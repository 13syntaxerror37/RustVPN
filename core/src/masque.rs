//! Cloudflare CONNECT-IP sessions run inside the existing routing service.
#[cfg(unix)]
use crate::checked;
use crate::{dns, kill_switch, System};
use std::{fs, net::SocketAddr};

pub const DEVICE: &str = crate::TUNNEL;
const STATUS: &str = "/run/mustela-masque";

#[cfg(all(unix, not(test)))]
mod native {
    use std::ffi::{c_char, c_void, CStr};
    extern "C" {
        fn mustela_masque_endpoint() -> *mut c_char;
        fn mustela_masque_start(fd: std::ffi::c_int) -> *mut c_char;
        fn mustela_masque_stop();
        fn mustela_bridge_open(endpoint:*const c_char,cert:*const c_char,iat:*const c_char) -> *mut c_char;
        fn mustela_bridge_stop();
        fn free(p: *mut c_void);
    }
    unsafe fn take(p: *mut c_char) -> Option<String> {
        if p.is_null() { return None; }
        let value = CStr::from_ptr(p).to_string_lossy().into_owned();
        free(p.cast());
        Some(value)
    }
    pub fn bridge(endpoint:&str,cert:&str,iat:&str)->Result<u16,String>{
        use std::ffi::CString;
        let arg=|s:&str|CString::new(s).map_err(|_|"Invalid bridge argument");
        let (ep,cert,iat)=(arg(endpoint)?,arg(cert)?,arg(iat)?);
        let out=unsafe{take(mustela_bridge_open(ep.as_ptr(),cert.as_ptr(),iat.as_ptr()))}.ok_or("Bridge failed")?;
        out.parse().map_err(|_|out)
    }
    pub fn close_bridge(){unsafe{mustela_bridge_stop()}}
    pub fn endpoint() -> Result<String,String> {
        unsafe { take(mustela_masque_endpoint()) }.ok_or_else(|| "Could not enroll WARP".to_owned())
    }
    pub fn start() -> Result<(),String> {
        unsafe { take(mustela_masque_start(crate::attempt::source())) }.map_or(Ok(()), Err)
    }
    pub fn stop() { unsafe { mustela_masque_stop() } }
}
/// Windows loads the same Go transport from mustela-transport.dll.
#[cfg(all(windows, not(test)))]
mod native {
    use crate::sys::transport;
    pub fn bridge(endpoint:&str,cert:&str,iat:&str)->Result<u16,String>{
        let out=transport::bridge_open(endpoint,cert,iat)?;
        out.parse().map_err(|_|out)
    }
    pub fn close_bridge(){transport::bridge_stop()}
    pub fn endpoint() -> Result<String,String> { transport::masque_endpoint() }
    pub fn start() -> Result<(),String> { transport::masque_start(crate::attempt::source()) }
    pub fn stop() { transport::masque_stop() }
}
#[cfg(test)]
mod native {
    const UNAVAILABLE: &str = "No live MASQUE transport in unit tests";
    pub fn endpoint() -> Result<String,String> { Err(UNAVAILABLE.into()) }
    pub fn start() -> Result<(),String> { Err(UNAVAILABLE.into()) }
    pub fn stop() {}
    pub fn bridge(_: &str,_: &str,_: &str)->Result<u16,String>{Err("Live bridge unavailable".into())}
    pub fn close_bridge(){}
}
pub fn active() -> Option<(String,String)> {
    if !crate::sys::interface_exists(DEVICE) { return None; }
    let data=fs::read_to_string(crate::sys::path(STATUS)).ok()?;
    let (uuid,mode)=data.trim().split_once(' ')?;
    (crate::valid_uuid(uuid) && (mode=="default" || dns::valid_mode(mode))).then(||(uuid.into(),mode.into()))
}

/// Routes added for the Windows tunnel; Linux routes belong to the device.
#[cfg(windows)]
static ROUTES: std::sync::Mutex<Option<crate::sys::net::Routes>> = std::sync::Mutex::new(None);

pub fn stop() -> Result<(),String> {
    #[cfg(windows)]
    {
        if let Err(error) = crate::sys::dns::clear() { eprintln!("Mustela VPN DNS cleanup: {error}"); }
        drop(ROUTES.lock().map_err(|_| "MASQUE route state unavailable")?.take());
    }
    native::stop();
    match fs::remove_file(crate::sys::path(STATUS)) {
        Err(e) if e.kind()!=std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(())
    }
}

pub fn endpoint()->Result<SocketAddr,String>{
    crate::warp::prepare_masque()?;
    let peer = native::endpoint()?;
    if let Some(error)=peer.strip_prefix("error: "){return Err(error.into());}
    peer.parse().map_err(|_|"Invalid endpoint returned by Cloudflare".into())
}

