//! Qué puertos están ocupados en este PC, sin que el cortafuegos pregunte nada.
//!
//! Windows deja abrir 127.0.0.1:P aunque otro programa tenga 0.0.0.0:P. Si ese
//! programa fuera el propio servidor (probando en un solo PC), el túnel se
//! conectaría consigo mismo sin fin. Por eso se mira también la IP general.

use crate::wire::{Port, Proto};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::TcpSocket;

/// Si un programa podría abrir ese puerto en este PC.
pub fn port_is_free(port: Port) -> bool {
    let local = (Ipv4Addr::LOCALHOST, port.number);
    match port.proto {
        Proto::Tcp => {
            let probe = TcpSocket::new_v4().and_then(|s| {
                #[cfg(unix)]
                s.set_reuseaddr(true)?;
                s.bind(local.into())
            });
            !tcp_taken(port.number) && probe.is_ok()
        }
        Proto::Udp => !udp_taken(port.number) && std::net::UdpSocket::bind(local).is_ok(),
    }
}

pub(crate) fn tcp_taken(port: u16) -> bool {
    let probe = |socket: io::Result<TcpSocket>, addr: SocketAddr| {
        let Ok(socket) = socket else { return false };
        #[cfg(unix)]
        let _ = socket.set_reuseaddr(true);
        // Sin `listen`, así el cortafuegos no pregunta nada.
        matches!(socket.bind(addr), Err(e) if e.kind() == io::ErrorKind::AddrInUse)
    };
    probe(TcpSocket::new_v4(), (Ipv4Addr::UNSPECIFIED, port).into())
        || probe(TcpSocket::new_v6(), (Ipv6Addr::UNSPECIFIED, port).into())
}

/// Con UDP basta abrirlo un instante en 0.0.0.0 para que Windows pregunte si el
/// programa puede recibir visitas, así que se busca en su lista de puertos.
#[cfg(windows)]
pub(crate) fn udp_taken(port: u16) -> bool {
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    // Cada fila son números de 32 bits: la IP (1 o 4), en IPv6 la zona, el
    // puerto y el programa.
    let listed = |family: u16, ip: usize, port_at: usize| {
        let table = udp_table(family);
        let rows = table.get(1..).unwrap_or_default().chunks_exact(port_at + 2);
        rows.take(table.first().map_or(0, |n| *n as usize))
            .any(|row| row[..ip].iter().all(|part| *part == 0) && u16::from_be(row[port_at] as u16) == port)
    };
    listed(AF_INET, 1, 1) || listed(AF_INET6, 4, 5)
}

/// La lista de puertos UDP abiertos: cuántos hay y, detrás, sus filas.
#[cfg(windows)]
fn udp_table(family: u16) -> Vec<u32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedUdpTable, UDP_TABLE_OWNER_PID};
    let mut bytes = 0;
    // La primera vez solo dice cuánto ocupa, y puede crecer entre una y otra.
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..5 {
        let into = if table.is_empty() { std::ptr::null_mut() } else { table.as_mut_ptr().cast() };
        // SAFETY: `bytes` es lo que mide `table`, y Windows no escribe más.
        if unsafe { GetExtendedUdpTable(into, &mut bytes, 0, family.into(), UDP_TABLE_OWNER_PID, 0) } == 0 {
            return table;
        }
        bytes += 1024;
        table = vec![0; bytes as usize / 4];
        bytes = table.len() as u32 * 4;
    }
    Vec::new()
}

#[cfg(not(windows))]
pub(crate) fn udp_taken(port: u16) -> bool {
    let in_use = |r: io::Result<std::net::UdpSocket>| matches!(r, Err(e) if e.kind() == io::ErrorKind::AddrInUse);
    in_use(std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)))
        || in_use(std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, port)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;

    fn free(proto: Proto, number: u16) -> bool {
        port_is_free(Port { proto, number })
    }

    /// Un servidor de verdad abre su puerto en 0.0.0.0, y Windows dejaría abrirlo
    /// otra vez en 127.0.0.1. Aquí se apartan sin escuchar y sin elegir número,
    /// para que el cortafuegos no pregunte nada.
    #[test]
    fn un_puerto_abierto_en_la_red_esta_ocupado() {
        let tcp = TcpSocket::new_v4().unwrap();
        tcp.bind((Ipv4Addr::UNSPECIFIED, 0).into()).unwrap();
        assert!(!free(Proto::Tcp, tcp.local_addr().unwrap().port()));

        for ip in [Ipv4Addr::UNSPECIFIED.into(), std::net::IpAddr::from(Ipv6Addr::UNSPECIFIED)] {
            let udp = UdpSocket::bind((ip, 0)).unwrap();
            let number = udp.local_addr().unwrap().port();
            assert!(udp_taken(number) && !free(Proto::Udp, number), "{ip}");
            drop(udp);
            assert!(!udp_taken(number) && free(Proto::Udp, number), "{ip}, ya cerrado");
        }
    }

    #[test]
    fn un_puerto_de_este_pc_tambien_esta_ocupado() {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(!free(Proto::Udp, udp.local_addr().unwrap().port()));
    }
}
