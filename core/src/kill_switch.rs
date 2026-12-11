//! A runtime-only firewall controlled by the administrator-authorized desktop user.
use crate::{checked, Runner, System};
use std::{fs, io::{self, Read, Write}, net::{IpAddr, SocketAddr},
    os::{fd::AsRawFd, unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}}},
    sync::atomic::{AtomicBool, Ordering}, thread, time::{Duration, Instant}};

const OWNER_FILE: &str = "/etc/mustela-firewall-owner";
const SOCKET: &str = "/run/mustela-firewall.sock";
const TOR_OFF: &str = "/var/lib/mustela/tor-setup-off";
const LOCK: &str = "/var/lib/mustela/block-offline";
const ARMED: &str = "/run/mustela-killswitch-armed";
const TABLE: &str = "mustela_killswitch";
const COMMENT: &str = "Mustela VPN kill switch";
static FIREWALL_UPDATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
const MAX_REQUEST: u64 = 32_768;

fn owner() -> Option<u32> {
    let uid = fs::read_to_string(OWNER_FILE).ok()?.trim().parse().ok()?;
    (uid != 0).then_some(uid)
}

pub(crate) fn available() -> bool {
    owner() == Some(crate::user::uid()) && std::path::Path::new(SOCKET).exists()
}

pub(crate) fn armed() -> bool { std::path::Path::new(ARMED).exists() }
pub(crate) fn offline_armed() -> bool { fs::read_to_string(ARMED).as_deref().ok() == Some("offline") }

pub(crate) fn request(message: &str) -> Result<(), String> {
    exchange(message, false).map(drop)
}

pub(crate) fn warp_profile() -> Result<String, String> {
    exchange("warp-enroll", true)
}

pub(crate) fn fetch_https(resource: &str) -> Result<String, String> {
    exchange(&format!("https {resource}"), true)
}

fn exchange(message: &str, fetch_profile: bool) -> Result<String, String> {
    let cancellable = crate::attempt::source() == crate::attempt::DESKTOP
        && ["wireguard ", "openvpn ", "masque ", "bridge ", "masque-prepare", "warp-enroll", "https "]
            .iter().any(|prefix| message.starts_with(prefix));
    if cancellable && crate::attempt::cancelled() {
        return Err(crate::attempt::CANCELLED.into());
    }
    let mut stream = UnixStream::connect(SOCKET).map_err(|e| format!("Mustela VPN firewall service is unavailable: {e}"))?;
    let seconds = if message == "sync" || cancellable || message == "masque-prepare" || message.starts_with("https ")
        || message.starts_with("wireguard ") || message.starts_with("openvpn ") || message.starts_with("masque ")
        { 90 } else { 16 };
    stream.set_read_timeout(Some(Duration::from_millis(100))).map_err(|e| e.to_string())?;
    stream.set_write_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
    stream.write_all(message.as_bytes()).map_err(|e| e.to_string())?;
    stream.shutdown(std::net::Shutdown::Write).map_err(|e| e.to_string())?;
    let mut output = Vec::new();
    let mut buffer = [0; 1024];
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        if cancellable && crate::attempt::cancelled() {
            drop(stream);
            // The service handles requests in order. Wait for the abandoned
            // request to finish rolling back before another connect is allowed.
            crate::attempt::scoped(-1, || request("sync"))?;
            return Err(crate::attempt::CANCELLED.into());
        }
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) if output.len() + size <= (if fetch_profile { 65_544 } else { 4096 }) =>
                output.extend_from_slice(&buffer[..size]),
            Ok(_) => return Err("Mustela VPN service response is too long.".into()),
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
                && Instant::now() < deadline => {},
            Err(error) => return Err(error.to_string()),
        }
    }
    let reply = String::from_utf8_lossy(&output);
    match reply.as_ref() {
        "ok" if !fetch_profile => Ok(String::new()),
        profile if fetch_profile && profile.starts_with("profile\n") => Ok(profile[8..].into()),
        data if fetch_profile && data.starts_with("data\n") => Ok(data[5..].into()),
        "" => Err("No response from the Mustela VPN firewall service.".into()),
        _ => Err(reply.into_owned()),
    }
}

pub(crate) fn prepare(device: &str, protocol: &str, endpoints: &[SocketAddr], guard: bool) -> Result<(), String> {
    let mut message = format!("arm {device} {protocol}");
    for endpoint in endpoints { message.push_str(&format!(" {endpoint}")); }
    crate::user::write_private(&crate::user::data_dir()?.join(format!("{device}.firewall")),message.as_bytes())?;
    if guard {request(&message)} else {Ok(())}
}

