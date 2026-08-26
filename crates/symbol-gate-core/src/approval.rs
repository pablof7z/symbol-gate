//! Canonical approval statements and the stored approved state.
//!
//! The statement binds a repository identity, an extraction policy digest, and
//! an exact canonical surface digest. It deliberately contains no Git commit, so
//! approval survives rebases and implementation-body edits.

use serde::{Deserialize, Serialize};

use crate::canonical::{sha256_hex, to_canonical_bytes};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::store::{read_file, write_all_atomic, RepoPaths};
use crate::surface::Surface;

/// Format version of the approval statement.
pub const STATEMENT_FORMAT_VERSION: u32 = 1;

/// Legacy name retained for the marker the approval event carries.
pub const SIGNATURE_NAMESPACE: &str = "symbol-gate-v1";

/// Whether an approval adopts an existing repository or accepts a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// The first accepted surface for a repository.
    Baseline,
    /// An accepted change relative to a previous signed surface.
    Change,
}

/// The exact bytes an authorized private key signs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalStatement {
    /// Statement format version.
    pub format_version: u32,
    /// The repository identity this approval belongs to.
    pub repository_id: String,
    /// Whether this is a baseline or a change.
    pub approval_kind: ApprovalKind,
    /// Digest of the canonical policy projection.
    pub policy_sha256: String,
    /// Digest of the canonical surface being approved.
    pub surface_sha256: String,
    /// Digest of the previously approved surface; absent for a baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_surface_sha256: Option<String>,
    /// Monotonic approval sequence, starting at 1 for the baseline.
    ///
    /// Informational for a plain verify; `verify --min-sequence` uses it to
    /// refuse a rollback to an older, still validly signed surface.
    pub sequence: u64,
    /// Informational signer identity. Carries no authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signer_hint: Option<String>,
}

impl ApprovalStatement {
    /// The canonical bytes to sign and to verify against.
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        crate::canonical::to_canonical_bytes(self)
    }

    /// Parse a statement from canonical bytes, rejecting unsupported versions.
    ///
    /// The input must be *exactly* the canonical serialization of the value it
    /// decodes to. A signature covers bytes, not a parsed structure: if bytes
    /// that re-serialize differently were accepted, the file on disk and the
    /// value the rest of the program reasons about would be two different
    /// things, and only one of them would be signed. The round trip also
    /// rejects unknown members, which `serde` would otherwise drop silently.
    pub fn parse(bytes: &[u8]) -> Result<ApprovalStatement> {
        let parsed: ApprovalStatement = serde_json::from_slice(bytes).map_err(|e| {
            Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                format!("approval statement is not a valid statement document: {e}"),
            )
            .with_source(e)
        })?;

        let canonical = to_canonical_bytes(&parsed)?;
        if canonical != bytes {
            return Err(Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                "approval statement bytes are not canonical; the signature covers exact bytes, \
                 so a statement that re-serializes differently has been rewritten since signing",
            ));
        }

        parsed.validate()?;
        Ok(parsed)
    }

    /// Reject statements that are internally inconsistent or unsupported.
    fn validate(&self) -> Result<()> {
        let invalid = |message: String| {
            Err(Error::new(ErrorCode::ApprovalEvidenceInvalid, message))
        };

        if self.format_version != STATEMENT_FORMAT_VERSION {
            return invalid(format!(
                "approval statement format version {} is not supported (this build signs and \
                 verifies version {STATEMENT_FORMAT_VERSION})",
                self.format_version
            ));
        }
        if self.repository_id.is_empty() {
            return invalid("approval statement has an empty repository_id".into());
        }
        check_digest("policy_sha256", &self.policy_sha256)?;
        check_digest("surface_sha256", &self.surface_sha256)?;
        if let Some(previous) = &self.previous_surface_sha256 {
            check_digest("previous_surface_sha256", previous)?;
        }
        if self.sequence == 0 {
            return invalid(
                "approval statement sequence is 0; sequences start at 1 for the baseline".into(),
            );
        }
        match (self.approval_kind, &self.previous_surface_sha256) {
            (ApprovalKind::Baseline, Some(_)) => invalid(
                "baseline approval statement carries a previous_surface_sha256; a baseline \
                 has no predecessor"
                    .into(),
            ),
            (ApprovalKind::Change, None) => invalid(
                "change approval statement has no previous_surface_sha256; a change must name \
                 the surface it succeeds"
                    .into(),
            ),
            _ => Ok(()),
        }
    }

    /// Human-readable single-line rendering used by CLI output.
    pub fn describe(&self) -> String {
        format!(
            "{:?} #{} surface {} policy {}",
            self.approval_kind,
            self.sequence,
            short_digest(&self.surface_sha256),
            short_digest(&self.policy_sha256),
        )
    }
}

