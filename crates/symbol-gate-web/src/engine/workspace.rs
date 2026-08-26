//! The real engine: an adapter over `symbol_gate_core::workspace::Workspace`.
//!
//! The only module in this crate that may name `Workspace`. Two jobs beyond
//! forwarding calls:
//!
//! 1. **Consistency.** [`Engine::snapshot`] must hand back a session and the
//!    surfaces it was derived from as one unit. `Workspace` exposes the scan and
//!    the session through separate calls, so this module re-derives and retries
//!    until the pair provably describes one scan, rather than shipping a
//!    projection of review work that does not exist.
//! 2. **Redaction.** Core errors carry absolute paths in their messages and in
//!    [`ErrorDetail::File`], and a signer failure carries the signer's raw
//!    stderr. None of that may reach the browser, so every fallible core call
//!    goes through [`WorkspaceEngine::sanitize`] and nothing returns from this
//!    module by another route.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use symbol_gate_core::error::{Error, ErrorCode, ErrorDetail};
use symbol_gate_core::store::{self, UserPaths};
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::workspace::{SignOptions, Workspace};
use symbol_gate_core::{notes, signing, Result};

use super::{
    Engine, EngineNote, EngineSignOutcome, EngineSnapshot, FeedbackPreset, RepositoryIdentity,
};

/// Client name this application stores its user-local state under.
const CLIENT_NAME: &str = "web";

/// File name of the reviewer's saved feedback presets.
const PRESETS_FILE: &str = "feedback_presets.json";

/// How the presets file is named in an error the browser will show.
///
/// Not a path: the real one is user-local and absolute, and its client
/// directory is a hash of the client name, so neither half would help the
/// reviewer even if it were safe to send.
const PRESETS_DISPLAY: &str = "the web client's user-local feedback_presets.json";

/// Schema version of the persisted presets file.
const PRESETS_SCHEMA_VERSION: u32 = 1;

/// Most presets one reviewer may store.
pub(crate) const MAX_PRESETS: usize = 64;

/// Longest preset message, in characters.
pub(crate) const MAX_PRESET_TEXT_CHARS: usize = 1000;

/// Longest preset id, in characters.
pub(crate) const MAX_PRESET_ID_CHARS: usize = 64;

/// Longest error message this boundary will forward, in characters.
const MAX_MESSAGE_CHARS: usize = 512;

/// How many times [`capture`] will re-derive before giving up.
///
/// One attempt is the steady state. A second covers a session that predates the
/// current source. More than that means the source is being rewritten while it
/// is scanned, which no number of retries fixes.
const MAX_CAPTURE_ATTEMPTS: usize = 3;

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
    /// The lock is not about `Sync` — `Workspace` is plain data and is already
    /// `Send + Sync`. It exists because every mutator is a read-modify-write of
    /// one session file, and because [`Workspace::set_labels`] leaves the cached
    /// policy stale and must be followed by `reload_policy`, which needs `&mut`.
    workspace: Mutex<Workspace>,
    /// Cached identity, so [`Engine::identity`] never waits on a signing key.
    ///
    /// Safe to cache: `repository_id` is the repository's stable identity and
    /// the root cannot move under an open handle. `set_labels` rewrites the
    /// policy's labels, never its id.
    identity: RepositoryIdentity,
    /// User-local layout, used for presets and the signer config without the lock.
    user: UserPaths,
    /// How to strip absolute paths out of anything leaving this module.
    redactor: Redactor,
}

impl WorkspaceEngine {
    /// Open the repository containing `start`.
    pub fn open(start: &Path) -> Result<WorkspaceEngine> {
        // Not yet redactable: there is no repository root to redact against, and
        // the caller is the local process, not the browser.
        WorkspaceEngine::from_workspace(Workspace::open(start)?)
    }

    /// Open the repository rooted exactly at `root`.
    pub fn open_at(root: &Path) -> Result<WorkspaceEngine> {
        WorkspaceEngine::from_workspace(Workspace::open_at(root)?)
    }

    /// Adopt an already-opened workspace.
    ///
    /// Exists so a caller that had to configure the workspace — an explicit
    /// user-local root, for instance — does not have to reopen it.
    pub fn new(workspace: Workspace) -> Result<WorkspaceEngine> {
        WorkspaceEngine::from_workspace(workspace)
    }

