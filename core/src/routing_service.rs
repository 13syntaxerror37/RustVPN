//! Privileged control plane. It accepts only active RustVPN profile metadata.
#[cfg(unix)]
use crate::checked;
use crate::{dns, ipv6, kill_switch, System};
use std::{fs, sync::atomic::{AtomicBool, Ordering}, thread, time::{Duration, Instant}};

pub const STATUS: &str = "/run/rustvpn-dns-status";
#[cfg(unix)]
const OVERRIDE: &str = "/run/systemd/resolved.conf.d/zzzz-rustvpn-service.conf";
#[cfg(unix)]
const LEGACY_CONFIG: &str = "# RustVPN DNS service\n[Resolve]\nDNS=\nDNS=127.0.0.2:5053\nDomains=\nDomains=~.\nDNSOverTLS=no\n";
#[cfg(unix)]
const CONFIG: &str = "# RustVPN DNS service\n[Resolve]\nDNS=\nDNS=127.0.0.2:5053\nDomains=\nDomains=~.\nDNSOverTLS=no\nCache=yes\nCacheFromLocalhost=yes\n";
pub const VERSION: &str = "/run/rustvpn-dns-version";
static RESOLVER_UPDATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
const SUFFIX: &str = " / DNS ";
#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection { uuid: String, device: &'static str, mode: String }

