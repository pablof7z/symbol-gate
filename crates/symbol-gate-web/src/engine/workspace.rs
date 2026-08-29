//! The [`Engine`] backed by a real repository.
//!
//! Everything that leaves this module is redacted: an absolute filesystem path
//! is how a reader learns where the trust root lives, and the trust root is the
//! whole security model.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use symbol_gate_core::approval;
use symbol_gate_core::declaration::symbol_path;
use symbol_gate_core::surface::Surface;
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::workspace::Workspace;
use symbol_gate_core::{Error, ErrorCode, Result};

use super::{Engine, EngineSnapshot, EngineSymbol, RepositoryIdentity, SignedEvent};

/// Substituted for the repository root in any text that reaches the browser.
const REPO_PLACEHOLDER: &str = "<repo>";

/// Substituted for the user-local state root.
const USER_PLACEHOLDER: &str = "<user-data>";

/// Substituted for any other absolute path.
const PATH_PLACEHOLDER: &str = "<path>";

/// An [`Engine`] backed by a real repository.
pub struct WorkspaceEngine {
    /// The core façade, serialized against itself.
    ///
    /// The lock is not about `Sync` — `Workspace` is plain data. It exists
    /// because storing an approval is a read-modify-write of the index.
    workspace: Mutex<Workspace>,
    /// Cached identity, so [`Engine::identity`] never waits on a scan.
    identity: RepositoryIdentity,
    /// How to strip absolute paths out of anything leaving this module.
    redactor: Redactor,
}

impl WorkspaceEngine {
    /// Open the repository containing `start`.
    pub fn open(start: &Path) -> Result<WorkspaceEngine> {
        WorkspaceEngine::from_workspace(Workspace::open(start)?)
    }

    /// Open the repository rooted exactly at `root`.
    pub fn open_at(root: &Path) -> Result<WorkspaceEngine> {
        WorkspaceEngine::from_workspace(Workspace::open_at(root)?)
    }

    /// Adopt an already-opened workspace.
    pub fn new(workspace: Workspace) -> Result<WorkspaceEngine> {
        WorkspaceEngine::from_workspace(workspace)
    }

    fn from_workspace(workspace: Workspace) -> Result<WorkspaceEngine> {
        let id = workspace.policy().repository_id.clone();
        let root = workspace.root().to_path_buf();
        // A root with no final component — `/`, or a bare drive letter — has no
        // name to show. Falling back to the path would be exactly the leak this
        // field exists to prevent, so fall back to the identity instead.
        let display_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.clone());
        let redactor = Redactor {
            repo_root: root.display().to_string(),
            user_root: workspace.user().root.display().to_string(),
        };
        Ok(WorkspaceEngine {
            workspace: Mutex::new(workspace),
            identity: RepositoryIdentity { id, display_name },
            redactor,
        })
    }

    /// Take the workspace lock, recovering from a panicked holder.
    ///
    /// A previous caller's panic says nothing about the repository, which is
    /// re-read on every call. Refusing service forever afterwards would strand
    /// the reviewer for no protection.
    fn lock(&self) -> MutexGuard<'_, Workspace> {
        self.workspace.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn sanitize<T>(&self, result: Result<T>) -> Result<T> {
        result.map_err(|err| self.redactor.sanitize(err))
    }

    /// Build the snapshot the browser renders from, scanning the source first.
    fn capture(&self, workspace: &Workspace) -> Result<EngineSnapshot> {
        let scan = workspace.scan()?;
        self.overlay(workspace, &scan.surface)
    }

    /// Build the snapshot from an already-scanned `surface`.
    ///
    /// The whole cost of a capture that is not the scan: read the stored
    /// approvals, the questions, and the policy, then stamp each reviewable
    /// declaration `signed` or not. Signing calls this against the surface the
    /// last scan produced, because a new signature changes none of it.
    fn overlay(&self, workspace: &Workspace, surface: &Surface) -> Result<EngineSnapshot> {
        let store = workspace.approvals()?;
        let index = approval::Index::load(workspace.paths())?;
        let policy_document = workspace.policy_document()?;

        let mut symbols = std::collections::BTreeMap::new();
        for node in symbol_gate_core::verify::reviewable(surface, &workspace.policy().reviewable) {
            let symbol = symbol_path(&node.key);
            let declaration = symbol_gate_core::declaration::declaration_in(surface, node);
            let signed = store
                .for_symbol(&symbol)
                .iter()
                .any(|stored| stored.event.content == declaration);
            let note = approval::note(workspace.paths(), &symbol)?;
            symbols.insert(
                node.key.clone(),
                EngineSymbol {
                    question: index.questions.get(&symbol).map(|q| q.text.clone()),
                    symbol,
                    declaration,
                    signed,
                    note,
                },
            );
        }

        Ok(EngineSnapshot {
            policy_signed: store
                .policy()
                .iter()
                .any(|stored| stored.event.content == policy_document),
            policy_digest: workspace.policy().digest()?,
            reviewable: workspace.policy().reviewable.clone(),
            surface: surface.clone(),
            symbols,
        })
    }
}

impl Engine for WorkspaceEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        Ok(self.identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(self.capture(&workspace))
    }

    fn restamp(&self, surface: &Surface) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(self.overlay(&workspace, surface))
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        // Every capture scans, so there is nothing extra to force. The route
        // survives because the browser needs a way to say "look again".
        self.snapshot()
    }

    fn store_approvals(&self, events: &[SignedEvent]) -> Result<usize> {
        let workspace = self.lock();
        let mut stored = 0usize;
        for event in events {
            let event = symbol_gate_core::nostr::Event {
                id: event.id.clone(),
                pubkey: event.pubkey.clone(),
                created_at: event.created_at,
                kind: event.kind,
                tags: event.tags.clone(),
                content: event.content.clone(),
                sig: event.sig.clone(),
            };
            // Nothing is checked. See `Engine::store_approvals`.
            self.sanitize(workspace.store_approval(&event))?;
            stored += 1;
        }
        Ok(stored)
    }

    fn ask(&self, symbol: &str, question: &str) -> Result<()> {
        let workspace = self.lock();
        self.sanitize(approval::ask(workspace.paths(), symbol, question))?;
        Ok(())
    }
}

