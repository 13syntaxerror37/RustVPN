//! Fixed HTTPS endpoints used by the privileged service for setup and metadata.
use crate::kill_switch::SetupRoute;
use bytes::Bytes;
use http::{Request, Method, header};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use std::{future::Future, sync::{Arc, OnceLock}, time::Duration};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpStream, runtime::Runtime};
use tokio_rustls::TlsConnector;

pub(crate) const WARP_HOST: &str = "api.cloudflareclient.com";
pub(crate) const SETUP_MARK: u32 = 42429;
pub(crate) const LIMIT: usize = 65_536;

pub(crate) fn runtime() -> Result<&'static Runtime, String> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME.get_or_init(|| tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2).enable_all().build().map_err(|error| error.to_string()))
        .as_ref().map_err(Clone::clone)
}

pub(crate) fn tls() -> Arc<rustls::ClientConfig> {
    static TLS: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    TLS.get_or_init(|| {
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions().expect("AWS-LC supports TLS 1.2 and 1.3")
            .with_root_certificates(roots).with_no_client_auth())
    }).clone()
}

pub(crate) struct Reply {
    pub status: u16,
    pub body: String,
}

async fn send(
    stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    host: &str,
    request: Request<Full<Bytes>>,
) -> Result<Reply, String> {
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| "Invalid setup host")?;
    let stream = TlsConnector::from(tls()).connect(name, stream).await
        .map_err(|error| format!("TLS handshake failed: {error}"))?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await
        .map_err(|error| format!("HTTPS setup failed: {error}"))?;
    struct Driver(tokio::task::AbortHandle);
    impl Drop for Driver {
        fn drop(&mut self) { self.0.abort(); }
    }
    let _driver = Driver(tokio::spawn(connection).abort_handle());
    let response = sender.send_request(request).await.map_err(|_| "HTTPS request failed")?;
    let status = response.status().as_u16();
    let bytes = Limited::new(response.into_body(), LIMIT).collect().await
        .map_err(|_| "Invalid or oversized HTTPS response")?.to_bytes();
    let body = String::from_utf8(bytes.to_vec()).map_err(|_| "HTTPS response was not UTF-8")?;
    Ok(Reply { status, body })
}

pub(crate) fn wait<T>(limit: Duration, future: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    crate::attempt::check()?;
    runtime()?.block_on(async {
        tokio::select! {
            result = tokio::time::timeout(limit, future) => result.map_err(|_| "HTTPS setup request timed out".to_owned())?,
            () = async {
                while !crate::attempt::cancelled() { tokio::time::sleep(Duration::from_millis(50)).await; }
            } => Err(crate::attempt::CANCELLED.into()),
        }
    })
}

async fn connect_ipv4(address: std::net::Ipv4Addr, guarded: bool) -> std::io::Result<TcpStream> {
    let socket = tokio::net::TcpSocket::new_v4()?;
    if guarded { crate::sys::mark_socket(socket2::SockRef::from(&socket), SETUP_MARK)?; }
    socket.connect((address, 443).into()).await
}

async fn direct_connect(host: &str, guarded: bool) -> Result<TcpStream, String> {
    // Use HTTPS bootstrap when system DNS is blocked or WARP is being enrolled.
    if !guarded && host != WARP_HOST {
        return TcpStream::connect((host, 443)).await.map_err(|error| error.to_string());
    }
    const RESOLVER: &str = "cloudflare-dns.com";
    let query = Request::get(format!("/dns-query?name={host}&type=A"))
        .header(header::HOST, RESOLVER).header(header::CONNECTION, "close")
        .header(header::ACCEPT, "application/dns-json")
        .body(Full::new(Bytes::new())).map_err(|error| error.to_string())?;
    let stream = connect_ipv4(std::net::Ipv4Addr::new(1, 1, 1, 1), guarded).await
        .map_err(|error| format!("Could not reach the setup resolver: {error}"))?;
    let response = send(stream, RESOLVER, query).await?;
    if response.status != 200 {
        return Err(format!("Setup resolver returned HTTP {}.", response.status));
    }
    let data = crate::json::parse(&response.body)?;
    if !matches!(data.get("Status"), Some(crate::json::Json::Number(code)) if *code == 0.0) {
        return Err("Setup resolver could not resolve the API host.".into());
    }
    let addresses = data.get("Answer").and_then(crate::json::Json::array).unwrap_or_default();
    for answer in addresses {
        if !matches!(answer.get("type"), Some(crate::json::Json::Number(kind)) if *kind == 1.0) { continue; }
        let Some(address) = answer.get("data").and_then(crate::json::Json::text)
            .and_then(|value| value.parse::<std::net::Ipv4Addr>().ok()) else { continue; };
        if address.is_private() || address.is_loopback() || address.is_link_local() ||
            address.is_unspecified() || address.is_multicast() || address.is_broadcast() { continue; }
        if let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(3), connect_ipv4(address, guarded)).await {
            return Ok(stream);
        }
    }
    Err("Could not connect to any address returned by the setup resolver.".into())
}

pub(crate) fn request(
    host: &str, path: &str, method: Method, headers: &[(&str, &str)], body: &str,
) -> Result<Reply, String> {
    if !path.starts_with('/') || path.starts_with("//") || path.len() > 2048 || body.len() > LIMIT {
        return Err("Invalid HTTPS setup request.".into());
    }
    let mut builder = Request::builder().method(method).uri(path)
        .header(header::HOST, host).header(header::CONNECTION, "close");
    for (name, value) in headers {
        if !value.is_empty() { builder = builder.header(*name, *value); }
    }
    let request = builder.body(Full::new(Bytes::copy_from_slice(body.as_bytes())))
        .map_err(|_| "Invalid HTTPS setup request headers.")?;
    crate::kill_switch::with_control_https(|route| {
        let use_tor = matches!(route, SetupRoute::Tor);
        let deadline = if use_tor {
            crate::diagnostic("INFO", &format!("Mustela VPN setup HTTPS to {host} via Tor."));
            40
        } else { 10 };
        wait(Duration::from_secs(deadline), async {
            if use_tor {
                let stream = crate::tor_setup::connect(host).await?;
                send(stream, host, request).await
            } else {
                let stream = direct_connect(host, matches!(route, SetupRoute::Direct)).await
                    .map_err(|error| format!("Could not reach {host}: {error}"))?;
                send(stream, host, request).await
            }
        }).map_err(|error| {
            if use_tor && error != crate::attempt::CANCELLED {
                format!("Tor setup for {host}: {error}")
            } else { error }
        })
    })
}
