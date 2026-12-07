//! User-owned Riseup credentials and a fresh private NetworkManager profile.
use crate::{checked, json::{self, Json}, user, legacy, Runner, State};
#[cfg(test)] use crate::System;
use std::fs;
use std::net::Ipv4Addr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use std::hash::{Hash, Hasher};
use std::os::unix::fs::MetadataExt;

struct Memo<T> { key:String, since:Instant, value:T }
fn cached<T:Clone>(slot:&Mutex<Option<Memo<T>>>,key:&str,seconds:u64)->Option<T> {
    let lock=slot.lock().ok()?;
    let item=lock.as_ref()?;
    (item.key==key && item.since.elapsed()<Duration::from_secs(seconds)).then(||item.value.clone())
}
fn remember<T>(slot:&Mutex<Option<Memo<T>>>,key:String,value:T) {
    if let Ok(mut lock)=slot.lock() { *lock=Some(Memo {key,since:Instant::now(),value}); }
}
fn network_key()->String {
    let routes=fs::read_to_string("/proc/net/route").unwrap_or_default();
    let mut key=String::new();
    for line in routes.lines().skip(1) {
        let fields:Vec<_>=line.split_whitespace().collect();
        if fields.len()>2 && fields[1]=="00000000" {
            key.push_str(line);
            key.push_str(&fs::read_to_string(format!("/sys/class/net/{}/address",fields[0])).unwrap_or_default());
        }
    }
    key.push_str(&fs::read_to_string("/proc/net/arp").unwrap_or_default()); key
}
fn credential_key(dir:&std::path::Path)->Option<String> {
    let mut key=dir.to_str()?.to_string();
    for name in ["ca.pem","client.pem"] {
        let meta=fs::metadata(dir.join(name)).ok()?;
        key.push_str(&format!("/{}/{}/{}/{}/{}",meta.ino(),meta.len(),meta.mtime(),meta.mtime_nsec(),meta.mode()));
    }
    Some(key)
}


