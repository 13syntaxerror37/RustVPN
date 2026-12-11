#[cfg(unix)]
use crate::checked;
use crate::Runner;

#[cfg(unix)]
pub const UNIT: &str = "mustela.service";

pub(crate) fn ready<R: Runner>(r: &R) -> bool {
    let version=std::fs::read_to_string(crate::sys::path(crate::routing_service::VERSION)).ok();
    version.as_deref()==Some(env!("CARGO_PKG_VERSION")) && service_active(r)
}

#[cfg(unix)]
fn service_active<R: Runner>(r: &R) -> bool { checked(r,"systemctl",&["is-active",UNIT],5).is_ok() }
#[cfg(windows)]
fn service_active<R: Runner>(_: &R) -> bool { crate::sys::service::running() }
