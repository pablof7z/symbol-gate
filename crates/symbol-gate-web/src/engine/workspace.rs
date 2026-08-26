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
use symbol_gate_core::workspace::Workspace;
use symbol_gate_core::{notes, Result};

use super::{
    Engine, EngineNote, EngineSignOutcome, EngineSnapshot, FeedbackPreset, PolicyStatus,
    RepositoryIdentity, SignedEvent, UnsignedEvent,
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
    /// The event most recently issued by [`Engine::prepare_sign`], if any.
    ///
    /// The reviewer's browser is not trusted to say what it signed. Signing is
    /// two round trips with a human reading an extension prompt in between, so
    /// this process has to remember what it asked for: a browser that could
    /// choose the bytes being signed could approve a surface nobody reviewed.
    /// Cleared once consumed, so one issued event authorizes exactly one
    /// approval and a replayed event is refused like any other unissued one.
    issued: Mutex<Option<UnsignedEvent>>,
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
            issued: Mutex::new(None),
        })
    }

    /// Record the event `prepare_sign` is about to hand the browser.
    ///
    /// Replaces any previous one: a reviewer who starts signing, abandons the
    /// extension prompt, and starts again has made the earlier event obsolete,
    /// and honoring a superseded one would let the older surface be approved.
    ///
    /// Unused until the core exposes a Nostr signing path for `prepare_sign` to
    /// call; kept, and tested, because it is half of the check that stops a
    /// browser choosing its own bytes to sign.
    #[allow(dead_code)]
    fn remember_issued(&self, event: &UnsignedEvent) {
        let mut issued =
            self.issued.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *issued = Some(event.clone());
    }

    /// Refuse a signed event this process did not ask for.
    ///
    /// Compares every field the signature commits to, not just `content`: the
    /// NIP-01 event id covers `kind`, `created_at`, `tags`, and `content`
    /// together, so checking one of them would leave the rest chosen by the
    /// caller. `kind` and the `symbol-gate` tag are what stop a Nostr note
    /// signed for some other purpose from verifying as an approval, and they
    /// are only worth anything if they are the ones this process issued.
    ///
    /// Consumes the record on success, so one issued event authorizes exactly
    /// one approval and a replay is refused like any other unissued event.
    fn check_issued(&self, event: &SignedEvent) -> Result<()> {
        let mut issued =
            self.issued.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        let expected = issued.as_ref().ok_or_else(|| {
            Error::new(
                ErrorCode::SignatureInvalid,
                "no signing request is outstanding; start signing again so the statement being \
                 signed is one this review session produced",
            )
        })?;

        let matches = expected.kind == event.kind
            && expected.created_at == event.created_at
            && expected.tags == event.tags
            && expected.content == event.content;

        if !matches {
            // Deliberately not reporting which field differed: the caller
            // supplied the mismatching value and telling it exactly which check
            // it failed is a free oracle for shaping the next attempt.
            return Err(Error::new(
                ErrorCode::SignatureInvalid,
                "the signed event is not the one this review session issued; nothing was stored",
            ));
        }

        *issued = None;
        Ok(())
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
        let approved_state = workspace.approved()?;
        let session = workspace.session()?;

        // Derived here rather than asked of the core, because the only thing
        // stored about the signed policy is its digest: `approved/` holds the
        // surface, the statement, and the signature, and `ApprovalStatement`
        // carries `policy_sha256` and nothing else. Digest inequality is
        // therefore the whole honest answer, and it is the one that blocks
        // signing. Before a baseline exists there is nothing to differ from.
        let policy_changed = approved_state
            .as_ref()
            .is_some_and(|state| state.statement.policy_sha256 != scan.policy_digest);
        let approved = approved_state.map(|state| state.surface);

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

            // The projection above this boundary assumes both surfaces are
            // sorted, duplicate-free, and of a schema it reads, and uses
            // `Surface::get`'s binary search accordingly. `ApprovedState::load`
            // already validates the signed surface; `scan` never calls
            // `validate` — it builds from a `BTreeMap`, so the invariant holds
            // by construction rather than by assertion. Asserting it here costs
            // one pass and turns a silent wrong-node lookup into a refusal.
            scan.surface.validate()?;
            if let Some(approved) = &approved {
                approved.validate()?;
            }

            // `changed_fields` stays empty, always. A field list would need the
            // policy document that was signed, and only its digest is stored:
            // `approved/` holds `surface.json`, `statement.json`, and
            // `statement.sig`, and `ApprovalStatement` carries `policy_sha256`
            // and nothing else. There is nothing to diff against, so naming
            // fields here would mean inventing them. `changed_since_signed` is
            // the honest signal, and it is the one that blocks signing.
            let policy = PolicyStatus {
                digest: scan.policy_digest,
                changed_since_signed: policy_changed,
                changed_fields: Vec::new(),
            };

            return Ok(EngineSnapshot { session, current: scan.surface, approved, policy });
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

    fn prepare_sign(
        &self,
        allow_baseline: bool,
        allow_policy_change: bool,
    ) -> Result<UnsignedEvent> {
        let workspace = self.lock();

        // Rescan and re-derive first. Never state what is to be signed from what
        // was last persisted: between the last decision and now, the source may
        // have moved under the reviewer.
        let snapshot = self.sanitize(capture(&workspace, true))?;

        // Every current item decided, with nothing outstanding.
        let readiness = snapshot.session.readiness();
        if !readiness.ready {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                format!(
                    "{} item(s) pending, {} awaiting changes, {} incomplete",
                    readiness.pending.len(),
                    readiness.feedback_requested.len(),
                    readiness.incomplete.len()
                ),
            ));
        }

        // Adopting a repository is never implicit, and it can happen only once.
        match (snapshot.approved.is_some(), allow_baseline) {
            (false, false) => {
                return Err(Error::new(
                    ErrorCode::NoBaseline,
                    "this repository has no signed surface yet; adopting an existing repository \
                     is never implicit, so the first approval requires an explicit baseline",
                ))
            }
            (true, true) => {
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    "this repository already has a signed surface, so this cannot be a baseline",
                ))
            }
            _ => {}
        }

        // A policy edit that leaves the surface alone produces zero review
        // items, so `readiness` above was vacuously ready and the reviewer was
        // shown an empty diff. Binding the moved policy digest has to be its own
        // explicit act.
        if snapshot.policy.changed_since_signed && !allow_policy_change {
            return Err(Error::new(
                ErrorCode::NotReadyToSign,
                "the extraction policy changed since the last approval and no review item covers \
                 it: review compares surfaces, and a policy edit that leaves the surface unchanged \
                 is shown to nobody. Read the policy diff, then sign again acknowledging it.",
            ));
        }

        // Everything above is decidable from the snapshot. What is left is not:
        // the event's `content` must be the canonical approval statement bytes
        // built from *this* scan, and `complete_sign` must later store those
        // exact bytes. `Workspace::refresh` — the only call that returns a scan
        // and its session together — is private, so reproducing this here would
        // mean scanning a second time and reopening the window where the
        // signature covers a surface nobody looked at.
        //
        // NEEDED FROM CORE, and nothing else in this method is blocked:
        //   Workspace::prepare_sign(&self, &SignOptions) -> Result<UnsignedApproval>
        //     where UnsignedApproval yields the Nostr kind, tags, and the
        //     canonical statement bytes, and pins the scan they came from.
        let _ = &workspace;
        todo!(
            "W-ENGINE: needs Workspace::prepare_sign; core has no Nostr module yet \
             (allow_baseline={allow_baseline}, allow_policy_change={allow_policy_change})"
        )
    }

    fn complete_sign(&self, event: &SignedEvent) -> Result<EngineSignOutcome> {
        // The content check runs before anything else and does not depend on the
        // core: a browser that can choose the bytes being signed can approve a
        // surface nobody reviewed, so this refuses an event this process did not
        // issue rather than handing it to a verifier that would happily confirm
        // a valid signature over the wrong statement.
        self.check_issued(event)?;

        let workspace = self.lock();
        let _ = &workspace;

        // NEEDED FROM CORE:
        //   symbol_gate_core::nostr (or signing): BIP-340 Schnorr verification,
        //     NIP-01 event id recomputation, and a Nostr trusted-key store
        //     reading user-local configuration or an explicit path.
        //   Workspace::complete_sign(&self, &SignedApproval) -> Result<SignOutcome>
        //     verifying the signature, recomputing the id, checking the pubkey
        //     against the trusted set, and storing the approval evidence.
        //
        // Deliberately not reimplemented here: verification is core's, and a
        // second implementation of it in the web layer is exactly the kind of
        // divergence that turns into an authorization bug.
        todo!("W-ENGINE: needs Workspace::complete_sign; core has no Nostr module yet")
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
    /// An unsigned event shaped like the one `prepare_sign` will issue.
    fn unsigned_event(content: &str) -> UnsignedEvent {
        UnsignedEvent {
            kind: 29999,
            created_at: 1_735_689_600,
            tags: vec![
                vec!["d".into(), "sg-test-repository".into()],
                vec!["symbol-gate".into(), "v1".into()],
            ],
            content: content.to_string(),
        }
    }

    /// The same event as a NIP-07 extension would return it.
    ///
    /// `id`, `pubkey`, and `sig` are placeholders: `check_issued` runs before
    /// any signature is verified, precisely so an event this process never
    /// issued is refused without consulting a verifier at all.
    fn signed_event(content: &str) -> SignedEvent {
        let unsigned = unsigned_event(content);
        SignedEvent {
            id: "0".repeat(64),
            pubkey: "1".repeat(64),
            kind: unsigned.kind,
            created_at: unsigned.created_at,
            tags: unsigned.tags,
            content: unsigned.content,
            sig: "2".repeat(128),
        }
    }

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
    fn an_unissued_event_is_refused_before_anything_is_verified() {
        let (_repo, _home, engine) = engine();

        // Nothing outstanding: the browser is not trusted to say what it signed,
        // so an event arriving with no matching request is refused outright.
        let event = signed_event("issued content");
        let err = engine.check_issued(&event).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);

        // Issued, but the caller altered the statement it signed.
        engine.remember_issued(&unsigned_event("issued content"));
        let tampered = signed_event("some other content");
        let err = engine.check_issued(&tampered).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(
            !err.message.contains("content"),
            "the refusal named the field that differed: {}",
            err.message
        );

        // The matching event is accepted exactly once; a replay is not.
        engine.check_issued(&event).unwrap();
        assert_eq!(
            engine.check_issued(&event).unwrap_err().code,
            ErrorCode::SignatureInvalid,
            "a replayed event was accepted a second time"
        );
    }

    #[test]
    fn every_signed_field_is_checked_not_only_the_content() {
        let (_repo, _home, engine) = engine();
        let issued = unsigned_event("statement");

        // The event id commits to kind, created_at, tags, and content together,
        // so a check that looked only at content would leave the rest chosen by
        // the caller — and `kind` plus the `symbol-gate` tag are what stop a
        // note signed for another purpose from verifying as an approval.
        for mutate in [
            (|e: &mut SignedEvent| e.kind = 1) as fn(&mut SignedEvent),
            |e: &mut SignedEvent| e.created_at += 1,
            |e: &mut SignedEvent| e.tags = vec![vec!["d".into(), "other".into()]],
        ] {
            engine.remember_issued(&issued);
            let mut event = signed_event("statement");
            mutate(&mut event);
            assert_eq!(
                engine.check_issued(&event).unwrap_err().code,
                ErrorCode::SignatureInvalid
            );
        }
    }

    #[test]
    fn a_core_error_carrying_an_absolute_path_never_escapes_the_engine() {
        let (_repo, home, engine) = engine();

        // A hand-damaged presets file: the core reports it with the absolute
        // path of the file, which must not survive this boundary.
        let path = UserPaths { root: home.path().to_path_buf() }
            .client_dir(CLIENT_NAME)
            .join(PRESETS_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();

        let err = engine.presets().unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(
            !err.message.contains(&home.path().display().to_string()),
            "an absolute path escaped: {}",
            err.message
        );
        assert!(
            !err.details.iter().any(|d| matches!(d, ErrorDetail::File(p) if p.starts_with('/'))),
            "an absolute file detail escaped: {:?}",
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