/// Replaces absolute paths in anything crossing this boundary.
///
/// The repository root and the user-local root get named placeholders because
/// which one a path was under is useful; anything else collapses to one.
#[derive(Debug, Clone)]
struct Redactor {
    repo_root: String,
    user_root: String,
}

impl Redactor {
    /// Strip every absolute path out of one message.
    pub(crate) fn redact(&self, message: &str) -> String {
        let mut out = message.to_string();
        // Longest first: the user root may sit under the repository root in a
        // test layout, and replacing the shorter one first would leave a tail.
        let mut roots = [
            (self.repo_root.as_str(), REPO_PLACEHOLDER),
            (self.user_root.as_str(), USER_PLACEHOLDER),
        ];
        roots.sort_by_key(|(root, _)| std::cmp::Reverse(root.len()));
        for (root, placeholder) in roots {
            if !root.is_empty() {
                out = out.replace(root, placeholder);
            }
        }
        crate::wire::sanitize_message(&out)
    }

    /// Strip every absolute path out of one error, details included.
    ///
    /// Every detail survives: a path is replaced, never dropped. Losing one
    /// would take a piece of the failure away from the reviewer.
    fn sanitize(&self, error: Error) -> Error {
        let message = self.redact(&error.message);
        Error::new(error.code, message).with_details(
            error
                .details
                .iter()
                .map(|detail| match detail {
                    // A repository-relative file path is safe and useful.
                    symbol_gate_core::ErrorDetail::File(path) if !path.starts_with('/') => {
                        symbol_gate_core::ErrorDetail::File(path.clone())
                    }
                    symbol_gate_core::ErrorDetail::File(_) => {
                        symbol_gate_core::ErrorDetail::File(PATH_PLACEHOLDER.to_string())
                    }
                    other => other.clone(),
                })
                .collect::<Vec<_>>(),
        )
    }
}

/// Open a repository, or an engine that reports why it could not be opened.
///
/// `symbol-gate serve` is launched by someone about to look at a browser. A
/// repository that will not open at all must produce a page that says so, not
/// an exit code in a terminal they have stopped watching.
pub fn open_or_blocked(root: &Path) -> Box<dyn Engine> {
    match WorkspaceEngine::open_at(root) {
        Ok(engine) => Box::new(engine),
        Err(err) => Box::new(super::blocked::BlockedEngine::new(root, err)),
    }
}

/// A symbol key the browser named, parsed.
pub fn parse_key(raw: &str) -> Result<SymbolKey> {
    if raw.is_empty() || !raw.contains("::") {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            "a canonical symbol key is `<language>::<path>`",
        ));
    }
    Ok(SymbolKey::new(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor() -> Redactor {
        Redactor {
            repo_root: "/Users/r/code/repo".into(),
            user_root: "/Users/r/.local/share/symbol-gate".into(),
        }
    }

    #[test]
    fn the_repository_root_becomes_a_named_placeholder() {
        let message = redactor().redact("cannot read /Users/r/code/repo/.symbol-gate/policy.toml");
        assert!(message.contains(REPO_PLACEHOLDER), "{message}");
        assert!(!message.contains("/Users"), "{message}");
    }

    #[test]
    fn the_user_root_becomes_its_own_placeholder() {
        let message = redactor().redact("cannot read /Users/r/.local/share/symbol-gate/trusted_keys");
        assert!(message.contains(USER_PLACEHOLDER), "{message}");
        assert!(!message.contains("/Users"), "{message}");
    }

    #[test]
    fn an_unrelated_absolute_path_is_replaced_wholesale() {
        let message = redactor().redact("cannot run /home/r/bin/sign: denied");
        assert!(!message.contains("/home/r"), "{message}");
        assert!(message.contains(PATH_PLACEHOLDER), "{message}");
    }

    #[test]
    fn a_core_error_carrying_an_absolute_path_never_escapes() {
        let err = Error::new(ErrorCode::Io, "cannot read /Users/r/code/repo/x")
            .with_detail(symbol_gate_core::ErrorDetail::File("/Users/r/code/repo/x".into()));
        let safe = redactor().sanitize(err);
        assert!(!safe.message.contains("/Users"), "{}", safe.message);
        for detail in &safe.details {
            assert!(!format!("{detail:?}").contains("/Users"), "{detail:?}");
        }
    }

    #[test]
    fn a_repository_relative_detail_survives_because_it_leaks_nothing() {
        let err = Error::new(ErrorCode::PolicyInvalid, "bad policy")
            .with_detail(symbol_gate_core::ErrorDetail::File(".symbol-gate/policy.toml".into()));
        let safe = redactor().sanitize(err);
        assert_eq!(safe.details.len(), 1);
        assert!(format!("{:?}", safe.details[0]).contains(".symbol-gate/policy.toml"));
    }

    #[test]
    fn a_key_the_browser_named_must_look_like_a_canonical_key() {
        assert!(parse_key("rust::pkg:a/struct:B").is_ok());
        assert_eq!(parse_key("").unwrap_err().code, ErrorCode::InvalidArgument);
        assert_eq!(parse_key("not-a-key").unwrap_err().code, ErrorCode::InvalidArgument);
    }
}
