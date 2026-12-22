//! Comparte los puertos de un servidor de juegos con amigos, sin tocar el
//! router. El anfitrión usa [`Host`]; el amigo, [`join`].

mod code;
mod host;
mod join;
mod keep;
mod net;
mod ports;
mod wire;

pub use code::InviteCode;
pub use host::{Friend, Host, Request, Store};
pub use iroh::{EndpointAddr, SecretKey};
pub use join::{JoinError, Joined, LocalPort, Status, answered, join, load_or_create_key, tidy};
pub use net::{Link, Network};
pub use ports::{is_connected, port_is_free};
pub use wire::{Port, Proto};
