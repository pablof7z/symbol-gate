//! Verification: for each symbol, is there a trusted signature over its
//! declaration as it stands right now?
//!
//! That question is the whole product, and this module is the only thing that
//! answers it. Everything it needs is a clone of the repository and a public key
//! from outside it — no server, no session, no sequence number, no review state,
//! and no trust in whatever wrote the files under `.symbol-gate/`.
//!
//! # Approval is derived, never recorded
//!
//! Nothing stores "this symbol was approved". A symbol is approved when a
//! trusted key has signed **exactly** the text this build renders for it today.
//! Two consequences fall straight out and are worth stating, because most of
//! what this file used to contain existed to work around not having them:
//!
//! - A declaration nobody has touched keeps its approval across any number of
//!   rescans, with no further action, because the bytes are the same.
//! - A declaration that changed by one character loses its approval, and only
//!   its own. Every other symbol in the same event is unaffected — an event is a
//!   container, never a unit of validity.
//!
//! # What a valid signature does and does not prove
//!
//! It proves that whoever holds the trusted private key signed this exact
//! declaration text. It says nothing about who they are, how carefully they
//! read, or whether the declaration is any good. It also says nothing about
//! *where* they signed it: there is no repository binding, so the same
//! declaration text approved once is approved wherever it appears. That is what
//! the signature actually establishes, and claiming more would be a lie.
//!
//! # Rollback
//!
//! Reverting a declaration to any previously signed form makes that older
//! signature verify again, and nothing here notices. This is a deliberate
//! consequence of the rule — if the signature matches the declaration, the
//! declaration is one a trusted key approved — and not an oversight.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::approval::{ApprovalStore, StoredApproval};
use crate::declaration::{declaration_in, hosts_member, symbol_path};
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::policy::{Policy, ReviewablePolicy};
use crate::signing::{SignatureCheck, TrustedKeys};
use crate::store::{RepoPaths, UserPaths};
use crate::surface::Surface;
use crate::symbol::{CanonicalNode, SymbolKey};

/// Schema version of the verification result document.
pub const VERIFY_SCHEMA_VERSION: u32 = 1;

/// Most `ErrorDetail::Symbol` entries attached to one failure.
///
/// A first run over an unapproved repository would otherwise produce an error
/// document larger than the repository; the elided count is still reported.
const MAX_UNAPPROVED_DETAILS: usize = 50;

/// A successful verification: every reviewable symbol is approved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationOutcome {
    /// Result schema version.
    pub schema_version: u32,
    /// The repository identity from the policy.
    pub repository_id: String,
    /// The policy digest a trusted key signed.
    pub policy_digest: String,
    /// How many symbols were checked and found approved.
    pub approved: usize,
    /// Which trusted keys signed, and where each key came from.
    pub signers: Vec<SignatureCheck>,
    /// Number of in-scope source files that were classified and indexed.
    pub covered_files: usize,
    /// Honest statement of what the signatures do and do not prove.
    pub proof_note: String,
}

/// The standard honest description of what a valid signature establishes.
pub const PROOF_NOTE: &str =
    "A trusted private key signed each of these declarations exactly as it now stands. \
This proves key possession, not that any particular person or account read them carefully. \
Reverting a declaration to a previously signed form makes that older signature valid again.";

/// One symbol with no trusted signature over its current declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnapprovedSymbol {
    /// The readable symbol path.
    pub symbol: String,
    /// Why no stored signature covers it.
    pub reason: UnapprovedReason,
}

/// Why a symbol is not approved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnapprovedReason {
    /// No event names this symbol at all: it has never been signed.
    NeverSigned,
    /// Events exist, but none covers the declaration as it now reads.
    DeclarationChanged,
    /// The declaration was signed, by a key nobody trusts.
    UntrustedSigner,
}

impl UnapprovedReason {
    /// One line a reader can act on.
    pub fn describe(self) -> &'static str {
        match self {
            UnapprovedReason::NeverSigned => "never signed",
            UnapprovedReason::DeclarationChanged => "the declaration changed since it was signed",
            UnapprovedReason::UntrustedSigner => "signed, but by a key that is not trusted",
        }
    }
}

