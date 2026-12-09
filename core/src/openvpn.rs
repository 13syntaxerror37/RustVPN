//! Service-owned Riseup OpenVPN lifecycle.
use crate::{checked, dns, ipv6, kill_switch, riseup, System};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddrV4},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const DEVICE: &str = riseup::IFACE;
const DIRECTORY: &str = "/run/rustvpn-openvpn";
const STATUS: &str = "/run/rustvpn-openvpn-status";
const MANAGEMENT: &str = "/run/rustvpn-openvpn/management";
static PROCESS: Mutex<Option<Child>> = Mutex::new(None);

pub fn active() -> Option<(String, String)> {
    if !Path::new("/sys/class/net").join(DEVICE).exists() { return None; }
    let state = fs::read_to_string(STATUS).ok()?;
    let (id, mode) = state.split_once(' ')?;
    (crate::valid_uuid(id) && (mode == "default" || dns::valid_mode(mode)))
        .then(|| (id.into(), mode.into()))
}

fn credentials(bytes: &str) -> Result<Vec<u8>, String> {
    if bytes.len() > 24_576 || bytes.len() % 2 != 0 ||
        !bytes.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Invalid OpenVPN credential data.".into());
    }
    (0..bytes.len()).step_by(2)
        .map(|i| u8::from_str_radix(&bytes[i..i+2], 16).map_err(|e| e.to_string()))
        .collect()
}

fn ready() -> bool {
    let Ok(mut stream) = UnixStream::connect(MANAGEMENT) else { return false; };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
    if stream.write_all(b"state\n").is_err() { return false; }
    BufReader::new(stream).lines().take(16).map_while(Result::ok)
        .take_while(|line| line != "END")
        .any(|line| line.split(',').nth(1) == Some("CONNECTED") &&
            line.split(',').nth(2) == Some("SUCCESS"))
}