/// The first twelve characters of a digest, for human-readable output.
///
/// Truncates on a character boundary rather than a byte offset. `check_digest`
/// makes every stored digest 64 ASCII hex bytes, but nothing orders validation
/// before `describe`, and a slice through a multi-byte character would turn a
/// display call into a panic.
fn short_digest(digest: &str) -> &str {
    let end = digest.char_indices().nth(12).map_or(digest.len(), |(offset, _)| offset);
    &digest[..end]
}

/// Require a field to be a lowercase hex SHA-256 digest.
///
/// Case and length are part of the value, not presentation: an uppercase digest
/// would compare unequal to every digest Symbol Gate computes, so accepting one
/// would silently turn a mismatch into a missing check.
fn check_digest(field: &str, value: &str) -> Result<()> {
    let well_formed = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if well_formed {
        return Ok(());
    }
    Err(Error::new(
        ErrorCode::ApprovalEvidenceInvalid,
        format!(
            "approval statement {field} is not a 64-character lowercase hex SHA-256 digest: {value:?}"
        ),
    ))
}

/// Approved state as stored in the repository, before any trust check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedState {
    /// The canonical surface bytes exactly as stored.
    pub surface_bytes: Vec<u8>,
    /// The parsed approved surface.
    pub surface: Surface,
    /// The canonical statement bytes exactly as stored.
    pub statement_bytes: Vec<u8>,
    /// The parsed statement.
    pub statement: ApprovalStatement,
    /// The signed approval event exactly as stored.
    pub signature: Vec<u8>,
}

impl ApprovedState {
    /// Load stored approved state, returning `None` when no baseline exists.
    ///
    /// Every stored component is checked for self-consistency before use: stored
    /// surface bytes must hash to the digest the statement claims, and the stored
    /// statement bytes must be canonical.
    ///
    /// This is *not* a trust check. Nothing here consults a key, and the
    /// signature is returned unexamined; `signing::verify_event` and
    /// `verify` decide whether the evidence is authorized. A successful `load`
    /// means only that the three files agree with each other, which an attacker
    /// with write access to the repository can always arrange.
    pub fn load(paths: &RepoPaths) -> Result<Option<ApprovedState>> {
        let components = [
            ("surface.json", paths.approved_surface()),
            ("statement.json", paths.statement()),
            ("statement.event.json", paths.signature()),
        ];

        let missing: Vec<&str> = components
            .iter()
            .filter(|(_, path)| !path.is_file())
            .map(|(name, _)| *name)
            .collect();

        if missing.len() == components.len() {
            return Ok(None);
        }
        if !missing.is_empty() {
            // A partial set is never "no baseline": treating it as one would let
            // deleting a single file downgrade a repository to unapproved.
            return Err(Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                format!(
                    "approval evidence in {} is incomplete; missing {}",
                    paths.approved_dir().display(),
                    missing.join(", ")
                ),
            )
            .with_details(
                missing
                    .iter()
                    .map(|name| ErrorDetail::File(paths.approved_dir().join(name).display().to_string())),
            ));
        }

