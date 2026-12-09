//! Read-only verification of resolver state and migration from old user services.
use crate::{checked, dns, legacy, object, quote, routing_service, user, Runner};
use std::{fs, thread, time::{Duration, Instant}};

fn global_value(text: &str) -> &str {
    text.lines().find_map(|line|line.trim().strip_prefix("Global:")).unwrap_or("").trim()
}
fn system_dns<R: Runner>(r: &R) -> Result<(String,String),String> {
    Ok((checked(r,"resolvectl",&["dns"],5)?,checked(r,"resolvectl",&["domain"],5)?))
}
fn global_conflict(servers: &str, domains: &str) -> bool {
    !global_value(servers).is_empty() && global_value(domains).split_whitespace().any(|word|word=="~.")
}
fn service_mode() -> Option<(String,String)> {
    let data=fs::read_to_string(routing_service::STATUS).ok()?;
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
            let (servers,domains)=system_dns(r)?;
            if global_value(&servers)==dns::ADDRESS && global_conflict(&servers,&domains) {
                return Ok(());
            }
        }
        if Instant::now() >= deadline { break; }
        thread::sleep(Duration::from_millis(50));
    }
    if let Ok(detail)=fs::read_to_string("/run/rustvpn-dns-error"){
        let mut lines=detail.lines();
        if lines.next()==Some(uuid) && lines.next()==Some(mode){
            if let Some(message)=lines.next(){return Err(format!("Encrypted DNS setup failed: {message}"));}
        }
    }
    Err("RustVPN DNS service did not confirm this profile. See journalctl -u rustvpn-dns.service.".into())
}
pub(crate) fn retire_old_workers<R: Runner>(r: &R) -> Result<(),String> {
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
    let (servers,domains)=if state.is_some() {system_dns(r).unwrap_or_default()} else {Default::default()};
    let selected=state.is_some() && global_value(&servers)==dns::ADDRESS && global_conflict(&servers,&domains);
    object(&[("ok","true".into()),("available",dns::available().to_string()),("doq_available",dns::doq_available().to_string()),
        ("mode",quote(state.as_ref().map(|(_,mode)|mode.as_str()).unwrap_or(""))),
        ("running",selected.to_string()),("selected",selected.to_string()),
        ("global_route",(!selected && global_conflict(&servers,&domains)).to_string())])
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
