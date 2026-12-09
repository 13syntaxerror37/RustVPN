//! WARP WireGuard enrollment. The API shape is documented by the wgcf project.
use crate::{checked, json::{self, Json}, quote, user, Runner};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;

const API: &str = "https://api.cloudflareclient.com/v0a5641/reg";
const ERR: &str = "Cloudflare returned an invalid WARP registration or profile.";

fn key_pair() -> Result<(String,String),String> {
    use std::ffi::{c_char,c_int,c_void};
    use std::ptr::null_mut;

    #[link(name="crypto")]
    extern "C" {
        fn EVP_PKEY_Q_keygen(ctx: *mut c_void, propq: *const c_char, kind: *const c_char, ...) -> *mut c_void;
        fn EVP_PKEY_get_raw_private_key(key: *const c_void, out: *mut u8, len: *mut usize) -> c_int;
        fn EVP_PKEY_get_raw_public_key(key: *const c_void, out: *mut u8, len: *mut usize) -> c_int;
        fn EVP_PKEY_free(key: *mut c_void);
    }
    let mut secret = [0u8;32];
    let mut public = [0u8;32];
    let (mut secret_len, mut public_len) = (32usize,32usize);
    let valid = unsafe {
        let pkey = EVP_PKEY_Q_keygen(null_mut(), std::ptr::null(), b"X25519\0".as_ptr().cast());
        if pkey.is_null() { return Err("Could not generate a WireGuard key.".into()); }
        let ok = EVP_PKEY_get_raw_private_key(pkey,secret.as_mut_ptr(),&mut secret_len) == 1 &&
            EVP_PKEY_get_raw_public_key(pkey,public.as_mut_ptr(),&mut public_len) == 1;
        EVP_PKEY_free(pkey);
        ok
    };
    if !valid || secret_len!=32 || public_len!=32 { return Err("Invalid WireGuard key length.".into()); }
    // WireGuard uses the clamped representation of the X25519 private key.
    secret[0] &= 248;
    secret[31] = (secret[31] & 127) | 64;
    Ok((base64_key(&secret),base64_key(&public)))
}
fn base64_key(bytes: &[u8;32]) -> String {
    const ALPHABET: &[u8;64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = String::with_capacity(44);
    for chunk in bytes.chunks(3) {
        let n = ((chunk[0] as usize) << 16) | ((chunk[1] as usize) << 8) | chunk.get(2).copied().unwrap_or(0) as usize;
        for shift in [18,12,6] { result.push(ALPHABET[(n >> shift) & 63] as char); }
        result.push(if chunk.len()==3 { ALPHABET[n & 63] as char } else { '=' });
    }
    result
}
fn text<'a>(json: &'a Json, key: &str) -> Result<&'a str,&'static str> {
    json.get(key).and_then(Json::text).filter(|s| !s.is_empty()).ok_or(ERR)
}
fn config_profile(response: &Json, secret: &str) -> Result<String,&'static str> {
    let config = response.get("config").ok_or(ERR)?;
    let addresses = config.get("interface").and_then(|v|v.get("addresses")).ok_or(ERR)?;
    let v4: Ipv4Addr = text(addresses,"v4")?.parse().map_err(|_|ERR)?;
    let v6: Ipv6Addr = text(addresses,"v6")?.parse().map_err(|_|ERR)?;
    let peer = config.get("peers").and_then(Json::array).and_then(|a|a.first()).ok_or(ERR)?;
    let key = text(peer,"public_key")?;
    if key.len()!=44 || !key.ends_with('=') ||
        !key.as_bytes()[..43].iter().copied().all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c)) { return Err(ERR); }
    let endpoint = peer.get("endpoint").ok_or(ERR)?;
    let port = endpoint.get("ports").and_then(Json::array).and_then(|p|p.first()).and_then(|p| {
        if let Json::Number(n)=p {
            if *n>=1.0 && *n<=65535.0 && n.fract()==0.0 { return Some(*n as u16); }
        }
        None
    }).unwrap_or(2408);
    let remote = text(endpoint,"host").ok().and_then(|host| {
        if let Ok(addr)=host.parse::<SocketAddr>() { return Some(addr.to_string()); }
        let (name,port)=host.rsplit_once(':')?;
        if port.parse::<u16>().ok()? == 0 || !name.ends_with(".cloudflareclient.com") ||
            !name.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)) { return None; }
        Some(host.to_owned())
    }).or_else(|| {
        let host=text(endpoint,"v4").ok()?.parse::<Ipv4Addr>().ok()
            .or_else(|| text(endpoint,"v4").ok()?.parse::<std::net::SocketAddrV4>().ok().map(|a|*a.ip()))?;
        Some(SocketAddr::from((host,port)).to_string())
    }).or_else(|| {
        let host=text(endpoint,"v6").ok()?.parse::<Ipv6Addr>().ok()
            .or_else(|| text(endpoint,"v6").ok()?.parse::<std::net::SocketAddrV6>().ok().map(|a|*a.ip()))?;
        Some(SocketAddr::from((host,port)).to_string())
    }).ok_or(ERR)?;
    Ok(format!("[Interface]\nPrivateKey = {secret}\nAddress = {v4}/32, {v6}/128\nDNS = 1.1.1.1, 1.0.0.1, 2606:4700:4700::1111, 2606:4700:4700::1001\nMTU = 1280\n[Peer]\nPublicKey = {key}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = {remote}\n"))
}
fn request<R: Runner>(r: &R, args: &[&str], url: &str) -> Result<Json,String> {
    let mut command=vec!["--disable","--noproxy","*","--fail","--silent","--show-error","--http1.1",
        "--tlsv1.2","--tls-max","1.2","--ciphers","ECDHE-ECDSA-AES256-GCM-SHA384:ECDHE-RSA-AES256-GCM-SHA384",
        "--connect-timeout","10","--max-time","20","--max-filesize","65536",
        "--user-agent","1.1.1.1/6.38.9-5641 (Android 16.0.0)","--header","CF-Client-Version: a-6.38.9-5641",
        "--header","Accept:","--header","Connection: Keep-Alive"];
    command.extend_from_slice(args);
    command.push(url);
    let stage = if url == API { "registration" } else { "profile retrieval" };
    let response=checked(r,"curl",&command,23).map_err(|error| {
        // Curl's normal error output contains transport details or the HTTP status.
        // Keep the response body, authorization headers, and request parameters private.
        format!("Cloudflare WARP {stage} at api.cloudflareclient.com: {error}")
    })?;
    json::parse(&response).map_err(|_|ERR.into())
}
pub(crate) fn enroll<R:Runner>(r: &R, dir: &Path) -> Result<String,String> {
    enroll_once(r, dir, true)
}
fn enroll_once<R:Runner>(r: &R, dir: &Path, renew: bool) -> Result<String,String> {
    let pending=dir.join("wireguard-registration.json");
    let (secret,device)=match std::fs::read_to_string(&pending) {
        Ok(stored) => {
            let device=json::parse(&stored).map_err(|_|ERR)?;
            (text(&device,"private_key")?.to_owned(),device)
        }
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => {
            let (secret,public)=key_pair()?;
            let timestamp=checked(r,"date",&["-u","+%Y-%m-%dT%H:%M:%S.000Z"],5)?;
            let payload=format!(r#"{{"key":{},"tos":{},"install_id":"","fcm_token":"","serial_number":"","locale":"en_US","model":"PC","os_version":"16.0.0","key_type":"curve25519","tunnel_type":"wireguard"}}"#,quote(&public),quote(&timestamp));
            let device=request(r,&["--header","Content-Type: application/json; charset=UTF-8","--data-binary",&payload],API)?;
            if let Ok(profile)=config_profile(&device,&secret) { return Ok(profile); }
            let stored=format!(r#"{{"private_key":{},"id":{},"token":{}}}"#,quote(&secret),quote(text(&device,"id")?),quote(text(&device,"token")?));
            user::write_private(&pending,stored.as_bytes())?;
            (secret,device)
        }
        Err(_) => return Err("Could not read the saved WARP registration.".into()),
    };
    let id=text(&device,"id")?;
    let token=text(&device,"token")?;
    if id.len()>128 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)) ||
        token.len()>4096 || !token.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_./+=~".contains(&c)) { return Err(ERR.into()); }
    let header=dir.join("wireguard-authorization");
    let header_arg=format!("@{}",user::text(&header)?);
    user::write_private(&header,format!("Authorization: Bearer {token}\n").as_bytes())?;
    let result=request(r,&["--header",&header_arg],&format!("{API}/{id}"));
    let _=std::fs::remove_file(&header);
    match result {
        Err(error) if renew && ["401", "404", "410"].iter().any(|status| {
            error.ends_with(&format!("requested URL returned error: {status}"))
        }) => {
            crate::diagnostic("INFO","Cloudflare invalidated the pending WARP registration. Registering a new identity.");
            std::fs::remove_file(&pending).map_err(|e| format!("Could not discard the stale registration: {e}"))?;
            enroll_once(r, dir, false)
        }
        result => Ok(config_profile(&result?,&secret)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn produces_a_dual_stack_profile_from_registration() {
        let (secret, public)=key_pair().unwrap();
        assert_eq!(secret.len(),44);
        assert_ne!(secret,public);
        let response=json::parse(&format!(r#"{{"config":{{"interface":{{"addresses":{{"v4":"172.16.0.2","v6":"2606:4700::2"}}}},"peers":[{{"public_key":"{public}","endpoint":{{"v4":"162.159.192.1:0","ports":[2408]}}}}]}}}}"#)).unwrap();
        let profile=config_profile(&response,&secret).unwrap();
        assert!(profile.contains("Endpoint = 162.159.192.1:2408\n"));
        assert!(profile.contains("AllowedIPs = 0.0.0.0/0, ::/0\n"));
    }
}