/// Verify current source against the stored approval events and a trusted key.
///
/// # Trust boundary
///
/// `trusted` is supplied by the caller and is the only authority in play. This
/// function never reads a key, a key path, or a key fingerprint out of
/// `.symbol-gate/policy.toml` or any other repository file: the repository is
/// exactly what is under review, so anything it names about trust is worthless.
///
/// Two further conditions on `trusted` are enforced here rather than left to the
/// loader, so that no caller can reach this function having skipped them:
///
/// * the trust source must have been **named by the operator**, never picked up
///   by default from the user-local store — see
///   [`crate::signing::TrustedKeys::from_user_store`]; and
/// * the trust source must resolve **outside the repository under review** — see
///   [`crate::signing::TrustedKeys::ensure_outside_repository`].
///
/// Both are checked before the policy is read and long before any extractor
/// runs, so a repository can never spend our time, or run its own code, on
/// evidence we would have had no authority to believe.
///
/// # What this does not defend against
///
/// Symbol Gate does not sandbox extractors. Running [`crate::scan::scan`] — which
/// this does, and which `scan`, `status` and `serve` also do — executes the
/// repository's configured extractor commands as the invoking user, with that
/// user's full access to their own files. A hostile repository can therefore
/// rewrite user-local state: the trust store and the signer configuration. The
/// checks above keep that from deciding *this* verification, and every signature
/// is checked against a key read before any extractor starts.
///
/// # Freshness
///
/// The declarations compared against the signatures are always rebuilt by
/// [`crate::scan::scan`], which reruns every configured extractor. The
/// inspection-only scan sidecar under `.symbol-gate/work/` and any surface
/// document the repository provides are ignored as authority — they are
/// repository-controlled and could be made to agree with anything.
pub fn verify(paths: &RepoPaths, trusted: &TrustedKeys) -> Result<VerificationOutcome> {
    // 1. No external key means there is nothing to verify against. Checked first
    //    so that a repository can never spend our time on work whose result we
    //    would have no authority to believe.
    if trusted.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "no trusted key was supplied from outside repository authority; \
             pass --trusted-key <path>. \
             A key named by repository files carries no authority, because the \
             repository under review controls those files.",
        ));
    }

    // 1a. The operator must have named the trust source. Falling back to the
    //     user-local store would let a repository that was merely *scanned* once
    //     append its own key there and be believed forever after.
    trusted.ensure_named()?;

    // 1b. And that source must not live inside the repository under review.
    //     Naming a path is not the same as the path being outside our subject:
    //     `--trusted-key .symbol-gate/reviewer.pub`, or a SYMBOL_GATE_HOME
    //     relocated into the checkout, are both the repository choosing its own
    //     auditor. Checked before the policy is read, so it costs nothing.
    trusted.ensure_outside_repository(&paths.root)?;

    // 2. Policy. Absence is "not initialized", not an unclassified I/O failure.
    let policy_path = paths.policy();
    let policy = match Policy::load(&policy_path) {
        Ok(policy) => policy,
        Err(err) if err.code == ErrorCode::Io && !policy_path.exists() => {
            return Err(Error::new(
                ErrorCode::NotInitialized,
                format!("{} does not exist; run `symbol-gate init`", policy_path.display()),
            )
            .with_detail(ErrorDetail::File(policy_path.display().to_string())));
        }
        Err(err) => return Err(err),
    };

    // 3. The stored events. Reading them checks nothing — see `approval` — so a
    //    repository full of garbage costs a directory read and decides nothing.
    let store = ApprovalStore::load(paths)?;

    // 4. The policy is signed too, and it is checked before any extractor runs.
    //    It decides which symbols are reviewable at all: unsigned, an attacker
    //    edits it, symbols vanish from review, and this function would happily
    //    report that everything left is approved.
    let policy_digest = policy.digest()?;
    let policy_document = policy.document()?;
    let mut signers: Vec<SignatureCheck> = Vec::new();
    match trusted_signature(store.policy(), &policy_document, trusted) {
        Some(check) => signers.push(check),
        None => {
            return Err(Error::new(
                ErrorCode::PolicyChanged,
                format!(
                    "no trusted key has signed this extraction policy (digest {policy_digest}). \
                     The policy decides which symbols are reviewable at all, so an unsigned one \
                     could remove symbols from review without anything noticing. Approve it in \
                     the review application, or run `symbol-gate review` to sign it."
                ),
            )
            .with_detail(ErrorDetail::File(
                paths.relativize(&policy_path).unwrap_or_default(),
            )))
        }
    }

    // 5. Fresh extraction. Coverage and extraction failures propagate unchanged:
    //    a repository that cannot be fully indexed has not been verified.
    let scan_result = crate::scan::scan(paths, &policy)?;

    // 6. Every symbol must have an identity of its own. An approval is filed
    //    under a symbol path and found by looking one up, so two symbols
    //    sharing a path are one symbol as far as approval is concerned — and if
    //    their declarations also match, signing either approves both. That is
    //    "approval is per symbol" failing, so it fails the run rather than
    //    quietly approving something nobody read.
    let reviewable_nodes = reviewable(&scan_result.surface, &policy.reviewable);
    if let Some(error) = colliding_paths(&reviewable_nodes) {
        return Err(error);
    }

    // 7. The question, asked once per symbol.
    let mut approved = 0usize;
    let mut unapproved: Vec<UnapprovedSymbol> = Vec::new();
    for node in reviewable_nodes {
        let symbol = symbol_path(&node.key);
        let declaration = declaration_in(&scan_result.surface, node);
        let events = store.for_symbol(&symbol);

        match trusted_signature(events, &declaration, trusted) {
            Some(check) => {
                approved += 1;
                if !signers.iter().any(|seen| seen.fingerprint == check.fingerprint) {
                    signers.push(check);
                }
            }
            None => unapproved.push(UnapprovedSymbol {
                symbol,
                reason: why_not(events, &declaration, trusted),
            }),
        }
    }

    if !unapproved.is_empty() {
        return Err(unapproved_error(&unapproved, approved, &store));
    }

    Ok(VerificationOutcome {
        schema_version: VERIFY_SCHEMA_VERSION,
        repository_id: policy.repository_id,
        policy_digest,
        approved,
        // Deliberately not a name, an email, or an account: the outcome reports
        // key fingerprints and claims nothing about who held them.
        signers,
        covered_files: scan_result.coverage.files.len(),
        proof_note: PROOF_NOTE.to_string(),
    })
}

