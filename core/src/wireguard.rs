//! Prepare provider profiles for GotaTun and recognize legacy NetworkManager sessions.
use crate::{checked, riseup, user, valid_uuid, Runner, State};
use std::fs;
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    Warp,
    Proton,
}

impl Provider {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        match id {
            "warp" => Some(Self::Warp),
            "proton" => Some(Self::Proton),
            _ => None,
        }
    }

    pub(crate) fn interface(self) -> &'static str { crate::TUNNEL }

    fn legacy_interface(self) -> &'static str {
        match self { Self::Warp => "rustwarp", Self::Proton => "rustproton" }
    }

    pub(crate) fn id(self) -> &'static str {
        match self { Self::Warp => "warp", Self::Proton => "proton" }
    }

    fn name(self) -> &'static str {
        match self { Self::Warp => "RustVPN Cloudflare", Self::Proton => "RustVPN Proton VPN" }
    }

    fn config_path(self) -> Result<std::path::PathBuf, String> {
        Ok(user::data_dir()?.join("wireguard").join(format!("{}.conf", self.legacy_interface())))
    }

    fn uuid_file(self) -> Result<std::path::PathBuf, String> {
        let file = match self { Self::Warp => "warp.uuid", Self::Proton => "proton.uuid" };
        Ok(user::data_dir()?.join(file))
    }

    fn own_uuid(self) -> Option<String> {
        let text = fs::read_to_string(self.uuid_file().ok()?).ok()?;
        valid_uuid(text.trim()).then(|| text.trim().to_string())
    }
}

static VERIFIED: Mutex<Option<(String, Instant)>> = Mutex::new(None);

pub(crate) fn import(provider: Provider, path: &str) -> Result<String, String> {
    let _lock = user::lock()?;
    if !fs::metadata(path).map(|m| m.is_file()).unwrap_or(false) {
        return Err("Select a regular WireGuard configuration file.".into());
    }
    let file = fs::File::open(path).map_err(|e| format!("Cannot open WireGuard file: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Select a regular WireGuard configuration file.".into());
    }
    let mut config = String::new();
    file.take(16385).read_to_string(&mut config).map_err(|_| "Cannot read WireGuard configuration")?;
    let config = validate(&config)?;
    user::write_private(&provider.config_path()?, config.as_bytes())?;
    Ok("WireGuard profile saved privately. The tunnel is verified on Connect.".into())
}

/// Enroll after the user accepts the provider's terms in the GUI.
pub(crate) fn enroll_warp<R: Runner>(r: &R) -> Result<String, String> {
    let _lock=user::lock()?;
    let profile = Provider::Warp.config_path()?;
    if profile.is_file() { return Ok("Saved WARP profile is ready.".into()); }
    crate::ensure_other_vpn_idle()?;
    crate::ensure_nm_clear(r,None)?;
    if riseup::legacy_running(r) { return Err("Stop the previous VPN first.".into()); }

    let config = validate(&crate::kill_switch::warp_profile()?)?;
    user::write_private(&profile,config.as_bytes())?;
    Ok("Cloudflare WARP profile generated and saved privately.".into())
}

pub(crate) fn service_enroll_warp() -> Result<String, String> {
    crate::ensure_other_vpn_idle()?;
    if crate::sys::interface_exists(crate::TUNNEL) {
        return Err("Disconnect the current VPN before registering Cloudflare WARP.".into());
    }
    let dir = crate::sys::path("/var/lib/rustvpn/warp-wireguard");
    let dir = dir.as_path();
    let profile = dir.join("profile.conf");
    if profile.is_file() { return fs::read_to_string(profile).map_err(|error| error.to_string()); }
    let config = validate(&crate::warp::enroll(&crate::System, dir)?)?;
    user::write_private(&profile, config.as_bytes())?;
    let _ = fs::remove_file(dir.join("wireguard-registration.json"));
    Ok(config)
}

