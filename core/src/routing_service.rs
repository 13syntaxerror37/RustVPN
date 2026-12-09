//! Privileged control plane. It accepts only active RustVPN profile metadata.
use crate::{checked, dns, ipv6, kill_switch, Profile, System};
use std::{fs, sync::atomic::{AtomicBool,Ordering}, thread, time::Duration};

pub const STATUS: &str = "/run/rustvpn-dns-status";
const OVERRIDE: &str = "/run/systemd/resolved.conf.d/zzzz-rustvpn-service.conf";
const LEGACY_CONFIG: &str = "# RustVPN DNS service\n[Resolve]\nDNS=\nDNS=127.0.0.2:5053\nDomains=\nDomains=~.\nDNSOverTLS=no\n";
const CONFIG: &str = "# RustVPN DNS service\n[Resolve]\nDNS=\nDNS=127.0.0.2:5053\nDomains=\nDomains=~.\nDNSOverTLS=no\nCache=yes\nCacheFromLocalhost=yes\n";
pub const VERSION: &str = "/run/rustvpn-dns-version";
const SUFFIX: &str = " / DNS ";
const PROVIDERS: [(&str,&str,&str);3] = [
    ("RustVPN Riseup","tunriseup","vpn"),
    ("RustVPN Cloudflare","rustwarp","wireguard"),
    ("RustVPN Proton VPN","rustproton","wireguard"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection { uuid: String, device: &'static str, mode: String }

pub(crate) fn profile_name(base: &str, mode: Option<&str>) -> String {
    mode.map(|mode|format!("{base}{SUFFIX}{mode}")).unwrap_or_else(||base.into())
}
fn profile_mode<'a>(name: &'a str, base: &str) -> Option<&'a str> {
    let name=if base==crate::riseup::NAME {ipv6::base_name(name)} else {name};
    let mode=name.strip_prefix(base)?.strip_prefix(SUFFIX)?;
    dns::valid_mode(mode).then_some(mode)
}
pub(crate) fn matches_name(name:&str,base:&str) -> bool {
    (if base==crate::riseup::NAME {ipv6::base_name(name)} else {name})==base ||
        profile_mode(name,base).is_some()
}
fn selected(r: &System, profiles: &[Profile]) -> Result<Option<Selection>,String> {
    let mut selected = [(crate::masque::active(), crate::masque::DEVICE),
        (crate::openvpn::active(), crate::riseup::IFACE)]
        .into_iter().find_map(|(session, device)| {
            let (uuid, mode) = session?;
            (mode != "default" && crate::tunnel_has_ipv4_route(r, device))
                .then_some(Selection { uuid, mode, device })
        });
    if let Some((provider, uuid, mode)) = crate::gota::active() {
        if mode != "default" && crate::tunnel_has_ipv4_route(r, provider.interface()) {
            selected = Some(Selection { uuid, mode, device: provider.interface() });
        }
    }
    for profile in profiles {
        // NetworkManager can retain the activation-time ID after a temporary profile is renamed.
        let current;
        let name=if profile.name.starts_with(crate::riseup::NAME) {
            current=checked(r,"nmcli",&["--escape","no","-g","connection.id","connection","show","uuid",&profile.uuid],5)?;
            current.trim()
        } else {&profile.name};
        let Some((device,kind,mode))=PROVIDERS.iter().find_map(|&(base,device,kind)|
            profile_mode(name,base).map(|mode|(device,kind,mode))) else {continue;};
        let fields=if kind=="wireguard" {
            "connection.type,connection.permissions,connection.interface-name,GENERAL.STATE"
        } else { "connection.type,connection.permissions,vpn.service-type,GENERAL.STATE" };
        let data=checked(r,"nmcli",&["--escape","no","-g",fields,"connection","show","uuid",&profile.uuid],5)?;
        let mut values=data.lines();
        let expected=if kind=="wireguard" {device} else {"org.freedesktop.NetworkManager.openvpn"};
        if values.next()!=Some(kind) ||
                !values.next().is_some_and(|permissions|permissions.starts_with("user:")) ||
                values.next()!=Some(expected) || values.next()!=Some("activated") ||
                !crate::tunnel_has_ipv4_route(r,device) {
            continue;
        }
        if selected.is_some() {return Err("Multiple active RustVPN DNS profiles.".into());}
        selected=Some(Selection {uuid:profile.uuid.clone(),device,mode:mode.into()});
    }
    Ok(selected)
}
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
pub fn cleanup() -> Result<(),String> {
    let _=fs::remove_file(STATUS);
    match fs::read_to_string(OVERRIDE) {
        Ok(config) if config==CONFIG || config==LEGACY_CONFIG => {
            fs::remove_file(OVERRIDE).map_err(|e|e.to_string())?;
            reload(&System)?;
        }
        Ok(_) => return Err("The RustVPN runtime DNS override differs from the service configuration.".into()),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => {},
        Err(e) => return Err(e.to_string()),
    }
    Ok(())
}
fn activate(r:&System, choice:&Selection, resolver:&dns::Forwarder) -> Result<(),String> {
    let domains=checked(r,"resolvectl",&["domain"],5)?;
    for line in domains.lines().filter(|line|line.starts_with("Link ")) {
        let Some((link,domains))=line.split_once(": ") else {continue;};
        if !domains.split_whitespace().any(|word|word=="~.") {continue;}
        if !link.ends_with(&format!("({})",choice.device)) {
            return Err(format!("{link} owns a competing catch-all DNS domain (~.)."));
        }
        // This transient VPN profile is configured to ignore provider DNS.
        // Direct its auto-generated default DNS scope to the same encrypted forwarder.
        checked(r,"resolvectl",&["dns",choice.device,dns::ADDRESS],5)?;
        checked(r,"resolvectl",&["dnsovertls",choice.device,"no"],5)?;
    }
    resolver.select(choice.device,&choice.mode)?;
    let result=(|| {
        dns::local_probe()?;
        if selected(r, &crate::profiles(r)?)?.as_ref() != Some(choice) {
            return Err("The VPN changed during DNS setup.".into());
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
                fs::write(STATUS,format!("{}\n{}\n",choice.uuid,choice.mode)).map_err(|e|e.to_string())?;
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

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_:i32) {STOP.store(true,Ordering::Relaxed);}

pub fn serve() -> Result<(),String> {
    extern "C" {fn signal(signum:i32, handler:extern "C" fn(i32))->usize;}
    if unsafe {signal(15,stop)}==usize::MAX {return Err("Could not install the DNS service shutdown handler.".into());}
    let r=System;
    crate::masque::close_bridge();
    crate::masque::stop()?;
    crate::gota::recover();
    crate::openvpn::stop()?;
    ipv6::clear_confirmation()?;
    cleanup()?;
    let resolver=dns::Forwarder::start()?;
    let firewall=kill_switch::start(&STOP)?;
    fs::write(VERSION,env!("CARGO_PKG_VERSION")).map_err(|e|e.to_string())?;
    let result=(|| {
        let mut active: Option<Selection>=None;
        let mut previous_error=String::new();
        let mut guard_error=String::new();
        while !STOP.load(Ordering::Relaxed) {
            crate::openvpn::reap()?;
            let profiles=crate::profiles(&r);
            let guard=profiles.as_ref().map_err(|error|error.clone())
                .and_then(|profiles|ipv6::requested(&r,profiles))
                .and_then(|uuids|ipv6::sync(&r,&uuids));
            match guard {
                Ok(()) => guard_error.clear(),
                Err(error) if error!=guard_error => {
                    eprintln!("RustVPN IPv6 protection: {error}");
                    guard_error=error;
                }
                Err(_) => {}
            }
            let requested=profiles.and_then(|profiles|selected(&r,&profiles)).unwrap_or_else(|error| {
                if error!=previous_error {eprintln!("RustVPN DNS profile detection: {error}"); previous_error=error;}
                None
            });
            if active!=requested {
                resolver.clear();
                cleanup()?;
                active=None;
                if let Some(choice)=requested {
                    match activate(&r,&choice,&resolver) {
                        Ok(()) => {
                            eprintln!("RustVPN DNS applied on {} ({})",choice.device,choice.mode);
                            previous_error.clear();
                            active=Some(choice);
                        }
                        Err(error) => {
                            fs::write("/run/rustvpn-dns-error",format!("{}\n{}\n{}",choice.uuid,choice.mode,error)).map_err(|e|e.to_string())?;
                            cleanup()?;
                            if error!=previous_error {eprintln!("RustVPN DNS setup failed: {error}"); previous_error=error;}
                            thread::sleep(Duration::from_secs(2));
                        }
                    }
                }
            }
            thread::sleep(Duration::from_millis(400));
        }
        Ok::<(),String>(())
    })();
    let stopping=STOP.swap(true,Ordering::Relaxed);
    if let Some(handle)=firewall { kill_switch::stop(handle); }
    crate::gota::stop()?;
    crate::openvpn::stop()?;
    crate::masque::close_bridge();
    crate::masque::stop()?;
    resolver.clear();
    let _=fs::remove_file(VERSION);
    let restored=cleanup();
    let unblocked=if stopping {ipv6::sync(&r,&[])}
        else {ipv6::clear_confirmation()};
    result.and(restored).and(unblocked)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_only_selects_supported_dns_modes() {
        assert_eq!(profile_mode("RustVPN Riseup / DNS quad9-h3","RustVPN Riseup"),Some("quad9-h3"));
        assert_eq!(profile_mode("RustVPN Riseup / DNS arbitrary.service","RustVPN Riseup"),None);
        assert!(matches_name("RustVPN Riseup","RustVPN Riseup"));
    }
}
