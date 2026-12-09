//! Cancellation is scoped to a desktop operation or its service request.
use std::{cell::Cell, ffi::c_int, sync::atomic::{AtomicBool, Ordering}};

pub const CANCELLED: &str = "Connection cancelled.";
pub const DESKTOP: c_int = -2;
const NONE: c_int = -1;
static DESKTOP_CANCELLED: AtomicBool = AtomicBool::new(false);
thread_local! { static SOURCE: Cell<c_int> = const { Cell::new(NONE) }; }

pub fn reset() { DESKTOP_CANCELLED.store(false, Ordering::Release); }
pub fn cancel() { DESKTOP_CANCELLED.store(true, Ordering::Release); }
pub fn source() -> c_int { SOURCE.get() }

pub fn scoped<T>(source: c_int, f: impl FnOnce() -> T) -> T {
    struct Restore(c_int);
    impl Drop for Restore { fn drop(&mut self) { SOURCE.set(self.0); } }
    let _restore = Restore(SOURCE.replace(source));
    f()
}

#[no_mangle]
pub extern "C" fn rustvpn_stream_cancelled(fd: c_int) -> c_int {
    if fd < 0 { return 0; }
    #[repr(C)]
    struct PollFd { fd: c_int, events: i16, revents: i16 }
    extern "C" { fn poll(fds: *mut PollFd, count: usize, timeout: c_int) -> c_int; }
    // A request normally half-closes its write side. POLLHUP indicates
    // the desktop closed both sides and has abandoned the attempt.
    let mut poll_fd = PollFd { fd, events: 0, revents: 0 };
    (unsafe { poll(&mut poll_fd, 1, 0) } > 0 && poll_fd.revents & (8 | 16 | 32) != 0) as c_int
}

pub fn cancelled() -> bool {
    if source() == DESKTOP { DESKTOP_CANCELLED.load(Ordering::Acquire) }
    else { rustvpn_stream_cancelled(source()) != 0 }
}

pub fn check() -> Result<(), String> {
    if cancelled() { Err(CANCELLED.into()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{net::Shutdown, os::{fd::AsRawFd, unix::net::UnixStream}};

    #[test]
    fn a_completed_request_frame_is_distinct_from_cancellation() {
        let (desktop, service) = UnixStream::pair().unwrap();
        desktop.shutdown(Shutdown::Write).unwrap();
        assert_eq!(rustvpn_stream_cancelled(service.as_raw_fd()), 0);
        drop(desktop);
        assert_eq!(rustvpn_stream_cancelled(service.as_raw_fd()), 1);
    }
}
