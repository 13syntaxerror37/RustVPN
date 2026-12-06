use crate::{checked, Runner};

pub const UNIT: &str = "rustvpn-dns.service";

pub(crate) fn ready<R: Runner>(r: &R) -> bool {
    let version=std::fs::read_to_string(crate::routing_service::VERSION).ok();
    version.as_deref()==Some(env!("CARGO_PKG_VERSION")) &&
        checked(r,"systemctl",&["is-active",UNIT],5).is_ok()
}
pub(crate) fn status<R: Runner>(r: &R) -> Result<String,String> {
    checked(r,"resolvectl",&["status"],5)?;
    let ready=ready(r);
    Ok(crate::object(&[("ok","true".into()),("service_ready",ready.to_string())]))
}