pub(crate) fn release() -> Result<(), String> {
    if available() { request("release") } else { Ok(()) }
}

pub(crate) fn tor_setup_enabled() -> bool { !std::path::Path::new(TOR_OFF).is_file() }

pub(crate) fn locked() -> bool { std::path::Path::new(LOCK).is_file() }

pub(crate) fn set_lock(enable: bool) -> Result<(), String> {
    request(if enable { "lock" } else { "unlock" })
}

pub(crate) fn after_disconnect() -> Result<(), String> {
    if locked() { request("idle") } else { release() }
}

pub(crate) fn restore() -> Result<(), String> {
    after_disconnect_service()
}

#[derive(Clone, Copy)]
pub(crate) enum SetupRoute { Normal, Tor, Direct }

fn idle_rules(route: SetupRoute) -> String {
    let enrollment = match route {
        SetupRoute::Normal => String::new(),
        SetupRoute::Tor => format!(
            "meta skuid 0 meta mark {} meta l4proto tcp accept;", crate::tor_setup::RELAY_MARK),
        SetupRoute::Direct => format!(
            "meta skuid 0 meta mark {} tcp dport 443 accept;", crate::control_http::SETUP_MARK),
    };
    format!(r#"table inet {TABLE} {{
    comment "{COMMENT}";
    chain outbound {{ type filter hook output priority filter; policy drop;
        oifname "lo" accept;
        meta skuid 0 udp sport 68 udp dport 67 accept;
        {enrollment}
    }}
    chain transit {{ type filter hook forward priority filter; policy drop; }}
}}"#)
}

fn idle<R: Runner>(r: &R, route: SetupRoute) -> Result<(), String> {
    let mut script = idle_rules(route);
    if exists(r)? { script.insert_str(0, &format!("delete table inet {TABLE}\n")); }
    checked(r, "nft", &[&script], 6)?;
    fs::write(ARMED, "offline").map_err(|e| e.to_string())
}

pub(crate) fn with_control_https<T>(enroll: impl FnOnce(SetupRoute) -> Result<T, String>) -> Result<T, String> {
    if !armed() || !offline_armed() { return enroll(SetupRoute::Normal); }
    let _update = FIREWALL_UPDATE.lock().map_err(|_| "Firewall update lock failed")?;
    if !locked() || !offline_armed() {
        return Err("Offline VPN setup requests require the kill switch to be idle.".into());
    }
    crate::attempt::check()?;
    let route = if tor_setup_enabled() { SetupRoute::Tor } else { SetupRoute::Direct };
    crate::attempt::scoped(-1, || idle(&System, route))?;
    let result = enroll(route);
    // Restore the original block even when the desktop cancels the request.
    crate::attempt::scoped(-1, || idle(&System, SetupRoute::Normal))?;
    result
}

pub(crate) fn control_url(resource: &str) -> Option<&'static str> {
    Some(match resource {
        "riseup-gateways" => "https://api.black.riseup.net/3/config/eip-service.json",
        "riseup-cert" => "https://api.black.riseup.net/3/cert",
        "riseup-ca" => "https://black.riseup.net/ca.crt",
        "release-mustela" => {
            static RELEASE_URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
            RELEASE_URL.get_or_init(|| format!("https://api.github.com/repos/{}/releases/latest",
                option_env!("MUSTELA_RELEASE_REPOSITORY").unwrap_or("UnLovedCookie/MustelaVPN"))).as_str()
        }
        "engine-openvpn3" => "https://api.github.com/repos/OpenVPN/openvpn3/git/ref/heads/released",
        "engine-gotatun" => "https://api.github.com/repos/mullvad/gotatun/releases/latest",
        "engine-usque" => "https://api.github.com/repos/Diniboy1123/usque/releases/latest",
        "engine-arti" => "https://crates.io/api/v1/crates?q=arti-client&per_page=10",
        "engine-lyrebird" => "https://proxy.golang.org/gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird/@latest",
        "engine-quinn" => "https://crates.io/api/v1/crates?q=quinn&per_page=10",
        "engine-h3" => "https://crates.io/api/v1/crates?q=h3&per_page=10",
        "engine-h3-quinn" => "https://crates.io/api/v1/crates?q=h3-quinn&per_page=10",
        "engine-hyper" => "https://crates.io/api/v1/crates?q=hyper&per_page=10",
        _ => return None,
    })
}

