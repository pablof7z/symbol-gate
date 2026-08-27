//! Symbol Gate core.
//!
//! Symbol Gate extracts a repository's declared vocabulary, presents every change
//! to it as explicit review work, and accepts a symbol surface only when an
//! authorized private key signs the exact canonical surface and extraction
//! policy.
//!
//! # Trust model
//!
//! Repository contents are untrusted: a coding agent may control commits, CI
//! credentials, and any file under `.symbol-gate/`. The only authority is an
//! externally supplied public key. A valid signature proves that the
//! corresponding private key signed one exact canonical surface — nothing about
//! who reviewed it or how carefully.
//!
//! # How approval works
//!
//! A symbol is approved when a trusted key has signed **exactly** its current
//! declaration. That is derived, never recorded: nothing stores "this was
//! approved". A symbol whose declaration is unchanged across any number of
//! rescans stays approved with no further action, and one whose declaration
//! changes loses its approval — and only its own.
//!
//! It follows that there is no session, no sequence number, no review state and
//! no server in the trust path. A clone of the repository plus a trusted key is
//! everything [`verify`] needs.
//!
//! # Layering
//!
//! [`policy`] and [`inventory`] define scope; [`extractor`] turns source into
//! candidates; [`scan`] canonicalizes them into a [`surface::Surface`];
//! [`declaration`] renders the text a reviewer reads and a key signs;
//! [`approval`] stores the signed events; [`signing`] decides which keys count;
//! and [`verify`] answers, for each symbol, whether one of them covers it.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

pub mod approval;
pub mod canonical;
pub mod declaration;
pub mod docparams;
pub mod error;
pub mod extractor;
pub mod inventory;
pub mod nostr;
pub mod onboarding;
pub mod policy;
pub mod process;
pub mod scan;
pub mod signing;
pub mod store;
pub mod surface;
pub mod symbol;
pub mod verify;
pub mod workspace;

pub use error::{Error, ErrorCode, ErrorDetail, Result};

/// The crate version, reported by `symbol-gate --version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
