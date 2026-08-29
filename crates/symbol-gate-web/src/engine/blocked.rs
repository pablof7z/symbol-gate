//! An engine for a repository that could not be opened.
//!
//! `symbol-gate serve` is launched by someone who is about to look at a
//! browser. When the repository will not open at all — an unreadable or invalid
//! policy, a missing scaffold — exiting to a terminal they may have already
//! stopped watching tells them nothing. So the server starts anyway and every
//! operation reports the same concrete reason, which the frontend renders as
//! its one blocking screen with whatever recovery command applies.
//!
//! Nothing here is signable or writable. Every method fails with the original
//! error, so no route can mistake a blocked repository for an empty one — an
//! empty tree would read as "nothing to review", and a reviewer signing nothing
//! is exactly the outcome this screen exists to prevent.

use std::path::Path;

use symbol_gate_core::{Error, Result};

use super::{Engine, EngineSnapshot, RepositoryIdentity, SignedEvent};

/// An [`Engine`] that reports one opening failure and refuses everything else.
pub struct BlockedEngine {
    /// How the repository identifies itself, as far as is knowable.
    identity: RepositoryIdentity,
    /// Why the repository could not be opened.
    reason: Error,
}

impl BlockedEngine {
    /// Wrap the error that stopped a repository from opening.
    pub fn new(root: &Path, reason: Error) -> BlockedEngine {
        // Only the directory name: the repository identity lives in the policy,
        // and the policy is exactly what could not be read. A path would be the
        // one thing that must not reach the browser, so it falls back to a
        // placeholder rather than to the root.
        let display_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "this repository".to_string());
        BlockedEngine {
            identity: RepositoryIdentity { id: display_name.clone(), display_name },
            reason,
        }
    }

    /// The opening failure, cloned for one more caller.
    fn blocked<T>(&self) -> Result<T> {
        Err(Error::new(self.reason.code, self.reason.message.clone()))
    }
}

impl Engine for BlockedEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        // The one thing that still answers: the header needs a name to show
        // beside the blocking screen.
        Ok(self.identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn restamp(&self, _surface: &symbol_gate_core::surface::Surface) -> Result<EngineSnapshot> {
        self.blocked()
    }

    fn store_approvals(&self, _events: &[SignedEvent]) -> Result<usize> {
        self.blocked()
    }

    fn ask(&self, _symbol: &str, _question: &str) -> Result<()> {
        self.blocked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symbol_gate_core::ErrorCode;

    fn blocked() -> BlockedEngine {
        BlockedEngine::new(
            Path::new("/tmp/some/where/my-repo"),
            Error::new(ErrorCode::PolicyInvalid, "policy declares no extractors"),
        )
    }

    #[test]
    fn it_names_the_repository_without_naming_its_path() {
        let identity = blocked().identity().unwrap();
        assert_eq!(identity.display_name, "my-repo");
        assert!(!identity.display_name.contains('/'));
    }

    #[test]
    fn every_operation_reports_the_original_reason() {
        let engine = blocked();
        for err in [
            engine.snapshot().unwrap_err(),
            engine.rescan().unwrap_err(),
            engine.store_approvals(&[]).unwrap_err(),
            engine.ask("a::B", "what is this?").unwrap_err(),
        ] {
            assert_eq!(err.code, ErrorCode::PolicyInvalid);
            assert_eq!(err.message, "policy declares no extractors");
        }
    }
}
