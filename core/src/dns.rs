//! Loopback-only DNS forwarder. QUIC transports use libcurl and OpenSSL.
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::{atomic::{AtomicU64, AtomicUsize, Ordering}, mpsc, Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

pub const ADDRESS: &str = "127.0.0.2:5053";
#[derive(Clone, Copy)]
struct Transport { provider: i32, protocol: i32, fallback: bool }
fn transport(mode: &str) -> Option<Transport> {
    let (provider, protocol) = mode.split_once('-').unwrap_or(("quad9",mode));
    let provider = match provider {"quad9"=>0,"adguard"=>1,_=>return None};
    let (protocol, fallback) = match protocol {
        "h3"=>(0,false), "auto"|"h3-fallback"=>(0,true), "h2"=>(2,false),
        "doq"=>(3,false), "doq-fallback"=>(3,true), _=>return None,
    };
    Some(Transport {provider,protocol,fallback})
}
pub fn valid_mode(mode: &str) -> bool { transport(mode).is_some() }

#[cfg(not(test))]
extern "C" {
    fn rustvpn_doh_available() -> i32;
    fn rustvpn_doq_available() -> i32;
    fn rustvpn_doq_query(query: *const u8, length: usize, provider: i32,
        answer: *mut u8, capacity: *mut usize) -> i32;
    fn rustvpn_doh_query(query: *const u8, length: usize, transport: i32,
        answer: *mut u8, capacity: *mut usize, version: *mut i32,
        error: *mut std::ffi::c_char, error_capacity: usize) -> i32;
}
pub fn available() -> bool {
    #[cfg(not(test))] { unsafe { rustvpn_doh_available() == 1 } }
    #[cfg(test)] { false }
}
pub fn doq_available() -> bool {
    #[cfg(not(test))] { unsafe { rustvpn_doq_available() == 1 } }
    #[cfg(test)] { false }
}
fn upstream(query: &[u8], transport: Transport) -> Result<(Vec<u8>, i32), String> {
    #[cfg(test)] {
        let _ = (query, transport);
        Err("Native HTTP/3 transport is exercised by the CMake smoke test.".into())
    }
    #[cfg(not(test))] {
        let mut answer = vec![0u8; 65535];
        let mut capacity = answer.len();
        if transport.protocol == 3 {
            if unsafe { rustvpn_doq_query(query.as_ptr(), query.len(), transport.provider, answer.as_mut_ptr(), &mut capacity) } == 0 {
                answer.truncate(capacity);
                return Ok((answer, 4));
            }
            if !transport.fallback { return Err("DoQ query failed.".into()); }
        }
        let mut version = 0;
        let mut error = [0 as std::ffi::c_char; 512];
        let mut request_doh = |protocol| {
            capacity = answer.len();
            unsafe { rustvpn_doh_query(query.as_ptr(), query.len(), 4*transport.provider+protocol,
                answer.as_mut_ptr(), &mut capacity, &mut version, error.as_mut_ptr(), error.len()) }
        };
        let code = match transport.protocol {
            3 => request_doh(2), // DoQ failed above and HTTPS fallback was enabled.
            0 if transport.fallback => {
                if available() && request_doh(0) == 0 { 0 } else { request_doh(2) }
            }
            protocol => request_doh(protocol),
        };
        if code != 0 {
            return Err(unsafe { std::ffi::CStr::from_ptr(error.as_ptr()) }.to_string_lossy().into_owned());
        }
        if capacity > answer.len() { return Err("Invalid DNS transport response length".into()); }
        answer.truncate(capacity);
        Ok((answer, version))
    }
}
fn example_query() -> Vec<u8> {
    vec![0x54,0x51,1,0,0,1,0,0,0,0,0,0,7,b'e',b'x',b'a',b'm',b'p',b'l',b'e',
         3,b'c',b'o',b'm',0,0,1,0,1]
}
fn u16_at(data: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*data.get(p)?, *data.get(p+1)?]) as usize)
}
fn skip_name(data: &[u8], mut p: usize) -> Option<usize> {
    let start = p;
    loop {
        let n = *data.get(p)? as usize;
        p += 1;
        if n == 0 { return Some(p); }
        if n & 0xc0 == 0xc0 {
            data.get(p)?;
            return Some(p+1);
        }
        if n > 63 || p + n > data.len() || p + n - start > 255 { return None; }
        p += n;
    }
}
fn question_end(query: &[u8]) -> Option<usize> {
    if query.len() < 12 || query.len() > 4096 || query[2] & 0xf8 != 0 ||
        u16_at(query, 4)? != 1 || u16_at(query, 6)? != 0 || u16_at(query, 8)? != 0 ||
        u16_at(query, 10)? > 1 { return None; }
    let end = skip_name(query, 12)?.checked_add(4)?;
    if end > query.len() { None } else { Some(end) }
}
fn udp_limit(query: &[u8], end: usize) -> usize {
    if u16_at(query, 10) == Some(1) {
        if let Some(rr) = skip_name(query, end) {
            if u16_at(query, rr) == Some(41) {
                return u16_at(query, rr+2).unwrap_or(512).clamp(512, 4096);
            }
        }
    }
    512
}
fn error_reply(query: &[u8], truncated: bool) -> Vec<u8> {
    let Some(end) = question_end(query) else { return Vec::new(); };
    let mut reply = query[..end].to_vec();
    reply[2] = 0x80 | (query[2] & 1) | if truncated { 2 } else { 0 };
    reply[3] = 0x80 | (query[3] & 0x10) | if truncated { 0 } else { 2 };
    reply[6..12].fill(0);
    reply
}
enum Target { Udp(Arc<UdpSocket>, SocketAddr), Tcp(mpsc::SyncSender<Vec<u8>>) }
struct Job { query: Vec<u8>, target: Target, created: Instant }
impl Job {
    fn deliver(self, mut reply: Vec<u8>) {
        match self.target {
            Target::Udp(socket, address) => {
                if let Some(end) = question_end(&self.query) {
                    if reply.len() > udp_limit(&self.query, end) { reply = error_reply(&self.query, true); }
                }
                if !reply.is_empty() { let _ = socket.send_to(&reply, address); }
            }
            Target::Tcp(sender) => { let _ = sender.send(reply); }
        }
    }
    fn reject(self) { let reply = error_reply(&self.query, false); self.deliver(reply); }
}
#[derive(Default)]
struct Stats { queries: AtomicU64, h3: AtomicU64, doq: AtomicU64, h2: AtomicU64, errors: AtomicU64 }
fn handle_tcp(mut stream: TcpStream, sender: &mpsc::SyncSender<Job>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_nodelay(true);
    // A bounded number of queries per connection avoids monopolizing workers.
    for _ in 0..32 {
        let mut prefix = [0;2];
        if stream.read_exact(&mut prefix).is_err() { return; }
        let size = u16::from_be_bytes(prefix) as usize;
        if !(12..=4096).contains(&size) { return; }
        let mut query = vec![0; size];
        if stream.read_exact(&mut query).is_err() || question_end(&query).is_none() { return; }
        let (tx, rx) = mpsc::sync_channel(1);
        match sender.try_send(Job { query, target: Target::Tcp(tx), created: Instant::now() }) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(job)) => job.reject(),
            Err(_) => return,
        }
        let Ok(reply) = rx.recv_timeout(Duration::from_secs(6)) else { return; };
        if reply.len() < 12 || stream.write_all(&(reply.len() as u16).to_be_bytes()).is_err() ||
            stream.write_all(&reply).is_err() { return; }
    }
}
#[derive(Clone, Copy)]
struct Selection { transport: Transport, device: &'static str, generation: u64 }
pub struct Forwarder {
    selection: Arc<RwLock<Option<Selection>>>,
    generation: AtomicU64,
}
impl Forwarder {
    pub fn select(&self, device: &'static str, mode: &str) -> Result<(), String> {
        let transport=transport(mode).ok_or("Invalid DNS mode.")?;
        if !transport.fallback && transport.protocol==0 && !available() {return Err("HTTP/3 is unavailable.".into());}
        if !transport.fallback && transport.protocol==3 && !doq_available() {return Err("DoQ is unavailable.".into());}
        let generation=self.generation.fetch_add(1,Ordering::Relaxed)+1;
        *self.selection.write().unwrap()=Some(Selection {transport,device,generation});
        Ok(())
    }
    pub fn probe(&self) -> Result<(), String> {
        let chosen = (*self.selection.read().unwrap()).ok_or("No encrypted DNS upstream is configured.")?;
        let query = example_query();
        set_socket_scope(chosen.device, chosen.generation);
        let (reply, _) = upstream(&query, chosen.transport)
            .map_err(|error| format!("Encrypted upstream on {} failed: {error}", chosen.device))?;
        if reply.len() < 12 || reply[..2] != query[..2] || reply[2] & 0x80 == 0 || reply[3] & 15 != 0 {
            let rcode=reply.get(3).map(|byte| byte & 15);
            return Err(match rcode {
                Some(5) => format!("Encrypted upstream on {} refused the DNS probe (REFUSED, rcode 5).", chosen.device),
                Some(2) => format!("Encrypted upstream on {} failed to resolve the DNS probe (SERVFAIL, rcode 2).", chosen.device),
                Some(code) if code != 0 => format!("Encrypted upstream on {} returned DNS rcode {code}.", chosen.device),
                _ => format!("Encrypted upstream on {} returned an invalid DNS probe response.", chosen.device),
            });
        }
        Ok(())
    }
    pub fn clear(&self) { *self.selection.write().unwrap()=None; }
    pub fn start() -> Result<Self,String> {
        let selection=Arc::new(RwLock::new(None::<Selection>));
        let socket = Arc::new(UdpSocket::bind(ADDRESS).map_err(|e| format!("Could not bind DNS UDP: {e}"))?);
        let tcp = TcpListener::bind(ADDRESS).map_err(|e| format!("Could not bind DNS TCP: {e}"))?;
        let (sender, receiver) = mpsc::sync_channel::<Job>(32);
        let receiver = Arc::new(Mutex::new(receiver));
        let stats = Arc::new(Stats::default());
        let last_error=Arc::new(Mutex::new(None::<Instant>));
        for _ in 0..4 {
            let last_error=Arc::clone(&last_error);
            let receiver = Arc::clone(&receiver);
            let stats = Arc::clone(&stats);
            let selection=Arc::clone(&selection);
            std::thread::spawn(move || loop {
                let job = { receiver.lock().unwrap().recv() };
                let Ok(job) = job else { break; };
                stats.queries.fetch_add(1, Ordering::Relaxed);
                if job.created.elapsed() > Duration::from_secs(1) {
                    stats.errors.fetch_add(1, Ordering::Relaxed);
                    job.reject(); continue;
                }
                let Some(chosen)=*selection.read().unwrap() else {job.reject(); continue;};
                set_socket_scope(chosen.device,chosen.generation);
                let reply = match upstream(&job.query, chosen.transport) {
                    Ok((reply, version)) => {
                        if version == 4 { stats.doq.fetch_add(1, Ordering::Relaxed); }
                        else if version == 3 { stats.h3.fetch_add(1, Ordering::Relaxed); }
                        else { stats.h2.fetch_add(1, Ordering::Relaxed); }
                        reply
                    }
                    Err(error) => {
                        let mut last=last_error.lock().unwrap();
                        if last.map_or(true,|time|time.elapsed()>=Duration::from_secs(5)){
                            eprintln!("RustVPN upstream DNS on {}: {error}",chosen.device);
                            *last=Some(Instant::now());
                        }
                        stats.errors.fetch_add(1, Ordering::Relaxed);
                        error_reply(&job.query, false)
                    }
                };
                if selection.read().unwrap().is_some_and(|current|current.generation==chosen.generation) {
                    job.deliver(reply);
                } else {job.reject();}
            });
        }
        let telemetry = Arc::clone(&stats);
        std::thread::spawn(move || {
            let mut previous=0;
            loop {
                std::thread::sleep(Duration::from_secs(30));
                let current=telemetry.queries.load(Ordering::Relaxed);
                if current==previous {continue;}
                previous=current;
                eprintln!("RustVPN DNS: {current} queries, {} DoH3, {} HTTP/2, {} DoQ, {} errors",
                    telemetry.h3.load(Ordering::Relaxed),telemetry.h2.load(Ordering::Relaxed),
                    telemetry.doq.load(Ordering::Relaxed),telemetry.errors.load(Ordering::Relaxed));
            }
        });
        let tcp_sender = sender.clone();
        let connections = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for connection in tcp.incoming() {
                let Ok(stream) = connection else { continue; };
                if connections.fetch_add(1, Ordering::Relaxed) >= 16 {
                    connections.fetch_sub(1, Ordering::Relaxed); continue;
                }
                let sender = tcp_sender.clone();
                let count = Arc::clone(&connections);
                std::thread::spawn(move || {
                    handle_tcp(stream, &sender);
                    count.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        std::thread::spawn(move || loop {
            let mut buffer = [0;4097];
            let Ok((size,address))=socket.recv_from(&mut buffer) else { break; };
            if question_end(&buffer[..size]).is_none() { continue; }
            let job = Job { query: buffer[..size].to_vec(), target: Target::Udp(Arc::clone(&socket), address), created: Instant::now() };
            match sender.try_send(job) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(job)) => job.reject(),
                Err(_) => break,
            }
        });
        Ok(Self {selection,generation:AtomicU64::new(0)})
    }
}

fn set_socket_scope(device: &str, generation: u64) {
    #[cfg(not(test))]
    {
        extern "C" {fn rustvpn_dns_scope(device: *const std::ffi::c_char,generation:u64,ipv6:std::ffi::c_int);}
        debug_assert_eq!(device, crate::TUNNEL);
        let ipv6 = crate::openvpn::active().is_none() as std::ffi::c_int;
        unsafe { rustvpn_dns_scope(c"rustvpn0".as_ptr(), generation, ipv6); }
    }
    #[cfg(test)]
    let _=(device,generation);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn wire_header_and_servfail_are_validated() {
        let q = example_query();
        assert_eq!(question_end(&q), Some(q.len()));
        let r = error_reply(&q, false);
        assert_eq!(&r[..2], &q[..2]); assert_eq!(r[3] & 15, 2);
        assert_eq!(&r[6..12], &[0;6]);
        let t = error_reply(&q, true); assert_ne!(t[2] & 2, 0); assert_eq!(t[3] & 15, 0);
        let mut bad = q.clone(); bad[2] |= 0x80; assert!(question_end(&bad).is_none());
        assert!(question_end(&q[..15]).is_none());
        assert!(question_end(&vec![0;4097]).is_none());
    }
    #[test] fn fallback_is_explicit_and_provider_scoped() {
        let doq=transport("adguard-doq").unwrap();
        assert_eq!((doq.provider,doq.protocol,doq.fallback),(1,3,false));
        assert!(transport("adguard-doq-fallback").unwrap().fallback);
        assert!(transport("quad9-h3-fallback").unwrap().fallback);
        assert!(!valid_mode("quad9-udp"));
    }
    #[test] fn edns_udp_budget_is_bounded() {
        let mut q = example_query();
        assert_eq!(udp_limit(&q, q.len()), 512);
        let end = q.len(); q[11] = 1;
        q.extend_from_slice(&[0,0,41,4,208,0,0,0,0,0,0]);
        assert_eq!(udp_limit(&q, end), 1232);
        q[end+3] = 255; q[end+4] = 255;
        assert_eq!(udp_limit(&q, end), 4096);
    }
}
