use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket as StdUdpSocket};
use tokio::net::UdpSocket;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adapter {
    pub name: String,
    pub address: Ipv4Addr,
    index: u32,
}

pub fn adapters() -> anyhow::Result<Vec<Adapter>> {
    let mut adapters = Vec::new();
    for interface in NetworkInterface::show()? {
        for address in interface.addr {
            if let Addr::V4(address) = address
                && !address.ip.is_unspecified()
                && !interface.internal
            {
                adapters.push(Adapter {
                    name: interface.name.clone(),
                    address: address.ip,
                    index: interface.index,
                });
            }
        }
    }
    Ok(adapters)
}

pub fn find_adapter(key: &str, address: Ipv4Addr) -> anyhow::Result<Option<Adapter>> {
    if address.is_unspecified() {
        return Ok(None);
    }
    Ok(adapters()?
        .into_iter()
        .find(|adapter| adapter.name == key && adapter.address == address))
}

pub fn bind(port: u16, adapter: Option<&Adapter>) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    configure(&socket, adapter)?;
    socket.set_broadcast(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())?;
    UdpSocket::from_std(StdUdpSocket::from(socket))
}

#[cfg(windows)]
fn configure(socket: &Socket, adapter: Option<&Adapter>) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{
        IP_ADD_IFLIST, IP_IFLIST, IP_UNICAST_IF, IPPROTO_IP, SO_EXCLUSIVEADDRUSE, SOCKET_ERROR,
        SOL_SOCKET, WSAGetLastError, setsockopt,
    };

    let set = |level, option, value: u32| {
        let bytes = value.to_ne_bytes();
        // Winsock copies the four-byte option synchronously; the socket and buffer are live.
        let result = unsafe {
            setsockopt(
                socket.as_raw_socket() as usize,
                level,
                option,
                bytes.as_ptr(),
                4,
            )
        };
        if result == SOCKET_ERROR {
            return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
        }
        Ok(())
    };
    set(SOL_SOCKET, SO_EXCLUSIVEADDRUSE, 1)?;
    if let Some(adapter) = adapter {
        set(IPPROTO_IP, IP_IFLIST, 1)?;
        set(IPPROTO_IP, IP_ADD_IFLIST, adapter.index)?;
        set(IPPROTO_IP, IP_UNICAST_IF, adapter.index.to_be())?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn configure(socket: &Socket, adapter: Option<&Adapter>) -> io::Result<()> {
    if let Some(adapter) = adapter {
        socket.bind_device(Some(adapter.name.as_bytes()))?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn configure(socket: &Socket, adapter: Option<&Adapter>) -> io::Result<()> {
    if let Some(adapter) = adapter {
        socket.bind_device_by_index_v4(std::num::NonZeroU32::new(adapter.index))?;
    }
    Ok(())
}
