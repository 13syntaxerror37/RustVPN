//! A control plane. Established system backends handle encryption and packets.
mod attempt;
mod control_http;
mod dns_transport;
mod tor_setup;
mod json;
mod dns;
mod session;
mod dns_setup;
mod routing_service;
mod ipv6;
mod kill_switch;
mod masque;
mod openvpn;
mod user;
mod legacy;
mod wireguard;
mod warp;
mod gota;
mod riseup_pem;
pub mod riseup;
use std::ffi::{c_char, CStr, CString};
use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const TUNNEL: &str = "rustvpn0";
const SHORT: u64 = 5;
const OUTPUT_LIMIT: usize = 65536;

#[derive(Clone, Debug)]
pub struct Reply { pub success: bool, pub out: String, pub err: String }

pub trait Runner {
    fn run(&self, program: &str, args: &[&str], timeout: u64) -> Result<Reply, String>;
}
pub struct System;

fn drain<R: Read>(mut stream: R) -> String {
    let mut output = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let keep = n.min(OUTPUT_LIMIT.saturating_sub(output.len()));
                output.extend_from_slice(&chunk[..keep]);
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

impl Runner for System {
    fn run(&self, program: &str, args: &[&str], timeout: u64) -> Result<Reply, String> {
        if !["openvpn", "nmcli", "nft", "ip", "curl", "systemctl", "openssl", "ping", "resolvectl", "id", "date"].contains(&program) {
            return Err("Unsupported system program".into());
        }
        let cancellable = matches!(program, "curl" | "ping");
        if cancellable { attempt::check()?; }
        // Ignore writable PATH entries for network-control commands.
        let path = ["/usr/bin", "/usr/sbin", "/bin", "/sbin"].iter()
            .map(|base| format!("{base}/{program}"))
            .find(|p| std::path::Path::new(p).is_file())
            .ok_or_else(|| format!("{program} is not installed"))?;
        let started=Instant::now();
        let journal=
            (program=="nmcli" && args.iter().any(|v| matches!(*v,"up"|"down"|"modify"|"add"|"delete"))) ||
            (program=="systemctl" && args.iter().any(|v| matches!(*v,"restart"|"stop"|"daemon-reload")));
        let mut child = Command::new(path).args(args)
            .env("LC_ALL", "C").env("NO_COLOR", "1")
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| format!("Could not start {program}: {e}"))?;
        let stdout = child.stdout.take().ok_or("Could not capture stdout")?;
        let stderr = child.stderr.take().ok_or("Could not capture stderr")?;
        let out_reader = thread::spawn(move || drain(stdout));
        let err_reader = thread::spawn(move || drain(stderr));
        let deadline = Instant::now() + Duration::from_secs(timeout);
        let mut pause=Duration::from_millis(2);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline && !(cancellable && attempt::cancelled()) => {
                    thread::sleep(pause); pause=(pause*2).min(Duration::from_millis(20));
                },
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let out = out_reader.join().unwrap_or_default();
        let err = err_reader.join().unwrap_or_default();
        if journal {
            let status_text=status.as_ref().map(ToString::to_string).unwrap_or_else(||"timed out".into());
            diagnostic(if status.as_ref().is_some_and(|s| s.success()) {"INFO"} else {"WARN"},
                &format!("{program}: {status_text} after {} ms", started.elapsed().as_millis()));
        }
        match status {
            Some(status) => Ok(Reply { success: status.success(), out, err }),
            None if cancellable && attempt::cancelled() => Err(attempt::CANCELLED.into()),
            None => Err(format!("{program} timed out. Its service may still be completing the request; refresh status.")),
        }
    }
}

pub(crate) fn diagnostic(level: &str, message: &str) {
    #[cfg(not(test))]
    {
        extern "C" { fn rustvpn_log_backend(level: *const c_char, message: *const c_char); }
        if let (Ok(level),Ok(message))=(CString::new(level),CString::new(message)) {
            unsafe { rustvpn_log_backend(level.as_ptr(),message.as_ptr()); }
        }
    }
    #[cfg(test)]
    let _=(level,message);
}