pub(crate) fn validate(config: &str) -> Result<String, String> {
    if config.len() > 16384 { return Err("WireGuard profile is too large.".into()); }
    let mut section = "";
    let mut result = String::new();
    let mut interface = false;
    let mut peer = false;
    let mut fields = std::collections::HashSet::new();
    let mut default_route = false;
    let mut ipv6_address=false;
    let invalid = "Expected one WireGuard interface and peer with keys, endpoint, an IPv6 address and full IPv4 and IPv6 routes. Hooks and custom routing are unsupported.";
    for raw in config.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() { continue; }
        match line {
            "[Interface]" if !interface && !peer => { interface = true; section = "interface"; }
            "[Peer]" if interface && !peer => { peer = true; section = "peer"; }
            _ => {
                let (key, value) = line.split_once('=').ok_or(invalid)?;
                let (key, value) = (key.trim(), value.trim());
                let accepted = match section {
                    "interface" => ["PrivateKey", "Address", "DNS", "MTU"].contains(&key),
                    "peer" => ["PublicKey", "PresharedKey", "AllowedIPs", "Endpoint", "PersistentKeepalive"].contains(&key),
                    _ => false,
                };
                if !accepted || value.is_empty() || value.chars().any(char::is_control) || !fields.insert(key) {
                    return Err(invalid.into());
                }
                if key=="Address" {ipv6_address=value.split(',').filter_map(|ip|ip.trim().split('/').next())
                    .any(|ip|ip.parse::<std::net::Ipv6Addr>().is_ok());}
                if key=="AllowedIPs" {default_route=["0.0.0.0/0","::/0"].iter().all(|route|value.split(',').any(|ip|ip.trim()==*route));}
            }
        }
        result.push_str(line);
        result.push('\n');
    }
    if !peer || !ipv6_address || !default_route || !["PrivateKey", "PublicKey", "Address", "Endpoint"].iter().all(|key| fields.contains(*key)) {
        return Err(invalid.into());
    }
    Ok(result)
}

fn profile_state<R: Runner>(r: &R, provider: Provider, uuid: &str) -> Option<String> {
    let info = checked(r, "nmcli", &["--escape", "no", "-g",
        "connection.id,connection.type,connection.interface-name,GENERAL.STATE",
        "connection", "show", "uuid", uuid], 5).ok()?;
    let mut fields = info.lines();
    let name = fields.next()?;
    if !crate::routing_service::matches_name(name, provider.name()) ||
        fields.next() != Some("wireguard") || fields.next() != Some(provider.legacy_interface()) {
        return None;
    }
    Some(fields.next().unwrap_or("").into())
}

pub(crate) fn status<R: Runner>(r: &R, provider: Provider) -> (State, String) {
    if crate::gota::active().is_some_and(|(current, _, _)| provider == current) {
        return if crate::tunnel_has_ipv4_route(r, provider.interface()) {
            (State::Connected, "WireGuard · GotaTun".into())
        } else {
            (State::Connecting, "Waiting for the WireGuard route.".into())
        };
    }
    if let Some(uuid) = provider.own_uuid() {
        if let Some(state) = profile_state(r, provider, &uuid) {
            if state == "activated" {
                let confirmed = VERIFIED.lock().ok().and_then(|entry| entry.as_ref()
                    .map(|(id, time)| id == &uuid && time.elapsed() < Duration::from_secs(45))).unwrap_or(false);
                let ready = if confirmed { crate::tunnel_has_ipv4_route(r,provider.legacy_interface()) }
                    else { verify_on(r, provider, provider.legacy_interface()).is_ok() };
                if ready {
                    if !confirmed {
                        if let Ok(mut entry) = VERIFIED.lock() { *entry = Some((uuid, Instant::now())); }
                    }
                    return (State::Connected, "WireGuard · verified tunnel egress".into());
                }
                return (State::Connecting, "Waiting for verified WireGuard egress.".into());
            }
            if state == "activating" { return (State::Connecting, "Starting WireGuard".into()); }
            if state == "deactivating" { return (State::Disconnecting, "Stopping WireGuard".into()); }
        }
    }
    if provider.config_path().map(|p| p.is_file()).unwrap_or(false) {
        (State::Disconnected, "Imported WireGuard profile ready".into())
    } else {
        let message = match provider {
            Provider::Warp => "WARP enrollment will start on Connect.",
            Provider::Proton => "Download a WireGuard profile from your Proton account.",
        };
        (State::NeedsSetup, message.into())
    }
}

pub(crate) fn verify<R: Runner>(r: &R, provider: Provider) -> Result<(), String> {
    verify_on(r, provider, provider.interface())
}

