//! The real engine: an adapter over `symbol_gate_core::workspace::Workspace`.
//!
//! Owned by worker W-ENGINE. The only module in this crate that may name
//! `Workspace`. Placeholder: W-ENGINE replaces this file wholesale.

use std::path::Path;

use symbol_gate_core::Result;

/// An [`Engine`](super::Engine) backed by a real repository.
pub struct WorkspaceEngine {
    _private: (),
}

impl WorkspaceEngine {
    /// Open the repository containing `start`.
    pub fn open(start: &Path) -> Result<WorkspaceEngine> {
        let _ = start;
        todo!("W-ENGINE: Workspace::open and cache the identity")
    }
}