fn quote(value: &str) -> String {
    let mut result = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c < ' ' => result.push_str(&format!("\\u{:04x}", c as u32)),
            c => result.push(c),
        }
    }
    result.push('"');
    result
}
fn object(fields: &[(&str, String)]) -> String {
    format!("{{{}}}", fields.iter().map(|(k, v)| format!("{}:{v}", quote(k)))
        .collect::<Vec<_>>().join(","))
}
fn failure(message: &str) -> String {
    object(&[("ok", "false".into()), ("message", quote(message))])
}
fn success(message: &str) -> String {
    object(&[("ok", "true".into()), ("message", quote(message))])
}
fn checked<R: Runner>(runner: &R, program: &str, args: &[&str], timeout: u64) -> Result<String, String> {
    let reply = runner.run(program, args, timeout)?;
    if reply.success { Ok(reply.out.trim().into()) }
    else {
        let message = if reply.err.trim().is_empty() { &reply.out } else { &reply.err };
        let message: String = message.trim().chars().take(1600).collect();
        Err(if message.is_empty() { format!("{program} failed") } else { message })
    }
}

// nmcli terse records escape colons/backslashes, including in profile names.
fn fields(line: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut part = String::new();
    let mut escaped = false;
    for c in line.chars() {
        if escaped { part.push(c); escaped = false; }
        else if c == '\\' { escaped = true; }
        else if c == ':' { result.push(std::mem::take(&mut part)); }
        else { part.push(c); }
    }
    if escaped { part.push('\\'); }
    result.push(part);
    result
}