pub const IFACE: &str = "tunriseup";
pub(crate) const NAME: &str = "RustVPN Riseup";
pub fn valid_region(s: &str) -> bool { ["auto", "mtl", "mia", "par", "ams"].contains(&s) }
fn phase(text: &str) -> State {
    match text.trim() {
        "activated" => State::Connected,
        "activating" => State::Connecting,
        "deactivating" => State::Disconnecting,
        "" | "--" | "deactivated" => State::Disconnected,
        _ => State::Unknown,
    }
}
pub fn legacy_running<R: Runner>(r: &R) -> bool {
    checked(r, "systemctl", &["show", legacy::ROOT_VPN_UNIT, "--property=ActiveState", "--value"], 5)
        .map(|s| matches!(s.trim(), "active" | "activating" | "deactivating")).unwrap_or(false)
}
fn profile_file() -> Result<std::path::PathBuf, String> { Ok(user::data_dir()?.join("profile.uuid")) }
pub fn own_uuid() -> Option<String> {
    let s = fs::read_to_string(profile_file().ok()?).ok()?;
    let value = s.trim();
    if crate::valid_uuid(value) { Some(value.into()) } else { None }
}
fn matches_identity<R: Runner>(r: &R, uuid: &str) -> bool {
    checked(r, "nmcli", &["--escape", "no", "--get-values", "connection.id,vpn.service-type",
        "connection", "show", "uuid", uuid], 5)
        .map(|s| { let lines:Vec<_>=s.lines().collect(); lines.len()==2 && (crate::routing_service::matches_name(lines[0],NAME) || lines[0]==legacy::PROFILE) && lines[1]=="org.freedesktop.NetworkManager.openvpn" })
        .unwrap_or(false)
}
pub fn rename_profile<R:Runner>(r:&R)->Result<(),String> {
    if let Some(uuid)=own_uuid() {
        let name=checked(r,"nmcli", &["--get-values","connection.id","connection","show","uuid",&uuid],5);
        if name.as_deref()==Ok(legacy::PROFILE) && matches_identity(r,&uuid) {
            let directory=user::data_dir()?.join("riseup");
            let ca=directory.join("ca.pem");let pem=directory.join("client.pem");
            let paths=format!("ca={},cert={},key={}",escape_data(user::text(&ca)?),escape_data(user::text(&pem)?),escape_data(user::text(&pem)?));
            let mut args=vec!["connection","modify","--temporary","uuid",&uuid,"connection.id",NAME];
            if ca.is_file() && pem.is_file() {args.extend_from_slice(&["+vpn.data",&paths]);}
            checked(r,"nmcli", &args,15)?;
        }
    }
    Ok(())
}
pub(crate) fn status<R: Runner>(r: &R) -> Result<(State, String), String> {
    if let Some(uuid)=own_uuid() {
        if let Ok(text)=checked(r,"nmcli", &["--escape","no","--get-values", "connection.id,vpn.service-type,GENERAL.STATE",
            "connection","show","uuid",&uuid],5) {
            let lines:Vec<_>=text.lines().collect();
            if lines.len()>=2 && (crate::routing_service::matches_name(lines[0],NAME) || lines[0]==legacy::PROFILE) && lines[1]=="org.freedesktop.NetworkManager.openvpn" {
                let state=phase(lines.get(2).copied().unwrap_or(""));
                if state==State::Unknown {return Ok((state,"Unknown NetworkManager state".into()));}
                if state==State::Connected {
                    if !crate::ipv6::confirmed(&uuid) {
                        return Ok((State::Connecting,"Waiting for IPv6 protection.".into()));
                    }
                    if !crate::tunnel_has_ipv4_route(r,IFACE) {
                        return Ok((State::Connecting,"Waiting for the VPN's IPv4 route.".into()));
                    }
                }
                if matches!(state,State::Connected|State::Connecting|State::Disconnecting) {
                    let detail=if state==State::Connected { offload(r) } else { "OpenVPN".into() };
                    return Ok((state,detail));
                }
            }
        }
    }
    if legacy_running(r) { return Ok((State::Legacy,"Previous prototype VPN is active.".into())); }
    Ok((State::Disconnected,"Ready".into()))
}
fn offload<R:Runner>(r:&R)->String {
    static CACHE:OnceLock<Mutex<Option<Memo<String>>>>=OnceLock::new();
    let cache=CACHE.get_or_init(||Mutex::new(None));
    let key=fs::read_to_string(format!("/sys/class/net/{IFACE}/ifindex")).unwrap_or_default();
    if let Some(text)=cached(cache,&key,300) {return text;}
    let text=match checked(r,"ip", &["-d","link","show",IFACE],5) {
        Ok(s) if s.contains("ovpn mode")=>"OpenVPN · Kernel offload",
        Ok(_)=>"OpenVPN · Userspace tunnel", Err(_)=>"OpenVPN",
    }.to_string();
    remember(cache,key,text.clone()); text
}
#[derive(Clone, Debug, PartialEq)]
struct Gateway { host: String, ip: Ipv4Addr, ports: Vec<u16>, bridge: Option<(String,String)> }
pub(crate) fn public_ipv4(ip: Ipv4Addr) -> bool {
    let [a,b,c,_] = ip.octets();
    !(a == 0 || a == 10 || a == 127 || a >= 224 ||
      (a == 100 && (64..=127).contains(&b)) || (a == 169 && b == 254) ||
      (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) ||
      (a == 192 && b == 0) ||
      (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100))) ||
      (a == 203 && b == 0 && c == 113))
}
fn gateways(text: &str, region: &str, protocol: &str) -> Result<Vec<Gateway>, String> {
    if !valid_region(region) { return Err("Unknown Riseup region".into()); }
    let root = json::parse(text)?;
    let list = root.get("gateways").and_then(Json::array).ok_or("Missing Riseup gateways")?;
    let mut out = Vec::new();
    if list.len() > 64 { return Err("Unexpectedly large Riseup gateway list".into()); }
    for g in list {
        let host = g.get("host").and_then(Json::text).ok_or("Missing gateway host")?;
        let bridge_mode=protocol=="obfs4";
        if bridge_mode && !g.get("capabilities").and_then(|c|c.get("transport")).and_then(Json::array)
            .is_some_and(|ts|ts.iter().any(|t|t.get("type").and_then(Json::text)==Some("obfs4"))){continue;}
        if host.len() > 100 || !host.ends_with(".riseup.net") || (!bridge_mode && !host.starts_with("vpn")) ||
            !host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') {
            return Err("Unexpected Riseup gateway host".into());
        }
        if region != "auto" && !host.contains(&format!("-{region}.")) { continue; }
        let ip: Ipv4Addr = g.get("ip_address").and_then(Json::text).ok_or("Missing IPv4 gateway")?
            .parse().map_err(|_| "Invalid IPv4 gateway")?;
        if !public_ipv4(ip) { return Err("Riseup advertised a non-public gateway address".into()); }
        let transports = g.get("capabilities").and_then(|c| c.get("transport"))
            .and_then(Json::array).ok_or("Missing gateway transports")?;
        let mut ports = Vec::new();
        let mut bridge=None;
        for t in transports {
            if t.get("type").and_then(Json::text) != Some(if bridge_mode {"obfs4"} else {"openvpn"}) { continue; }
            let protocols = t.get("protocols").and_then(Json::array).ok_or("Missing protocols")?;
            if !protocols.iter().any(|p| p.text() == Some(if bridge_mode {"tcp"} else {protocol})) { continue; }
            if bridge_mode {
                let opts=t.get("options").ok_or("Missing bridge options")?;
                let cert=opts.get("cert").and_then(Json::text).ok_or("Missing bridge certificate")?;
                if cert.is_empty() || cert.len()>128 || !cert.bytes().all(|b|b.is_ascii_alphanumeric() || b"+/=".contains(&b)){return Err("Invalid obfs4 certificate".into());}
                bridge=Some((cert.into(),opts.get("iat-mode").and_then(Json::text).unwrap_or("0").into()));
            }
            for p in t.get("ports").and_then(Json::array).ok_or("Missing UDP ports")? {
                let value = match p {
                    Json::String(s) => s.parse::<u16>().ok(),
                    Json::Number(n) if n.fract() == 0.0 && *n > 0.0 && *n <= 65535.0 => Some(*n as u16),
                    _ => None,
                }.filter(|p| *p > 0).ok_or("Invalid UDP port")?;
                if !ports.contains(&value) { ports.push(value); }
                if ports.len() > 16 { return Err("Too many gateway ports".into()); }
            }
            if bridge_mode && !ports.is_empty() {
                out.push(Gateway {host:host.into(),ip,ports:std::mem::take(&mut ports),bridge:bridge.take()});
            }
        }
        // Prefer the usual OpenVPN port, followed by the other advertised ports.
        ports.sort_by_key(|p| if *p == 1194 { 0u32 } else { 1 + *p as u32 });
        if !ports.is_empty() && !out.iter().any(|g: &Gateway| g.ip == ip) {
            out.push(Gateway { host: host.into(), ip, ports, bridge });
        }
    }
    if out.is_empty() { return Err("No Riseup gateways advertise this protocol in the selected region.".into()); }
    Ok(out)
}
fn ping_ms(text: &str) -> Option<f64> {
    let line = text.lines().find(|s| s.starts_with("rtt ") || s.starts_with("round-trip "))?;
    let value: f64 = line.split('=').nth(1)?.trim().split('/').nth(1)?.parse().ok()?;
    if value.is_finite() && value >= 0.0 { Some(value) } else { None }
}
fn rank<R: Runner + Sync>(r: &R, list: Vec<Gateway>) -> Vec<(Gateway, Option<f64>)> {
    let mut results = std::thread::scope(|scope| {
        let jobs: Vec<_> = list.into_iter().map(|g| scope.spawn(move || {
            let measured = checked(r, "ping", &["-n", "-c", "2", "-i", "0.1", "-W", "1", &g.ip.to_string()], 4)
                .ok().and_then(|text| ping_ms(&text));
            (g, measured)
        })).collect();
        jobs.into_iter().filter_map(|job| job.join().ok()).collect::<Vec<_>>()
    });
    results.sort_by(|a, b| a.1.unwrap_or(f64::INFINITY).total_cmp(&b.1.unwrap_or(f64::INFINITY)));
    results
}
fn escape_data(value: &str) -> String { value.replace('\\', "\\\\").replace(',', "\\,") }
fn vpn_data(list: &[(Gateway, Option<f64>)], ca: &str, pem: &str, protocol: &str) -> String {
    let remotes = list.iter().flat_map(|(g,_)| g.ports.iter().map(move |p| format!("{}:{p}",g.ip)))
        .collect::<Vec<_>>().join(" ");
    let values = [("connection-type","tls"),("ca",ca),("cert",pem),("key",pem),
        ("dev",IFACE),("dev-type","tun"),("proto-tcp",if protocol=="tcp" {"yes"} else {"no"}),("allow-compression","no"),
        ("cipher","AES-256-GCM"),("data-ciphers","AES-256-GCM:AES-128-GCM:CHACHA20-POLY1305"),
        ("remote-cert-tls","server"),("tls-version-min","1.2"),
        ("remote-random","no"),("remote",remotes.as_str()),("connect-timeout","10"),
        ("ping","10"),("ping-restart","30")];
    values.iter().map(|(key,value)| format!("{key}={}",escape_data(value))).collect::<Vec<_>>().join(",")
}
fn download<R: Runner>(r: &R, url: &str) -> Result<String, String> {
    checked(r, "curl", &["--disable", "--ipv4", "--noproxy", "*", "--fail", "--silent", "--show-error",
        "--proto", "=https", "--tlsv1.2", "--connect-timeout", "5", "--max-time", "25",
        "--max-filesize", "65536", url], 28)
}
fn validate_client<R: Runner>(r: &R, pem: &str) -> Result<(), String> {
    // Riseup deliberately uses different CAs for client and server certificates.
    // The HTTPS-authenticated API supplies these client credentials. Check their
    // usability here; the VPN server validates their issuing CA during TLS.
    // CA remains the trust anchor for authenticating the remote VPN server.
    checked(r, "openssl", &["x509", "-in", pem, "-noout", "-checkend", "604800"], 5)?;
    checked(r, "openssl", &["pkey", "-in", pem, "-passin", "pass:", "-check", "-noout"], 5)?;
    let cert_pub = checked(r, "openssl", &["x509", "-in", pem, "-noout", "-pubkey"], 5)?;
    let key_pub = checked(r, "openssl", &["pkey", "-in", pem, "-passin", "pass:", "-pubout"], 5)?;
    if cert_pub != key_pub { return Err("Downloaded certificate/key mismatch".into()); }
    Ok(())
}
fn credentials<R: Runner>(r: &R, dir: &std::path::Path) -> Result<(), String> {
    let ca_path = dir.join("ca.pem"); let pem_path = dir.join("client.pem");
    let ca_file = user::text(&ca_path)?; let pem = user::text(&pem_path)?;
    static VERIFIED:OnceLock<Mutex<Option<Memo<()>>>>=OnceLock::new();
    let cache=VERIFIED.get_or_init(||Mutex::new(None));
    if credential_key(dir).and_then(|key|cached(cache,&key,300)).is_some() {return Ok(());}
    // The first-party HTTPS endpoint is verified against the OS Web PKI.
    // The provider CA is used for OpenVPN, not incorrectly substituted for the API's Web PKI.
    let fresh_ca=fs::metadata(&ca_path).ok().and_then(|m|m.modified().ok()).and_then(|t|t.elapsed().ok())
        .map(|age|age<Duration::from_secs(86400)).unwrap_or(false);
    if (!fresh_ca && !crate::kill_switch::armed()) || checked(r,"openssl", &["x509","-in",ca_file,"-noout","-checkend","604800"],5).is_err() {
        let ca=download(r,"https://black.riseup.net/ca.crt")?;
        let pending=dir.join("ca.pending"); let file=user::text(&pending)?;
        user::write_private(&pending,ca.as_bytes())?;
        checked(r,"openssl", &["x509","-in",file,"-noout","-checkend","604800"],5)?;
        fs::rename(&pending,&ca_path).map_err(|e|e.to_string())?;
    }
    if validate_client(r,pem).is_ok() {
        if let Some(key)=credential_key(dir) {remember(cache,key,());} return Ok(());
    }
    let combined = download(r, "https://api.black.riseup.net/3/cert")?;
    let pending_path = dir.join("client.pending"); let pending = user::text(&pending_path)?;
    user::write_private(&pending_path, combined.as_bytes())?;
    let validate = (|| {
        validate_client(r, pending)?;
        fs::rename(pending, pem).map_err(|e| e.to_string())
    })();
    let _ = fs::remove_file(&pending_path);
    validate?;
    if let Some(key)=credential_key(dir) {remember(cache,key,());}
    Ok(())
}

