//! Lo que viaja entre los dos PC.
//!
//! TCP va en un flujo por conexión. UDP va en datagramas sin garantía, que es
//! lo que los juegos esperan: reenviar un paquete viejo solo añade retraso.
//! Un datagrama tiene tamaño máximo, así que los paquetes grandes se trocean.

use anyhow::{Context, Result, bail};
use bytes::{BufMut, Bytes, BytesMut};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;
use std::time::{Duration, Instant};

pub(crate) const ALPN: &[u8] = b"tunel-juegos/1";

pub(crate) const CLOSE_REVOKED: u32 = 1;
pub(crate) const CLOSE_REPLACED: u32 = 2;
pub(crate) const CLOSE_HOST_OFF: u32 = 3;
/// El amigo vuelve a entrar y se entera de los puertos nuevos.
pub(crate) const CLOSE_NEW_PORTS: u32 = 4;

/// Número de puerto reservado: el flujo no va al juego, es un pedido al
/// anfitrión. Las versiones viejas lo rechazan como «no compartido».
pub(crate) const REQUEST_PORT: u16 = 0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Tcp,
    Udp,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Port {
    pub proto: Proto,
    pub number: u16,
}

impl fmt::Display for Port {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let proto = match self.proto {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        };
        write!(f, "{proto}:{}", self.number)
    }
}

impl FromStr for Port {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        let (proto, number) = s.split_once(':').context("Escribe el puerto como tcp:25565 o udp:8211")?;
        let proto = match proto {
            "tcp" => Proto::Tcp,
            "udp" => Proto::Udp,
            _ => bail!("«{proto}» no es tcp ni udp"),
        };
        match number.parse() {
            Ok(number) if number > 0 => Ok(Port { proto, number }),
            _ => bail!("«{number}» no es un puerto válido"),
        }
    }
}

#[derive(Serialize, Deserialize, Debug)]
pub(crate) enum Reply {
    Welcome { game: String, ports: Vec<Port> },
    Denied { reason: String },
}

pub(crate) async fn write_msg<T: Serialize>(send: &mut SendStream, msg: &T) -> Result<()> {
    let body = serde_json::to_vec(msg)?;
    let len = u16::try_from(body.len()).context("mensaje demasiado largo")?;
    send.write_all(&len.to_be_bytes()).await?;
    send.write_all(&body).await?;
    Ok(())
}

pub(crate) async fn read_token(recv: &mut RecvStream) -> Result<[u8; 16]> {
    let mut token = [0u8; 16];
    recv.read_exact(&mut token).await?;
    Ok(token)
}