        let surface_bytes = read_file(&paths.approved_surface())?;
        let statement_bytes = read_file(&paths.statement())?;
        let signature = read_file(&paths.signature())?;

        let statement = ApprovalStatement::parse(&statement_bytes)?;

        let actual = sha256_hex(&surface_bytes);
        if actual != statement.surface_sha256 {
            return Err(Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                format!(
                    "stored surface hashes to {actual} but the signed statement approves {}; \
                     the approved surface has been modified since it was signed",
                    statement.surface_sha256
                ),
            )
            .with_detail(ErrorDetail::File(paths.approved_surface().display().to_string())));
        }

        let surface: Surface = serde_json::from_slice(&surface_bytes).map_err(|e| {
            Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                format!("stored approved surface is not a valid surface document: {e}"),
            )
            .with_detail(ErrorDetail::File(paths.approved_surface().display().to_string()))
            .with_source(e)
        })?;

        // `serde` restores whatever array the file holds, and neither the digest
        // above nor the canonical round trip below inspects element *order*:
        // canonical JSON sorts object members, not array entries. A reordered
        // `nodes` array therefore re-serializes byte-identically, while every
        // `Surface::get` binary search misses.
        surface.validate().map_err(|e| {
            e.with_detail(ErrorDetail::File(paths.approved_surface().display().to_string()))
        })?;

        // Same reasoning as the statement round trip: the digest above covers the
        // bytes, so if the parsed surface re-canonicalizes to anything else the
        // program would be reasoning about a value the signature does not cover.
        if to_canonical_bytes(&surface)? != surface_bytes {
            return Err(Error::new(
                ErrorCode::ApprovalEvidenceInvalid,
                "stored approved surface is not canonical; the parsed surface does not \
                 re-serialize to the bytes that were signed",
            )
            .with_detail(ErrorDetail::File(paths.approved_surface().display().to_string())));
        }

        Ok(Some(ApprovedState {
            surface_bytes,
            surface,
            statement_bytes,
            statement,
            signature,
        }))
    }

    /// Persist surface, statement, and signature so that all three land or none do.
    pub fn store(
        paths: &RepoPaths,
        surface_bytes: &[u8],
        statement_bytes: &[u8],
        signature: &[u8],
    ) -> Result<()> {
        write_all_atomic(&[
            (paths.approved_surface(), surface_bytes.to_vec()),
            (paths.statement(), statement_bytes.to_vec()),
            (paths.signature(), signature.to_vec()),
        ])
    }

    /// Digest of the stored surface bytes.
    pub fn surface_digest(&self) -> String {
        sha256_hex(&self.surface_bytes)
    }
}

