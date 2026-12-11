//! Name resolution through the tunnel, the Windows form of the `~.` routing
//! domain that Mustela VPN gives the tunnel in systemd-resolved.
//!
//! The tunnel adapter carries the chosen resolvers and a firewall filter
//! keeps queries from leaving through any other adapter. A catch-all Name
//! Resolution Policy rule would do the same, but every change to that policy
//! makes the DNS client reread the hosts file, and all lookups wait for
//! seconds when it holds a large blocklist. Adapter resolvers do not.
use super::{net, wfp::DnsGuard};
use crate::{checked, System, TUNNEL};
use std::{net::IpAddr, sync::Mutex};

static GUARD: Mutex<Option<DnsGuard>> = Mutex::new(None);

/// Sends all name resolution to `servers`.
pub(crate) fn route_all(servers: &[IpAddr]) -> Result<(), String> {
    if servers.is_empty() { return Err("No DNS servers to apply.".into()); }
    let mut guard = GUARD.lock().map_err(|_| "DNS filter state unavailable")?;
    // Filters name the adapter, which is new for every connection.
    *guard = Some(DnsGuard::new(TUNNEL)?);
    net::set_dns(TUNNEL, servers).inspect_err(|_| *guard = None)
}

/// The resolvers applied by `route_all`, also when asked by the desktop app.
pub(crate) fn routed_servers() -> Result<Vec<String>, String> { net::dns_servers(TUNNEL) }

/// Returns name resolution to the other adapters.
pub(crate) fn clear() -> Result<(), String> {
    *GUARD.lock().map_err(|_| "DNS filter state unavailable")? = None;
    if net::interface_exists(TUNNEL) { net::set_dns(TUNNEL, &[]) } else { Ok(()) }
}

/// Removes the policy rule that Mustela VPN 0.9.3 and earlier left after a crash.
pub(crate) fn remove_old_rule() -> Result<(), String> {
    checked(&System, "powershell", &["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
        "$ErrorActionPreference='Stop'; Get-DnsClientNrptRule | Where-Object { $_.Comment -eq 'RustVPN' } | \
         Remove-DnsClientNrptRule -Force"], 20).map(drop)
}