pub(crate) async fn read_msg<T: DeserializeOwned>(recv: &mut RecvStream) -> Result<T> {
    let mut len = [0u8; 2];
    recv.read_exact(&mut len).await?;
    let mut body = vec![0u8; u16::from_be_bytes(len).into()];
    recv.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

// puerto(1) sesión(2) mensaje(2) trozo(1) total(1)
const HEADER: usize = 7;
const MAX_PENDING: usize = 256;
const MAX_PENDING_BYTES: usize = 2 * 1024 * 1024;
const PENDING_TTL: Duration = Duration::from_secs(2);

/// Trocea un paquete UDP. Vacío si no cabe ni con 255 trozos.
pub(crate) fn split(port: u8, session: u16, id: u16, payload: &[u8], max: usize) -> Vec<Bytes> {
    let room = max.saturating_sub(HEADER);
    if room == 0 {
        return vec![];
    }
    let count = payload.len().div_ceil(room).max(1);
    let Ok(count) = u8::try_from(count) else {
        return vec![];
    };
    (0..count)
        .map(|index| {
            let start = usize::from(index) * room;
            let chunk = &payload[start..payload.len().min(start + room)];
            let mut out = BytesMut::with_capacity(HEADER + chunk.len());
            out.put_u8(port);
            out.put_u16(session);
            out.put_u16(id);
            out.put_u8(index);
            out.put_u8(count);
            out.put_slice(chunk);
            out.freeze()
        })
        .collect()
}

pub(crate) fn send_packet(conn: &Connection, port: u8, session: u16, id: u16, payload: &[u8]) {
    let Some(max) = conn.max_datagram_size() else {
        return;
    };
    for chunk in split(port, session, id, payload, max) {
        // Si falla se pierde el paquete, igual que en cualquier red UDP.
        if conn.send_datagram(chunk).is_err() {
            return;
        }
    }
}

struct Partial {
    chunks: Vec<Option<Bytes>>,
    missing: usize,
    bytes: usize,
    since: Instant,
}

#[derive(Default)]
pub(crate) struct Reassembler {
    pending: HashMap<(u8, u16, u16), Partial>,
    /// Lo que ocupan entre todos los que están a medias.
    bytes: usize,
}

impl Reassembler {
    /// Devuelve (puerto, sesión, paquete) cuando ya están todos los trozos.
    pub(crate) fn push(&mut self, datagram: Bytes) -> Option<(u8, u16, Bytes)> {
        if datagram.len() < HEADER {
            return None;
        }
        let port = datagram[0];
        let session = u16::from_be_bytes([datagram[1], datagram[2]]);
        let id = u16::from_be_bytes([datagram[3], datagram[4]]);
        let (index, count) = (usize::from(datagram[5]), usize::from(datagram[6]));
        if index >= count {
            return None;
        }
        if count == 1 {
            return Some((port, session, datagram.slice(HEADER..)));
        }

        // Copiado, porque un trozo pequeño retiene entero el paquete en que vino.
        let chunk = Bytes::copy_from_slice(&datagram[HEADER..]);
        self.make_room(chunk.len());
        let key = (port, session, id);
        // El contador dio la vuelta y quedaba un resto de un paquete viejo.
        if self.pending.get(&key).is_some_and(|p| p.chunks.len() != count || p.chunks[index].is_some()) {
            self.forget(&key);
        }
        let fresh = || Partial { chunks: vec![None; count], missing: count, bytes: 0, since: Instant::now() };
        let partial = self.pending.entry(key).or_insert_with(fresh);
        partial.bytes += chunk.len();
        self.bytes += chunk.len();
        partial.chunks[index] = Some(chunk);
        partial.missing -= 1;
        if partial.missing > 0 {
            return None;
        }
        let done = self.forget(&key)?;
        let mut out = BytesMut::with_capacity(done.bytes);
        for chunk in done.chunks.into_iter().flatten() {
            out.extend_from_slice(&chunk);
        }
        Some((port, session, out.freeze()))
    }

    fn forget(&mut self, key: &(u8, u16, u16)) -> Option<Partial> {
        let gone = self.pending.remove(key)?;
        self.bytes -= gone.bytes;
        Some(gone)
    }

    /// Sitio para un trozo más. Cuando aprieta se van los más viejos: a esos ya se
    /// les perdió algún trozo.
    fn make_room(&mut self, bytes: usize) {
        let full = |r: &Self| r.pending.len() >= MAX_PENDING || r.bytes + bytes > MAX_PENDING_BYTES;
        if !full(self) {
            return;
        }
        self.pending.retain(|_, p| p.since.elapsed() < PENDING_TTL);
        self.bytes = self.pending.values().map(|p| p.bytes).sum();
        while full(self)
            && let Some(oldest) = self.pending.iter().min_by_key(|(_, p)| p.since).map(|(k, _)| *k)
        {
            self.forget(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trocea_y_recompone_en_cualquier_orden() {
        for size in [0, 1, 1193, 1194, 5000, 65_507] {
            let payload: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let mut chunks = split(3, 500, 9, &payload, 1200);
            assert!(chunks.iter().all(|c| c.len() <= 1200));
            chunks.reverse();
            let mut r = Reassembler::default();
            let last = chunks.len() - 1;
            for (i, chunk) in chunks.into_iter().enumerate() {
                match r.push(chunk) {
                    Some(got) => {
                        assert_eq!(i, last);
                        assert_eq!(got, (3, 500, Bytes::from(payload.clone())));
                    }
                    None => assert!(i < last),
                }
            }
            assert!(r.pending.is_empty());
        }
    }

    #[test]
    fn la_memoria_no_crece_si_se_pierden_trozos() {
        let mut r = Reassembler::default();
        for id in 0..5000u16 {
            let chunks = split(0, 0, id, &[0; 3000], 1200);
            assert_eq!(r.push(chunks[0].clone()), None);
        }
        assert!(r.pending.len() <= MAX_PENDING);

        // Paquetes enormes a los que siempre les falta el último trozo.
        let mut r = Reassembler::default();
        for id in 0..200u16 {
            let chunks = split(0, 0, id, &[0; 65_000], 1200);
            for chunk in &chunks[1..] {
                assert_eq!(r.push(chunk.clone()), None);
                assert!(r.bytes <= MAX_PENDING_BYTES);
            }
        }
        assert_eq!(r.bytes, r.pending.values().map(|p| p.bytes).sum::<usize>());
    }

    #[test]
    fn ignora_datagramas_corruptos() {
        let mut r = Reassembler::default();
        for bad in [&[][..], &[1, 2, 3], &[0, 0, 0, 0, 0, 5, 2, 9], &[0, 0, 0, 0, 0, 0, 0]] {
            assert_eq!(r.push(Bytes::copy_from_slice(bad)), None);
        }
    }

    #[test]
    fn puertos() {
        assert_eq!("udp:8211".parse::<Port>().unwrap().to_string(), "udp:8211");
        for bad in ["8211", "udp:0", "udp:99999", "icmp:1"] {
            assert!(bad.parse::<Port>().is_err(), "{bad}");
        }
    }
}
