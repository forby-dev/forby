use std::{
    io,
    net::{SocketAddr, TcpStream},
    num::NonZeroU32,
    time::Duration,
};

use socket2::{Domain, Protocol, SockAddr, Socket, Type};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct TcpRoute {
    ipv4: Option<NonZeroU32>,
    ipv6: Option<NonZeroU32>,
}

impl TcpRoute {
    pub(crate) fn before_tun() -> Self {
        // These destinations select the Internet routes without sending a probe.
        Self {
            ipv4: super::outbound_interface(SocketAddr::from(([1, 1, 1, 1], 443))),
            ipv6: super::outbound_interface(SocketAddr::from((
                [0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111],
                443,
            ))),
        }
    }

    pub(crate) fn connect(self, address: SocketAddr, timeout: Duration) -> io::Result<()> {
        let address = match address {
            SocketAddr::V6(v6) => v6
                .ip()
                .to_ipv4_mapped()
                .map_or(address, |ip| SocketAddr::from((ip, v6.port()))),
            SocketAddr::V4(_) => address,
        };
        if address.ip().is_loopback() {
            return TcpStream::connect_timeout(&address, timeout).map(drop);
        }
        let index = match address {
            SocketAddr::V4(_) => self.ipv4,
            SocketAddr::V6(_) => self.ipv6,
        }
        .ok_or(io::ErrorKind::NetworkUnreachable)?;
        let socket = Socket::new(
            Domain::for_address(address),
            Type::STREAM,
            Some(Protocol::TCP),
        )?;
        super::bind_outbound_interface(&socket, address.is_ipv4(), index)?;
        socket.connect_timeout(&SockAddr::from(address), timeout)
    }
}
