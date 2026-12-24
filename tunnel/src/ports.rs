//! Which ports are taken on this PC, without the firewall asking anything.
//!
//! Windows allows opening 127.0.0.1:P even if another program has 0.0.0.0:P. If that program were
//! the server itself (testing on a single PC), the tunnel would connect to itself endlessly. That
//! is why the general IP is checked too.

use crate::wire::{Port, Proto};
use std::io;
#[cfg(any(windows, target_os = "linux", test))]
use std::net::IpAddr;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use tokio::net::TcpSocket;

/// Whether a program could open that port on this PC.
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
        // Without `listen`, so the firewall asks nothing.
        matches!(socket.bind(addr), Err(e) if e.kind() == io::ErrorKind::AddrInUse)
    };
    probe(TcpSocket::new_v4(), (Ipv4Addr::UNSPECIFIED, port).into())
        || probe(TcpSocket::new_v6(), (Ipv6Addr::UNSPECIFIED, port).into())
}

/// With UDP, opening it for an instant on 0.0.0.0 is enough for Windows to ask whether the program
/// may receive visitors, so it is looked up in its list of ports.
#[cfg(windows)]
pub(crate) fn udp_taken(port: u16) -> bool {
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    // Each row is 32-bit numbers: the IP (1 or 4), in IPv6 the zone, the port and the program.
    let listed = |family: u16, ip: usize, port_at: usize| {
        let table = udp_table(family);
        let rows = table.get(1..).unwrap_or_default().chunks_exact(port_at + 2);
        rows.take(table.first().map_or(0, |n| *n as usize))
            .any(|row| row[..ip].iter().all(|part| *part == 0) && u16::from_be(row[port_at] as u16) == port)
    };
    listed(AF_INET, 1, 1) || listed(AF_INET6, 4, 5)
}

/// The list of open UDP ports: how many there are and, after that, their rows.
#[cfg(windows)]
fn udp_table(family: u16) -> Vec<u32> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedUdpTable, UDP_TABLE_OWNER_PID};
    // SAFETY: `bytes` is the size of what there is in `into`, and Windows writes no more.
    let ask = |into, bytes: &mut u32| unsafe { GetExtendedUdpTable(into, bytes, 0, family.into(), UDP_TABLE_OWNER_PID, 0) };
    table(ask).unwrap_or_default()
}

/// A Windows table, which it only gives whole if it fits. The first time it says how much it takes
/// up, and it can grow between one call and the next.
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

/// Whether someone is really connected to port `port` of this PC from that address. `None` if it
/// cannot be known.
#[cfg(windows)]
pub fn is_connected(port: u16, from: SocketAddr) -> Option<bool> {
    use windows_sys::Win32::NetworkManagement::IpHelper::TCP_TABLE_OWNER_PID_CONNECTIONS;
    let from = SocketAddr::new(from.ip().to_canonical(), from.port());
    Some(tcp_table(TCP_TABLE_OWNER_PID_CONNECTIONS)?.iter().any(|row| row.here.port() == port && row.there == from))
}

#[cfg(target_os = "linux")]
pub fn is_connected(port: u16, from: SocketAddr) -> Option<bool> {
    let from = SocketAddr::new(from.ip().to_canonical(), from.port());
    Some(tcp_lines()?.iter().filter_map(|line| ends(line)).any(|(here, there)| here.port() == port && there == from))
}

/// Whether what answers at 127.0.0.1 on that port is one of those programs, as far as the system
/// lets it be seen. `None` if it does not say who answers.
#[cfg(windows)]
pub fn is_answered_by(port: u16, programs: &[u32]) -> Option<bool> {
    use windows_sys::Win32::NetworkManagement::IpHelper::TCP_TABLE_OWNER_PID_LISTENER;
    let table = tcp_table(TCP_TABLE_OWNER_PID_LISTENER)?;
    let doors = table.iter().filter(|row| row.here.port() == port).map(|row| (row.here.ip(), row.program));
    let owners = reached(&doors.collect::<Vec<_>>());
    Some(!owners.is_empty() && owners.iter().all(|owner| programs.contains(owner)))
}