    /// Cache the identity and redaction roots, then take ownership.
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
        let user = workspace.user().clone();
        Ok(WorkspaceEngine {
            workspace: Mutex::new(workspace),
            identity: RepositoryIdentity { id, display_name },
            user,
            redactor,
        })
    }

    /// Take the workspace lock, recovering from a panicked holder.
    ///
    /// A previous caller's panic says nothing about the session file, which is
    /// written atomically and re-read on every call. Refusing service forever
    /// afterwards would strand the reviewer for no protection.
    fn lock(&self) -> MutexGuard<'_, Workspace> {
        self.workspace.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Strip absolute paths and raw signer output out of a core error.
    ///
    /// Every fallible core call in this module is routed through here. The
    /// error's `source` chain is dropped, not rewritten: it is opaque, it can
    /// carry the same paths, and nothing above this boundary reads it.
    fn sanitize<T>(&self, result: Result<T>) -> Result<T> {
        result.map_err(|err| self.redactor.sanitize(err))
    }

    /// The path of the reviewer's presets file.
    fn presets_path(&self) -> std::path::PathBuf {
        self.user.client_dir(CLIENT_NAME).join(PRESETS_FILE)
    }
}

/// Load the session and the surfaces it was derived from as one consistent unit.
///
/// `Workspace` reports the scan, the approved evidence, and the persisted session
/// through three independent calls, and the session is a cache that may predate
/// any of them. A snapshot whose surface and session disagree would render review
/// items for symbols the surface does not contain, so this re-derives and looks
/// again rather than returning a pair it cannot vouch for.
///
/// `force` re-derives before the first look, which is what `rescan` means.
fn capture(workspace: &Workspace, force: bool) -> Result<EngineSnapshot> {
    let mut refresh = force;
    for _ in 0..MAX_CAPTURE_ATTEMPTS {
        if refresh {
            workspace.refresh_session()?;
        }
        let scan = workspace.scan()?;
        let approved = workspace.approved_surface()?;
        let session = workspace.session()?;

        let approved_digest = match &approved {
            Some(surface) => Some(surface.digest()?),
            None => None,
        };
        let agrees = session.as_ref().is_some_and(|session| {
            session.current_surface_digest == scan.surface_digest
                && session.previous_surface_digest == approved_digest
        });

        if agrees {
            // `agrees` is false for `None`, so the session is present here.
            let session = session.expect("agreeing session is present");
            return Ok(EngineSnapshot { session, current: scan.surface, approved });
        }
        refresh = true;
    }

    Err(Error::new(
        ErrorCode::ExtractionFailed,
        "the source changed on every attempt to scan it, so the review surface and the review \
         session could never be captured together; stop whatever is rewriting the working tree \
         and try again",
    ))
}