pub(crate) fn nm_permissions(username: &str) -> Result<String,String> {
    if username.is_empty() || username.chars().any(|c|c.is_control() || matches!(c, ':' | ',' | '\\')) {
        return Err("Unsupported account name".into());
    }
    // nmcli strips user: and validates the remaining username. Unlike the
    // D-Bus representation, its input must not include a trailing colon.
    Ok(format!("user:{username}"))
}

fn prepare_gateways<R:Runner+Sync>(r:&R,region:&str,protocol:&str)->Result<Vec<(Gateway,Option<f64>)>,String> {
    static METADATA:OnceLock<Mutex<Option<Memo<String>>>>=OnceLock::new();
    static ORDER:OnceLock<Mutex<Option<Memo<Vec<(Gateway,Option<f64>)>>>>>=OnceLock::new();
    let network=network_key();
    let meta=METADATA.get_or_init(||Mutex::new(None));
    let metadata=if let Some(text)=cached(meta,&network,300) {text} else {
        let file=user::data_dir()?.join("riseup").join("gateways.json");
        let text=if crate::kill_switch::armed() {
            fs::read_to_string(&file).map_err(|_|"Connect to Riseup once before enabling Block without VPN.")?
        } else {
            let text=download(r,"https://api.black.riseup.net/3/config/eip-service.json")?;
            json::parse(&text)?;
            user::write_private(&file,text.as_bytes())?;
            text
        };
        gateways(&text,region,protocol)?; // Cache only validated, HTTPS-authenticated provider data.
        remember(meta,network.clone(),text.clone()); text
    };
    let mut hash=std::collections::hash_map::DefaultHasher::new(); metadata.hash(&mut hash);
    let order_key=format!("{region}/{protocol}/{network}/{}",hash.finish());
    let order=ORDER.get_or_init(||Mutex::new(None));
    let ranked=if let Some(list)=cached(order,&order_key,120) {list} else {
        let list=rank(r,gateways(&metadata,region,protocol)?); remember(order,order_key,list.clone()); list
    };
    if ranked.is_empty() { return Err("No Riseup gateways available".into()); }
    Ok(ranked)
}