/// Linux gives each open door a number and does not say whose it is: each program has the ones it
/// opened among its files.
#[cfg(target_os = "linux")]
pub fn is_answered_by(port: u16, programs: &[u32]) -> Option<bool> {
    let lines = tcp_lines()?;
    let doors = lines.iter().filter_map(|line| door(line)).filter(|(here, _)| here.port() == port);
    let doors = reached(&doors.map(|(here, number)| (here.ip(), number)).collect::<Vec<_>>());
    let mut own = vec![];
    for program in programs {
        // One that has closed has none, and those of a program with more permissions are not shown.
        let Ok(files) = std::fs::read_dir(format!("/proc/{program}/fd")) else { continue };
        own.extend(files.flatten().filter_map(|file| std::fs::read_link(file.path()).ok()));
    }
    let is_own = |number: &u64| own.iter().any(|file| file.as_os_str() == format!("socket:[{number}]").as_str());
    Some(!doors.is_empty() && doors.iter().all(is_own))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn is_answered_by(_: u16, _: &[u32]) -> Option<bool> {
    None
}

/// Of all the doors open on one port, the ones someone calling at 127.0.0.1 reaches: whoever asked
/// for that address goes before whoever asked for all of them.
#[cfg(any(windows, target_os = "linux", test))]
fn reached<T: Copy>(doors: &[(IpAddr, T)]) -> Vec<T> {
    let turn = |ip: IpAddr| match ip {
        IpAddr::V4(Ipv4Addr::LOCALHOST) => Some(0),
        IpAddr::V4(Ipv4Addr::UNSPECIFIED) => Some(1),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED) => Some(2),
        _ => None,
    };
    let first = doors.iter().filter_map(|(ip, _)| turn(*ip)).min();
    doors.iter().filter(|(ip, _)| first.is_some() && turn(*ip) == first).map(|(_, whose)| *whose).collect()
}

/// A row of the Windows list of connections.
#[cfg(windows)]
struct Row {
    here: SocketAddr,
    there: SocketAddr,
    program: u32,
}

#[cfg(windows)]
fn tcp_table(class: i32) -> Option<Vec<Row>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::GetExtendedTcpTable;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let rows = |family: u16, wide: usize| {
        // SAFETY: `bytes` is the size of what there is in `into`, and Windows writes no more.
        let ask = |into, bytes: &mut u32| unsafe { GetExtendedTcpTable(into, bytes, 0, family.into(), class, 0) };
        let table = table(ask)?;
        let many = table.first().map_or(0, |n| *n as usize);
        Some(table.get(1..)?.chunks_exact(wide).take(many).map(<[u32]>::to_vec).collect::<Vec<_>>())
    };
    let number = |cell: u32| u16::from_be(cell as u16);
    let narrow = |ip: u32, port: u32| SocketAddr::new(IpAddr::from(ip.to_ne_bytes()), number(port));
    let wide = |ip: &[u32], port: u32| {
        let mut bytes = [0; 16];
        bytes.as_chunks_mut::<4>().0.iter_mut().zip(ip).for_each(|(into, part)| *into = part.to_ne_bytes());
        SocketAddr::new(IpAddr::from(bytes).to_canonical(), number(port))
    };
    // Each row is 32-bit numbers. In IPv4: state, IP and port here, IP and port there, and the
    // program. In IPv6: IP here (4), zone and port; IP there (4), zone and port; state and program.
    let mut all: Vec<Row> = rows(AF_INET, 6)?
        .iter()
        .map(|row| Row { here: narrow(row[1], row[2]), there: narrow(row[3], row[4]), program: row[5] })
        .collect();
    all.extend(rows(AF_INET6, 14)?.iter().map(|row| Row {
        here: wide(&row[..4], row[5]),
        there: wide(&row[6..10], row[11]),
        program: row[13],
    }));
    Some(all)
}

/// The list Linux makes of its connections.
#[cfg(target_os = "linux")]
fn tcp_lines() -> Option<Vec<String>> {
    let tables = ["/proc/net/tcp", "/proc/net/tcp6"].map(|table| std::fs::read_to_string(table).ok());
    // The first is always there. Without IPv6 the other is missing, and then nobody comes in that
    // way.
    tables[0].as_ref()?;
    Some(tables.iter().flatten().flat_map(|table| table.lines().map(String::from)).collect())
}

/// Where someone waits for others to call, and the number of that door.
#[cfg(any(target_os = "linux", test))]
fn door(line: &str) -> Option<(SocketAddr, u64)> {
    let mut cells = line.split_ascii_whitespace().skip(3);
    // State 0A is listening.
    let listens = cells.next()? == "0A";
    let number = cells.nth(5)?.parse().ok()?;
    listens.then_some((ends(line)?.0, number))
}

