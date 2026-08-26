//! Relay addressing and NIP-29 group vocabulary.
//!
//! This crate exists so that `nmp-query` can hold fields and parameters whose
//! declared types live in a different package, which is what proves
//! cross-package type navigation in the extracted surface.

pub mod group;
pub mod relay;

/// The wire protocol version this crate speaks.
pub const PROTOCOL_VERSION: u32 = 29;

/// The default relay used when a request names none.
pub static DEFAULT_RELAY_HOST: &str = "relay.example";