pub(crate) fn prime<R:Runner+Sync>(r:&R,region:&str,protocol:&str)->Result<(),String>{
    let dir=user::data_dir()?.join("riseup");
    user::private_dir(&dir)?;
    credentials(r,&dir)?;
    prepare_gateways(r,region,protocol).map(drop)
}
pub fn connect<R: Runner + Sync>(r: &R, region: &str, protocol: &str, mode: Option<&str>, guard: bool) -> Result<(String, String), String> {
    if !valid_region(region) { return Err("Unknown Riseup region".into()); }
    if legacy_running(r) { return Err("Stop the previous tunnel-riseup service before connecting.".into()); }
    let _lock = user::lock()?;
    let dir = user::data_dir()?.join("riseup"); user::private_dir(&dir)?;
    let ranked=std::thread::scope(|scope| {
        let certificates=scope.spawn(||credentials(r,&dir));
        let list=prepare_gateways(r,region,protocol);
        certificates.join().map_err(|_|"Credential preparation failed".to_string())??;
        list
    })?;
    let ca = dir.join("ca.pem"); let pem = dir.join("client.pem");
    struct BridgeLease(bool);
    impl Drop for BridgeLease {fn drop(&mut self){if self.0 {let _=crate::kill_switch::request("bridge-stop");}}}
    let mut lease=BridgeLease(false);
    let data=if protocol=="obfs4" {
        let mut selected=None;
        let mut last_error=String::from("No usable bridge advertised");
        for (gateway,port) in ranked.iter().flat_map(|(g,_)|g.ports.iter().map(move |p|(g,*p))).take(6) {
            let (cert,iat)=gateway.bridge.as_ref().ok_or("Missing bridge credentials")?;
            let remote=std::net::SocketAddr::from((gateway.ip,port));
            crate::kill_switch::prepare(IFACE,"tcp",&[remote],guard)?;
            match crate::kill_switch::request(&format!("bridge {remote} {cert} {iat}")) {
                Ok(())=>{selected=Some(gateway);break;}
                Err(error)=>{crate::diagnostic("WARN",&format!("Bridge {remote}: {error}"));last_error=error;}
            }
        }
        let gateway=selected.ok_or(last_error)?;
        lease.0=true;
        let port=fs::read_to_string("/run/rustvpn-bridge").map_err(|e|e.to_string())?.parse::<u16>().map_err(|_|"Invalid bridge port")?;
        let mut local=gateway.clone();local.ip=Ipv4Addr::LOCALHOST;local.ports=vec![port];
        vpn_data(&[(local,None)],user::text(&ca)?,user::text(&pem)?,"tcp")
    } else {vpn_data(&ranked,user::text(&ca)?,user::text(&pem)?,protocol)};
    let existing = own_uuid().filter(|id| matches_identity(r, id));
    let uuid = if let Some(id) = existing.as_ref() { id.clone() }
        else { fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?.trim().to_string() };
    if !crate::valid_uuid(&uuid) { return Err("Could not obtain a valid connection UUID".into()); }
    let username = checked(r, "id", &["-un"], 5)?;
    let permissions = nm_permissions(&username)?;
    let name=crate::routing_service::profile_name(NAME,mode);
    let pending=crate::ipv6::pending_name(&name);
    let mut args = if existing.is_some() { vec!["connection","modify","--temporary","uuid",&uuid,"connection.id",&pending] }
        else { vec!["connection","add","save","no","type","vpn","vpn-type","openvpn",
            "connection.uuid",&uuid,"connection.id",&pending] };
    let ignore_dns=if mode.is_some() {"yes"} else {"no"};
    args.extend_from_slice(&["connection.permissions",&permissions,"connection.autoconnect","no",
        "vpn.data",&data,"ipv4.method","auto","ipv4.never-default","no",
        "ipv4.ignore-auto-dns",ignore_dns,"ipv4.dns-priority","-50","ipv6.method","disabled"]);
    let domain=if mode.is_some() {""} else {"~."};
    args.extend_from_slice(&["ipv4.dns-search",domain]);
    if existing.is_some() { args.extend_from_slice(&["ipv4.dns","","ipv6.dns","","ipv6.dns-search","","connection.dns-over-tls","default"]); }
    checked(r, "nmcli", &args, 30)?;
    let activation=(|| {
        user::write_private(&profile_file()?, uuid.as_bytes())?;
        crate::ensure_nm_clear(r, Some(&uuid))?;
        if protocol!="obfs4" {
            let endpoints: Vec<_> = ranked.iter().flat_map(|(gateway, _)| gateway.ports.iter().map(move |port|
                std::net::SocketAddr::from((gateway.ip, *port)))).collect();
            crate::kill_switch::prepare(IFACE, protocol, &endpoints, guard)?;
        }
        crate::ipv6::wait(&uuid)?;
        crate::activate_nm(r,&uuid)?;
        crate::ipv6::wait(&uuid)
    })();
    if activation.is_err() {
        if let Err(error)=checked(r,"nmcli",&["--wait","15","connection","down","uuid",&uuid],17) {
            crate::diagnostic("WARN",&format!("Riseup activation cleanup: {error}"));
        }
    }
    let clear_lease=checked(r,"nmcli",&["connection","modify","--temporary","uuid",&uuid,"connection.id",&name],15);
    activation?;
    if let Err(error)=clear_lease {
        crate::diagnostic("WARN",&format!("The Riseup IPv6 lease will expire automatically: {error}"));
    }
    if !crate::wait_for_ipv4_route(r, IFACE) {
        let _ = disconnect(r);
        return Err("The system IPv4 route did not switch to Riseup.".into());
    }
    lease.0=false;
    Ok((format!("VPN activated. First ranked gateway: {} ({}).",ranked[0].0.host,ranked[0].0.ip), uuid))
}
pub fn disconnect<R: Runner>(r: &R) -> Result<String, String> {
    let uuid = own_uuid().ok_or("No app-managed NetworkManager connection exists yet")?;
    if !matches_identity(r, &uuid) { return Err("The cached profile is missing or is not this app's VPN. No connection was changed.".into()); }
    checked(r, "nmcli", &["--wait","15","connection","down","uuid",&uuid],20)?;
    if std::path::Path::new("/run/rustvpn-bridge").exists(){crate::kill_switch::request("bridge-stop")?;}
    let deadline=Instant::now()+Duration::from_secs(6);
    while crate::ipv6::confirmed(&uuid) {
        if Instant::now()>=deadline{return Err("Riseup disconnected but the service has not released its IPv6 block.".into());}
        std::thread::sleep(Duration::from_millis(75));
    }
    Ok("App-managed VPN disconnected.".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn metadata(ip: &str, proto: &str) -> String {
        format!(r#"{{"gateways":[{{"host":"vpn10-mtl.riseup.net","ip_address":"{ip}","capabilities":{{"transport":[{{"type":"openvpn","protocols":["{proto}"],"ports":["53","1194","80"]}}]}}}}]}}"#)
    }
    #[test] fn udp_gateways_are_typed_and_port_ordered() {
        let list = gateways(&metadata("199.58.83.11", "udp"), "mtl", "udp").unwrap();
        assert_eq!(list[0].ports, vec![1194, 53, 80]);
        assert!(gateways(&metadata("199.58.83.11", "tcp"), "mtl", "udp").is_err());
        assert!(gateways(&metadata("199.58.83.11", "udp"), "par", "udp").is_err());
    }
    #[test] fn refuses_private_addresses_and_config_injection() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "100.100.100.100", "1.1.1.1\nup evil"] {
            assert!(gateways(&metadata(ip, "udp"), "mtl", "udp").is_err());
        }
        let bad = metadata("199.58.83.11", "udp").replace("vpn10-mtl.riseup.net", "vpn10-mtl.evil.example");
        assert!(gateways(&bad, "mtl", "udp").is_err());
        assert!(!valid_region("--config"));
    }
    #[test] fn nmcli_permissions_accept_usernames_without_dbus_reserved_suffix() {
        assert_eq!(nm_permissions("corelith").unwrap(), "user:corelith");
        assert_eq!(nm_permissions("another-user").unwrap(), "user:another-user");
        for invalid in ["", "someone:", "one,user:two", "one\ntwo", "one\\two"] {
            assert!(nm_permissions(invalid).is_err());
        }
    }
    #[test] fn nm_profile_keeps_udp_aead_and_owned_interface() {
        let g = gateways(&metadata("199.58.83.11", "udp"), "mtl", "udp").unwrap().remove(0);
        let data = vpn_data(&[(g, Some(20.0))], "/tmp/ca.pem", "/tmp/client.pem","udp");
        assert!(data.contains("proto-tcp=no"));
        assert!(data.contains("allow-compression=no"));
        assert!(data.contains("remote-cert-tls=server"));
        assert!(data.contains("dev=tunriseup"));
        assert!(data.contains("remote=199.58.83.11:1194 199.58.83.11:53 199.58.83.11:80"));
        assert_eq!(phase("activated"), State::Connected);
        assert_eq!(phase("--"), State::Disconnected);
    }
    #[test] fn pending_and_unknown_states_are_never_connected() {
        for raw in ["activating","deactivating","deactivated","--","unexpected"] {
            assert_ne!(phase(raw),State::Connected);
        }
        assert_eq!(phase("deactivating"),State::Disconnecting);
        assert_eq!(phase("activated"),State::Connected);
    }
    #[test] fn cached_preparation_expires_and_is_scoped_to_context() {
        let cache=Mutex::new(None);
        remember(&cache,"network-a/mtl".into(),123);
        assert_eq!(cached(&cache,"network-a/mtl",120),Some(123));
        assert_eq!(cached(&cache,"network-b/mtl",120),None);
        assert_eq!(cached(&cache,"network-a/par",120),None);
        cache.lock().unwrap().as_mut().unwrap().since=Instant::now()-Duration::from_secs(121);
        assert_eq!(cached(&cache,"network-a/mtl",120),None);
    }
    #[test] fn parses_ping_average_without_inventing_measurements() {
        assert_eq!(ping_ms("rtt min/avg/max/mdev = 21.1/23.4/25.7/2.3 ms"), Some(23.4));
        assert_eq!(ping_ms("100% packet loss"), None);
    }
    #[test] fn client_credentials_can_use_a_different_ca_than_the_server() {
        // Real OpenSSL regression: two distinct roots and a client-only leaf.
        // No root permissions, provider calls or real credentials are involved.
        use std::os::unix::fs::DirBuilderExt;
        use std::time::{SystemTime, UNIX_EPOCH};
        struct Temporary(std::path::PathBuf);
        impl Drop for Temporary {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = Temporary(std::env::temp_dir().join(format!("rustvpn-certificate-test-{}-{nonce}", std::process::id())));
        fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
        let path = |name: &str| dir.0.join(name).to_str().unwrap().to_string();
        let run = |args: &[&str]| checked(&System, "openssl", args, 5).unwrap();
        for (name, subject) in [("server", "/CN=Test VPN server CA"), ("client", "/CN=Test client-only CA")] {
            run(&["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
                "-noenc", "-days", "30", "-subj", subject,
                "-keyout", &path(&format!("{name}.key")), "-out", &path(&format!("{name}.pem")),
                "-addext", "basicConstraints=critical,CA:TRUE"]);
        }
        run(&["req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
            "-noenc", "-subj", "/CN=UNLIMITED", "-keyout", &path("leaf.key"), "-out", &path("leaf.csr")]);
        fs::write(path("leaf.ext"), "basicConstraints=critical,CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=clientAuth\n").unwrap();
        run(&["x509", "-req", "-in", &path("leaf.csr"), "-CA", &path("client.pem"),
            "-CAkey", &path("client.key"), "-set_serial", "1", "-days", "30",
            "-extfile", &path("leaf.ext"), "-out", &path("leaf.pem")]);
        let certificate = fs::read_to_string(path("leaf.pem")).unwrap();
        let private_key = fs::read_to_string(path("leaf.key")).unwrap();
        fs::write(path("combined.pem"), format!("{private_key}{certificate}")).unwrap();
        // Reproduce the old invalid cross-check.
        assert!(checked(&System, "openssl", &["verify", "-purpose", "sslclient", "-CAfile",
            &path("server.pem"), &path("combined.pem")], 5).is_err());
        // Demonstrate that this is a valid client certificate under its own CA.
        run(&["verify", "-purpose", "sslclient", "-CAfile", &path("client.pem"), &path("combined.pem")]);
        // Exercise the actual corrected validation function, not a copy of it.
        validate_client(&System, &path("combined.pem")).unwrap();
        // Warm reconnects skip subprocess validation only for unchanged files.
        let prepared=dir.0.join("prepared"); fs::create_dir(&prepared).unwrap();
        fs::copy(path("server.pem"),prepared.join("ca.pem")).unwrap();
        fs::copy(path("combined.pem"),prepared.join("client.pem")).unwrap();
        credentials(&System,&prepared).unwrap();
        struct NoCommands;
        impl Runner for NoCommands {
            fn run(&self,_:&str,_:&[&str],_:u64)->Result<crate::Reply,String> {Err("Unexpected subprocess".into())}
        }
        credentials(&NoCommands,&prepared).unwrap();
        fs::write(prepared.join("client.pem"),"changed").unwrap();
        assert!(credentials(&NoCommands,&prepared).is_err());
        let wrong_key = fs::read_to_string(path("server.key")).unwrap();
        fs::write(path("mismatch.pem"), format!("{wrong_key}{certificate}")).unwrap();
        assert!(validate_client(&System, &path("mismatch.pem")).is_err());
        run(&["x509", "-req", "-in", &path("leaf.csr"), "-CA", &path("client.pem"),
            "-CAkey", &path("client.key"), "-set_serial", "2", "-days", "1", "-out", &path("short.pem")]);
        fs::write(path("renew.pem"), format!("{private_key}{}", fs::read_to_string(path("short.pem")).unwrap())).unwrap();
        assert!(validate_client(&System, &path("renew.pem")).is_err());
    }
}