pub fn start(mode:&str,guard:bool) -> Result<(),String> {
    if mode!="default" && !dns::valid_mode(mode) {return Err("Invalid DNS mode.".into());}
    if !guard && kill_switch::armed() {return Err("Firewall protection is active.".into());}
    if crate::gota::active().is_some() || crate::openvpn::active().is_some() {
        return Err("Disconnect the existing tunnel first.".into());
    }
    crate::ensure_nm_clear(&System)?;
    if crate::sys::interface_exists(DEVICE){return Err("MASQUE interface already exists.".into());}
    let addr=endpoint()?;
    if guard { kill_switch::service_arm(DEVICE,addr)?; }
    crate::attempt::check()?;
    native::start()?;
    let result=(|| {
        crate::attempt::check()?;
        #[cfg(windows)]
        return windows::setup(mode,addr);
        #[cfg(unix)]
        {
        checked(&System, "ip", &["link", "set", "dev", DEVICE, "alias", "Mustela VPN MASQUE"], 4)?;
        if !crate::tunnel_has_ipv4_route(&System,DEVICE) {return Err("Missing MASQUE IPv4 route.".into());}
        let v6=checked(&System,"ip",&["-6","route","get","2620:fe::fe"],4)?;
        if !v6.split_whitespace().zip(v6.split_whitespace().skip(1)).any(|p|p==("dev",DEVICE)){
            return Err("Missing MASQUE IPv6 route.".into());
        }
        if mode=="default" {
            checked(&System,"resolvectl",&["dns",DEVICE,"1.1.1.1","2606:4700:4700::1111"],5)?;
            checked(&System,"resolvectl",&["domain",DEVICE,"~."],5)?;
        }
        let trace=checked(&System,"curl",&["--disable","--noproxy","*","--silent","--fail","--interface",&format!("if!{DEVICE}"),"--resolve","www.cloudflare.com:443:104.16.123.96","--max-time","6","https://www.cloudflare.com/cdn-cgi/trace"],8)?;
        if !trace.lines().any(|l|matches!(l,"warp=on"|"warp=plus")) { return Err("WARP egress verification failed.".into()); }
        write_status(mode)
        }
    })();
    if result.is_err(){stop()?;}
    result
}


fn write_status(mode:&str)->Result<(),String>{
    let uuid=crate::sys::random_uuid()?;
    fs::write(crate::sys::path(STATUS),format!("{} {mode}",uuid.trim())).map_err(|e|e.to_string())
}

/// The adapter exists once the transport has connected. The service then
/// gives it the WARP addresses, the full-tunnel routes and the resolvers,
/// as it does for WireGuard.
#[cfg(windows)]
mod windows {
    use super::{DEVICE, ROUTES};
    use std::net::{IpAddr, SocketAddr};

    pub(super) fn setup(mode:&str,endpoint:SocketAddr)->Result<(),String>{
        let (ipv4,ipv6)=crate::warp::masque_addresses()?;
        let addresses=[ipnetwork::IpNetwork::new(ipv4.into(),32).map_err(|e|e.to_string())?,
            ipnetwork::IpNetwork::new(ipv6.into(),128).map_err(|e|e.to_string())?];
        crate::sys::net::configure(DEVICE,1280,&addresses)?;
        // An armed kill switch can now admit the adapter.
        crate::kill_switch::refresh_tunnel()?;
        let mut routes=crate::sys::net::Routes::default();
        routes.tunnel_all(DEVICE,&[endpoint.ip()])?;
        *ROUTES.lock().map_err(|_|"MASQUE route state unavailable")?=Some(routes);
        if mode=="default" {
            let servers:[IpAddr;2]=["1.1.1.1".parse().unwrap(),"2606:4700:4700::1111".parse().unwrap()];
            crate::sys::dns::route_all(&servers)?;
        }
        crate::attempt::check()?;
        crate::wireguard::verify_on(&crate::System,crate::wireguard::Provider::Warp,DEVICE).inspect_err(|error|{
            eprintln!("Mustela VPN MASQUE: egress probe failed: {error}");
            eprintln!("Mustela VPN MASQUE {}",crate::sys::net::diagnose(DEVICE,"104.16.123.96".parse().unwrap()));
        }).map_err(|_|"WARP egress verification failed.".to_string())?;
        super::write_status(mode)
    }
}

pub fn open_bridge(endpoint:&str,cert:&str,iat:&str)->Result<(),String>{
    let addr=endpoint.parse::<std::net::SocketAddrV4>().map_err(|_|"Invalid bridge endpoint")?;
    if addr.port()==0 || !crate::riseup::public_ipv4(*addr.ip()) || !matches!(iat,"0"|"1"|"2") || cert.len()>128 {
        return Err("Invalid bridge parameters".into());
    }
    let port=native::bridge(endpoint,cert,iat)?;
    if let Err(e)=fs::write(crate::sys::path("/run/mustela-bridge"),port.to_string()){native::close_bridge();return Err(e.to_string());}
    Ok(())
}
pub fn close_bridge(){
    native::close_bridge();
    let _=fs::remove_file(crate::sys::path("/run/mustela-bridge"));
}