impl Engine for WorkspaceEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        Ok(self.identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(capture(&workspace, false))
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(capture(&workspace, true))
    }

    fn approve(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.approve(item_id, Some(expect_revision)))?;
        self.sanitize(capture(&workspace, false))
    }

    fn unapprove(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.unapprove(item_id, Some(expect_revision)))?;
        self.sanitize(capture(&workspace, false))
    }

    fn request_feedback(
        &self,
        item_id: &str,
        message: &str,
        expect_revision: u64,
    ) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.request_feedback(item_id, message, Some(expect_revision)))?;
        self.sanitize(capture(&workspace, false))
    }

    fn clear_feedback(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.clear_feedback(item_id, Some(expect_revision)))?;
        self.sanitize(capture(&workspace, false))
    }

    fn label_editing_supported(&self) -> bool {
        true
    }

    fn set_labels(&self, symbol_key: &SymbolKey, values: &[String]) -> Result<EngineSnapshot> {
        let mut workspace = self.lock();
        self.sanitize(workspace.set_labels(symbol_key, values))?;
        // `set_labels` rewrote `policy.toml`; the handle's cached copy is now the
        // old one, and scanning under it would produce a surface that disagrees
        // with the policy digest the next signature will cover.
        self.sanitize(workspace.reload_policy())?;
        self.sanitize(capture(&workspace, false))
    }

    fn note(&self, symbol_key: &SymbolKey) -> Result<EngineNote> {
        let workspace = self.lock();
        let location = self.sanitize(workspace.note(symbol_key))?;
        // A note that exists but is garbled is an error, never an empty note:
        // handing the editor a blank body would invite the reviewer to save over
        // prose the parser merely failed to read.
        let body = self
            .sanitize(notes::read(workspace.paths(), symbol_key))?
            .map(|note| note.body)
            .unwrap_or_default();
        Ok(EngineNote {
            symbol_key: location.symbol_key,
            path: location.path,
            exists: location.exists,
            content_digest: location.content_digest,
            body,
        })
    }

    fn write_note(
        &self,
        symbol_key: &SymbolKey,
        body: &str,
        expect_digest: Option<&str>,
    ) -> Result<EngineNote> {
        let workspace = self.lock();

        // `expect_digest: None` means the caller read the note and found none.
        // The core's own documentation calls a `None` against an existing note a
        // stale write, but its code only checks the `Some` half, so the check
        // lives here — without it a reviewer opening a symbol whose note an
        // agent created a second later would silently erase it.
        if expect_digest.is_none() {
            let current = self.sanitize(workspace.note(symbol_key))?;
            if current.exists {
                return Err(self.redactor.sanitize(
                    Error::new(
                        ErrorCode::NoteStale,
                        format!(
                            "a note for {symbol_key} already exists but the caller expected none; \
                             re-read it and retry"
                        ),
                    )
                    .with_detail(ErrorDetail::Symbol(symbol_key.to_string())),
                ));
            }
        }

        let location = self.sanitize(workspace.write_note(symbol_key, body, expect_digest))?;
        Ok(EngineNote {
            symbol_key: location.symbol_key,
            path: location.path,
            exists: location.exists,
            content_digest: location.content_digest,
            // The core writes the body verbatim, so echoing it back is exactly
            // what a re-read would return.
            body: body.to_string(),
        })
    }

    fn presets(&self) -> Result<Vec<FeedbackPreset>> {
        let path = self.presets_path();
        match std::fs::read(&path) {
            Ok(bytes) => decode_presets(&bytes),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(default_presets()),
            Err(err) => Err(self.redactor.sanitize(Error::io(&path, err))),
        }
    }

    fn save_presets(&self, presets: &[FeedbackPreset]) -> Result<Vec<FeedbackPreset>> {
        validate_presets(presets)?;
        let bytes = encode_presets(presets)?;
        let path = self.presets_path();
        self.sanitize(store::write_atomic(&path, &bytes))?;
        Ok(presets.to_vec())
    }

    fn sign(&self, allow_baseline: bool) -> Result<EngineSignOutcome> {
        // Loading and building the signer touches only user-local state, so it
        // happens before the lock: a missing configuration then fails instantly
        // instead of queueing behind whatever else is running.
        let config = self
            .sanitize(signing::load_signer_config(&self.user))?
            .ok_or_else(|| {
                Error::new(
                    ErrorCode::SignerFailed,
                    "no signer is configured for this user; run \
                     `symbol-gate signer set --key <PATH>` (or `--command <ARGV>`) and try again",
                )
            })?;
        let signer = self.sanitize(signing::signer_for(&config))?;
        // Every field of `SignOptions` other than the hint is a permission.
        // Starting from `Default` and turning on only what the reviewer
        // explicitly asked for means a permission the core adds later arrives
        // switched off here rather than silently granted. `allow_policy_change`
        // is exactly that case today: a policy edit that leaves the surface
        // alone produces zero review items, so consenting to it through a
        // browser that showed nothing would be consent to nothing. `Engine::sign`
        // carries only `allow_baseline`, so the core's refusal — which names the
        // approved and current policy digests — is the right answer until the
        // trait can carry the policy change alongside `Workspace::policy_change`.
        // The update base is the point, not an oversight: it is what makes a
        // field added to `SignOptions` tomorrow arrive off rather than absent.
        #[allow(clippy::needless_update)]
        let options = SignOptions {
            allow_baseline,
            signer_hint: Some(format!("symbol-gate {}", symbol_gate_core::VERSION)),
            ..SignOptions::default()
        };

        // The lock covers exactly `Workspace::sign` and nothing else. That call
        // rescans, re-derives, revalidates readiness, and then blocks on the
        // signer — possibly for minutes, waiting on a hardware key touch. An
        // approval landing inside that window would be a decision on an item set
        // the signature does not cover, so decisions wait. Nothing else does:
        // `identity`, the presets, and the event stream never take this lock.
        let workspace = self.lock();
        let outcome = self.sanitize(workspace.sign(signer.as_ref(), &options))?;
        drop(workspace);

        Ok(EngineSignOutcome {
            surface_digest: outcome.surface_digest,
            sequence: outcome.sequence,
            // A public key's SHA-256 fingerprint. Public by construction and not
            // a credential — it names which key signed, which is the one thing
            // the reviewer needs to recognize.
            signer_hint: outcome.signer_fingerprint,
        })
    }
}

/// The persisted shape of the reviewer's feedback presets.
///
/// A versioned envelope rather than a bare array so a future format is a stated
/// refusal instead of a silent misreading.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PresetFile {
    /// Schema version of this file.
    schema_version: u32,
    /// The reviewer's presets, in the order they chose.
    presets: Vec<FeedbackPreset>,
}

/// The presets a reviewer who has never saved any starts with.
///
/// Documented defaults, not a fallback for a damaged file: a file that exists
/// and cannot be read is an error, because a reviewer's saved text is theirs and
/// must not vanish quietly.
pub(crate) fn default_presets() -> Vec<FeedbackPreset> {
    [
        "Add examples to illustrate this further.",
        "Explain why this needs to exist instead of using an existing concept.",
        "This distinction looks unnecessary. Can these concepts be combined?",
        "Explain how this differs from the closest existing concept.",
        "Find a name that makes the role obvious without this extra terminology.",
    ]
    .iter()
    .enumerate()
    .map(|(index, text)| FeedbackPreset {
        id: format!("default-{}", index + 1),
        text: (*text).to_string(),
    })
    .collect()
}