/// Every symbol a human is expected to approve on its own.
///
/// Excludes what the policy makes non-reviewable, and excludes anything that is
/// part of another declaration: a parameter, a variant and a field are rendered
/// inside their owner, so approving the owner covers them and asking for a
/// second signature would be approving one change twice.
pub fn reviewable<'a>(
    surface: &'a Surface,
    policy: &ReviewablePolicy,
) -> Vec<&'a CanonicalNode> {
    surface
        .nodes
        .iter()
        .filter(|node| policy.includes(node))
        .filter(|node| {
            node.parent_key
                .as_ref()
                .and_then(|parent| surface.get(parent))
                .is_none_or(|owner| !hosts_member(owner.kind, node.kind))
        })
        .collect()
}

/// The first pair of symbols that share a readable path, as an error.
///
/// `symbol_path` is derived from the canonical key, and the key is unique, so
/// this should be unreachable. It is checked anyway because the consequence of
/// being wrong is not a wrong answer but a *confidently wrong* one: `verify`
/// would report a symbol approved because a different symbol was signed. A
/// guard that never fires costs one pass over the surface; one that does fire
/// has caught the worst failure this program has.
fn colliding_paths(nodes: &[&CanonicalNode]) -> Option<Error> {
    let mut seen: BTreeMap<String, &SymbolKey> = BTreeMap::new();
    for node in nodes {
        let path = symbol_path(&node.key);
        if let Some(first) = seen.insert(path.clone(), &node.key) {
            return Some(
                Error::new(
                    ErrorCode::Malformed,
                    format!(
                        "two declarations share the symbol path `{path}`, so an approval of                          one would be read as an approval of the other: `{}` and `{}`.                          Nothing was verified.",
                        first.as_str(),
                        node.key.as_str()
                    ),
                )
                .with_detail(ErrorDetail::Symbol(path)),
            );
        }
    }
    None
}

/// The first stored event that is a trusted signature over exactly `content`.
///
/// Byte equality, and nothing looser. A declaration that differs by one
/// character is a different declaration, which is the entire mechanism.
fn trusted_signature(
    events: &[StoredApproval],
    content: &str,
    trusted: &TrustedKeys,
) -> Option<SignatureCheck> {
    events
        .iter()
        .filter(|stored| stored.event.content == content)
        .find_map(|stored| crate::signing::verify_event(&stored.event, trusted).ok())
}

