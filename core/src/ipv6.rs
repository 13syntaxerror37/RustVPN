//! A temporary IPv6 block for app-managed Riseup connections.
use crate::{checked, nm_profiles, riseup, Profile, Runner, System};
use std::{fs, io::ErrorKind, thread, time::{Duration, SystemTime, UNIX_EPOCH}};

const STATUS: &str = "/run/rustvpn-riseup-ipv6";
const TABLE: &str = "rustvpn_ipv6";
const OWNER: &str = "RustVPN Riseup IPv6 guard";
const PENDING: &str = " / IPv6 pending ";
const LEASE: u64 = 120;
const RULES: &str = r#"table ip6 rustvpn_ipv6 {
    comment "RustVPN Riseup IPv6 guard";
    chain inbound { type filter hook input priority filter; policy accept; iifname != "lo" drop; }
    chain outbound { type filter hook output priority filter; policy accept; oifname != "lo" reject with icmpv6 type no-route; }
    chain transit { type filter hook forward priority filter; policy drop; }
}"#;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
pub(crate) fn pending_name(name: &str) -> String {
    format!("{name}{PENDING}{}", now() + LEASE)
}
fn pending(name: &str) -> Option<(&str, u64)> {
    let (base, deadline) = name.rsplit_once(PENDING)?;
    Some((base, deadline.parse().ok()?))
}
pub(crate) fn base_name(name: &str) -> &str {
    pending(name).map_or(name, |(base, _)| base)
}
fn unexpired(expiry: u64, time: u64) -> bool {
    expiry > time && expiry - time <= LEASE
}
fn owned_riseup(r: &System, profile: &Profile) -> Result<bool, String> {
    let fields = checked(r, "nmcli", &["--escape", "no", "-g",
        "connection.type,connection.permissions,vpn.service-type,ipv6.method",
        "connection", "show", "uuid", &profile.uuid], 5)?;
    let mut fields = fields.lines();
    Ok(fields.next() == Some("vpn")
        && fields.next().is_some_and(|permissions| permissions.starts_with("user:"))
        && fields.next() == Some("org.freedesktop.NetworkManager.openvpn")
        && fields.next() == Some("disabled"))
}
pub(crate) fn requested(r: &System, active: &[Profile]) -> Result<Vec<String>, String> {
    let mut uuids = Vec::new();
    for profile in active {
        if crate::routing_service::matches_name(&profile.name, riseup::NAME) && owned_riseup(r, profile)? {
            uuids.push(profile.uuid.clone());
        }
    }
    // A short lease arms the guard before NetworkManager starts OpenVPN. Once
    // active, the profile keeps the guard in place even if the GUI exits.
    let time = now();
    for profile in nm_profiles(r, false)? {
        if pending(&profile.name).is_some_and(|(name, expiry)| unexpired(expiry, time)
            && crate::routing_service::matches_name(name, riseup::NAME))
            && !uuids.contains(&profile.uuid) && owned_riseup(r, &profile)? {
            uuids.push(profile.uuid);
        }
    }
    uuids.sort_unstable();
    Ok(uuids)
}
fn installed<R: Runner>(r: &R) -> Result<bool, String> {
    let reply = match r.run("nft", &["list", "table", "ip6", TABLE], 5) {
        Err(error) if error == "nft is not installed" => return Ok(false),
        result => result?,
    };
    if reply.success {
        let marker = format!("comment \"{OWNER}\"");
        if reply.out.lines().any(|line| line.trim().trim_end_matches(';') == marker) { return Ok(true); }
        return Err("The IPv6 firewall table exists without RustVPN's ownership marker.".into());
    }
    if reply.err.contains("No such file or directory") { return Ok(false); }
    Err(format!("Could not inspect the RustVPN IPv6 firewall: {}", reply.err.trim()))
}
pub(crate) fn nft_available<R: Runner>(r: &R) -> Result<(), String> {
    checked(r, "nft", &["--version"], 5).map(|_| ())
}
pub(crate) fn clear_confirmation() -> Result<(), String> {
    match fs::remove_file(STATUS) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
pub(crate) fn sync(r: &System, uuids: &[String]) -> Result<(), String> {
    let blocked = !uuids.is_empty();
    let present = installed(r)?;
    if blocked && !present {
        clear_confirmation()?;
        checked(r, "nft", &[RULES], 5)?;
        eprintln!("RustVPN blocked non-loopback IPv6 for Riseup");
    }
    if blocked {
        let value = uuids.join("\n");
        if fs::read_to_string(STATUS).as_deref().ok() != Some(value.as_str()) {
            let temporary = format!("{STATUS}.tmp");
            fs::write(&temporary, value).map_err(|e| e.to_string())?;
            fs::rename(temporary, STATUS).map_err(|e| e.to_string())?;
        }
    } else {
        if present {
            checked(r, "nft", &["delete", "table", "ip6", TABLE], 5)?;
            eprintln!("RustVPN removed its IPv6 firewall block");
        }
        clear_confirmation()?;
    }
    Ok(())
}
pub(crate) fn confirmed(uuid: &str) -> bool {
    fs::read_to_string(STATUS).is_ok_and(|data| data.lines().any(|line| line == uuid))
}
pub(crate) fn wait(uuid: &str) -> Result<(), String> {
    for _ in 0..60 {
        if confirmed(uuid) { return Ok(()); }
        thread::sleep(Duration::from_millis(50));
    }
    Err("RustVPN could not enable IPv6 protection. See journalctl -u rustvpn-dns.service.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_expire_and_cannot_claim_an_unbounded_block() {
        assert_eq!(pending("RustVPN Riseup / IPv6 pending 130"), Some(("RustVPN Riseup", 130)));
        assert_eq!(base_name("RustVPN Riseup / IPv6 pending bad"), "RustVPN Riseup / IPv6 pending bad");
        assert!(unexpired(130, 10));
        assert!(!unexpired(131, 10));
        assert!(!unexpired(10, 10));
    }

    #[test]
    fn ignores_absent_table_but_refuses_unowned_table() {
        struct Nft(bool);
        impl Runner for Nft {
            fn run(&self, _: &str, _: &[&str], _: u64) -> Result<crate::Reply, String> {
                Ok(crate::Reply { success: self.0, out: String::new(), err: if self.0 {
                    String::new()
                } else { "Error: No such file or directory".into() } })
            }
        }
        assert_eq!(installed(&Nft(false)), Ok(false));
        assert!(installed(&Nft(true)).is_err());
    }
}
