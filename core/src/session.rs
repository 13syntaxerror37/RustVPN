//! Read-only verification of resolver state and migration from old user services.
use crate::{checked, dns, legacy, object, quote, routing_service, user, Runner};
use std::{fs, thread, time::{Duration, Instant}};

#[cfg_attr(windows, allow(dead_code))]
fn global_value(text: &str) -> &str {
    text.lines().find_map(|line|line.trim().strip_prefix("Global:")).unwrap_or("").trim()
}
#[cfg(unix)]
fn system_dns<R: Runner>(r: &R) -> Result<(String,String),String> {
    Ok((checked(r,"resolvectl",&["dns"],5)?,checked(r,"resolvectl",&["domain"],5)?))
}
/// Whether the system resolver uses the RustVPN forwarder, and whether any
/// catch-all DNS route is installed.
#[cfg(unix)]
fn resolver_state<R: Runner>(r: &R) -> Result<(bool,bool),String> {
    let (servers,domains)=system_dns(r)?;
    let conflict=global_conflict(&servers,&domains);
    Ok((global_value(&servers)==dns::ADDRESS && conflict, conflict))
}
#[cfg(windows)]
fn resolver_state<R: Runner>(_: &R) -> Result<(bool,bool),String> {
    let servers=crate::sys::dns::routed_servers()?;
    let forwarder=dns::ADDRESS.split(':').next();
    Ok((servers.iter().any(|server| Some(server.as_str())==forwarder), !servers.is_empty()))
}
#[cfg_attr(windows, allow(dead_code))]
fn global_conflict(servers: &str, domains: &str) -> bool {
    !global_value(servers).is_empty() && global_value(domains).split_whitespace().any(|word|word=="~.")
}
fn service_mode() -> Option<(String,String)> {
    let data=fs::read_to_string(crate::sys::path(routing_service::STATUS)).ok()?;
    let mut fields=data.lines();
    let uuid=fields.next()?;
    let mode=fields.next()?;
    (crate::valid_uuid(uuid) && dns::valid_mode(mode) && fields.next().is_none()).then(||(uuid.into(),mode.into()))
}
pub(crate) fn wait_for_service<R: Runner>(r: &R, uuid: &str, mode: &str) -> Result<(),String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        crate::attempt::check()?;
        if service_mode().is_some_and(|(active,configured)|active==uuid && configured==mode) {
            if resolver_state(r)?.0 { return Ok(()); }
        }
        if Instant::now() >= deadline { break; }
        thread::sleep(Duration::from_millis(50));
    }
    if let Ok(detail)=fs::read_to_string(crate::sys::path("/run/rustvpn-dns-error")){
        let mut lines=detail.lines();
        if lines.next()==Some(uuid) && lines.next()==Some(mode){
            if let Some(message)=lines.next(){return Err(format!("Encrypted DNS setup failed: {message}"));}
        }
    }
    Err(if cfg!(windows) { "RustVPN DNS service did not confirm this profile. See the RustVPN service log." }
        else { "RustVPN DNS service did not confirm this profile. See journalctl -u rustvpn.service." }.into())
}
pub(crate) fn retire_old_workers<R: Runner>(r: &R) -> Result<(),String> {
    if cfg!(windows) { return Ok(()); }
    for unit in ["rustvpn-dns-user.service",legacy::DNS_UNIT] {
        if checked(r,"systemctl",&["--user","is-active",unit],5).is_ok() {
            checked(r,"systemctl",&["--user","stop",unit],10)?;
        }
    }
    if let Ok(dir)=user::data_dir() {
        match fs::remove_file(dir.join("dns-link")) {
            Ok(()) => {},
            Err(e) if e.kind()==std::io::ErrorKind::NotFound => {},
            Err(e) => return Err(format!("Could not remove the old DNS binding: {e}")),
        }
    }
    Ok(())
}
pub fn status<R: Runner>(r: &R) -> String {
    let state=service_mode();
    let (ours,conflict)=if state.is_some() {resolver_state(r).unwrap_or_default()} else {Default::default()};
    let selected=state.is_some() && ours;
    object(&[("ok","true".into()),
        ("mode",quote(state.as_ref().map(|(_,mode)|mode.as_str()).unwrap_or(""))),
        ("running",selected.to_string()),("selected",selected.to_string()),
        ("global_route",(!selected && conflict).to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn global_route_conflicts_depend_on_servers_and_domains() {
        assert!(global_conflict("Global: 127.0.0.1","Global: ~."));
        assert!(!global_conflict("Global: 127.0.0.1","Global:"));
        assert!(!global_conflict("Global:","Global: ~."));
    }
}
