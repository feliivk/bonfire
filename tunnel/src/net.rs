//! Common setup of the iroh endpoint and the connection status.

use crate::wire::ALPN;
use anyhow::{Result, anyhow};
use i18n::t;
use iroh::endpoint::{Connection, QuicTransportConfig, presets};
use iroh::{Endpoint, RelayMode, SecretKey};
use std::time::Duration;

/// Small datagram queue: on a bad network it is better to lose old packets than to pile up seconds
/// of lag.
const DATAGRAM_QUEUE: usize = 128 * 1024;
/// What is kept in memory from each PC while the game does not pick it up. With the default limit,
/// which is none, a single friend could fill it.
const UNREAD: u32 = 8 * 1024 * 1024;
/// Simultaneous connections per PC: the game, and whatever the browser opens on the map.
const STREAMS: u32 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Network {
    /// Direct connection if possible; otherwise, through a relay server.
    #[default]
    Internet,
    /// Forces going through the relay. Useful for testing the worst case.
    RelayOnly,
    /// Without external services: only addresses known in advance.
    Local,
}

pub(crate) async fn bind(secret: SecretKey, network: Network) -> Result<Endpoint> {
    let transport = QuicTransportConfig::builder()
        .datagram_send_buffer_size(DATAGRAM_QUEUE)
        .receive_window(UNREAD.into())
        .max_concurrent_bidi_streams(STREAMS.into())
        .max_concurrent_uni_streams(4u32.into())
        .build();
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
        .map_err(|e| anyhow!(t!("Couldn't get the network ready: {e}", e = format!("{e:#}"))))
}

/// How the connection with the other PC is going right now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Link {
    pub direct: bool,
    pub rtt: Duration,
}

pub(crate) fn link(conn: &Connection) -> Option<Link> {
    conn.paths().iter().find(|p| p.is_selected()).map(|p| Link { direct: p.is_ip(), rtt: p.rtt() })
}