/// Parse a stored presets file, refusing anything it cannot read exactly.
pub(crate) fn decode_presets(bytes: &[u8]) -> Result<Vec<FeedbackPreset>> {
    let file: PresetFile = serde_json::from_slice(bytes).map_err(|err| {
        Error::new(
            ErrorCode::Malformed,
            format!(
                "{PRESETS_DISPLAY} is not readable as saved feedback presets ({err}); fix or \
                 remove it rather than losing what it holds"
            ),
        )
    })?;
    if file.schema_version != PRESETS_SCHEMA_VERSION {
        return Err(Error::new(
            ErrorCode::Malformed,
            format!(
                "{PRESETS_DISPLAY} is schema version {} but this build understands {PRESETS_SCHEMA_VERSION}",
                file.schema_version
            ),
        ));
    }
    validate_presets(&file.presets)?;
    Ok(file.presets)
}

/// Render presets for storage, in the reviewer's own order.
pub(crate) fn encode_presets(presets: &[FeedbackPreset]) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(&PresetFile {
        schema_version: PRESETS_SCHEMA_VERSION,
        presets: presets.to_vec(),
    })?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// Enforce the preset limits, in both directions.
///
/// Applied to what is read as well as to what is written: a file edited by hand
/// past the cap would otherwise come back as a payload the writer would refuse.
pub(crate) fn validate_presets(presets: &[FeedbackPreset]) -> Result<()> {
    if presets.len() > MAX_PRESETS {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("{} feedback presets exceeds the limit of {MAX_PRESETS}", presets.len()),
        ));
    }
    let mut seen: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for preset in presets {
        if preset.id.trim().is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "a feedback preset has an empty id",
            ));
        }
        if preset.id.chars().count() > MAX_PRESET_ID_CHARS {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!(
                    "feedback preset id `{}` is longer than {MAX_PRESET_ID_CHARS} characters",
                    preset.id
                ),
            ));
        }
        if !seen.insert(preset.id.as_str()) {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!("feedback preset id `{}` appears twice", preset.id),
            ));
        }
        if preset.text.trim().is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!("feedback preset `{}` has no text", preset.id),
            ));
        }
        if preset.text.chars().count() > MAX_PRESET_TEXT_CHARS {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!(
                    "feedback preset `{}` is longer than {MAX_PRESET_TEXT_CHARS} characters",
                    preset.id
                ),
            ));
        }
    }
    Ok(())
}

/// Rewrites absolute paths and raw signer output out of anything leaving here.
///
/// Worker W-WIRE owns a `wire::sanitize_message` for the same class of problem
/// on the response side. This one is deliberately local and independent: an
/// error must be safe the moment it crosses out of this module, not only when it
/// happens to be serialized.
#[derive(Debug, Clone)]
struct Redactor {
    /// Displayed repository root, substituted with [`REPO_PLACEHOLDER`].
    repo_root: String,
    /// Displayed user-local state root, substituted with [`USER_PLACEHOLDER`].
    user_root: String,
}

impl Redactor {
    /// Replace known roots, then any remaining absolute path, then truncate.
    fn redact(&self, text: &str) -> String {
        let mut out = text.replace(['\n', '\r'], " ");
        // A root of `/` (or an empty one) would match every separator in the
        // message; the generic pass below covers that case correctly.
        if self.user_root.len() > 1 {
            out = out.replace(&self.user_root, USER_PLACEHOLDER);
        }
        if self.repo_root.len() > 1 {
            out = out.replace(&self.repo_root, REPO_PLACEHOLDER);
        }
        let mut scrubbed = String::with_capacity(out.len());
        for (index, token) in out.split(' ').enumerate() {
            if index > 0 {
                scrubbed.push(' ');
            }
            scrubbed.push_str(&scrub_token(token));
        }
        truncate_chars(&scrubbed, MAX_MESSAGE_CHARS)
    }

    /// Produce a browser-safe replacement for a core error.
    fn sanitize(&self, err: Error) -> Error {
        // A signer failure's message embeds the signer command's captured
        // stderr verbatim. There is no reliable way to keep the useful prefix
        // and drop the rest, and `docs/REVIEW-API.md` forbids the raw output
        // outright, so the whole message is replaced. Its details go with it:
        // they name key files.
        if err.code == ErrorCode::SignerFailed {
            return Error::new(
                ErrorCode::SignerFailed,
                "the external signer did not produce a signature: it failed, timed out, or was \
                 cancelled. Its output was not captured here; run `symbol-gate approve` in a \
                 terminal to see it.",
            );
        }

        let message = self.redact(&err.message);
        let details = err
            .details
            .iter()
            .filter_map(|detail| self.sanitize_detail(detail))
            .collect::<Vec<_>>();
        Error::new(err.code, message).with_details(details)
    }

