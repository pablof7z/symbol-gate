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
//! # Layering
//!
//! [`policy`] and [`inventory`] define scope; [`extractor`] turns source into
//! candidates; [`scan`] canonicalizes them into a [`surface::Surface`];
//! [`diff`] derives review work; [`review`], [`feedback`], and [`notes`] carry
//! the human loop; [`approval`] and [`signing`] produce portable evidence; and
//! [`verify`] checks fresh source against it.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

pub mod approval;
pub mod canonical;
pub mod diff;
pub mod docparams;
pub mod error;
pub mod extractor;
pub mod feedback;
pub mod inventory;
pub mod nostr;
pub mod notes;
pub mod onboarding;
pub mod policy;
pub mod process;
pub mod review;
pub mod scan;
pub mod signing;
pub mod store;
pub mod surface;
pub mod symbol;
pub mod verify;
pub mod workspace;

pub use error::{Error, ErrorCode, ErrorDetail, Result};

/// The crate version, reported by `symbol-gate --version` and `signer_hint`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
