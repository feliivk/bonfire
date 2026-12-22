//! Preparación común del extremo iroh y estado de la conexión.

use crate::wire::ALPN;
use anyhow::{Result, anyhow};
use iroh::endpoint::{Connection, QuicTransportConfig, presets};
use iroh::{Endpoint, RelayMode, SecretKey};
use std::time::Duration;

/// Cola de datagramas pequeña: con mala red es mejor perder paquetes viejos
/// que acumular segundos de retraso.
const DATAGRAM_QUEUE: usize = 128 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Network {
    /// Conexión directa si se puede; si no, por un servidor intermedio.
    #[default]
    Internet,
    /// Obliga a pasar por el intermedio. Sirve para probar el peor caso.
    RelayOnly,
    /// Sin servicios externos: solo direcciones conocidas de antemano.
    Local,
}

pub(crate) async fn bind(secret: SecretKey, network: Network) -> Result<Endpoint> {
    let transport = QuicTransportConfig::builder().datagram_send_buffer_size(DATAGRAM_QUEUE).build();
    let builder = match network {
        Network::Internet => Endpoint::builder(presets::N0),
        Network::RelayOnly => Endpoint::builder(presets::N0).clear_ip_transports(),
        Network::Local => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
    };
    builder
        .secret_key(secret)
        .alpns(vec![ALPN.to_vec()])
        .transport_config(transport)
        .bind()
        .await
        .map_err(|e| anyhow!("No se pudo preparar la red: {e:#}"))
}

/// Cómo va la conexión con el otro PC en este momento.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Link {
    pub direct: bool,
    pub rtt: Duration,
}

pub(crate) fn link(conn: &Connection) -> Option<Link> {
    conn.paths().iter().find(|p| p.is_selected()).map(|p| Link { direct: p.is_ip(), rtt: p.rtt() })
}
