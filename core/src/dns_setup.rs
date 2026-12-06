//! Install a root-owned service executable and fixed unit definitions once.
use crate::{checked, Runner};

pub const UNIT: &str = "rustvpn-dns.service";
const INSTALLER: &str = include_str!("../../packaging/dns-routing-install.sh");
const ROUTER: &str = include_str!("../../packaging/rustvpn-dns.service");

pub(crate) fn ready<R: Runner>(r: &R) -> bool {
    let version=std::fs::read_to_string(crate::routing_service::VERSION).ok();
    matches!(version.as_deref(), Some("0.8.4" | "0.8.5" | "0.8.6") | Some(env!("CARGO_PKG_VERSION"))) &&
        checked(r,"systemctl",&["is-active",UNIT],5).is_ok()
}
pub(crate) fn status<R: Runner>(r: &R) -> Result<String,String> {
    checked(r,"resolvectl",&["status"],5)?;
    let ready=ready(r);
    Ok(crate::object(&[("ok","true".into()),("service_ready",ready.to_string())]))
}
pub(crate) fn install<R: Runner>(r: &R, firewall: bool) -> Result<String,String> {
    let ready = || ready(r) && (!firewall || crate::kill_switch::available());
    if ready() {
        return Ok("RustVPN DNS background service is already running.".into());
    }
    let pid=std::process::id().to_string();
    let path=format!("/proc/{pid}/exe");
    let digest=checked(r,"sha256sum",&[&path],10)?;
    let hash=digest.split_whitespace().next().ok_or("Missing application checksum.")?;
    let grant = if firewall { "firewall" } else { "dns" };
    checked(r,"pkexec",&["/bin/sh","-c",INSTALLER,"rustvpn-dns-setup",&pid,hash,ROUTER,grant],240)?;
    for _ in 0..12 {
        if ready() {return Ok("RustVPN background service is running.".into());}
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Err("The installed DNS service did not start. See journalctl -u rustvpn-dns.service.".into())
}
