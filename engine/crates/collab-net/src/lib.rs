//! Live sessions over the network for FigCraft (milestone M9, steps 2 and 4
//! of `docs/collab-protocol.md`): the WebSocket transport, the session host the desktop app embeds,
//! invite links, and presence relay. It carries the collaboration core's messages
//! ([`figcraft_collab::message`]) and runs its [`Server`](figcraft_collab::Server) as the host's
//! authority.
//!
//! The app installs a [`NetLink`] into the engine session (`session.live.install(…)`); the
//! engine's `collab.*` commands drive it and the UI reads the engine's live state. Network
//! threads wake the UI through a [`Waker`] only when something arrives; nothing polls.
//!
//! The browser build's [`NetLink`] joins sessions, publishes files to servers and asks them about
//! team libraries and plugin directories through the browser's WebSocket API (`web-sys`); hosting
//! a session needs the desktop app. Its connection
//! logic (`driver.rs`, `exchange.rs`) is target-independent and tested natively.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(test)]
mod driver;
#[cfg(test)]
mod exchange;
pub mod inbox;
pub mod invite;
mod join;
pub mod limits;
mod requests;
mod sessions;
pub mod throttle;

pub mod cert;
mod fetch;
pub mod guest;
pub mod host;
pub mod hub;
mod link;
pub mod links;
pub mod manage;
pub mod net;
pub mod tls;
pub mod token;

pub use inbox::{Inbox, Waker};
pub use invite::{Endpoint, Invite, Lookup};
pub use limits::{NetLimits, ProxyRange};
pub use link::{DEFAULT_PORT, NetLink, lan_ip};
#[cfg(test)]
mod client_cap_tests;
#[cfg(test)]
mod code_tests;
#[cfg(test)]
mod driver_tests;
#[cfg(test)]
mod exchange_tests;
#[cfg(test)]
mod image_cache_tests;
#[cfg(test)]
mod invite_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod loopback_tests;
#[cfg(test)]
mod rename_tests;
#[cfg(test)]
mod session_tests;
#[cfg(test)]
mod sessions_tests;
#[cfg(test)]
mod team_library_tests;
#[cfg(test)]
mod tls_tests;
#[cfg(test)]
mod upload_progress_tests;