    /// Make one structured detail safe, or drop it.
    fn sanitize_detail(&self, detail: &ErrorDetail) -> Option<ErrorDetail> {
        match detail {
            // Canonical keys and ids are identities, not paths.
            ErrorDetail::Symbol(_) | ErrorDetail::Item(_) | ErrorDetail::Extractor(_) => {
                Some(detail.clone())
            }
            ErrorDetail::File(path) => {
                let redacted = self.redact(path);
                // Repository-relative with `/` separators is the only shape a
                // path may take on the wire.
                if let Some(relative) = redacted.strip_prefix(REPO_PLACEHOLDER) {
                    let relative = relative.trim_start_matches(['/', '\\']);
                    return (!relative.is_empty())
                        .then(|| ErrorDetail::File(relative.replace('\\', "/")));
                }
                // Anything outside the repository — user-local state, a signing
                // key, a path this process cannot place — names nothing the
                // browser may act on.
                if redacted.contains(USER_PLACEHOLDER) || redacted.contains(PATH_PLACEHOLDER) {
                    return None;
                }
                Some(ErrorDetail::File(redacted.replace('\\', "/")))
            }
            ErrorDetail::Note(text) => Some(ErrorDetail::Note(self.redact(text))),
        }
    }
}

/// Replace one whitespace-delimited token if it names an absolute path.
///
/// Punctuation around the token is preserved so a sanitized sentence still reads
/// as a sentence.
fn scrub_token(token: &str) -> String {
    const OPENERS: [char; 5] = ['(', '[', '`', '"', '\''];
    const CLOSERS: [char; 10] = [')', ']', '`', '"', '\'', ',', '.', ';', ':', '?'];

    let head_len = token.len() - token.trim_start_matches(OPENERS).len();
    let (head, rest) = token.split_at(head_len);
    let core = rest.trim_end_matches(CLOSERS);
    let tail = &rest[core.len()..];

    if is_absolute(core) {
        format!("{head}{PATH_PLACEHOLDER}{tail}")
    } else {
        token.to_string()
    }
}

/// Whether this text names an absolute path on any platform Symbol Gate runs on.
fn is_absolute(text: &str) -> bool {
    if text.starts_with('/') || text.starts_with("\\\\") {
        return true;
    }
    // A Windows drive-qualified path: `C:\…` or `C:/…`.
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(drive), Some(':'), Some('\\' | '/')) if drive.is_ascii_alphabetic()
    )
}

/// Cut a string to a character budget, marking that it was cut.
fn truncate_chars(text: &str, budget: usize) -> String {
    if text.chars().count() <= budget {
        return text.to_string();
    }
    let mut out: String = text.chars().take(budget.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor() -> Redactor {
        Redactor {
            repo_root: "/Users/r/code/widgets".to_string(),
            user_root: "/Users/r/Library/Application Support/symbol-gate".to_string(),
        }
    }

    /// A `WorkspaceEngine` is not needed to exercise the preset store; it only
    /// needs the same paths the engine would compute.
    fn preset_paths() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().to_path_buf() };
        let path = user.client_dir(CLIENT_NAME).join(PRESETS_FILE);
        (dir, path)
    }

    /// The smallest policy `Workspace::open_at` will accept.
    ///
    /// Its extractor is never run: every test below stops short of a scan.
    const POLICY: &str = r#"
format_version = 1
repository_id = "sg-test-repository"
normalization_version = 1
roots = ["src"]

