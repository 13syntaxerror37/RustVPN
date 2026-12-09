//! WARP WireGuard enrollment. The API shape is documented by the wgcf project.
use crate::{checked, json::{self, Json}, quote, user, Runner};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use gotatun::x25519::{PublicKey, StaticSecret};
use std::io::Read;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;

const API: &str = "/v0a5641/reg";
const ERR: &str = "Cloudflare returned an invalid WARP registration or profile.";

fn key_pair() -> Result<(String,String),String> {
    let mut secret = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut rng| rng.read_exact(&mut secret))
        .map_err(|error| format!("Could not generate a WireGuard key: {error}"))?;
    // WireGuard uses the clamped representation of the X25519 private key.
    secret[0] &= 248;
    secret[31] = (secret[31] & 127) | 64;
    let public = PublicKey::from(&StaticSecret::from(secret));
    Ok((STANDARD.encode(secret), STANDARD.encode(public.as_bytes())))
}
fn text<'a>(json: &'a Json, key: &str) -> Result<&'a str,&'static str> {
    json.get(key).and_then(Json::text).filter(|s| !s.is_empty()).ok_or(ERR)
}
fn config_profile(response: &Json, secret: &str) -> Result<String,&'static str> {
    let config = response.get("config").ok_or(ERR)?;
    let addresses = config.get("interface").and_then(|v|v.get("addresses")).ok_or(ERR)?;
    let v4: Ipv4Addr = text(addresses,"v4")?.parse().map_err(|_|ERR)?;
    let v6: Ipv6Addr = text(addresses,"v6")?.parse().map_err(|_|ERR)?;
    let peer = config.get("peers").and_then(Json::array).and_then(|a|a.first()).ok_or(ERR)?;
    let key = text(peer,"public_key")?;
    if key.len()!=44 || !key.ends_with('=') ||
        !key.as_bytes()[..43].iter().copied().all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c)) { return Err(ERR); }
    let endpoint = peer.get("endpoint").ok_or(ERR)?;
    let port = endpoint.get("ports").and_then(Json::array).and_then(|p|p.first()).and_then(|p| {
        if let Json::Number(n)=p {
            if *n>=1.0 && *n<=65535.0 && n.fract()==0.0 { return Some(*n as u16); }
        }
        None
    }).unwrap_or(2408);
    // Prefer the authenticated numeric endpoint so first connect works with offline blocking.
    let remote = text(endpoint,"v4").ok().and_then(|value| {
        let host = value.parse::<Ipv4Addr>().ok()
            .or_else(|| value.parse::<std::net::SocketAddrV4>().ok().map(|addr| *addr.ip()))?;
        Some(SocketAddr::from((host, port)).to_string())
    }).or_else(|| text(endpoint,"host").ok().and_then(|host| {
        if let Ok(addr)=host.parse::<SocketAddr>() { return Some(addr.to_string()); }
        let (name,port)=host.rsplit_once(':')?;
        if port.parse::<u16>().ok()? == 0 || !name.ends_with(".cloudflareclient.com") ||
            !name.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)) { return None; }
        Some(host.to_owned())
    })).or_else(|| {
        let host=text(endpoint,"v6").ok()?.parse::<Ipv6Addr>().ok()
            .or_else(|| text(endpoint,"v6").ok()?.parse::<std::net::SocketAddrV6>().ok().map(|a|*a.ip()))?;
        Some(SocketAddr::from((host,port)).to_string())
    }).ok_or(ERR)?;
    Ok(format!("[Interface]\nPrivateKey = {secret}\nAddress = {v4}/32, {v6}/128\nDNS = 1.1.1.1, 1.0.0.1, 2606:4700:4700::1111, 2606:4700:4700::1001\nMTU = 1280\n[Peer]\nPublicKey = {key}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = {remote}\n"))
}
#[cfg(not(test))]
fn request(path: &str, token: &str, payload: &str) -> Result<Json,String> {
    use std::ffi::{c_char, c_void, CStr, CString};
    extern "C" {
        fn rustvpn_warp_http(path: *const c_char, token: *const c_char, payload: *const c_char) -> *mut c_char;
        fn free(pointer: *mut c_void);
    }
    let (path, token, payload) = (CString::new(path).map_err(|_| ERR)?,
        CString::new(token).map_err(|_| ERR)?, CString::new(payload).map_err(|_| ERR)?);
    crate::attempt::check()?;
    let response = unsafe {
        let ptr = rustvpn_warp_http(path.as_ptr(), token.as_ptr(), payload.as_ptr());
        if ptr.is_null() { return Err(ERR.into()); }
        let response = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        free(ptr.cast());
        response
    };
    crate::attempt::check()?;
    let body = response.strip_prefix("ok\n").ok_or_else(|| response.clone())?;
    json::parse(body).map_err(|_| ERR.into())
}
#[cfg(test)]
fn request(_: &str, _: &str, _: &str) -> Result<Json,String> {
    Err("Live WARP registration is unavailable in unit tests".into())
}
pub(crate) fn enroll<R:Runner>(r: &R, dir: &Path) -> Result<String,String> {
    enroll_once(r, dir, true)
}
fn enroll_once<R:Runner>(r: &R, dir: &Path, renew: bool) -> Result<String,String> {
    let pending=dir.join("wireguard-registration.json");
    let (secret,device)=match std::fs::read_to_string(&pending) {
        Ok(stored) => {
            let device=json::parse(&stored).map_err(|_|ERR)?;
            (text(&device,"private_key")?.to_owned(),device)
        }
        Err(e) if e.kind()==std::io::ErrorKind::NotFound => {
            let (secret,public)=key_pair()?;
            let timestamp=checked(r,"date",&["-u","+%Y-%m-%dT%H:%M:%S.000Z"],5)?;
            let payload=format!(r#"{{"key":{},"tos":{},"install_id":"","fcm_token":"","serial_number":"","locale":"en_US","model":"PC","os_version":"16.0.0","key_type":"curve25519","tunnel_type":"wireguard"}}"#,quote(&public),quote(&timestamp));
            let device=request(API,"",&payload)?;
            if let Ok(profile)=config_profile(&device,&secret) { return Ok(profile); }
            let stored=format!(r#"{{"private_key":{},"id":{},"token":{}}}"#,quote(&secret),quote(text(&device,"id")?),quote(text(&device,"token")?));
            user::write_private(&pending,stored.as_bytes())?;
            (secret,device)
        }
        Err(_) => return Err("Could not read the saved WARP registration.".into()),
    };
    let id=text(&device,"id")?;
    let token=text(&device,"token")?;
    if id.len()>128 || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)) ||
        token.len()>4096 || !token.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_./+=~".contains(&c)) { return Err(ERR.into()); }
    let result=request(&format!("{API}/{id}"),token,"");
    match result {
        Err(error) if renew && ["401", "404", "410"].iter().any(|status| {
            error.ends_with(&format!("returned HTTP {status}"))
        }) => {
            crate::diagnostic("INFO","Cloudflare invalidated the pending WARP registration. Registering a new identity.");
            std::fs::remove_file(&pending).map_err(|e| format!("Could not discard the stale registration: {e}"))?;
            enroll_once(r, dir, false)
        }
        result => Ok(config_profile(&result?,&secret)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn produces_a_dual_stack_profile_from_registration() {
        let (secret, public)=key_pair().unwrap();
        assert_eq!(secret.len(),44);
        assert_ne!(secret,public);
        let response=json::parse(&format!(r#"{{"config":{{"interface":{{"addresses":{{"v4":"172.16.0.2","v6":"2606:4700::2"}}}},"peers":[{{"public_key":"{public}","endpoint":{{"host":"engage.cloudflareclient.com:2408","v4":"162.159.192.1:0","ports":[2408]}}}}]}}}}"#)).unwrap();
        let profile=config_profile(&response,&secret).unwrap();
        assert!(profile.contains("Endpoint = 162.159.192.1:2408\n"));
        assert!(profile.contains("AllowedIPs = 0.0.0.0/0, ::/0\n"));
    }
}