/// The two ends of a connection, in the list Linux makes: `0: 0100007F:63DD 0100007F:A1B2 01 …`.
/// Each piece of the IP is a 32-bit number written as this PC stores it.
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

    /// A real server opens its port on 0.0.0.0, and Windows would let it be opened again on
    /// 127.0.0.1. Here they are set aside without listening and without choosing a number, so the
    /// firewall asks nothing.
    #[test]
    fn a_port_open_on_the_network_is_taken() {
        let tcp = TcpSocket::new_v4().unwrap();
        tcp.bind((Ipv4Addr::UNSPECIFIED, 0).into()).unwrap();
        assert!(!free(Proto::Tcp, tcp.local_addr().unwrap().port()));

        for ip in [Ipv4Addr::UNSPECIFIED.into(), std::net::IpAddr::from(Ipv6Addr::UNSPECIFIED)] {
            let udp = UdpSocket::bind((ip, 0)).unwrap();
            let number = udp.local_addr().unwrap().port();
            assert!(udp_taken(number) && !free(Proto::Udp, number), "{ip}");
            drop(udp);
            assert!(!udp_taken(number) && free(Proto::Udp, number), "{ip}, already closed");
        }
    }

    /// What a server writes in its console can be faked; this cannot.
    #[tokio::test]
    async fn knows_who_is_connected() {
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
            assert_eq!(is_connected(port, other), Some(false), "that port is not its own");
            assert_eq!(is_connected(port, "127.77.0.9:4000".parse().unwrap()), Some(false));
            assert_eq!(is_connected(port ^ 1, from), Some(false), "nor is it in another server");
        }
    }

    #[test]
    fn understands_the_linux_connection_list() {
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

    #[tokio::test]
    async fn knows_which_program_answers() {
        let door = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = door.local_addr().unwrap().port();
        // One that is always there, and that does not let itself be looked at.
        let (me, other) = (std::process::id(), if cfg!(windows) { 4 } else { 1 });
        if !cfg!(any(windows, target_os = "linux")) {
            assert_eq!(is_answered_by(port, &[me]), None);
            return;
        }
        assert_eq!(is_answered_by(port, &[me]), Some(true));
        assert_eq!(is_answered_by(port, &[u32::MAX, other, me]), Some(true));
        assert_eq!(is_answered_by(port, &[]), Some(false));
        assert_eq!(is_answered_by(port, &[other]), Some(false), "it is somebody else's");
        // Being connected to it is not having it.
        let _visit = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.unwrap();
        drop(door);
        assert_eq!(is_answered_by(port, &[me]), Some(false), "nobody is there any more");
    }

    #[test]
    fn whoever_asked_for_the_address_answers_first() {
        let doors =
            |ips: &[&str]| ips.iter().enumerate().map(|(n, ip)| (ip.parse().unwrap(), n)).collect::<Vec<(IpAddr, usize)>>();
        assert_eq!(reached(&doors(&["0.0.0.0", "127.0.0.1", "::"])), [1]);
        assert_eq!(reached(&doors(&["::", "0.0.0.0", "::1"])), [1]);
        assert_eq!(reached(&doors(&["::", "192.168.1.2", "::1"])), [0]);
        assert_eq!(reached(&doors(&["0.0.0.0", "0.0.0.0"])), [0, 1], "one of the two, and there is no knowing which");
        assert_eq!(reached(&doors(&["192.168.1.2", "::1"])), [0; 0]);
    }

    #[test]
    fn understands_the_doors_of_linux() {
        let read = |line: &str| door(line).map(|(here, number)| format!("{here} {number}"));
        let line =
            "   0: 00000000:1FA4 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4711 1 0 100 0 0 10 0";
        assert_eq!(read(line).as_deref(), Some("0.0.0.0:8100 4711"));
        assert_eq!(read(&line.replace(" 0A ", " 01 ")), None, "that one is a visit");
        for odd in
            ["  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode", "", "0: 1 2 0A"]
        {
            assert_eq!(read(odd), None, "{odd}");
        }
    }

    #[test]
    fn a_port_of_this_pc_is_taken_too() {
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(!free(Proto::Udp, udp.local_addr().unwrap().port()));
    }
}