/// Why nothing covered this declaration, for a message a reader can act on.
///
/// Diagnosis only. Every branch means "not approved"; they differ in what the
/// reader should do next, which is the difference between "sign it" and "your
/// trusted key set is wrong".
fn why_not(
    events: &[StoredApproval],
    content: &str,
    trusted: &TrustedKeys,
) -> UnapprovedReason {
    if events.is_empty() {
        return UnapprovedReason::NeverSigned;
    }
    let matching: Vec<&StoredApproval> =
        events.iter().filter(|stored| stored.event.content == content).collect();
    if matching.is_empty() {
        return UnapprovedReason::DeclarationChanged;
    }
    // The text was signed. Either the key is not trusted, or the signature does
    // not verify at all; both leave the reader with the same next move, which is
    // to look at who signed it.
    let _ = trusted;
    UnapprovedReason::UntrustedSigner
}

/// Build the failure that names the symbols nothing covers.
fn unapproved_error(
    unapproved: &[UnapprovedSymbol],
    approved: usize,
    store: &ApprovalStore,
) -> Error {
    let shown: Vec<&UnapprovedSymbol> = unapproved.iter().take(MAX_UNAPPROVED_DETAILS).collect();
    let elided = unapproved.len().saturating_sub(shown.len());

    let mut message = format!(
        "{} symbol(s) have no trusted signature over their current declaration ({approved} do). \
         Review and sign them: {}",
        unapproved.len(),
        shown
            .iter()
            .map(|u| format!("{} ({})", u.symbol, u.reason.describe()))
            .collect::<Vec<_>>()
            .join("; ")
    );
    if elided > 0 {
        message.push_str(&format!("; and {elided} more"));
    }
    if !store.unreadable().is_empty() {
        // Worth saying: a damaged event file is a plausible explanation for a
        // symbol that should have been covered and is not.
        message.push_str(&format!(
            ". {} stored event file(s) could not be read",
            store.unreadable().len()
        ));
    }

    Error::new(ErrorCode::SurfaceMismatch, message)
        .with_details(shown.iter().map(|u| ErrorDetail::Symbol(u.symbol.clone())))
        .with_details(crate::approval::unreadable_detail(store))
}