fn profile_mode<'a>(name: &'a str, base: &str) -> Option<&'a str> {
    let name=if base==crate::riseup::NAME {ipv6::base_name(name)} else {name};
    let mode=name.strip_prefix(base)?.strip_prefix(SUFFIX)?;
    dns::valid_mode(mode).then_some(mode)
}
pub(crate) fn matches_name(name:&str,base:&str) -> bool {
    (if base==crate::riseup::NAME {ipv6::base_name(name)} else {name})==base ||
        profile_mode(name,base).is_some()
}
fn selected(r: &System) -> Option<Selection> {
    let wireguard = crate::gota::active().map(|(provider, uuid, mode)| {
        Selection { uuid, mode, device: provider.interface() }
    });
    wireguard.or_else(|| crate::masque::active().map(|(uuid, mode)| {
        Selection { uuid, mode, device: crate::masque::DEVICE }
    })).or_else(|| crate::openvpn::active().map(|(uuid, mode)| {
        Selection { uuid, mode, device: crate::riseup::IFACE }
    })).filter(|choice| choice.mode != "default" && crate::tunnel_has_ipv4_route(r, choice.device))
}
#[cfg(unix)]
fn reload(r:&System) -> Result<(),String> {
    static HUP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let hup=*HUP.get_or_init(|| checked(r,"systemctl",&["--version"],5).ok()
        .and_then(|s| s.split_whitespace().nth(1)?.parse::<u32>().ok())
        .is_some_and(|version| version >= 256));
    if hup {
        checked(r,"systemctl",&["kill","--signal=HUP","--kill-whom=main","systemd-resolved"],10)?;
    } else {
        checked(r,"systemctl",&["restart","systemd-resolved"],20)?;
    }
    Ok(())
}
#[cfg(unix)]
pub fn cleanup() -> Result<(),String> {
    let _update = RESOLVER_UPDATE.lock().map_err(|_| "DNS update lock failed")?;
    let _ = fs::remove_file(crate::sys::path(STATUS));
    let removed = match fs::read_to_string(OVERRIDE) {
        Ok(config) if config == CONFIG || config == LEGACY_CONFIG => {
            fs::remove_file(OVERRIDE).map_err(|error| error.to_string())?;
            true
        }
        Ok(_) => return Err("The RustVPN runtime DNS override differs from the service configuration.".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    // Wait for the asynchronous HUP to reach resolved before shutting down
    // the local listener or starting a provider registration.
    let restored = || -> Result<bool, String> {
        let servers = checked(&System, "resolvectl", &["dns"], 4)?;
        Ok(!servers.lines().any(|line| line.strip_prefix("Global:")
            .is_some_and(|value| value.split_whitespace().any(|server| server == dns::ADDRESS))))
    };
    if !removed {
        // The file may be gone after a crash but still applied in resolved.
        if restored().unwrap_or(true) { return Ok(()); }
    }
    if reload(&System).is_ok() {
        for _ in 0..12 {
            match restored() {
                Ok(true) => return Ok(()),
                Ok(false) => {},
                Err(_) => break,
            }
            thread::sleep(Duration::from_millis(60));
        }
    }
    checked(&System, "systemctl", &["restart", "systemd-resolved"], 20)?;
    if restored()? { Ok(()) }
    else { Err("systemd-resolved still points to the RustVPN listener after cleanup.".into()) }
}
#[cfg(any(unix, test))]
fn catch_all_links(domains: &str, owned_device: &str) -> Result<bool, String> {
    let mut owned = false;
    for line in domains.lines().filter(|line| line.starts_with("Link ")) {
        let Some((link, domains)) = line.split_once(": ") else { continue; };
        if !domains.split_whitespace().any(|domain| domain == "~.") { continue; }
        let interface = link.rsplit_once(" (").and_then(|(_, name)| name.strip_suffix(')'));
        if interface != Some(owned_device) {
            return Err(format!("{link} owns a competing catch-all DNS domain (~.)."));
        }
        owned = true;
    }
    Ok(owned)
}

#[cfg(unix)]
fn activate(r:&System, choice:&Selection, resolver:&dns::Forwarder) -> Result<(),String> {
    catch_all_links(&checked(r, "resolvectl", &["domain"], 5)?, choice.device)?;
    resolver.select(choice.device,&choice.mode)?;
    let result=(|| {
        resolver.probe()?;
        let _update = RESOLVER_UPDATE.lock().map_err(|_| "DNS update lock failed")?;
        if selected(r).as_ref() != Some(choice) {
            return Err("The VPN changed during DNS setup.".into());
        }
        // The dedicated tunnel link is ours. Clear its automatic DNS scope
        // before publishing the loopback forwarder as the sole catch-all.
        if catch_all_links(&checked(r, "resolvectl", &["domain"], 5)?, choice.device)? {
            checked(r, "resolvectl", &["revert", choice.device], 5)?;
            if catch_all_links(&checked(r, "resolvectl", &["domain"], 5)?, choice.device)? {
                return Err("The tunnel's automatic DNS routing domain could not be cleared.".into());
            }
        }
        fs::create_dir_all("/run/systemd/resolved.conf.d").map_err(|e|e.to_string())?;
        if let Ok(existing)=fs::read_to_string(OVERRIDE) {
            if existing!=CONFIG {return Err("The runtime DNS override already exists with different contents.".into());}
        }
        fs::write(OVERRIDE,CONFIG).map_err(|e|e.to_string())?;
        reload(r)?;
        for _ in 0..10 {
            let current=checked(r,"resolvectl",&["dns"],5)?;
            if current.lines().any(|line|line.strip_prefix("Global:").is_some_and(|v|v.trim()==dns::ADDRESS)) {
                fs::write(crate::sys::path(STATUS),format!("{}\n{}\n",choice.uuid,choice.mode)).map_err(|e|e.to_string())?;
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("systemd-resolved did not apply the service DNS listener.".into())
    })();
    if result.is_err() {
        let _=cleanup();
        resolver.clear();
    }
    result
}

/// The forwarder's address as the Windows DNS client sees it.
#[cfg(windows)]
fn forwarder_ip() -> std::net::IpAddr { dns::ADDRESS.parse::<std::net::SocketAddr>().expect("fixed forwarder address").ip() }

#[cfg(windows)]
pub fn cleanup() -> Result<(),String> {
    let _update = RESOLVER_UPDATE.lock().map_err(|_| "DNS update lock failed")?;
    let _ = fs::remove_file(crate::sys::path(STATUS));
    // The tunnel's own servers belong to the tunnel and are removed when it
    // stops; only the forwarder is ours here.
    let forwarder = forwarder_ip().to_string();
    if crate::sys::dns::routed_servers()?.iter().any(|server| *server == forwarder) {
        crate::sys::dns::clear()?;
    }
    Ok(())
}

#[cfg(windows)]
fn activate(r:&System, choice:&Selection, resolver:&dns::Forwarder) -> Result<(),String> {
    resolver.select(choice.device,&choice.mode)?;
    let result=(|| {
        resolver.probe()?;
        let _update = RESOLVER_UPDATE.lock().map_err(|_| "DNS update lock failed")?;
        if selected(r).as_ref() != Some(choice) {
            return Err("The VPN changed during DNS setup.".into());
        }
        crate::sys::dns::route_all(&[forwarder_ip()])?;
        fs::write(crate::sys::path(STATUS),format!("{}\n{}\n",choice.uuid,choice.mode)).map_err(|e|e.to_string())
    })();
    if result.is_err() {
        let _=cleanup();
        resolver.clear();
    }
    result
}

fn stop_tunnels() -> Result<(), String> {
    let wireguard = crate::gota::stop();
    let openvpn = crate::openvpn::stop();
    crate::masque::close_bridge();
    let masque = crate::masque::stop();
    wireguard.and(openvpn).and(masque)
}

/// Wintun removes an adapter when the process that created it exits.
#[cfg(windows)]
pub(crate) fn remove_orphan_link(_: &str) -> Result<(), String> { Ok(()) }

#[cfg(unix)]
pub(crate) fn remove_orphan_link(name: &str) -> Result<(), String> {
    if !crate::sys::interface_exists(name) { return Ok(()); }
    let info = checked(&System, "ip", &["-details", "-json", "link", "show", "dev", name], 4)?;
    let link = crate::json::parse(&info)?;
    let kind = link.array().and_then(|links| links.first())
        .and_then(|link| link.get("linkinfo")).and_then(|detail| detail.get("info_kind"))
        .and_then(crate::json::Json::text);
    let args: &[&str] = match kind {
        Some("tun") => &["tuntap", "delete", "dev", name, "mode", "tun"],
        Some("ovpn" | "ovpn-dco") => &["link", "delete", "dev", name],
        _ => return Err(format!("Interface {name} has an unrecognized link type.")),
    };
    checked(&System, "ip", args, 4).map(|_| ())
}

pub fn recover_network() -> Result<(), String> {
    crate::gota::recover();
    #[cfg(windows)]
    if let Err(error) = crate::sys::dns::remove_old_rule() { eprintln!("RustVPN DNS policy cleanup: {error}"); }
    let links = remove_orphan_link(crate::TUNNEL);
    let tunnels = stop_tunnels();
    let dns = cleanup();
    let firewall = kill_switch::restore();
    links.and(tunnels).and(dns).and(firewall)
}

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_:i32) {STOP.store(true,Ordering::Relaxed);}
/// Asks the service loop to finish, as SIGTERM does on Linux.
#[cfg_attr(unix, allow(dead_code))]
pub fn request_stop() { STOP.store(true,Ordering::Relaxed); }

pub fn serve() -> Result<(),String> {
    crate::sys::install_stop_handler(stop)?;
    #[cfg(windows)]
    crate::sys::secure_state_dirs()?;
    let r=System;
    // Windows: a leftover from a crash must not keep the service from starting.
    #[cfg(windows)]
    if let Err(error) = recover_network() { eprintln!("RustVPN network recovery at startup: {error}"); }
    #[cfg(unix)]
    recover_network()?;
    let mut resolver: Option<dns::Forwarder> = None;
    let firewall=kill_switch::start(&STOP)?;
    fs::write(crate::sys::path(VERSION),env!("CARGO_PKG_VERSION")).map_err(|e|e.to_string())?;
    let result=(|| {
        let mut active: Option<Selection>=None;
        let mut previous_error=String::new();
        let mut reported_queries=0;
        let mut last_report=Instant::now();
        while !STOP.load(Ordering::Relaxed) {
            crate::openvpn::reap()?;
            let requested=selected(&r);
            if active!=requested {
                if let Err(error) = cleanup() {
                    if cfg!(unix) { return Err(error); }
                    // Windows: stopping here would leave the app without its
                    // service, so keep running and try again.
                    if error!=previous_error {eprintln!("RustVPN DNS cleanup failed: {error}"); previous_error=error;}
                    thread::sleep(Duration::from_millis(400));
                    continue;
                }
                if let Some(resolver) = &resolver { resolver.clear(); }
                active=None;
                if let Some(choice)=requested {
                    let setup = (|| {
                        if resolver.is_none() { resolver=Some(dns::Forwarder::start()?); }
                        activate(&r,&choice,resolver.as_ref().unwrap())
                    })();
                    match setup {
                        Ok(()) => {
                            eprintln!("RustVPN DNS applied on {} ({})",choice.device,choice.mode);
                            previous_error.clear();
                            active=Some(choice);
                        }
                        Err(error) => {
                            fs::write(crate::sys::path("/run/rustvpn-dns-error"),format!("{}\n{}\n{}",choice.uuid,choice.mode,error)).map_err(|e|e.to_string())?;
                            // The next pass cleans up again before retrying.
                            if let Err(error) = cleanup() { if cfg!(unix) { return Err(error); } }
                            if error!=previous_error {eprintln!("RustVPN DNS setup failed: {error}"); previous_error=error;}
                            thread::sleep(Duration::from_secs(2));
                        }
                    }
                }
            }
            if last_report.elapsed() >= Duration::from_secs(30) {
                if let Some(resolver) = &resolver { resolver.report_stats(&mut reported_queries); }
                last_report=Instant::now();
            }
            thread::sleep(Duration::from_millis(400));
        }
        Ok::<(),String>(())
    })();
    let stopping=STOP.swap(true,Ordering::Relaxed);
    if let Some(handle)=firewall { kill_switch::stop(handle); }
    let restored = cleanup();
    if let Some(resolver) = &resolver { resolver.clear(); }
    let _ = fs::remove_file(crate::sys::path(VERSION));
    let tunnels = stop_tunnels();
    let unblocked = if stopping { ipv6::sync(&r, &[]) } else { ipv6::clear_confirmation() };
    result.and(restored).and(tunnels).and(unblocked)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identifies_our_catch_all_without_accepting_other_default_routes() {
        assert_eq!(catch_all_links("Global: ~.\nLink 10 (rustvpn0): ~.", "rustvpn0"), Ok(true));
        assert_eq!(catch_all_links("Global: ~.\nLink 2 (wlan0): lan", "rustvpn0"), Ok(false));
        assert!(catch_all_links("Link 10 (rustvpn0): ~.\nLink 2 (wlan0): ~.", "rustvpn0").is_err());
    }
    #[test]
    fn metadata_only_selects_supported_dns_modes() {
        assert_eq!(profile_mode("RustVPN Riseup / DNS quad9-h3","RustVPN Riseup"),Some("quad9-h3"));
        assert_eq!(profile_mode("RustVPN Riseup / DNS arbitrary.service","RustVPN Riseup"),None);
        assert!(matches_name("RustVPN Riseup","RustVPN Riseup"));
    }
}