pub(crate) fn verify_on<R: Runner>(r: &R, provider: Provider, device: &str) -> Result<(), String> {
    if !crate::tunnel_has_ipv4_route(r,device) {
        return Err("The system IPv4 route did not switch to the WireGuard tunnel.".into());
    }
    if !ipv6_routes_via(r, device)? {
        return Err("Missing IPv6 route through the WireGuard tunnel. Check the profile and IPv6 settings.".into());
    }
    let interface = curl_interface(device)?;
    // Windows curl (Schannel) may fetch a revocation list during the handshake,
    // which can outlast the probe's time limit for the service account. The
    // probe only checks egress; it sends nothing that needs revocation checks.
    let revocation: &[&str] = if cfg!(windows) { &["--ssl-no-revoke"] } else { &[] };
    let mut args = vec!["--disable", "--noproxy", "*", "--fail", "--silent", "--show-error"];
    args.extend_from_slice(revocation);
    args.extend_from_slice(&["--interface", &interface, "--resolve", "www.cloudflare.com:443:104.16.123.96,104.16.124.96",
        "--connect-timeout", "3", "--max-time", "4", "https://www.cloudflare.com/cdn-cgi/trace"]);
    let trace = checked(r, "curl", &args, 5)?;
    if confirms_egress(provider, &trace) { Ok(()) }
    else { Err("Could not verify egress through the imported WireGuard tunnel.".into()) }
}

#[cfg(unix)]
fn ipv6_routes_via<R: Runner>(r: &R, device: &str) -> Result<bool, String> {
    let v6=checked(r,"ip",&["-6","route","get","2620:fe::fe"],5)?;
    Ok(v6.split_whitespace().zip(v6.split_whitespace().skip(1)).any(|pair|pair==("dev",device)))
}
#[cfg(windows)]
fn ipv6_routes_via<R: Runner>(_: &R, device: &str) -> Result<bool, String> {
    Ok(crate::sys::net::routes_via(device, "2620:fe::fe".parse().expect("fixed probe address")))
}
/// curl's --interface value that pins the probe to the tunnel.
#[cfg(unix)]
fn curl_interface(device: &str) -> Result<String, String> { Ok(format!("if!{device}")) }
/// Windows curl binds to a source address rather than an interface name.
#[cfg(windows)]
fn curl_interface(device: &str) -> Result<String, String> {
    crate::sys::net::interface_ipv4(device).map(|ip| ip.to_string()).ok_or_else(|| "The WireGuard tunnel has no IPv4 address.".into())
}
fn confirms_egress(provider: Provider, trace: &str) -> bool {
    match provider {
        Provider::Warp => trace.lines().any(|line| matches!(line, "warp=on" | "warp=plus")),
        Provider::Proton => trace.lines().filter_map(|line| line.strip_prefix("ip="))
            .any(|ip| ip.parse::<std::net::Ipv4Addr>().is_ok()),
    }
}

fn pinned_profile(path: &std::path::Path, provider: Provider, guard: bool) -> Result<String, String> {
    use std::net::{SocketAddr, ToSocketAddrs};
    let config = validate(&fs::read_to_string(path).map_err(|_| "Could not read the WireGuard profile.")?)?;
    let directory = path.parent().ok_or("Missing profile directory")?.join("guarded");
    user::private_dir(&directory)?;
    let cache = directory.join(format!("{}.endpoint", provider.legacy_interface()));
    let mut pinned = String::new();
    let mut endpoint = None;
    for line in config.lines() {
        if let Some(("Endpoint", value)) = line.split_once('=').map(|(k,v)| (k.trim(), v.trim())) {
            let cached = fs::read_to_string(&cache).ok().and_then(|text| {
                let (original, address) = text.split_once('\n')?;
                (original == value).then(|| address.trim().parse::<SocketAddr>().ok()).flatten()
            });
            let address = if let Ok(address) = value.parse::<SocketAddr>() { address }
                else if crate::kill_switch::armed() { cached.ok_or("No cached address for this VPN endpoint while the firewall is armed.")? }
                else {
                    let mut addresses: Vec<_> = value.to_socket_addrs().into_iter().flatten().collect();
                    addresses.sort_by_key(|address| !address.is_ipv4());
                    addresses.first().copied().or(cached).ok_or("Could not resolve the WireGuard endpoint.")?
                };
            user::write_private(&cache, format!("{value}\n{address}").as_bytes())?;
            pinned.push_str(&format!("Endpoint = {address}\n"));
            endpoint = Some(address);
        } else { pinned.push_str(line); pinned.push('\n'); }
    }
    let endpoint = endpoint.ok_or("Missing WireGuard endpoint")?;
    crate::kill_switch::prepare(provider.interface(), "wireguard", &endpoints(provider, endpoint), guard)?;
    Ok(pinned)
}