/// Load the trusted keys verification will accept approvals from.
///
/// `explicit` is the path the operator named on this invocation. When there is
/// none, `use_user_store` decides: `true` reads the user-local trust store
/// because the operator asked for it by other means, and `false` — the default a
/// caller should prefer — refuses rather than picking a trust root on the
/// operator's behalf.
///
/// Every source is checked against `paths` before it is returned, so a key file
/// inside the repository under review is refused here as well as in [`verify`].
///
/// # Trust boundary
///
/// Repository *files* are never consulted: there is deliberately no policy field
/// or convention by which `.symbol-gate/` can name the key that will be used to
/// check it. That alone is not enough, because a repository does not have to
/// name the key — it can name, or relocate, the *directory the key is read
/// from*. `SYMBOL_GATE_HOME` is an ordinary environment variable, and whoever
/// writes the CI configuration sets it; a checkout can carry its own
/// `trusted_keys` and point Symbol Gate at it without ever mentioning a key.
/// So the containment check is on the resolved path, not on where the path came
/// from. A repository that could choose its own auditor is not audited.
pub fn load_trusted_keys(
    paths: &RepoPaths,
    explicit: Option<&Path>,
    user: &UserPaths,
    use_user_store: bool,
) -> Result<TrustedKeys> {
    let keys = match explicit {
        Some(path) => {
            if !path.exists() {
                return Err(Error::new(
                    ErrorCode::TrustedKeyMissing,
                    format!("trusted key file {} does not exist", path.display()),
                )
                .with_detail(ErrorDetail::File(path.display().to_string())));
            }
            TrustedKeys::from_path(path)?
        }
        None if use_user_store => {
            let store = user.trust_store();
            if !store.exists() {
                return Err(Error::new(
                    ErrorCode::TrustedKeyMissing,
                    format!(
                        "the user trust store {} was requested but does not exist; \
                         add a key with `symbol-gate trust add` or pass --trusted-key <path>",
                        store.display()
                    ),
                )
                .with_detail(ErrorDetail::File(store.display().to_string())));
            }
            // Named, because the operator asked for this store rather than
            // Symbol Gate reaching for it unprompted.
            TrustedKeys::from_named_user_store(user)?
        }
        None => {
            return Err(Error::new(
                ErrorCode::TrustedKeyMissing,
                format!(
                    "no trusted key was named. The user-local trust store at {} is not consulted \
                     by default: running any Symbol Gate command on a repository executes that \
                     repository's configured extractors as you, so a repository you have scanned \
                     could have added a key to it. Pass `--trusted-key <path>` to name the key \
                     you mean.",
                    user.trust_store().display()
                ),
            )
            .with_detail(ErrorDetail::File(user.trust_store().display().to_string())));
        }
    };

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "the named trust source contains no usable public keys; \
             pass --trusted-key <path> naming a file that holds one",
        ));
    }
    keys.ensure_named()?;
    keys.ensure_outside_repository(&paths.root)?;
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::{append, POLICY_TAG};
    use crate::canonical::NORMALIZATION_VERSION;
    use crate::nostr::{Event, UnsignedEvent};
    use crate::symbol::{Origin, Shape, ShapeForm, SymbolKey, SymbolKind, Visibility};
    use k256::schnorr::SigningKey;

    fn key(seed: u8) -> SigningKey {
        let mut bytes = [seed; 32];
        bytes[0] = 0x01;
        SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    fn sign_with(signing: &SigningKey, tag: &str, value: &str, content: &str) -> Event {
        let pubkey = hex::encode(signing.verifying_key().to_bytes());
        let mut unsigned = UnsignedEvent::approval(value, content, 1_735_689_600);
        unsigned.tags = vec![vec![tag.to_string(), value.to_string()]];
        let id = unsigned.id_for(&pubkey);
        let sig = signing.sign_raw(&hex::decode(&id).unwrap(), &[0u8; 32]).unwrap();
        Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags,
            content: content.to_string(),
            sig: hex::encode(sig.to_bytes()),
        }
    }

    fn node(key: &str, kind: SymbolKind, form: ShapeForm) -> CanonicalNode {
        let key = SymbolKey::new(key);
        let name = key
            .as_str()
            .rsplit('/')
            .next()
            .and_then(|s| s.split_once(':'))
            .map(|(_, n)| n.to_string())
            .unwrap_or_default();
        CanonicalNode {
            language: "rust".into(),
            parent_key: key.parent().filter(|p| !p.as_str().ends_with("::")),
            key,
            name,
            kind,
            disambiguator: None,
            position_within_parent: None,
            visibility: Visibility::Public,
            summary: Some("A summary that is not part of the declaration.".into()),
            extended_documentation: None,
            doc_links: Vec::new(),
            shape: Shape { form, ..Shape::default() },
            resolved_type_references: Vec::new(),
            labels: Vec::new(),
            origin: Origin::SourceAuthored,
        }
    }

    fn surface(nodes: Vec<CanonicalNode>) -> Surface {
        Surface::new(NORMALIZATION_VERSION, nodes)
    }

    /// A field is part of its struct's declaration, so it is never its own
    /// review work — approving the struct covers it.
    #[test]
    fn a_field_is_not_separately_reviewable() {
        let policy = ReviewablePolicy::default();
        let s = surface(vec![
            node("rust::pkg:a/struct:S", SymbolKind::Struct, ShapeForm::TypeDecl),
            node("rust::pkg:a/struct:S/field:x", SymbolKind::Field, ShapeForm::DataMember),
        ]);
        let keys: Vec<&str> = reviewable(&s, &policy).iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a/struct:S"]);
    }

    /// The same for a parameter and a variant, which the policy also excludes by
    /// kind — the two rules agree rather than one covering for the other.
    #[test]
    fn parameters_and_variants_are_not_separately_reviewable() {
        let policy = ReviewablePolicy::default();
        let s = surface(vec![
            node("rust::pkg:a/fn:f", SymbolKind::Function, ShapeForm::Callable),
            node("rust::pkg:a/fn:f/param:p", SymbolKind::Parameter, ShapeForm::ParameterDecl),
            node("rust::pkg:a/enum:E", SymbolKind::Enum, ShapeForm::TypeDecl),
            node("rust::pkg:a/enum:E/variant:V", SymbolKind::EnumVariant, ShapeForm::Variant),
        ]);
        let keys: Vec<&str> = reviewable(&s, &policy).iter().map(|n| n.key.as_str()).collect();
        assert_eq!(keys, vec!["rust::pkg:a/enum:E", "rust::pkg:a/fn:f"]);
    }

    #[test]
    fn a_trusted_signature_over_the_exact_declaration_approves_it() {
        let signing = key(7);
        let trusted = TrustedKeys::for_test(&[signing.verifying_key()]);
        let events = vec![StoredApproval {
            subject: "a::S".into(),
            event: sign_with(&signing, "symbol", "a::S", "pub struct S;"),
            file: "f.json".into(),
        }];
        assert!(trusted_signature(&events, "pub struct S;", &trusted).is_some());
    }

    /// One character, and the signature covers nothing.
    #[test]
    fn a_changed_declaration_is_no_longer_covered() {
        let signing = key(9);
        let trusted = TrustedKeys::for_test(&[signing.verifying_key()]);
        let events = vec![StoredApproval {
            subject: "a::S".into(),
            event: sign_with(&signing, "symbol", "a::S", "pub struct S;"),
            file: "f.json".into(),
        }];
        assert!(trusted_signature(&events, "pub struct S(u8);", &trusted).is_none());
        assert_eq!(
            why_not(&events, "pub struct S(u8);", &trusted),
            UnapprovedReason::DeclarationChanged
        );
    }

    #[test]
    fn a_signature_from_an_untrusted_key_approves_nothing() {
        let signing = key(11);
        let other = key(13);
        let trusted = TrustedKeys::for_test(&[other.verifying_key()]);
        let events = vec![StoredApproval {
            subject: "a::S".into(),
            event: sign_with(&signing, "symbol", "a::S", "pub struct S;"),
            file: "f.json".into(),
        }];
        assert!(trusted_signature(&events, "pub struct S;", &trusted).is_none());
        assert_eq!(
            why_not(&events, "pub struct S;", &trusted),
            UnapprovedReason::UntrustedSigner
        );
    }

    #[test]
    fn a_symbol_nobody_ever_signed_says_so() {
        let trusted = TrustedKeys::for_test(&[key(3).verifying_key()]);
        assert_eq!(why_not(&[], "pub struct S;", &trusted), UnapprovedReason::NeverSigned);
    }

    /// An event is a container, not a unit: one symbol losing its approval must
    /// leave every other symbol's alone.
    #[test]
    fn one_changed_symbol_never_disturbs_another() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let signing = key(17);
        let trusted = TrustedKeys::for_test(&[signing.verifying_key()]);

        append(&paths, &sign_with(&signing, "symbol", "a::One", "pub struct One;")).unwrap();
        append(&paths, &sign_with(&signing, "symbol", "a::Two", "pub struct Two;")).unwrap();
        let store = ApprovalStore::load(&paths).unwrap();

        // `One` was edited; `Two` was not.
        assert!(trusted_signature(store.for_symbol("a::One"), "pub struct One(u8);", &trusted)
            .is_none());
        assert!(
            trusted_signature(store.for_symbol("a::Two"), "pub struct Two;", &trusted).is_some(),
            "an untouched symbol lost its approval"
        );
    }

    /// Re-signing after an edit approves the new text without disturbing the
    /// old, so a revert is still covered — the documented rollback consequence.
    #[test]
    fn an_earlier_signature_still_covers_the_text_it_signed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let signing = key(19);
        let trusted = TrustedKeys::for_test(&[signing.verifying_key()]);

        append(&paths, &sign_with(&signing, "symbol", "a::S", "pub struct S;")).unwrap();
        append(&paths, &sign_with(&signing, "symbol", "a::S", "pub struct S(u8);")).unwrap();
        let store = ApprovalStore::load(&paths).unwrap();

        for text in ["pub struct S;", "pub struct S(u8);"] {
            assert!(
                trusted_signature(store.for_symbol("a::S"), text, &trusted).is_some(),
                "{text}"
            );
        }
    }

    #[test]
    fn the_policy_digest_must_itself_be_signed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        let signing = key(23);
        let trusted = TrustedKeys::for_test(&[signing.verifying_key()]);

        append(&paths, &sign_with(&signing, POLICY_TAG, "digest-abc", "{}")).unwrap();
        let store = ApprovalStore::load(&paths).unwrap();

        assert!(trusted_signature(store.policy(), "{}", &trusted).is_some());
        // A different policy document is a different content, so it is not.
        assert!(trusted_signature(store.policy(), "{\"changed\":true}", &trusted).is_none());
    }

    #[test]
    fn the_failure_names_the_symbols_and_counts_what_it_elides() {
        let store = ApprovalStore::default();
        let many: Vec<UnapprovedSymbol> = (0..MAX_UNAPPROVED_DETAILS + 10)
            .map(|i| UnapprovedSymbol {
                symbol: format!("a::S{i}"),
                reason: UnapprovedReason::NeverSigned,
            })
            .collect();
        let err = unapproved_error(&many, 3, &store);
        assert_eq!(err.code, ErrorCode::SurfaceMismatch);
        assert!(err.message.contains("and 10 more"), "{}", err.message);
        assert_eq!(err.details.len(), MAX_UNAPPROVED_DETAILS);
    }
}