pub fn start(request: &str) -> Result<(), String> {
    let mut fields = request.split_ascii_whitespace();
    let (Some(mode), Some(protocol), Some(remotes), Some(ca), Some(client)) =
        (fields.next(), fields.next(), fields.next(), fields.next(), fields.next())
        else { return Err("Incomplete OpenVPN request.".into()); };
    if fields.next().is_some() || !matches!(protocol, "udp" | "bridge")
        || (mode != "default" && !dns::valid_mode(mode)) {
        return Err("Invalid OpenVPN request.".into());
    }
    let endpoints = remotes.split(',').map(|value| {
        let endpoint = value.parse::<SocketAddrV4>().map_err(|_| "Invalid OpenVPN endpoint")?;
        let valid = if protocol == "bridge" { *endpoint.ip() == Ipv4Addr::LOCALHOST }
            else { riseup::public_ipv4(*endpoint.ip()) };
        if !valid || endpoint.port() == 0 { return Err("Invalid OpenVPN endpoint"); }
        Ok(endpoint)
    }).collect::<Result<Vec<_>, _>>()?;
    if endpoints.len() > 96 { return Err("Too many OpenVPN endpoints.".into()); }

    let mut process = PROCESS.lock().map_err(|_| "OpenVPN process lock failed")?;
    if crate::gota::active().is_some() || process.is_some() || Path::new("/sys/class/net").join(DEVICE).exists() ||
        crate::masque::active().is_some() {
        return Err("Disconnect the active tunnel before starting OpenVPN.".into());
    }
    crate::ensure_nm_clear(&System, None)?;
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let id = id.trim();
    let binary = ["/usr/bin/openvpn", "/usr/sbin/openvpn"].into_iter()
        .find(|path| Path::new(path).is_file()).ok_or("Install OpenVPN to connect to Riseup.")?;
    let ca = credentials(ca)?;
    let client = credentials(client)?;
    fs::DirBuilder::new().mode(0o700).create(DIRECTORY).map_err(|e| e.to_string())?;
    let result = (|| {
        fs::write(format!("{DIRECTORY}/ca.pem"), ca).map_err(|e| e.to_string())?;
        fs::write(format!("{DIRECTORY}/client.pem"), client).map_err(|e| e.to_string())?;
        ipv6::sync(&System, &[id.into()])?;
        let mut command = Command::new(binary);
        command.args(["--client", "--dev", DEVICE, "--dev-type", "tun", "--nobind",
            "--ca", &format!("{DIRECTORY}/ca.pem"), "--cert", &format!("{DIRECTORY}/client.pem"),
            "--key", &format!("{DIRECTORY}/client.pem"), "--remote-cert-tls", "server",
            "--tls-version-min", "1.2", "--allow-compression", "no", "--auth-nocache",
            "--data-ciphers", "AES-256-GCM:AES-128-GCM:CHACHA20-POLY1305",
            "--pull-filter", "ignore", "redirect-gateway",
            "--pull-filter", "ignore", "block-outside-dns",
            "--pull-filter", "ignore", "ifconfig-ipv6",
            "--pull-filter", "ignore", "setenv",
            "--pull-filter", "ignore", "route-ipv6", "--redirect-gateway", "def1",
            "--connect-retry-max", "1", "--server-poll-timeout", "5", "--verb", "3",
            "--management", MANAGEMENT, "unix"]);
        if mode == "default" {
            command.args(["--script-security", "2", "--up",
                "/usr/local/libexec/rustvpn-service --openvpn-dns"]);
        }
        for endpoint in endpoints {
            command.args(["--remote", &endpoint.ip().to_string(), &endpoint.port().to_string(),
                if protocol == "udp" { "udp4" } else { "tcp4-client" }]);
        }
        eprintln!("RustVPN starting Riseup OpenVPN ({protocol}, DNS {mode})");
        *process = Some(command.stdin(Stdio::null()).spawn().map_err(|e| e.to_string())?);
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            crate::attempt::check()?;
            if let Some(exit) = process.as_mut().unwrap().try_wait().map_err(|e| e.to_string())? {
                return Err(format!("OpenVPN exited with {exit}. See the RustVPN service journal."));
            }
            if ready() && crate::tunnel_has_ipv4_route(&System, DEVICE) {
                checked(&System, "ip", &["link", "set", "dev", DEVICE, "alias", "RustVPN OpenVPN"], 4)?;
                crate::attempt::check()?;
                fs::write(STATUS, format!("{id} {mode}")).map_err(|e| e.to_string())?;
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("OpenVPN did not establish a tunnel route within 30 seconds. See the RustVPN service journal.".into())
    })();
    if result.is_err() {
        stop_process(&mut process)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_credentials_are_bounded_and_cannot_inject_options() {
        assert_eq!(credentials("70656d").unwrap(), b"pem");
        assert!(credentials("0").is_err());
        assert!(credentials("00\n--up").is_err());
        assert!(credentials(&"00".repeat(12_289)).is_err());
    }
}

pub fn configure_dns() -> Result<(), String> {
    if std::env::var("dev").as_deref() != Ok(DEVICE) { return Err("Invalid OpenVPN DNS interface.".into()); }
    let mut servers = Vec::new();
    for index in 1..=64 {
        let Ok(option) = std::env::var(format!("foreign_option_{index}")) else { break; };
        if let Some(address) = option.strip_prefix("dhcp-option DNS ").and_then(|value| value.parse::<Ipv4Addr>().ok()) {
            servers.push(address.to_string());
        }
    }
    if servers.is_empty() { return Ok(()); }
    let mut args = vec!["dns", DEVICE];
    args.extend(servers.iter().map(String::as_str));
    checked(&System, "resolvectl", &args, 5)?;
    checked(&System, "resolvectl", &["domain", DEVICE, "~."], 5)?;
    Ok(())
}

fn stop_process(process: &mut Option<Child>) -> Result<(), String> {
    if let Some(mut child) = process.take() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            // The child is still unreaped, so its PID is ours even if it exits
            // immediately after try_wait. SIGTERM also works before management starts.
            extern "C" { fn kill(pid: i32, signal: i32) -> i32; }
            if unsafe { kill(child.id() as i32, 15) } != 0 {
                eprintln!("RustVPN could not signal OpenVPN: {}", std::io::Error::last_os_error());
            }
            for _ in 0..30 {
                if child.try_wait().map_err(|e| e.to_string())?.is_some() { break; }
                thread::sleep(Duration::from_millis(100));
            }
            if child.try_wait().map_err(|e| e.to_string())?.is_none() {
                child.kill().map_err(|e| e.to_string())?;
                child.wait().map_err(|e| e.to_string())?;
            }
        }
    }
    let _ = fs::remove_file(STATUS);
    let links = if Path::new(DIRECTORY).exists() {
        let removed = crate::routing_service::remove_orphan_link(DEVICE);
        let runtime = fs::remove_dir_all(DIRECTORY).map_err(|error| error.to_string());
        removed.and(runtime)
    } else { Ok(()) };
    crate::masque::close_bridge();
    links.and(ipv6::sync(&System, &[]))
}

pub fn stop() -> Result<(), String> {
    let mut process = PROCESS.lock().map_err(|_| "OpenVPN process lock failed")?;
    stop_process(&mut process)
}

pub fn reap() -> Result<(), String> {
    let Ok(mut process) = PROCESS.try_lock() else { return Ok(()); };
    if let Some(child) = process.as_mut() {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            eprintln!("RustVPN OpenVPN stopped unexpectedly ({status})");
            kill_switch::after_disconnect_service()?;
            stop_process(&mut process)?;
        }
    }
    Ok(())
}

// Include an in-progress session so the IPv6 block stays up during negotiation.
pub fn ipv6_lease() -> bool { Path::new(DIRECTORY).exists() }