fn control_get(resource: &str) -> Result<String, String> {
    let (host, path) = control_url(resource).and_then(|url| url.strip_prefix("https://"))
        .and_then(|url| url.split_once('/')).ok_or("Unknown VPN control request.")?;
    let reply = crate::control_http::request(host, &format!("/{path}"), http::Method::GET,
        &[("user-agent", "Mustela VPN")], "")?;
    if reply.status != 200 { return Err(format!("VPN control endpoint returned HTTP {}", reply.status)); }
    Ok(reply.body)
}

fn exists<R: Runner>(r: &R) -> Result<bool, String> {
    let reply = r.run("nft", &["list", "table", "inet", TABLE], 4)?;
    if !reply.success && reply.err.contains("No such file or directory") { return Ok(false); }
    let marker = format!("comment \"{COMMENT}\"");
    if reply.success && reply.out.lines().any(|line| line.trim().trim_end_matches(';') == marker) {
        return Ok(true);
    }
    if reply.success { Err("The firewall table name is already in use.".into()) }
    else { Err(format!("Could not inspect the Mustela VPN firewall: {}", reply.err.trim())) }
}

fn rules(device: &str, protocol: &str, endpoints: &[SocketAddr]) -> String {
    let mut script = format!(r#"table inet {TABLE} {{
    comment "{COMMENT}";
    chain outbound {{ type filter hook output priority filter; policy drop;
        oifname "lo" accept;
        oifname "{device}" accept;
        meta skuid 0 udp sport 68 udp dport 67 ip daddr {{ 255.255.255.255, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16 }} accept;
"#);
    use std::fmt::Write as _;
    if endpoints.iter().any(SocketAddr::is_ipv6) {
        script.push_str("        ip6 hoplimit 255 icmpv6 type { nd-router-solicit, nd-neighbor-solicit, nd-neighbor-advert } accept;\n");
    }
    for peer in endpoints {
        let family = if peer.is_ipv4() { "ip" } else { "ip6" };
        let socket = if protocol == "wireguard" { "meta mark 42427 udp" } else { protocol };
        let _ = writeln!(script, "        {family} daddr {} {socket} dport {} accept;", peer.ip(), peer.port());
    }
    let _ = write!(script, r#"    }}
    chain transit {{ type filter hook forward priority filter; policy drop;
        oifname "{device}" accept;
        iifname "{device}" ct state {{ established, related }} accept;
    }}
}}"#);
    script
}

pub(crate) fn service_arm(device:&str,endpoint:SocketAddr) -> Result<(),String> {
    apply(&System,&format!("arm {device} udp {endpoint}"))
}

pub(crate) fn after_disconnect_service() -> Result<(), String> {
    apply(&System, "idle")
}

fn apply<R: Runner>(r: &R, message: &str) -> Result<(), String> {
    if message == "sync" { return Ok(()); }
    if message == "wireguard-stop" {
        crate::gota::stop()?;
        let firewall = after_disconnect_service();
        return firewall.and(crate::routing_service::cleanup());
    }
    if let Some(args) = message.strip_prefix("wireguard ") {
        return crate::gota::start(args);
    }
    if message == "openvpn-stop" {
        crate::openvpn::stop()?;
        let firewall = after_disconnect_service();
        return firewall.and(crate::routing_service::cleanup());
    }
    if let Some(args) = message.strip_prefix("openvpn ") {
        return crate::openvpn::start(args);
    }
    if message=="bridge-stop"{crate::masque::close_bridge();return Ok(());}
    if let Some(args)=message.strip_prefix("bridge ") {
        let fields:Vec<_>=args.split_ascii_whitespace().collect();
        if let [endpoint,cert,iat]=fields.as_slice(){return crate::masque::open_bridge(endpoint,cert,iat);}
        return Err("Invalid bridge request".into());
    }
    if message=="masque-prepare"{return crate::masque::endpoint().map(|_|());}
    if message == "masque-stop" {
        let tunnel = crate::masque::stop();
        let firewall = after_disconnect_service();
        return tunnel.and(firewall).and(crate::routing_service::cleanup());
    }
    if let Some(args)=message.strip_prefix("masque ") {
        let (mode,guard)=args.split_once(' ').ok_or("Invalid MASQUE request")?;
        if !matches!(guard,"guard"|"open"){return Err("Invalid guard mode".into());}
        return crate::masque::start(mode,guard=="guard");
    }
    if let Some(device)=message.strip_prefix("live-masque ") {
        if device!=crate::masque::DEVICE || crate::masque::active().is_none(){return Err("No active MASQUE tunnel".into());}
        return apply(r,&format!("live arm {device} udp {}",crate::masque::endpoint()?));
    }
    let _update = FIREWALL_UPDATE.lock().map_err(|_| "Firewall update lock failed")?;
    if let Some(rule) = message.strip_prefix("live ") {
        let device = rule.split_whitespace().nth(1).ok_or("Missing tunnel")?;
        if !rule.starts_with("arm ") || !crate::tunnel_has_ipv4_route(r, device) {
            return Err("VPN route changed while enabling the kill switch".into());
        }
        return enable(r, || arm(r, rule));
    }
    match message {
        "tor-setup-on" => remove_marker(TOR_OFF),
        "tor-setup-off" => fs::write(TOR_OFF, "off").map_err(|error| error.to_string()),
        "lock" => enable(r, || idle(r, SetupRoute::Normal)),
        "idle" if locked() => idle(r, SetupRoute::Normal),
        "release" if locked() => Err("Turn off the kill switch first.".into()),
        "idle" | "release" => clear(r),
        "unlock" => {
            remove_marker(LOCK)?;
            clear(r)
        }
        _ => arm(r, message),
    }
}

fn enable<R: Runner>(r: &R, configure: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let previous = locked();
    fs::write(LOCK, "1").map_err(|error| error.to_string())?;
    if let Err(error) = configure() {
        if !previous {
            remove_marker(LOCK)?;
            clear(r)?;
        }
        return Err(error);
    }
    Ok(())
}

fn remove_marker(path: &str) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}

fn clear<R: Runner>(r: &R) -> Result<(), String> {
    if exists(r)? { checked(r, "nft", &["delete", "table", "inet", TABLE], 5)?; }
    remove_marker(ARMED)
}

fn arm<R: Runner>(r: &R, message: &str) -> Result<(), String> {
    let mut args = message.split_ascii_whitespace();
    let (Some("arm"), Some(device @ "mustela0"), Some(protocol @ ("udp" | "tcp" | "wireguard"))) =
        (args.next(), args.next(), args.next()) else { return Err("Invalid firewall request.".into()); };
    let endpoints = args.map(str::parse::<SocketAddr>).collect::<Result<Vec<_>,_>>()
        .map_err(|_| "The kill switch needs numeric VPN endpoints.")?;
    if endpoints.is_empty() || endpoints.len() > 1024 || endpoints.iter().any(|peer| {
        let ip: IpAddr = peer.ip();
        peer.port() == 0 || ip.is_unspecified() || ip.is_loopback() || ip.is_multicast()
            || matches!(peer, SocketAddr::V6(v6) if v6.scope_id() != 0 || v6.ip().to_ipv4_mapped().is_some())
    }) { return Err("Invalid VPN endpoints for the kill switch.".into()); }
    let mut script = rules(device, protocol, &endpoints);
    if exists(r)? { script.insert_str(0, &format!("delete table inet {TABLE}\n")); }
    // Publish the marker before applying the rule so a lost reply can still be recovered.
    let was_armed = armed();
    fs::write(ARMED, device).map_err(|e| e.to_string())?;
    if let Err(error) = checked(r, "nft", &[&script], 6) {
        if !was_armed { let _ = fs::remove_file(ARMED); }
        return Err(error);
    }
    Ok(())
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    // Linux SO_PEERCRED provides the UID assigned by the kernel.
    #[repr(C)]
    struct Credentials { pid: i32, uid: u32, gid: u32 }
    extern "C" { fn getsockopt(fd: i32, level: i32, name: i32,
        value: *mut Credentials, length: *mut u32) -> i32; }
    let mut credentials = Credentials { pid: 0, uid: 0, gid: 0 };
    let mut size = std::mem::size_of::<Credentials>() as u32;
    let rc = unsafe { getsockopt(stream.as_raw_fd(), 1, 17, &mut credentials, &mut size) };
    (rc == 0 && size as usize == std::mem::size_of::<Credentials>()).then_some(credentials.uid)
}

pub(crate) fn start(stop: &'static AtomicBool) -> Result<Option<thread::JoinHandle<()>>, String> {
    let Some(uid) = owner() else { return Ok(None); };
    match fs::remove_file(SOCKET) {
        Ok(()) => {},
        Err(e) if e.kind() == io::ErrorKind::NotFound => {},
        Err(e) => return Err(e.to_string()),
    }
    let listener = UnixListener::bind(SOCKET).map_err(|e| e.to_string())?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o666)).map_err(|e| e.to_string())?;
    Ok(Some(thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    if stop.load(Ordering::Relaxed) { break; }
                    if peer_uid(&stream) != Some(uid) { continue; }
                    if stream.set_read_timeout(Some(Duration::from_secs(2))).is_err() ||
                        stream.set_write_timeout(Some(Duration::from_secs(2))).is_err() { continue; }
                    let mut message = String::new();
                    let response = if (&mut stream).take(MAX_REQUEST + 1).read_to_string(&mut message).is_ok()
                        && message.len() as u64 <= MAX_REQUEST {
                        let result = crate::attempt::scoped(stream.as_raw_fd(), || {
                            if message == "warp-enroll" {
                                return crate::wireguard::service_enroll_warp().map(|profile| format!("profile\n{profile}"));
                            }
                            if let Some(resource) = message.strip_prefix("https ") {
                                return control_get(resource).map(|body| format!("data\n{body}"));
                            }
                            apply(&System, &message).map(|()| String::from("ok"))
                        });
                        let result = result.and_then(|reply| {
                            if message == "unlock" && crate::openvpn::active().is_none()
                                && crate::gota::active().is_none() && crate::masque::active().is_none() {
                                crate::routing_service::cleanup()?;
                            }
                            Ok(reply)
                        });
                        result.unwrap_or_else(|error| error)
                    } else { "Invalid firewall request.".into() };
                    let _ = stream.write_all(response.as_bytes());
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => { eprintln!("Mustela VPN firewall listener: {e}"); break; }
            }
        }
        let _ = fs::remove_file(SOCKET);
    })))
}

