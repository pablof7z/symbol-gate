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
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use symbol_gate_core::error::{Error, ErrorCode, ErrorDetail};
use symbol_gate_core::scan::ScanResult;
use symbol_gate_core::store::{self, UserPaths};
use symbol_gate_core::symbol::SymbolKey;
use symbol_gate_core::workspace::{SignOptions, Workspace};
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
    /// The preparation most recently issued by [`Engine::prepare_sign`].
    ///
    /// The reviewer's browser is not trusted to say what it signed. Signing is
    /// two round trips with a human reading an extension prompt in between, so
    /// this process has to remember what it asked for: a browser that could
    /// choose the bytes being signed could approve a surface nobody reviewed.
    /// Cleared once consumed, so one issued event authorizes exactly one
    /// approval and a replayed event is refused like any other unissued one.
    prepared: Mutex<Option<symbol_gate_core::workspace::PreparedSignature>>,
    /// The scan the most recent capture was derived from.
    ///
    /// Extraction is the expensive half of a capture: it runs every configured
    /// indexer over every in-scope file, which is seconds on a small repository
    /// and minutes on a large one. A decision only rewrites the user-local
    /// session file, so the surface it was derived from is still the surface —
    /// and re-extracting to learn that would put a full scan behind every click
    /// in the review UI.
    ///
    /// Reused only when the persisted session still names this scan's surface
    /// digest, which is the same agreement a freshly scanned capture checks.
    /// `rescan` never consults it, so freshness stays exactly one explicit
    /// request away, and `/sign`'s mandatory rescan is untouched.
    scan: Mutex<Option<Arc<ScanResult>>>,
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
            prepared: Mutex::new(None),
            scan: Mutex::new(None),
        })
    }

    /// Hold the preparation `prepare_sign` just issued.
    ///
    /// Replaces any previous one: a reviewer who starts signing, abandons the
    /// extension prompt, and starts again has made the earlier preparation
    /// obsolete, and honoring a superseded one would sign the older surface.
    fn remember_prepared(&self, prepared: symbol_gate_core::workspace::PreparedSignature) {
        let mut held = self.prepared.lock().unwrap_or_else(|e| e.into_inner());
        *held = Some(prepared);
    }

    /// Take the workspace lock, recovering from a panicked holder.
    ///
    /// A previous caller's panic says nothing about the session file, which is
    /// written atomically and re-read on every call. Refusing service forever
    /// afterwards would strand the reviewer for no protection.
    fn lock(&self) -> MutexGuard<'_, Workspace> {
        self.workspace.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Capture with a fresh extraction, then remember the scan it produced.
    ///
    /// The route for anything that may have moved the surface: `rescan`, whose
    /// whole meaning is a re-derivation, and `set_labels`, which rewrites the
    /// policy the surface is filtered by.
    fn capture_scanned(&self, workspace: &Workspace, force: bool) -> Result<EngineSnapshot> {
        self.remember(capture(workspace, force, None))
    }

    /// Capture without extracting, when the cached scan still describes the
    /// session.
    ///
    /// The route for a change that only rewrites the session file — every
    /// review decision — and for an ordinary read. `capture` still checks the
    /// session against the scan and falls back to extracting when they do not
    /// agree, so this is a shortcut through the work, never around the check.
    fn capture_decided(&self, workspace: &Workspace) -> Result<EngineSnapshot> {
        let reuse = self.cached_scan();
        self.remember(capture(workspace, false, reuse))
    }

    /// Sanitize a capture, cache the scan it used, and hand back the snapshot.
    fn remember(&self, captured: Result<Captured>) -> Result<EngineSnapshot> {
        let captured = self.sanitize(captured)?;
        *self.scan.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some(Arc::clone(&captured.scan));
        Ok(captured.snapshot)
    }

    /// The scan the last capture used, if there has been one.
    fn cached_scan(&self) -> Option<Arc<ScanResult>> {
        self.scan.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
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
///
/// `reuse` offers the scan a previous capture produced. It is taken only when
/// the persisted session names its surface digest, so a reused capture proves
/// the same agreement a scanned one does. Passing `None` is what `rescan`
/// means: extract, whatever the engine has cached.
///
/// # Why the re-derivation keeps its own scan
///
/// `Workspace::refresh_scanned` re-extracts, derives the session from that
/// extraction, and hands both back. Taking only the session and scanning again
/// to recover the surface — which is what this did — compares two *different*
/// scans, and on a working tree somebody is editing those two never have to
/// agree. Every attempt would then disagree for a reason no retry can fix, and
/// a review server would answer `extraction_failed` for as long as the editing
/// lasted, having burned a full extraction per attempt to get there. Keeping
/// the pair makes the retry converge on its second attempt instead: the session
/// and the surface come from one scan, so they agree by construction.
fn capture(
    workspace: &Workspace,
    force: bool,
    mut reuse: Option<Arc<ScanResult>>,
) -> Result<Captured> {
    // With no persisted session there is nothing for a scan to agree with, so
    // the first look would be a guaranteed-wasted extraction. Re-derive
    // straight away instead; on a repository of any size that is the whole
    // cost of opening the review.
    let mut refresh = force || workspace.session()?.is_none();
    for _ in 0..MAX_CAPTURE_ATTEMPTS {
        if refresh {
            reuse = Some(Arc::new(workspace.refresh_scanned()?.0));
        }
        let scan = match reusable(workspace, reuse.as_ref())? {
            Some(scan) => scan,
            None => Arc::new(workspace.scan()?),
        };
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
                digest: scan.policy_digest.clone(),
                changed_since_signed: policy_changed,
                changed_fields: Vec::new(),
                // The live policy, not the signed one. The signed policy is not
                // recoverable — `approved/` keeps only its digest — and the
                // live one is the right answer anyway: it is the rule that
                // decided which symbols in *this* session got a review item.
                reviewable: workspace.policy().reviewable.clone(),
            };

            let snapshot =
                EngineSnapshot { session, current: scan.surface.clone(), approved, policy };
            return Ok(Captured { snapshot, scan });
        }
        // Not carried: every further attempt re-derives, and a re-derivation
        // supplies its own scan. The one this attempt used described a session
        // that has just been replaced.
        refresh = true;
    }

    Err(Error::new(
        ErrorCode::ExtractionFailed,
        "the source changed on every attempt to scan it, so the review surface and the review \
         session could never be captured together; stop whatever is rewriting the working tree \
         and try again",
    ))
}

