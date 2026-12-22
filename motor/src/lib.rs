//! El motor de Fogata: crea, arranca y cuida los servidores.

pub mod addons;
pub mod art;
pub mod backup;
mod care;
mod engine;
pub mod files;
mod guests;
pub mod http;
pub mod java;
pub mod log;
pub mod profile;
pub mod properties;
mod run;
pub mod schedule;
pub mod sources;
pub mod version;
pub mod worlds;

pub use care::interrupt_if_asked;
pub use engine::*;
pub use guests::{GuestPhase, GuestView, HostState, News};
pub use tunel::Link;