[[extractors]]
id = "rust"
language = "rust"
command = ["true"]
pinned_version = "test-0"
claims = ["**/*.rs"]
"#;

    /// A real initialized repository and a real, empty user-local state root.
    ///
    /// `with_user` rather than `SYMBOL_GATE_HOME`: the env var is process-wide,
    /// and these tests run in parallel with every other test in the crate.
    fn engine() -> (tempfile::TempDir, tempfile::TempDir, WorkspaceEngine) {
        let repo = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(repo.path().join(".symbol-gate")).unwrap();
        std::fs::write(repo.path().join(".symbol-gate/policy.toml"), POLICY).unwrap();
        let workspace = Workspace::open_at(repo.path())
            .unwrap()
            .with_user(UserPaths { root: home.path().to_path_buf() });
        let engine = WorkspaceEngine::new(workspace).unwrap();
        (repo, home, engine)
    }

    #[test]
    fn a_real_engine_reports_a_name_and_never_a_path() {
        let (repo, _home, engine) = engine();
        let identity = engine.identity().unwrap();
        assert_eq!(identity.id, "sg-test-repository");
        assert_eq!(
            identity.display_name,
            repo.path().file_name().unwrap().to_string_lossy()
        );
        // A name, not a path: no separators, and not the root itself.
        assert!(!identity.display_name.contains(std::path::MAIN_SEPARATOR));
        assert!(!identity.display_name.contains('/'));
        assert_ne!(identity.display_name, repo.path().display().to_string());
    }

    #[test]
    fn a_real_engine_reads_writes_and_refuses_presets() {
        let (_repo, home, engine) = engine();
        assert_eq!(engine.presets().unwrap(), default_presets());

        let mine = vec![FeedbackPreset { id: "mine".into(), text: "Rename this.".into() }];
        assert_eq!(engine.save_presets(&mine).unwrap(), mine);
        assert_eq!(engine.presets().unwrap(), mine);

        // On disk, user-local, and nowhere near the repository.
        let path = UserPaths { root: home.path().to_path_buf() }
            .client_dir(CLIENT_NAME)
            .join(PRESETS_FILE);
        assert!(path.is_file());

        // A hand-damaged file is an error, not a silent reset to the defaults.
        std::fs::write(&path, b"{ broken").unwrap();
        assert_eq!(engine.presets().unwrap_err().code, ErrorCode::Malformed);

        // And the cap is refused before anything is written.
        std::fs::remove_file(&path).unwrap();
        let too_many: Vec<FeedbackPreset> = (0..=MAX_PRESETS)
            .map(|i| FeedbackPreset { id: format!("p{i}"), text: "x".into() })
            .collect();
        assert_eq!(engine.save_presets(&too_many).unwrap_err().code, ErrorCode::InvalidArgument);
        assert!(!path.exists(), "a refused save still wrote the file");
    }

    #[test]
    fn signing_without_a_configured_signer_says_how_to_configure_one() {
        let (_repo, _home, engine) = engine();
        let err = engine.sign(true).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("symbol-gate signer set"), "{}", err.message);
    }

    #[test]
    fn a_core_error_carrying_an_absolute_path_never_escapes_the_engine() {
        let (_repo, home, engine) = engine();
        // A malformed signer configuration: the core reports it with the
        // absolute path of the file, which must not survive this boundary.
        let config = UserPaths { root: home.path().to_path_buf() }.signer_config();
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, b"{ not json").unwrap();

        let raw = signing::load_signer_config(&UserPaths { root: home.path().to_path_buf() })
            .unwrap_err();
        assert!(
            raw.message.contains(&home.path().display().to_string()),
            "the core error under test no longer carries an absolute path: {}",
            raw.message
        );

        let err = engine.sign(true).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(
            !err.message.contains(&home.path().display().to_string()),
            "an absolute path escaped: {}",
            err.message
        );
        assert!(err.message.contains(USER_PLACEHOLDER), "{}", err.message);
        assert!(
            !err.details.iter().any(|d| matches!(d, ErrorDetail::File(p) if p.contains("signer"))),
            "a user-local file detail escaped: {:?}",
            err.details
        );
    }

    #[test]
    fn a_note_for_a_symbol_with_none_reads_as_absent() {
        let (_repo, _home, engine) = engine();
        let key = SymbolKey::new("rust::pkg:a/struct:B");
        let note = engine.note(&key).unwrap();
        assert!(!note.exists);
        assert_eq!(note.content_digest, None);
        assert_eq!(note.body, "");
        assert_eq!(note.path, format!(".symbol-gate/notes/{}.md", key.note_stem()));
    }

    #[test]
    fn a_conditional_note_write_is_refused_when_the_note_already_exists() {
        let (_repo, _home, engine) = engine();
        let key = SymbolKey::new("rust::pkg:a/struct:B");

        let created = engine.write_note(&key, "first\n", None).unwrap();
        assert!(created.exists);
        assert_eq!(created.body, "first\n");
        let digest = created.content_digest.clone().unwrap();

        // `None` means "I saw no note"; the note is there now, so this is stale.
        let err = engine.write_note(&key, "clobber\n", None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert_eq!(engine.note(&key).unwrap().body, "first\n");

        // The right digest succeeds; the old one is then stale.
        engine.write_note(&key, "second\n", Some(&digest)).unwrap();
        let err = engine.write_note(&key, "third\n", Some(&digest)).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoteStale);
        assert_eq!(engine.note(&key).unwrap().body, "second\n");
    }

    #[test]
    fn a_garbled_note_is_an_error_not_an_empty_body() {
        let (repo, _home, engine) = engine();
        let key = SymbolKey::new("rust::pkg:a/struct:B");
        engine.write_note(&key, "prose worth keeping\n", None).unwrap();

        let path = repo.path().join(".symbol-gate/notes").join(format!("{}.md", key.note_stem()));
        std::fs::write(&path, b"total garbage\n").unwrap();

        let err = engine.note(&key).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(!err.message.contains(&repo.path().display().to_string()), "{}", err.message);
    }

    #[test]
    fn label_editing_is_offered() {
        let (_repo, _home, engine) = engine();
        assert!(engine.label_editing_supported());
    }

    #[test]
    fn display_name_is_the_root_directory_name_only() {
        let root = std::path::Path::new("/Users/r/code/widgets");
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned());
        assert_eq!(name.as_deref(), Some("widgets"));
    }

    #[test]
    fn a_rootless_path_falls_back_to_the_repository_id() {
        // The exact expression `from_workspace` uses, exercised without a
        // repository: `/` has no file name, so the identity must be used.
        for raw in ["/", ""] {
            let root = std::path::Path::new(raw);
            let display = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "sg-abc".to_string());
            assert_eq!(display, "sg-abc", "{raw} produced a path-derived display name");
        }
    }

    #[test]
    fn an_absolute_repository_path_never_survives_redaction() {
        let r = redactor();
        let message = r.redact(
            "/Users/r/code/widgets/.symbol-gate/policy.toml does not exist; run `symbol-gate init`",
        );
        assert_eq!(
            message,
            "<repo>/.symbol-gate/policy.toml does not exist; run `symbol-gate init`"
        );
        assert!(!message.contains("/Users"));
    }

    #[test]
    fn an_unrelated_absolute_path_is_replaced_wholesale() {
        let r = redactor();
        let message = r.redact("cannot read signing key /home/r/.ssh/id_ed25519: denied");
        assert!(!message.contains("id_ed25519"), "{message}");
        assert!(message.contains(PATH_PLACEHOLDER), "{message}");
    }

    #[test]
    fn user_local_state_is_replaced_too() {
        let r = redactor();
        let message =
            r.redact("/Users/r/Library/Application Support/symbol-gate/signer.json: malformed");
        assert!(!message.contains("/Users/r"), "{message}");
        assert!(message.starts_with(USER_PLACEHOLDER), "{message}");
    }

    #[test]
    fn a_windows_path_is_replaced() {
        let r = redactor();
        let message = r.redact("cannot read C:\\Users\\r\\key.pub right now");
        assert!(!message.contains("C:\\Users"), "{message}");
        assert!(message.contains(PATH_PLACEHOLDER), "{message}");
    }

    #[test]
    fn a_repository_relative_path_is_left_alone() {
        let r = redactor();
        let message = r.redact("src/lib.rs is claimed by no extractor");
        assert_eq!(message, "src/lib.rs is claimed by no extractor");
    }

    #[test]
    fn sanitize_drops_the_source_chain_and_rewrites_file_details() {
        let r = redactor();
        let err = Error::io(
            std::path::Path::new("/Users/r/code/widgets/src/lib.rs"),
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"),
        );
        assert!(err.message.contains("/Users/r"));
        let safe = r.sanitize(err);
        assert_eq!(safe.code, ErrorCode::Io);
        assert!(!safe.message.contains("/Users"), "{}", safe.message);
        assert_eq!(safe.details, vec![ErrorDetail::File("src/lib.rs".to_string())]);
        assert!(std::error::Error::source(&safe).is_none());
    }

    #[test]
    fn sanitize_drops_a_detail_naming_state_outside_the_repository() {
        let r = redactor();
        let err = Error::new(ErrorCode::Malformed, "malformed signer configuration")
            .with_detail(ErrorDetail::File(
                "/Users/r/Library/Application Support/symbol-gate/signer.json".to_string(),
            ))
            .with_detail(ErrorDetail::Symbol("rust::pkg:a/struct:B".to_string()));
        let safe = r.sanitize(err);
        assert_eq!(safe.details, vec![ErrorDetail::Symbol("rust::pkg:a/struct:B".to_string())]);
    }

    #[test]
    fn a_signer_failure_never_forwards_its_message() {
        let r = redactor();
        let err = Error::new(
            ErrorCode::SignerFailed,
            "signer `ssh-keygen` exited 1: sign_and_send_pubkey: no mutual signature supported \
             for /Users/r/.ssh/id_rsa",
        )
        .with_detail(ErrorDetail::File("/Users/r/.ssh/id_rsa".to_string()));
        let safe = r.sanitize(err);
        assert_eq!(safe.code, ErrorCode::SignerFailed);
        assert!(!safe.message.contains("ssh-keygen"), "{}", safe.message);
        assert!(!safe.message.contains("id_rsa"), "{}", safe.message);
        assert!(safe.details.is_empty());
    }

    #[test]
    fn a_very_long_message_is_truncated() {
        let r = redactor();
        let long = "x".repeat(MAX_MESSAGE_CHARS * 2);
        let message = r.redact(&long);
        assert_eq!(message.chars().count(), MAX_MESSAGE_CHARS);
        assert!(message.ends_with('…'));
    }

    #[test]
    fn a_root_of_slash_does_not_shred_the_message() {
        let r = Redactor { repo_root: "/".to_string(), user_root: "/".to_string() };
        let message = r.redact("run `symbol-gate init` in /some/where");
        assert_eq!(message, "run `symbol-gate init` in <path>");
    }

    #[test]
    fn absent_presets_are_the_documented_defaults() {
        let defaults = default_presets();
        assert_eq!(defaults.len(), 5);
        assert_eq!(defaults[0].id, "default-1");
        assert_eq!(defaults[0].text, "Add examples to illustrate this further.");
        // Deterministic: the same call twice is the same list.
        assert_eq!(defaults, default_presets());
    }

    #[test]
    fn presets_round_trip_through_storage() {
        let (_dir, path) = preset_paths();
        let presets = vec![
            FeedbackPreset { id: "a".into(), text: "First.".into() },
            FeedbackPreset { id: "b".into(), text: "Second.".into() },
        ];
        store::write_atomic(&path, &encode_presets(&presets).unwrap()).unwrap();
        let read = decode_presets(&std::fs::read(&path).unwrap()).unwrap();
        // Order is the reviewer's, not sorted.
        assert_eq!(read, presets);
    }

    #[test]
    fn a_malformed_presets_file_is_an_error_not_a_reset() {
        for broken in [
            &b"not json"[..],
            &b"[]"[..],
            &br#"{"schema_version":1}"#[..],
            &br#"{"schema_version":2,"presets":[]}"#[..],
            &br#"{"schema_version":1,"presets":[],"extra":true}"#[..],
            &br#"{"schema_version":1,"presets":[{"id":"a"}]}"#[..],
        ] {
            let err = decode_presets(broken).unwrap_err();
            assert_eq!(
                err.code,
                ErrorCode::Malformed,
                "accepted a broken presets file: {}",
                String::from_utf8_lossy(broken)
            );
        }
    }

    #[test]
    fn a_malformed_presets_error_names_no_absolute_path() {
        let err = decode_presets(b"not json").unwrap_err();
        assert!(err.message.contains(PRESETS_DISPLAY), "{}", err.message);
        assert!(!err.message.contains("/Users"), "{}", err.message);
    }

    #[test]
    fn the_preset_cap_is_enforced_on_both_sides() {
        let too_many: Vec<FeedbackPreset> = (0..=MAX_PRESETS)
            .map(|i| FeedbackPreset { id: format!("p{i}"), text: "text".into() })
            .collect();
        assert_eq!(validate_presets(&too_many).unwrap_err().code, ErrorCode::InvalidArgument);

        // A file hand-edited past the cap is refused on the way in, too.
        let bytes = serde_json::to_vec(&PresetFile {
            schema_version: PRESETS_SCHEMA_VERSION,
            presets: too_many,
        })
        .unwrap();
        assert_eq!(decode_presets(&bytes).unwrap_err().code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn preset_text_and_id_limits_are_enforced() {
        let long_text = vec![FeedbackPreset {
            id: "a".into(),
            text: "x".repeat(MAX_PRESET_TEXT_CHARS + 1),
        }];
        assert_eq!(validate_presets(&long_text).unwrap_err().code, ErrorCode::InvalidArgument);

        let long_id = vec![FeedbackPreset {
            id: "i".repeat(MAX_PRESET_ID_CHARS + 1),
            text: "x".into(),
        }];
        assert_eq!(validate_presets(&long_id).unwrap_err().code, ErrorCode::InvalidArgument);

        let empty_text = vec![FeedbackPreset { id: "a".into(), text: "   ".into() }];
        assert_eq!(validate_presets(&empty_text).unwrap_err().code, ErrorCode::InvalidArgument);

        let empty_id = vec![FeedbackPreset { id: " ".into(), text: "x".into() }];
        assert_eq!(validate_presets(&empty_id).unwrap_err().code, ErrorCode::InvalidArgument);

        let duplicate = vec![
            FeedbackPreset { id: "a".into(), text: "one".into() },
            FeedbackPreset { id: "a".into(), text: "two".into() },
        ];
        assert_eq!(validate_presets(&duplicate).unwrap_err().code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn presets_live_under_the_user_local_client_directory_only() {
        let (dir, path) = preset_paths();
        let user = UserPaths { root: dir.path().to_path_buf() };
        assert_eq!(path, user.client_dir(CLIENT_NAME).join(PRESETS_FILE));
        assert!(path.starts_with(dir.path().join("clients")));
        // Never in the repository.
        assert!(!path.to_string_lossy().contains(".symbol-gate"));
    }
}