/// One consistent capture, and the scan it was derived from.
///
/// The scan is handed back so the engine can offer it to the next capture: a
/// snapshot alone does not carry the surface digest and the policy digest a
/// reuse has to be checked against.
struct Captured {
    /// What the caller asked for.
    snapshot: EngineSnapshot,
    /// The scan `snapshot` was built from, cached or freshly extracted.
    scan: Arc<ScanResult>,
}

/// Whether an offered scan may stand in for a fresh extraction.
///
/// The test is the persisted session's own claim about which surface it was
/// derived from. A session that names this digest was derived from this scan,
/// so reusing it cannot produce a snapshot whose halves disagree — the case
/// `capture`'s retry exists for. What it does not detect is a source edit made
/// since the scan, which is deliberate: that is what `rescan` is for, and what
/// `/sign`'s mandatory rescan refuses to sign without.
fn reusable(
    workspace: &Workspace,
    reuse: Option<&Arc<ScanResult>>,
) -> Result<Option<Arc<ScanResult>>> {
    let Some(scan) = reuse else {
        return Ok(None);
    };
    let Some(session) = workspace.session()? else {
        return Ok(None);
    };
    Ok((session.current_surface_digest == scan.surface_digest).then(|| Arc::clone(scan)))
}

impl Engine for WorkspaceEngine {
    fn identity(&self) -> Result<RepositoryIdentity> {
        Ok(self.identity.clone())
    }