/// Build the statement for a surface that is ready to sign.
///
/// With no previous statement this is the repository's baseline; otherwise it
/// succeeds `previous`, naming that surface digest and advancing the sequence.
/// The caller is responsible for the digests being the ones it is about to
/// store — `build_statement` binds them, it does not compute them.
pub fn build_statement(
    repository_id: &str,
    policy_digest: &str,
    surface_digest: &str,
    previous: Option<&ApprovalStatement>,
    signer_hint: Option<&str>,
) -> ApprovalStatement {
    let (approval_kind, previous_surface_sha256, sequence) = match previous {
        None => (ApprovalKind::Baseline, None, 1),
        Some(previous) => (
            ApprovalKind::Change,
            Some(previous.surface_sha256.clone()),
            previous.sequence + 1,
        ),
    };

    ApprovalStatement {
        format_version: STATEMENT_FORMAT_VERSION,
        repository_id: repository_id.to_string(),
        approval_kind,
        policy_sha256: policy_digest.to_string(),
        surface_sha256: surface_digest.to_string(),
        previous_surface_sha256,
        sequence,
        signer_hint: signer_hint.map(str::to_string),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(seed: &str) -> String {
        sha256_hex(seed.as_bytes())
    }

    fn baseline() -> ApprovalStatement {
        build_statement("sg-aaaa", &digest("policy"), &digest("surface"), None, Some("test"))
    }

    fn canonical(statement: &ApprovalStatement) -> Vec<u8> {
        to_canonical_bytes(statement).unwrap()
    }

    fn parse_err(statement: &ApprovalStatement) -> Error {
        ApprovalStatement::parse(&canonical(statement)).unwrap_err()
    }

    #[test]
    fn canonical_bytes_round_trip() {
        let statement = baseline();
        let parsed = ApprovalStatement::parse(&canonical(&statement)).unwrap();
        assert_eq!(parsed, statement);
    }

    #[test]
    fn pretty_printed_bytes_are_rejected() {
        let statement = baseline();
        let pretty = serde_json::to_vec_pretty(&statement).unwrap();
        // Same value, different bytes: the signature would not cover these.
        assert_eq!(
            serde_json::from_slice::<ApprovalStatement>(&pretty).unwrap(),
            statement
        );
        let err = ApprovalStatement::parse(&pretty).unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("canonical"), "{}", err.message);
    }

    #[test]
    fn unknown_members_are_rejected() {
        let mut value: serde_json::Value =
            serde_json::from_slice(&canonical(&baseline())).unwrap();
        value["extra"] = serde_json::json!("smuggled");
        let bytes = crate::canonical::to_canonical_bytes(&value).unwrap();
        assert_eq!(
            ApprovalStatement::parse(&bytes).unwrap_err().code,
            ErrorCode::ApprovalEvidenceInvalid
        );
    }

    #[test]
    fn wrong_format_version_is_rejected() {
        let mut statement = baseline();
        statement.format_version = STATEMENT_FORMAT_VERSION + 1;
        let err = parse_err(&statement);
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("format version"), "{}", err.message);
    }

    #[test]
    fn empty_repository_id_is_rejected() {
        let mut statement = baseline();
        statement.repository_id = String::new();
        assert_eq!(parse_err(&statement).code, ErrorCode::ApprovalEvidenceInvalid);
    }

    #[test]
    fn baseline_carrying_a_previous_digest_is_rejected() {
        let mut statement = baseline();
        statement.previous_surface_sha256 = Some(digest("older"));
        let err = parse_err(&statement);
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("no predecessor"), "{}", err.message);
    }

    #[test]
    fn change_without_a_previous_digest_is_rejected() {
        let mut statement = baseline();
        statement.approval_kind = ApprovalKind::Change;
        let err = parse_err(&statement);
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("succeeds"), "{}", err.message);
    }

    #[test]
    fn non_hex_digests_are_rejected() {
        for mutate in [
            |s: &mut ApprovalStatement| s.surface_sha256 = "z".repeat(64),
            |s: &mut ApprovalStatement| s.policy_sha256 = digest("policy").to_uppercase(),
            |s: &mut ApprovalStatement| s.surface_sha256 = "ab".into(),
        ] {
            let mut statement = baseline();
            mutate(&mut statement);
            assert_eq!(parse_err(&statement).code, ErrorCode::ApprovalEvidenceInvalid);
        }
    }

    #[test]
    fn zero_sequence_is_rejected() {
        let mut statement = baseline();
        statement.sequence = 0;
        assert_eq!(parse_err(&statement).code, ErrorCode::ApprovalEvidenceInvalid);
    }

    #[test]
    fn build_statement_numbers_baseline_and_change() {
        let first = baseline();
        assert_eq!(first.approval_kind, ApprovalKind::Baseline);
        assert_eq!(first.sequence, 1);
        assert!(first.previous_surface_sha256.is_none());

        let second = build_statement(
            "sg-aaaa",
            &digest("policy"),
            &digest("surface-2"),
            Some(&first),
            None,
        );
        assert_eq!(second.approval_kind, ApprovalKind::Change);
        assert_eq!(second.sequence, 2);
        assert_eq!(second.previous_surface_sha256.as_deref(), Some(first.surface_sha256.as_str()));

        let third = build_statement("sg-aaaa", &digest("policy"), &digest("s3"), Some(&second), None);
        assert_eq!(third.sequence, 3);
        assert_eq!(third.previous_surface_sha256.as_deref(), Some(second.surface_sha256.as_str()));
    }

    /// Approval for one repository must not satisfy another.
    ///
    /// The repository identity is inside the signed bytes, so the two statements
    /// cannot share a signature. Verification also compares `repository_id`
    /// against the local repository, which lives in `verify`.
    #[test]
    fn statements_for_different_repositories_sign_different_bytes() {
        let a = build_statement("sg-aaaa", &digest("policy"), &digest("surface"), None, None);
        let b = build_statement("sg-bbbb", &digest("policy"), &digest("surface"), None, None);
        assert_ne!(canonical(&a), canonical(&b));
        assert_ne!(sha256_hex(&canonical(&a)), sha256_hex(&canonical(&b)));
    }

    fn approved_fixture(root: &std::path::Path) -> (RepoPaths, Vec<u8>, Vec<u8>) {
        let paths = RepoPaths::new(root);
        let surface = Surface::empty(crate::canonical::NORMALIZATION_VERSION);
        let (surface_bytes, surface_digest) = surface.canonicalize().unwrap();
        let statement =
            build_statement("sg-aaaa", &digest("policy"), &surface_digest, None, None);
        let statement_bytes = canonical(&statement);
        (paths, surface_bytes, statement_bytes)
    }

    #[test]
    fn load_returns_none_for_an_empty_repository() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        assert!(ApprovedState::load(&paths).unwrap().is_none());
        std::fs::create_dir_all(paths.approved_dir()).unwrap();
        assert!(ApprovedState::load(&paths).unwrap().is_none());
    }

    #[test]
    fn store_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, surface_bytes, statement_bytes) = approved_fixture(dir.path());
        ApprovedState::store(&paths, &surface_bytes, &statement_bytes, b"sig").unwrap();

        assert!(paths.approved_surface().is_file());
        assert!(paths.statement().is_file());
        assert!(paths.signature().is_file());

        let state = ApprovedState::load(&paths).unwrap().unwrap();
        assert_eq!(state.surface_bytes, surface_bytes);
        assert_eq!(state.statement_bytes, statement_bytes);
        assert_eq!(state.signature, b"sig");
        assert_eq!(state.surface_digest(), state.statement.surface_sha256);
    }

    #[test]
    fn a_partial_set_is_not_no_baseline() {
        for removed in ["surface.json", "statement.json", "statement.event.json"] {
            let dir = tempfile::tempdir().unwrap();
            let (paths, surface_bytes, statement_bytes) = approved_fixture(dir.path());
            ApprovedState::store(&paths, &surface_bytes, &statement_bytes, b"sig").unwrap();
            std::fs::remove_file(paths.approved_dir().join(removed)).unwrap();

            let err = ApprovedState::load(&paths).unwrap_err();
            assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
            assert!(err.message.contains(removed), "{}", err.message);
        }
    }

    #[test]
    fn edited_surface_no_longer_matches_the_signed_digest() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, surface_bytes, statement_bytes) = approved_fixture(dir.path());
        ApprovedState::store(&paths, &surface_bytes, &statement_bytes, b"sig").unwrap();

        let mut surface: Surface = serde_json::from_slice(&surface_bytes).unwrap();
        surface.normalization_version += 1;
        let edited = to_canonical_bytes(&surface).unwrap();
        assert_ne!(edited, surface_bytes);
        std::fs::write(paths.approved_surface(), &edited).unwrap();

        let err = ApprovedState::load(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("modified since it was signed"), "{}", err.message);
    }

    #[test]
    fn non_canonical_stored_surface_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let (paths, surface_bytes, _) = approved_fixture(dir.path());
        // Re-hash the statement over the pretty bytes so only canonicality fails.
        let pretty = serde_json::to_vec_pretty(
            &serde_json::from_slice::<Surface>(&surface_bytes).unwrap(),
        )
        .unwrap();
        let statement =
            build_statement("sg-aaaa", &digest("policy"), &sha256_hex(&pretty), None, None);
        ApprovedState::store(&paths, &pretty, &canonical(&statement), b"sig").unwrap();

        let err = ApprovedState::load(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("not canonical"), "{}", err.message);
    }

    fn surface_node(key: &str) -> crate::symbol::CanonicalNode {
        use crate::symbol::{Origin, Shape, SymbolKey, SymbolKind, Visibility};
        let key = SymbolKey::new(key);
        crate::symbol::CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent().filter(|p| !p.as_str().ends_with("::")),
            name: key.as_str().rsplit(':').next().unwrap_or("x").to_string(),
            key,
            kind: SymbolKind::Struct,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A thing.".into()),
            extended_documentation: None,
            examples: Vec::new(),
            doc_links: Vec::new(),
            shape: Shape::default(),
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    /// Store a surface exactly as given, with a statement that matches its bytes.
    fn store_surface_verbatim(paths: &RepoPaths, surface: &Surface) {
        let surface_bytes = to_canonical_bytes(surface).unwrap();
        let statement = build_statement(
            "sg-aaaa",
            &digest("policy"),
            &sha256_hex(&surface_bytes),
            None,
            None,
        );
        ApprovedState::store(paths, &surface_bytes, &canonical(&statement), b"sig").unwrap();
    }

    /// Canonical JSON sorts object members, not array entries, so a reordered
    /// `nodes` array survives both the digest check and the canonicality check.
    /// Nothing but `Surface::validate` sees it, and every `get` then misses.
    #[test]
    fn a_reordered_approved_surface_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let mut surface = Surface::new(
            crate::canonical::NORMALIZATION_VERSION,
            vec![
                surface_node("rust::struct:A"),
                surface_node("rust::struct:B"),
                surface_node("rust::struct:C"),
            ],
        );
        surface.nodes.reverse();
        store_surface_verbatim(&paths, &surface);

        let err = ApprovedState::load(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("canonical key order"), "{}", err.message);
    }

    #[test]
    fn a_duplicated_node_in_the_approved_surface_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let mut surface = Surface::new(
            crate::canonical::NORMALIZATION_VERSION,
            vec![surface_node("rust::struct:A")],
        );
        surface.nodes.push(surface.nodes[0].clone());
        store_surface_verbatim(&paths, &surface);

        let err = ApprovedState::load(&paths).unwrap_err();
        assert_eq!(err.code, ErrorCode::ApprovalEvidenceInvalid);
        assert!(err.message.contains("more than once"), "{}", err.message);
    }

    #[test]
    fn a_well_formed_approved_surface_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let surface = Surface::new(
            crate::canonical::NORMALIZATION_VERSION,
            vec![surface_node("rust::struct:B"), surface_node("rust::struct:A")],
        );
        store_surface_verbatim(&paths, &surface);
        let state = ApprovedState::load(&paths).unwrap().unwrap();
        assert_eq!(state.surface.len(), 2);
    }

    #[test]
    fn describe_never_slices_through_a_character() {
        // `describe` has no callers that guarantee `check_digest` ran first, and
        // byte offset 12 lands inside a `\u{e9}` here, which the old slice split.
        let mut statement = baseline();
        statement.surface_sha256 = format!("a{}", "\u{e9}".repeat(20));
        let described = statement.describe();
        // Twelve characters, not twelve bytes, and no panic on the boundary.
        assert!(described.contains(&format!("surface a{}", "\u{e9}".repeat(11))), "{described}");
        assert!(!described.contains(&format!("a{}", "\u{e9}".repeat(12))), "{described}");
    }
}
