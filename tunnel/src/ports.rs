//! Qué puertos están ocupados en este PC, sin que el cortafuegos pregunte nada.
//!
//! Windows deja abrir 127.0.0.1:P aunque otro programa tenga 0.0.0.0:P. Si ese
//! programa fuera el propio servidor (probando en un solo PC), el túnel se
//! conectaría consigo mismo sin fin. Por eso se mira también la IP general.

use crate::wire::{Port, Proto};
use std::io;
#[cfg(any(windows, target_os = "linux", test))]
use std::net::IpAddr;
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
    // SAFETY: `bytes` es lo que mide lo que hay en `into`, y Windows no escribe más.
    let ask = |into, bytes: &mut u32| unsafe { GetExtendedUdpTable(into, bytes, 0, family.into(), UDP_TABLE_OWNER_PID, 0) };
    table(ask).unwrap_or_default()
}

/// Una tabla de Windows, que solo la da entera si cabe. La primera vez dice cuánto
/// ocupa, y puede crecer entre una y otra.
#[cfg(windows)]
fn table(ask: impl Fn(*mut std::ffi::c_void, &mut u32) -> u32) -> Option<Vec<u32>> {
    let mut bytes = 0;
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..5 {
        let into = if table.is_empty() { std::ptr::null_mut() } else { table.as_mut_ptr().cast() };
        if ask(into, &mut bytes) == 0 {
            return Some(table);
        }
        bytes += 1024;
        table = vec![0; bytes as usize / 4];
        bytes = table.len() as u32 * 4;
    }
    None
}

/// Si alguien está conectado de verdad al puerto `port` de este PC desde esa
/// dirección. `None` si no se puede saber.
#[cfg(windows)]
pub fn is_connected(port: u16, from: SocketAddr) -> Option<bool> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, TCP_TABLE_OWNER_PID_CONNECTIONS};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let rows = |family: u16, wide: usize| {
        // SAFETY: `bytes` es lo que mide lo que hay en `into`, y Windows no escribe más.
        let ask = |into, bytes: &mut u32| unsafe {
            GetExtendedTcpTable(into, bytes, 0, family.into(), TCP_TABLE_OWNER_PID_CONNECTIONS, 0)
        };
        let table = table(ask)?;
        let many = table.first().map_or(0, |n| *n as usize);
        Some(table.get(1..)?.chunks_exact(wide).take(many).map(<[u32]>::to_vec).collect::<Vec<_>>())
    };
    let number = |cell: u32| u16::from_be(cell as u16);
    let bytes = |cells: &[u32]| cells.iter().flat_map(|part| part.to_ne_bytes()).collect::<Vec<u8>>();
    let from = SocketAddr::new(from.ip().to_canonical(), from.port());
    // Cada fila son números de 32 bits. En IPv4: estado, IP y puerto de aquí, IP y
    // puerto de allí, y el programa. En IPv6: IP de aquí (4), zona y puerto; IP de
    // allí (4), zona y puerto; estado y programa.
    let narrow = rows(AF_INET, 6)?.into_iter().any(|row| {
        let there = <[u8; 4]>::try_from(bytes(&row[3..4])).map(IpAddr::from);
        number(row[2]) == port && number(row[4]) == from.port() && there == Ok(from.ip())
    });
    let wide = rows(AF_INET6, 14)?.into_iter().any(|row| {
        let there = <[u8; 16]>::try_from(bytes(&row[6..10])).map(|ip| IpAddr::from(ip).to_canonical());
        number(row[5]) == port && number(row[11]) == from.port() && there == Ok(from.ip())
    });
    Some(narrow || wide)
}