pub(crate) fn stop(handle: thread::JoinHandle<()>) {
    let _ = UnixStream::connect(SOCKET);
    let _ = handle.join();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn setup_exceptions_are_separate_and_limited_to_marked_service_sockets() {
        let offline = idle_rules(SetupRoute::Normal);
        let tor = idle_rules(SetupRoute::Tor);
        let direct = idle_rules(SetupRoute::Direct);
        assert!(!offline.contains("meta mark"));
        assert!(tor.contains("meta skuid 0 meta mark 42428 meta l4proto tcp accept"));
        assert!(!tor.contains("42429"));
        assert!(direct.contains("meta skuid 0 meta mark 42429 tcp dport 443 accept"));
        assert!(!direct.contains("42428"));
        for rules in [offline, tor, direct] {
            assert_eq!(rules.matches("policy drop").count(), 2);
            assert!(!rules.contains("udp dport 53"));
        }
    }
    #[test]
    fn control_requests_use_only_fixed_provider_resources() {
        assert!(control_url("riseup-gateways").unwrap().ends_with("/3/config/eip-service.json"));
        for target in ["https://example.com/", "riseup-cert/other", "engine-usque\nanything"] {
            assert!(control_url(target).is_none());
        }
    }
    #[test]
    fn firewall_rules_default_to_drop_and_scope_transport_exceptions() {
        let endpoints = ["192.0.2.4:2408".parse().unwrap(), "[2001:db8::4]:2408".parse().unwrap()];
        let script = rules("mustela0", "udp", &endpoints);
        assert_eq!(script.matches("policy drop").count(), 2);
        assert!(script.contains("ip daddr 192.0.2.4 udp dport 2408 accept"));
        assert!(script.contains("ip6 daddr 2001:db8::4 udp dport 2408 accept"));
        assert!(script.contains("oifname \"mustela0\" accept"));
        assert!(!script.contains("oifname \"wlan0\" accept"));
    }

    #[test]
    fn invalid_firewall_requests_are_rejected_before_nft() {
        struct NoCommands;
        impl Runner for NoCommands {
            fn run(&self, _: &str, _: &[&str], _: u64) -> Result<crate::Reply, String> {
                panic!("invalid request reached nft");
            }
        }
        for request in ["arm wlan0 udp 192.0.2.4:2408", "arm arbitrary0 tcp 192.0.2.4:2408",
            "arm mustela0 udp peer.example:2408", "arm mustela0 udp 127.0.0.1:53",
            "arm mustela0 udp [::ffff:192.0.2.4]:2408", "arm mustela0 udp 192.0.2.4:0"] {
            assert!(apply(&NoCommands, request).is_err(), "{request}");
        }
    }
}