#[derive(Clone, Debug)]
struct Profile { uuid: String, name: String }
fn valid_uuid(value: &str) -> bool {
    value.len() == 36 && value.bytes().enumerate().all(|(i, b)| {
        if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }
    })
}
fn profiles<R: Runner>(runner: &R) -> Result<Vec<Profile>, String> {
    let args = ["--terse", "--escape", "yes", "--fields", "UUID,NAME,TYPE", "connection", "show", "--active"];
    let text = match checked(runner, "nmcli", &args, SHORT) {
        Ok(text) => text,
        Err(error) if error == "nmcli is not installed" || error.contains("NetworkManager is not running") =>
            return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(text.lines().filter_map(|line| {
        let v = fields(line);
        if v.len() == 3 && ["vpn", "wireguard"].contains(&v[2].as_str()) && valid_uuid(&v[0]) {
            Some(Profile { uuid: v[0].clone(), name: v[1].clone() })
        } else { None }
    }).collect())
}

#[derive(Debug, PartialEq, Eq)]
enum State { Connected, Connecting, Disconnecting, Disconnected, NeedsSetup, Unknown, Legacy }
impl State {
    fn name(&self) -> &'static str {
        match self {
            Self::Connected => "connected", Self::Connecting => "connecting",
            Self::Disconnecting => "disconnecting",
            Self::Disconnected => "disconnected",
            Self::NeedsSetup => "needs_setup", Self::Unknown => "unknown", Self::Legacy => "legacy",
        }
    }
}
fn status<R: Runner>(runner: &R, provider: &str) -> Result<String, String> {
    let (state, detail) = match provider {
        "warp" if masque::active().is_some() => (State::Connected,"MASQUE · verified WARP egress".into()),
        "riseup" => riseup::status(runner)?,
        id => wireguard::status(runner, wireguard::Provider::from_id(id).ok_or("Unknown provider")?),
    };
    Ok(object(&[("ok", "true".into()), ("state", quote(state.name())), ("message", quote(&detail))]))
}
fn tunnel_has_ipv4_route<R: Runner>(runner: &R, interface: &str) -> bool {
    checked(runner,"ip",&["-4","route","get","1.1.1.1"],5)
        .map(|route| route.split_whitespace().zip(route.split_whitespace().skip(1))
            .any(|(key,value)| key=="dev" && value==interface))
        .unwrap_or(false)
}
fn ensure_nm_clear<R: Runner>(runner: &R, selected: Option<&str>) -> Result<(), String> {
    let active = profiles(runner)?;
    let conflicts: Vec<_> = active.iter().filter(|p| Some(p.uuid.as_str()) != selected).collect();
    if !conflicts.is_empty() {
        return Err(format!("Disconnect the other VPN first: {}",
            conflicts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    Ok(())
}
fn ensure_other_vpn_idle()->Result<(),String> {
    if std::path::Path::new("/sys/class/net/CloudflareWARP").exists() {
        return Err("Disconnect the existing Cloudflare WARP tunnel first.".into());
    }
    Ok(())
}

fn is_timeout(error: &str) -> bool {
    let message=error.to_ascii_lowercase();
    message.contains("timed out") || message.contains("timeout") || message.contains("curl: (28)")
}

fn change<R: Runner + Sync>(runner: &R, connect: bool, provider: &str, value: &str) -> Result<String, String> {
    if connect {
        if gota::active().is_some() { return Err("Disconnect WireGuard before connecting another tunnel.".into()); }
        if openvpn::active().is_some() { return Err("Disconnect Riseup before connecting another tunnel.".into()); }
        let (region, transport) = value.split_once('/').unwrap_or((value, "udp"));
        let (protocol,dns)=transport.split_once('/').unwrap_or((transport,"default"));
        let (mode, guard)=match dns.split_once('/') {
            Some((mode, "guard")) => (mode, true),
            Some(_) => return Err("Invalid firewall setting.".into()),
            None => (dns, false),
        };
        let custom=mode!="default";
        if custom && !dns::valid_mode(mode) { return Err("Invalid VPN DNS mode.".into()); }
        let service_ready = (provider == "riseup" || custom) && dns_setup::ready(runner);
        if provider == "riseup" && !service_ready {
            return Err("Install or update the RustVPN service to block IPv6 during Riseup connections.".into());
        }
        if provider == "riseup" { ipv6::nft_available(runner)?; }
        if custom && !service_ready {
            return Err(format!("Encrypted DNS requires the RustVPN service. {}", service_hint()));
        }
        if guard && !kill_switch::available() { return Err("Set up the RustVPN kill switch before connecting.".into()); }
        if !guard && kill_switch::armed() { return Err("Turn off the firewall block before making an unprotected connection.".into()); }

        if masque::active().is_some(){return Err("Disconnect the active MASQUE session first.".into());}
        let (message, uuid) = match provider {
            "warp" if region=="endpoint" && protocol=="masque" => {
                ensure_other_vpn_idle()?;
                if !kill_switch::available(){return Err(format!("MASQUE requires the RustVPN system service. {}", service_hint()));}
                if let Err(error) = kill_switch::request(&format!("masque {mode} {}",if guard {"guard"} else {"open"})) {
                    kill_switch::after_disconnect()?;
                    return Err(error);
                }
                let (uuid,_)=masque::active().ok_or("MASQUE disconnected during activation.")?;
                ("MASQUE tunnel egress verified.".into(),uuid)
            }
            "riseup" => {
                if !riseup::valid_region(region) || !matches!(protocol, "udp" | "obfs4") {
                    return Err("Choose a supported Riseup region and protocol.".into());
                }
                ensure_nm_clear(runner, riseup::own_uuid().as_deref())?;
                ensure_other_vpn_idle()?;
                riseup::connect(runner, region, protocol, custom.then_some(mode), guard)?
            }
            id if region == "endpoint" && protocol == "wireguard" => {
                let provider = wireguard::Provider::from_id(id).ok_or("Unknown WireGuard provider")?;
                ensure_other_vpn_idle()?;
                wireguard::connect(runner, provider, custom.then_some(mode), guard)?
            }
            _ => return Err("Unsupported VPN provider or protocol.".into()),
        };
        if custom {
            match session::wait_for_service(runner, &uuid, mode) {
                Ok(()) => {
                    if provider == "riseup" { riseup::remember_gateway(&uuid, region, protocol, mode); }
                    Ok(success(&format!("{message} RustVPN DNS service applied {mode}.")))
                }
                Err(error) => Ok(object(&[("ok", "true".into()), ("message", quote(&message)), ("dns_error", quote(&error))])),
            }
        } else {
            if provider == "riseup" { riseup::remember_gateway(&uuid, region, protocol, mode); }
            Ok(success(&message))
        }
    } else {
        let wireguard = wireguard::Provider::from_id(provider);
        if provider != "riseup" && wireguard.is_none() { return Err("Unknown provider".into()); }
        let message = if provider=="warp" && masque::active().is_some() {
            kill_switch::request("masque-stop")?; "MASQUE disconnected.".into()
        } else if let Some(provider) = wireguard {
            wireguard::disconnect(runner, provider)?
        } else {
            riseup::disconnect(runner)?
        };
        kill_switch::after_disconnect()?;
        Ok(success(&message))
    }
}

fn snapshot<R: Runner + Sync>(r: &R) -> String {
    // Read each independent backend concurrently; mutations remain serialized by the UI.
    std::thread::scope(|scope| {
        let riseup=scope.spawn(||status(r,"riseup").unwrap_or_else(|e|failure(&e)));
        let warp=scope.spawn(||status(r,"warp").unwrap_or_else(|e|failure(&e)));
        let proton=scope.spawn(||status(r,"proton").unwrap_or_else(|e|failure(&e)));
        let dns=scope.spawn(||session::status(r));
        object(&[("ok","true".into()),
            ("riseup",riseup.join().unwrap_or_else(|_|failure("Riseup status unavailable"))),
            ("warp",warp.join().unwrap_or_else(|_|failure("WARP status unavailable"))),
            ("proton",proton.join().unwrap_or_else(|_|failure("Proton VPN status unavailable"))),
            ("firewall_armed",kill_switch::armed().to_string()), ("offline_lock",kill_switch::locked().to_string()),
            ("tor_setup",kill_switch::tor_setup_enabled().to_string()),
            ("dns",dns.join().unwrap_or_else(|_|failure("DNS status unavailable")))])
    })
}
fn enable_lock<R:Runner+Sync>(r:&R,provider:&str,options:&str)->Result<String,String>{
    let (region,tail)=options.split_once('/').ok_or("Missing connection settings")?;
    let protocol=tail.split('/').next().unwrap_or("");
    if !matches!(provider, "warp" | "proton" | "riseup") { return Err("Unknown VPN provider".into()); }
    let device = TUNNEL;
    if tunnel_has_ipv4_route(r,device) {
        if masque::active().is_some() {kill_switch::request(&format!("live-masque {device}"))?;}
        else {
            let rule=std::fs::read_to_string(user::data_dir()?.join(format!("{device}.firewall")))
                .map_err(|_|"Reconnect once with this version to record the tunnel endpoints.")?;
            kill_switch::request(&format!("live {rule}"))?;
        }
    } else {
        if kill_switch::locked() && kill_switch::armed() {
            return Ok(success("Kill switch is already enabled."));
        }
        ensure_nm_clear(r,None)?;
        let prepared = match provider {
            "riseup" => riseup::prime(r, region, protocol),
            "warp" if protocol == "masque" => kill_switch::request("masque-prepare"),
            _ => wireguard::prime(r, wireguard::Provider::from_id(provider).ok_or("Invalid WireGuard provider")?),
        };
        prepared.map_err(|error| format!("Could not prepare {provider} before enabling the kill switch: {error}"))?;
        kill_switch::set_lock(true)?;
    }
    Ok(success("Kill switch enabled."))
}
/// GitHub repository that publishes RustVPN releases.
pub(crate) const RELEASES: &str = "13syntaxerror37/RustVPN";
pub(crate) const RELEASES_LATEST: &str = "https://api.github.com/repos/13syntaxerror37/RustVPN/releases/latest";
/// Engines and libraries with their own update check, and the field that names
/// the newest upstream version in each response.
const ENGINE_CHECKS: [(&str, &[&str]); 7] = [
    ("openvpn3", &["object", "sha"]), ("gotatun", &["tag_name"]), ("usque", &["tag_name"]),
    ("lyrebird", &["Version"]), ("arti", &["crate", "default_version"]),
    ("quinn", &["crate", "default_version"]), ("rustls", &["crate", "default_version"]),
];

fn upstream_version(data: &json::Json, path: &[&str]) -> Option<String> {
    path.iter().try_fold(data, |value, name| value.get(name))?.text()
        .filter(|value| !value.is_empty() && value.len() <= 48 && value.bytes().all(|byte|
            byte.is_ascii_alphanumeric() || b".-_".contains(&byte)))
        .map(str::to_owned)
}

/// The newest published RustVPN release and, when present, its AppImage for this machine.
fn release_fields(data: &json::Json) -> Vec<(&'static str, String)> {
    let Some(tag) = upstream_version(data, &["tag_name"]) else { return vec![("rustvpn", quote(""))] };
    let page = format!("https://github.com/{RELEASES}/releases/");
    let downloads = format!("https://github.com/{RELEASES}/releases/download/");
    let mut fields = vec![("rustvpn", quote(&tag))];
    if let Some(url) = data.get("html_url").and_then(json::Json::text).filter(|url| url.starts_with(&page)) {
        fields.push(("rustvpn_page", quote(url)));
    }
    let suffix = format!("-{}.AppImage", std::env::consts::ARCH);
    let asset = data.get("assets").and_then(json::Json::array).unwrap_or_default().iter().find(|asset|
        asset.get("name").and_then(json::Json::text).is_some_and(|name| name.ends_with(&suffix)));
    let url = asset.and_then(|asset| asset.get("browser_download_url")).and_then(json::Json::text)
        .filter(|url| url.starts_with(&downloads) && !url.contains("..") && url.bytes().all(|byte| byte.is_ascii_graphic()));
    // GitHub reports a SHA-256 digest for each uploaded asset.
    let digest = asset.and_then(|asset| asset.get("digest")).and_then(json::Json::text)
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    if let (Some(url), Some(digest)) = (url, digest) {
        fields.push(("rustvpn_appimage", quote(url)));
        fields.push(("rustvpn_sha256", quote(&digest.to_ascii_lowercase())));
    }
    fields
}

fn engine_updates<R: Runner + Sync>(r: &R) -> String {
    let fetch = |resource: &str| -> Option<json::Json> {
        let url = kill_switch::control_url(resource).expect("known update resource");
        let response = if kill_switch::offline_armed() { kill_switch::fetch_https(resource) } else {
            checked(r, "curl", &["--disable", "--fail", "--silent", "--show-error", "--proto", "=https",
                "--max-time", "8", "--max-filesize", "262144", "--user-agent", "RustVPN", url], 9)
        };
        json::parse_bounded(&response.ok()?, 262_144).ok()
    };
    thread::scope(|scope| {
        let engines: Vec<_> = ENGINE_CHECKS.iter().map(|&(id, path)| (id, scope.spawn(move ||
            fetch(&format!("engine-{id}")).and_then(|data| upstream_version(&data, path))))).collect();
        let release = fetch("rustvpn-release").map(|data| release_fields(&data))
            .unwrap_or_else(|| vec![("rustvpn", quote(""))]);
        let mut fields = vec![("ok", "true".to_owned())];
        fields.extend(release);
        for (id, thread) in engines {
            fields.push((id, quote(&thread.join().ok().flatten().unwrap_or_default())));
        }
        object(&fields)
    })
}

/// How to install the service for this kind of installation.
pub(crate) fn service_hint() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() { "Install it from Settings." } else { "Run install.sh." }
}

/// Whether the system service is installed and matches this build.
fn service_status<R: Runner>(r: &R) -> String {
    let installed = std::path::Path::new("/etc/systemd/system").join(dns_setup::UNIT).exists();
    object(&[("ok", "true".into()), ("installed", installed.to_string()),
        ("current", (installed && dns_setup::ready(r)).to_string())])
}

pub fn request<R: Runner + Sync>(runner: &R, action: &str, arg1: &str, arg2: &str) -> String {
    let result = match action {
        "startup" => riseup::rename_profile(runner).and_then(|_|session::retire_old_workers(runner))
            .map(|_|success("RustVPN ready")),
        "lock_on" => enable_lock(runner,arg1,arg2),
        "tor_setup_on" => kill_switch::request("tor-setup-on").map(|_| success("Tor setup enabled.")),
        "tor_setup_off" => kill_switch::request("tor-setup-off").map(|_| success("Tor setup disabled.")),
        "lock_off" => kill_switch::set_lock(false).map(|_|success("Firewall updated.")),
        "snapshot" => return snapshot(runner),
        "engine_updates" => return engine_updates(runner),
        "service_status" => return service_status(runner),
        "riseup_regions" => riseup::regions(runner, arg1),
        "reset_cancel" => { attempt::reset(); Ok(success("")) }
        "cancel_connect" => { attempt::cancel(); Ok(success("")) }
        "warp_enroll" => attempt::scoped(attempt::DESKTOP, || wireguard::enroll_warp(runner).map(|s|success(&s))),
        "wireguard_import" => wireguard::Provider::from_id(arg1).ok_or_else(||"Unknown WireGuard provider".to_string())
            .and_then(|provider| wireguard::import(provider, arg2)).map(|s|success(&s)),
        "connect" => {
            let was_idle = openvpn::active().is_none() && gota::active().is_none() && masque::active().is_none();
            let result = attempt::scoped(attempt::DESKTOP, || change(runner, true, arg1, arg2));
            if was_idle && attempt::scoped(attempt::DESKTOP, attempt::cancelled) {
                let started = match arg1 {
                    "riseup" => openvpn::active().is_some(),
                    "warp" if masque::active().is_some() => true,
                    id => gota::active().is_some_and(|(provider, _, _)| provider.id()==id),
                };
                if started { let _ = change(runner, false, arg1, ""); }
                let _ = kill_switch::after_disconnect();
                Err(attempt::CANCELLED.into())
            } else { result }
        }
        "disconnect" => change(runner, false, arg1, arg2),
        _ => Err("Unsupported operation".into()),
    };
    result.unwrap_or_else(|e| failure(&e))
}

/// Internal modes of the same executable. Called before QApplication exists.
#[no_mangle]
pub extern "C" fn rustvpn_headless() -> i32 {
    let result = std::panic::catch_unwind(|| {
        let args: Vec<_> = std::env::args().skip(1).collect();
        let result = (|| match args.first().map(String::as_str) {
            Some("--recover-network") if args.len()==1 && crate::user::uid()==0 => routing_service::recover_network().map(|_|String::new()),
            Some("--restore-firewall") if args.len()==1 && crate::user::uid()==0 => kill_switch::restore().map(|_|String::new()),
            Some("--dns-router") if args.len()==1 && crate::user::uid()==0 => routing_service::serve().map(|_|String::new()),
            _ => Err("Invalid internal application mode".into()),
        })();
        match result { Ok(message) => { if !message.is_empty() { println!("{message}"); } 0 },
            Err(message) => { eprintln!("{message}"); 1 } }
    });
    result.unwrap_or(1)
}

/// Inputs must be valid NUL-terminated C strings or null.
/// The returned allocation must be released exactly once with rustvpn_free.
#[no_mangle]
pub unsafe extern "C" fn rustvpn_request(action: *const c_char, arg1: *const c_char, arg2: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        let read = |p: *const c_char| -> String {
            if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        };
        request(&System, &read(action), &read(arg1), &read(arg2))
    }).unwrap_or_else(|_| failure("Internal controller error"));
    CString::new(result).unwrap_or_default().into_raw()
}
/// Only pass an allocation returned by rustvpn_request, exactly once.
#[no_mangle]
pub unsafe extern "C" fn rustvpn_free(value: *mut c_char) {
    if !value.is_null() { drop(CString::from_raw(value)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_unicode_profile_names() {
        assert_eq!(fields(r"uuid:Montréal\: VPN\\profile:vpn"),
            vec!["uuid", "Montréal: VPN\\profile", "vpn"]);
    }
    #[test]
    fn json_escaping() {
        assert_eq!(quote("a\"\\\n\u{0}é"), "\"a\\\"\\\\\\n\\u0000é\"");
    }
    #[test]
    fn release_check_accepts_only_this_repository() {
        assert!(RELEASES_LATEST.contains(&format!("/repos/{RELEASES}/")));
        assert_eq!(kill_switch::control_url("rustvpn-release"), Some(RELEASES_LATEST));
        let arch = std::env::consts::ARCH;
        let digest = "AB".repeat(32);
        let release = json::parse(&format!(r#"{{"tag_name":"v1.2.3",
            "html_url":"https://github.com/{RELEASES}/releases/tag/v1.2.3",
            "assets":[{{"name":"RustVPN-1.2.3-{arch}.AppImage.zsync","browser_download_url":"https://github.com/{RELEASES}/releases/download/v1.2.3/RustVPN-1.2.3-{arch}.AppImage.zsync","digest":"sha256:{digest}"}},
                      {{"name":"RustVPN-1.2.3-{arch}.AppImage","browser_download_url":"https://github.com/{RELEASES}/releases/download/v1.2.3/RustVPN-1.2.3-{arch}.AppImage","digest":"sha256:{digest}"}}]}}"#)).unwrap();
        let fields = object(&release_fields(&release));
        assert!(fields.contains(r#""rustvpn":"v1.2.3""#));
        assert!(fields.contains(&format!(r#""rustvpn_appimage":"https://github.com/{RELEASES}/releases/download/v1.2.3/RustVPN-1.2.3-{arch}.AppImage""#)));
        assert!(fields.contains(&format!(r#""rustvpn_sha256":"{}""#, digest.to_ascii_lowercase())));
        let foreign = json::parse(r#"{"tag_name":"v9.9.9","html_url":"https://example.com/",
            "assets":[{"name":"RustVPN-9.9.9-x86_64.AppImage","browser_download_url":"https://example.com/RustVPN-9.9.9-x86_64.AppImage","digest":"sha256:00"}]}"#).unwrap();
        assert_eq!(object(&release_fields(&foreign)), r#"{"rustvpn":"v9.9.9"}"#);
    }
    #[test]
    fn upstream_versions_are_plain_tokens() {
        let data = json::parse(r#"{"crate":{"default_version":"0.49.1"},"Version":"v0.0.0-20261201155143-0332f937b740","bad":"1.0\nup"}"#).unwrap();
        assert_eq!(upstream_version(&data, &["crate", "default_version"]).as_deref(), Some("0.49.1"));
        assert_eq!(upstream_version(&data, &["Version"]).as_deref(), Some("v0.0.0-20261201155143-0332f937b740"));
        assert_eq!(upstream_version(&data, &["bad"]), None);
        for (id, _) in ENGINE_CHECKS {
            assert!(kill_switch::control_url(&format!("engine-{id}")).is_some_and(|url| url.starts_with("https://")));
        }
    }
    #[test]
    fn ffi_round_trip_owns_and_frees_response() {
        let action = CString::new("unsupported").unwrap();
        unsafe {
            let value = rustvpn_request(action.as_ptr(), std::ptr::null(), std::ptr::null());
            assert!(!value.is_null());
            assert!(CStr::from_ptr(value).to_str().unwrap().contains("Unsupported operation"));
            rustvpn_free(value);
        }
    }
}