    fn snapshot(&self) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.capture_decided(&workspace)
    }

    fn rescan(&self) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.capture_scanned(&workspace, true)
    }

    fn approve(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.approve(item_id, Some(expect_revision)))?;
        self.capture_decided(&workspace)
    }

    fn unapprove(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.unapprove(item_id, Some(expect_revision)))?;
        self.capture_decided(&workspace)
    }

    fn request_feedback(
        &self,
        item_id: &str,
        message: &str,
        expect_revision: u64,
    ) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.request_feedback(item_id, message, Some(expect_revision)))?;
        self.capture_decided(&workspace)
    }

    fn clear_feedback(&self, item_id: &str, expect_revision: u64) -> Result<EngineSnapshot> {
        let workspace = self.lock();
        self.sanitize(workspace.clear_feedback(item_id, Some(expect_revision)))?;
        self.capture_decided(&workspace)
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
        // Extracted afresh, never reused: the policy decides which symbols the
        // surface contains, so a label change can move the surface even though
        // no source file did.
        self.capture_scanned(&workspace, false)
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

        // Every check signing requires happens inside the core: a pre-scan
        // session read, a fresh rescan, the reviewed-item-set staleness gate,
        // readiness, baseline exclusivity, and the policy-change gate. Nothing
        // reaches `complete_sign` without having passed them, because a
        // `PreparedSignature` is the only thing that produces one.
        let prepared = self.sanitize(workspace.prepare_sign(&SignOptions {
            allow_baseline,
            allow_policy_change,
            // Which client asked, not who signed: the signing key identifies
            // itself in the event, and this process never learns it beforehand.
            signer_hint: Some(format!("symbol-gate-web {}", symbol_gate_core::VERSION)),
        }))?;

        let event = UnsignedEvent {
            kind: prepared.event.kind,
            created_at: prepared.event.created_at,
            tags: prepared.event.tags.clone(),
            content: prepared.event.content.clone(),
        };

        // Held whole, not just the event: it carries the statement and surface
        // bytes that were checked, so completion stores what was reviewed
        // rather than whatever the source says at that later moment. Replaces
        // any previous one — a reviewer who abandons an extension prompt and
        // starts again has made the earlier preparation obsolete, and honoring
        // a superseded one would sign the older surface.
        self.remember_prepared(prepared);
        Ok(event)
    }

    fn complete_sign(&self, event: &SignedEvent) -> Result<EngineSignOutcome> {
        // Taken before anything else: the browser is not trusted to say what it
        // signed, so an event no preparation is outstanding for is refused
        // without consulting a verifier at all. Taking it also consumes it, so
        // one preparation authorizes exactly one approval and a replay is
        // refused like any other unprepared event.
        let prepared = {
            let mut held = self.prepared.lock().unwrap_or_else(|e| e.into_inner());
            held.take().ok_or_else(|| {
                Error::new(
                    ErrorCode::SignatureInvalid,
                    "no signing request is outstanding; start signing again so the statement \
                     being signed is one this review session produced",
                )
            })?
        };

        let signed = symbol_gate_core::nostr::Event {
            id: event.id.clone(),
            pubkey: event.pubkey.clone(),
            created_at: event.created_at,
            kind: event.kind,
            tags: event.tags.clone(),
            content: event.content.clone(),
            sig: event.sig.clone(),
        };

        let workspace = self.lock();
        // The core refuses any event whose content, tags, kind, or created_at
        // differ from the one prepared, then recomputes the id and checks the
        // signature before writing anything.
        let outcome = self.sanitize(workspace.complete_sign(&prepared, &signed))?;

        Ok(EngineSignOutcome {
            surface_digest: outcome.surface_digest,
            sequence: outcome.sequence,
            // The key that signed, as it identifies itself. Storing is not
            // approving: the core deliberately does not check this against a
            // trusted key, because `verify` decides authorization against a key
            // named from outside the repository.
            signer_pubkey: outcome
                .signer_fingerprint
                .unwrap_or_else(|| signed.pubkey.clone()),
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
    /// An event shaped as a NIP-07 extension would return it.
    ///
    /// `id`, `pubkey`, and `sig` are placeholders. The custody check runs before
    /// any signature is verified, precisely so an event this process never
    /// prepared is refused without a verifier being consulted at all.
    fn signed_event(content: &str) -> SignedEvent {
        SignedEvent {
            id: "0".repeat(64),
            pubkey: "1".repeat(64),
            kind: 29999,
            created_at: 1_735_689_600,
            tags: vec![
                vec!["d".into(), "sg-test-repository".into()],
                vec!["symbol-gate".into(), "v1".into()],
            ],
            content: content.to_string(),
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
    fn completing_without_an_outstanding_preparation_is_refused() {
        let (_repo, _home, engine) = engine();

        // The browser is not trusted to say what it signed. With no preparation
        // outstanding there is nothing to compare against, so the event is
        // refused without a verifier being consulted at all — which is also why
        // this test needs no valid signature to be meaningful.
        let err = engine.complete_sign(&signed_event("anything at all")).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(
            !err.message.contains("anything at all"),
            "the refusal echoed caller-supplied content: {}",
            err.message
        );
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
        let message = r.redact("cannot run signer /home/r/bin/approve-sign: denied");
        assert!(!message.contains("approve-sign"), "{message}");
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
            "signer `approve-sign` exited 1: the bunker refused the request \
             for /Users/r/.config/nostr/bunker.json",
        )
        .with_detail(ErrorDetail::File("/Users/r/.config/nostr/bunker.json".to_string()));
        let safe = r.sanitize(err);
        assert_eq!(safe.code, ErrorCode::SignerFailed);
        assert!(!safe.message.contains("approve-sign"), "{}", safe.message);
        assert!(!safe.message.contains("bunker.json"), "{}", safe.message);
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
