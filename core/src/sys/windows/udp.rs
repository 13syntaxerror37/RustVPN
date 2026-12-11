//! UDP sockets on Windows: WireGuard's transport and the DNS listener.
//!
//! Windows reports an ICMP port or network unreachable for an earlier
//! datagram as WSAECONNRESET or WSAENETRESET on the next receive. gotatun
//! treats that as fatal and stops receiving while it keeps sending, so the
//! tunnel goes deaf after one stray ICMP. Turning both reports off restores
//! the Linux behaviour, as other Windows WireGuard clients do.
use gotatun::udp::socket::{UdpSocket, UdpSocketFactory};
use gotatun::udp::{UdpTransportFactory, UdpTransportFactoryParams};
use std::io;
use std::os::windows::io::{AsRawSocket, AsSocket};
use windows_sys::Win32::Networking::WinSock::{WSAIoctl, SIO_UDP_CONNRESET, SIO_UDP_NETRESET, SOCKET};

#[derive(Default)]
pub(crate) struct Factory(UdpSocketFactory);

fn disable(socket: &impl AsSocket, option: u32) -> io::Result<()> {
    let off: u32 = 0;
    let mut returned = 0u32;
    let code = unsafe { WSAIoctl(socket.as_socket().as_raw_socket() as SOCKET, option, (&off as *const u32).cast(),
        std::mem::size_of::<u32>() as u32, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut(), None) };
    if code == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Keeps ICMP errors for earlier datagrams out of the receive path.
pub(crate) fn ignore_icmp_errors(socket: &impl AsSocket) -> io::Result<()> {
    disable(socket, SIO_UDP_CONNRESET)?;
    disable(socket, SIO_UDP_NETRESET)
}

impl UdpTransportFactory for Factory {
    type Send = UdpSocket;
    type Recv = UdpSocket;

    async fn bind(&mut self, params: &UdpTransportFactoryParams) -> io::Result<(UdpSocket, UdpSocket)> {
        let (send, receive) = self.0.bind(params).await?;
        ignore_icmp_errors(&send)?;
        ignore_icmp_errors(&receive)?;
        Ok((send, receive))
    }
}
