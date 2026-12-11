//! A catch-all name resolution policy, the Windows form of the `~.` routing
//! domain that RustVPN gives the tunnel in systemd-resolved.
//!
//! A Name Resolution Policy Table rule for the root namespace makes the DNS
//! client send every query to the chosen servers, whichever adapter would
//! otherwise answer. Rules are tagged with a comment so cleanup only removes
//! RustVPN's own rule.
use crate::{checked, System};
use std::net::IpAddr;

const COMMENT: &str = "RustVPN";

fn powershell(script: &str) -> Result<String, String> {
    checked(&System, "powershell", &["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script], 20)
}

const OWN_RULES: &str = "Get-DnsClientNrptRule | Where-Object { $_.Comment -eq 'RustVPN' }";

/// Sends all name resolution to `servers`.
pub(crate) fn route_all(servers: &[IpAddr]) -> Result<(), String> {
    if servers.is_empty() { return Err("No DNS servers to apply.".into()); }
    // Addresses come from parsed IpAddr values, so they need no quoting beyond this.
    let list = servers.iter().map(|ip| format!("'{ip}'")).collect::<Vec<_>>().join(",");
    // Changing the policy already makes the DNS client drop its cache and
    // reread the hosts file, which takes seconds when that file is large, so
    // an explicit Clear-DnsClientCache would only add another pause.
    powershell(&format!("$ErrorActionPreference='Stop'; {OWN_RULES} | Remove-DnsClientNrptRule -Force; \
        Add-DnsClientNrptRule -Namespace '.' -NameServers {list} -Comment '{COMMENT}'")).map(drop)
}

/// The servers of RustVPN's catch-all rule, if one is installed.
pub(crate) fn routed_servers() -> Result<Vec<String>, String> {
    let output = powershell(&format!("({OWN_RULES}).NameServers"))?;
    Ok(output.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect())
}

/// Removes RustVPN's rule and returns name resolution to the adapters.
pub(crate) fn clear() -> Result<(), String> {
    powershell(&format!("$ErrorActionPreference='Stop'; {OWN_RULES} | Remove-DnsClientNrptRule -Force")).map(drop)
}