pub(crate) fn endpoints(provider: Provider, endpoint: std::net::SocketAddr) -> Vec<std::net::SocketAddr> {
    let mut result = vec![endpoint];
    if provider == Provider::Warp {
        for port in [2408, 500, 1701, 4500] {
            if port != endpoint.port() {
                let mut peer = endpoint;
                peer.set_port(port);
                result.push(peer);
            }
        }
    }
    result
}

pub(crate) fn prime<R:Runner>(r:&R, provider:Provider)->Result<(),String>{
    if matches!(provider,Provider::Warp){enroll_warp(r)?;}
    pinned_profile(&provider.config_path()?,provider,false).map(drop)
}
pub(crate) fn connect<R: Runner>(r: &R, provider: Provider, mode: Option<&str>, guard: bool) -> Result<(String, String), String> {
    let _lock = user::lock()?;
    crate::ensure_nm_clear(r, None)?;
    if riseup::legacy_running(r) { return Err("Stop the previous VPN first.".into()); }
    if !crate::kill_switch::available() {
        return Err("WireGuard requires the RustVPN system service. Run install.sh.".into());
    }
    let pinned = pinned_profile(&provider.config_path()?, provider, guard)?;
    let mode = mode.unwrap_or("default");
    if let Err(error) = crate::kill_switch::request(&format!("wireguard {} {mode} {pinned}", provider.id())) {
        crate::kill_switch::after_disconnect()?;
        return Err(error);
    }
    let (_, uuid, _) = crate::gota::active().ok_or("WireGuard stopped during activation.")?;
    Ok(("GotaTun WireGuard tunnel egress verified.".into(), uuid))
}

pub(crate) fn disconnect<R: Runner>(r: &R, provider: Provider) -> Result<String, String> {
    let _lock = user::lock()?;
    if crate::gota::active().is_some_and(|(current, _, _)| provider == current) {
        crate::kill_switch::request("wireguard-stop")?;
        return Ok("WireGuard disconnected.".into());
    }
    let uuid = provider.own_uuid().filter(|id| profile_state(r, provider, id).is_some()).ok_or("No active RustVPN WireGuard profile")?;
    checked(r, "nmcli", &["--wait", "15", "connection", "down", "uuid", &uuid], 17)?;
    if let Ok(mut entry) = VERIFIED.lock() { *entry = None; }
    if checked(r,"nmcli",&["connection","delete","uuid",&uuid],10).is_err() {
        return Ok("WireGuard disconnected. NetworkManager retained the inactive profile for cleanup on the next connection.".into());
    }
    if let Ok(path)=provider.uuid_file() { let _=fs::remove_file(path); }
    Ok("WireGuard disconnected and the temporary connection profile was removed.".into())
}


#[cfg(test)]
mod tests {
    use super::{confirms_egress, endpoints, validate, Provider};

    #[test]
    fn only_warp_tries_alternate_udp_ports_on_the_same_peer_ip() {
        let peer = "162.159.192.1:2408".parse::<std::net::SocketAddr>().unwrap();
        assert_eq!(endpoints(Provider::Proton, peer), [peer]);
        let warp = endpoints(Provider::Warp, peer);
        assert!(warp.iter().all(|candidate| candidate.ip() == peer.ip()));
        assert_eq!(warp.iter().map(|candidate| candidate.port()).collect::<Vec<_>>(), [2408, 500, 1701, 4500]);
    }

    #[test]
    fn proton_verification_does_not_require_cloudflare_warp() {
        let trace = "ip=192.0.2.1\nwarp=off\n";
        assert!(confirms_egress(Provider::Proton, trace));
        assert!(!confirms_egress(Provider::Warp, trace));
        assert!(!confirms_egress(Provider::Proton, "ip=invalid\n"));
    }
    #[test]
    fn import_rejects_hooks_and_split_ipv4() {
        let base="[Interface]\nPrivateKey = dummy\nAddress = 192.0.2.4/32, 2001:db8::4/128\n[Peer]\nPublicKey = dummy\nEndpoint = example.com:2408\nAllowedIPs = 0.0.0.0/0, ::/0\n";
        assert!(validate(base).is_ok());
        assert!(validate(&base.replace("0.0.0.0/0","192.0.2.0/24")).is_err());
        assert!(validate(&base.replace("[Peer]","PostUp = unwanted\n[Peer]")).is_err());
    }
}