#[cfg(target_os = "linux")]
pub fn is_connected(port: u16, from: SocketAddr) -> Option<bool> {
    let from = SocketAddr::new(from.ip().to_canonical(), from.port());
    let tables = ["/proc/net/tcp", "/proc/net/tcp6"].map(|table| std::fs::read_to_string(table).ok());
    // El primero está siempre. Sin IPv6 falta el otro, y entonces nadie entra por ahí.
    tables[0].as_ref()?;
    let mut all = tables.iter().flatten().flat_map(|table| table.lines().filter_map(ends));
    Some(all.any(|(here, there)| here.port() == port && there == from))
}

/// Las dos puntas de una conexión, en la lista que hace Linux:
/// `0: 0100007F:63DD 0100007F:A1B2 01 …`. Cada trozo de la IP es un número de 32 bits
/// escrito como lo guarda este PC.
#[cfg(any(target_os = "linux", test))]
fn ends(line: &str) -> Option<(SocketAddr, SocketAddr)> {
    let read = |cell: &str| {
        let (ip, port) = cell.split_once(':')?;
        let part = |at: usize| Some(u32::from_str_radix(ip.get(8 * at..8 * at + 8)?, 16).ok()?.to_ne_bytes());
        let ip = match ip.len() {
            8 => IpAddr::from(part(0)?),
            32 => {
                let parts = [part(0)?, part(1)?, part(2)?, part(3)?];
                IpAddr::from(<[u8; 16]>::try_from(parts.concat()).ok()?).to_canonical()
            }
            _ => return None,
        };
        Some(SocketAddr::new(ip, u16::from_str_radix(port, 16).ok()?))
    };
    let mut cells = line.split_ascii_whitespace().skip(1);
    Some((read(cells.next()?)?, read(cells.next()?)?))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn is_connected(_: u16, _: SocketAddr) -> Option<bool> {
    None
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

    /// Lo que escribe un servidor en su consola se puede fingir; esto, no.
    #[tokio::test]
    async fn sabe_quien_esta_conectado() {
        for home in [std::net::IpAddr::from(Ipv4Addr::LOCALHOST), Ipv6Addr::LOCALHOST.into()] {
            let door = tokio::net::TcpListener::bind((home, 0)).await.unwrap();
            let port = door.local_addr().unwrap().port();
            let visit = tokio::net::TcpStream::connect((home, port)).await.unwrap();
            let (_inside, from) = door.accept().await.unwrap();
            assert_eq!(from, visit.local_addr().unwrap());
            if !cfg!(any(windows, target_os = "linux")) {
                assert_eq!(is_connected(port, from), None);
                continue;
            }
            assert_eq!(is_connected(port, from), Some(true), "{from}");
            let other = SocketAddr::new(from.ip(), from.port() ^ 1);
            assert_eq!(is_connected(port, other), Some(false), "ese puerto no es suyo");
            assert_eq!(is_connected(port, "127.77.0.9:4000".parse().unwrap()), Some(false));
            assert_eq!(is_connected(port ^ 1, from), Some(false), "ni está en otro servidor");
        }
    }

    #[test]
    fn entiende_la_lista_de_conexiones_de_linux() {
        let read = |line: &str| ends(line).map(|(here, there)| format!("{here} {there}"));
        let line = "   1: 0100007F:63DD 0200000A:A1B2 01 00000000:00000000 00:00000000 00000000  1000        0 4711 1";
        assert_eq!(read(line).as_deref(), Some("127.0.0.1:25565 10.0.0.2:41394"));
        let mapped = "0000000000000000FFFF00000100007F";
        let line = format!("   2: {mapped}:63DD 00000000000000000000000001000000:A1B2 06 00000000:00000000");
        assert_eq!(read(&line).as_deref(), Some("127.0.0.1:25565 [::1]:41394"));
        for odd in ["  sl  local_address rem_address   st tx_queue rx_queue", "", "1: 0100007F 0100007F:1", "1: ñ100007:63DD x:1"]
        {
            assert_eq!(read(odd), None, "{odd}");
        }
    }

    #[test]
    fn un_puerto_de_este_pc_tambien_esta_ocupado() {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(!free(Proto::Udp, udp.local_addr().unwrap().port()));
    }
}
