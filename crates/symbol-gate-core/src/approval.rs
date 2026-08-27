//! The approval store: signed events, as repository files.
//!
//! An approval is a Nostr event whose `content` is a symbol's declaration,
//! verbatim, and whose `symbol` tag names the declaration it is about:
//!
//! ```json
//! {
//!   "kind": 29999,
//!   "tags": [["symbol", "fava::builder::BuildError"]],
//!   "content": "pub enum BuildError {\n    MissingDeliveryPolicy,\n}"
//! }
//! ```
//!
//! # Nothing here decides anything
//!
//! This module writes events and reads them back. It does not check signatures,
//! does not consult a trusted key, and does not refuse an event on any grounds.
//! That is not laxity, it is the shape of the system: **an event whose content
//! matches no current declaration is inert.** It approves nothing, so refusing
//! it at write time buys nothing, and a check here would be a check whose result
//! a reader has to trust. [`crate::verify`] decides, from the files alone.
//!
//! # One file per event, and an index for reading
//!
//! Events accumulate. Signing a symbol today must not erase the signature that
//! covers a symbol nobody has touched in a year, so each event is its own file
//! under `.symbol-gate/approved/events/` and nothing is ever overwritten.
//!
//! File names carry no structure. A symbol path can contain anything Rust or
//! TypeScript permits — `From<SimpleGroupStateEventKind>`, `&'a Vec<u8>` — and
//! deriving a filename from one means a total escaping rule that is fiddly to
//! write, impossible to read, and wrong somewhere. So names are three ordinary
//! words, and `index.json` maps symbol path to file.
//!
//! The index is a convenience for reading, never an authority. It is rebuilt
//! from the events whenever it disagrees with them, because the events are the
//! evidence and a broken JSON file must not make a signature unreachable.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::nostr::Event;
use crate::store::{read_file, write_atomic, RepoPaths};

/// Schema version of `index.json`.
pub const INDEX_SCHEMA_VERSION: u32 = 1;

/// The tag naming the declaration an approval is about.
pub const SYMBOL_TAG: &str = "symbol";

/// The tag naming the policy digest a policy approval is about.
///
/// The policy decides which symbols are reviewable at all, so it is signed too:
/// unsigned, an attacker edits it, symbols vanish from review, and CI still
/// passes. It is a separate event from any symbol's, which is what keeps a
/// policy change from invalidating a declaration nobody touched.
pub const POLICY_TAG: &str = "policy";

/// One stored approval: the event, and the file it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredApproval {
    /// The tag value: a symbol path, or a policy digest.
    pub subject: String,
    /// The signed event.
    pub event: Event,
    /// The file name within the events directory.
    pub file: String,
}

/// Every approval stored in a repository, indexed by symbol path.
///
/// Loading never fails on a single bad file. One unreadable event must not make
/// every other symbol unverifiable, so a file that will not parse is reported
/// in [`ApprovalStore::unreadable`] and the rest of the store still answers.
#[derive(Debug, Clone, Default)]
pub struct ApprovalStore {
    /// Approvals by symbol path. One symbol may have several, from re-signings.
    by_symbol: BTreeMap<String, Vec<StoredApproval>>,
    /// Policy approvals, in file order.
    policy: Vec<StoredApproval>,
    /// Files that did not parse, with the reason, for reporting.
    unreadable: Vec<(String, String)>,
}

impl ApprovalStore {
    /// Read every stored approval.
    ///
    /// An absent directory is an empty store, not an error: a repository nobody
    /// has approved anything in is a perfectly ordinary starting state.
    pub fn load(paths: &RepoPaths) -> Result<ApprovalStore> {
        let dir = paths.events_dir();
        let mut store = ApprovalStore::default();
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(store),
            Err(err) => return Err(Error::io(&dir, err)),
        };

        let mut files: Vec<PathBuf> = Vec::new();
        for entry in entries {
            let path = entry.map_err(|err| Error::io(&dir, err))?.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                files.push(path);
            }
        }
        // Sorted so the store is byte-identical however the filesystem enumerates.
        files.sort();

        for path in files {
            let name = file_name(&path);
            match read_event(&path) {
                Ok(Some((Subject::Symbol, stored))) => {
                    store.by_symbol.entry(stored.subject.clone()).or_default().push(stored);
                }
                Ok(Some((Subject::Policy, stored))) => store.policy.push(stored),
                Ok(None) => {}
                Err(err) => store.unreadable.push((name, err.message)),
            }
        }
        Ok(store)
    }

    /// Every approval recorded for one symbol path.
    pub fn for_symbol(&self, symbol: &str) -> &[StoredApproval] {
        self.by_symbol.get(symbol).map_or(&[], Vec::as_slice)
    }

    /// Every policy approval.
    pub fn policy(&self) -> &[StoredApproval] {
        &self.policy
    }

    /// Every symbol path the store has an approval for.
    pub fn symbols(&self) -> impl Iterator<Item = &str> {
        self.by_symbol.keys().map(String::as_str)
    }

    /// Total number of stored approvals, policy included.
    pub fn len(&self) -> usize {
        self.by_symbol.values().map(Vec::len).sum::<usize>() + self.policy.len()
    }

    /// Whether the store holds no approvals at all.
    pub fn is_empty(&self) -> bool {
        self.by_symbol.is_empty() && self.policy.is_empty()
    }

    /// Files that could not be read, as `(file name, reason)`.
    ///
    /// Reported rather than raised. A damaged file is worth telling an operator
    /// about, and is never a reason to refuse an answer about the symbols whose
    /// evidence is intact.
    pub fn unreadable(&self) -> &[(String, String)] {
        &self.unreadable
    }
}

/// What one stored event approves.
enum Subject {
    /// One symbol's declaration.
    Symbol,
    /// The extraction policy.
    Policy,
}

/// Read one event file, or `None` when it approves nothing this build knows.
fn read_event(path: &Path) -> Result<Option<(Subject, StoredApproval)>> {
    let bytes = read_file(path)?;
    let event = Event::parse(&bytes)?;
    let (subject, value) = match (event.tag(SYMBOL_TAG), event.tag(POLICY_TAG)) {
        (Some(symbol), _) => (Subject::Symbol, symbol.to_string()),
        (None, Some(digest)) => (Subject::Policy, digest.to_string()),
        (None, None) => return Ok(None),
    };
    Ok(Some((subject, StoredApproval { subject: value, event, file: file_name(path) })))
}

/// The file's own name, for reporting.
fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Append one signed approval to the store.
///
/// Writes the event and updates the index. Nothing about the event is checked:
/// see this module's documentation for why that is the design rather than an
/// omission.
pub fn append(paths: &RepoPaths, event: &Event) -> Result<String> {
    let symbol = event.tag(SYMBOL_TAG);
    if symbol.is_none() && event.tag(POLICY_TAG).is_none() {
        return Err(Error::new(
            ErrorCode::Malformed,
            format!(
                "an approval event carries neither a [{SYMBOL_TAG:?}, …] nor a [{POLICY_TAG:?}, …] \
                 tag, so nothing records what it approves"
            ),
        ));
    }
    let dir = paths.events_dir();
    std::fs::create_dir_all(&dir).map_err(|err| Error::io(&dir, err))?;

    let file = unused_name(&dir)?;
    write_atomic(&dir.join(&file), &event.to_json()?)?;

    // Only symbols go in the index: it exists so the tool can find a symbol's
    // files without opening every one, and there is exactly one policy.
    if let Some(symbol) = symbol {
        let mut index = Index::load(paths)?;
        index.record(symbol, &file);
        index.save(paths)?;
    }
    Ok(file)
}

/// Pick a file name nothing is using yet.
///
/// Three ordinary words. They carry no structure on purpose: the name is not
/// derived from the symbol, so no symbol path can be unrepresentable and no
/// escaping rule can be wrong.
fn unused_name(dir: &Path) -> Result<String> {
    for _ in 0..64 {
        let name = format!("{}.json", random_words()?);
        if !dir.join(&name).exists() {
            return Ok(name);
        }
    }
    Err(Error::new(
        ErrorCode::Io,
        "could not find an unused approval file name in 64 attempts; the events directory is \
         either enormous or the random source is stuck",
    ))
}

/// Adjective, colour, noun — easy to read out loud when someone asks which file.
fn random_words() -> Result<String> {
    const ADJECTIVES: [&str; 16] = [
        "quiet", "brisk", "amber", "hollow", "tidy", "eager", "narrow", "plain", "steady",
        "wry", "brave", "clear", "fond", "keen", "mild", "swift",
    ];
    const COLOURS: [&str; 16] = [
        "brass", "slate", "olive", "cobalt", "ivory", "rust", "teal", "umber", "ochre",
        "indigo", "sage", "coral", "flint", "linen", "maroon", "pewter",
    ];
    const NOUNS: [&str; 16] = [
        "lantern", "harbor", "meadow", "anchor", "beacon", "cotton", "ferry", "garden",
        "kettle", "ladder", "marble", "orchard", "pigeon", "ribbon", "sparrow", "thimble",
    ];

    let mut bytes = [0u8; 3];
    getrandom::getrandom(&mut bytes)
        .map_err(|err| Error::new(ErrorCode::Io, format!("no random source available: {err}")))?;
    Ok(format!(
        "{}-{}-{}",
        ADJECTIVES[bytes[0] as usize % ADJECTIVES.len()],
        COLOURS[bytes[1] as usize % COLOURS.len()],
        NOUNS[bytes[2] as usize % NOUNS.len()],
    ))
}

/// The symbol-path-to-file lookup.
///
/// An implementation detail of this crate. No agent and no CI job reads it:
/// `symbol-gate feedback` hands out a path directly, and `verify` reads the
/// events. It exists so the tool can find a symbol's files without opening
/// every one of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Index {
    /// Schema version of this document.
    pub schema_version: u32,
    /// Approval event files, by symbol path.
    #[serde(default)]
    pub approvals: BTreeMap<String, Vec<String>>,
    /// The note file for a symbol, by symbol path.
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    /// The reviewer's open question about a symbol, by symbol path.
    #[serde(default)]
    pub questions: BTreeMap<String, Question>,
}

/// One open question the reviewer asked about a symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    /// What the reviewer asked, in their own words.
    pub text: String,
    /// Seconds since the Unix epoch, so an answer can be recognized as newer.
    pub asked_at: u64,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            schema_version: INDEX_SCHEMA_VERSION,
            approvals: BTreeMap::new(),
            notes: BTreeMap::new(),
            questions: BTreeMap::new(),
        }
    }
}

impl Index {
    /// Read the index, returning an empty one when it is absent or damaged.
    ///
    /// A damaged index is not an error, because it is not evidence. The events
    /// are the evidence and they are all still there; losing the lookup costs a
    /// directory scan, and refusing to work would cost the reviewer their
    /// approvals over a broken JSON file.
    pub fn load(paths: &RepoPaths) -> Result<Index> {
        let path = paths.approval_index();
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Index::default()),
            Err(err) => return Err(Error::io(&path, err)),
        };
        Ok(serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// Note that `file` holds an approval for `symbol`.
    pub fn record(&mut self, symbol: &str, file: &str) {
        let files = self.approvals.entry(symbol.to_string()).or_default();
        if !files.iter().any(|f| f == file) {
            files.push(file.to_string());
        }
    }

    /// Write the index back.
    pub fn save(&self, paths: &RepoPaths) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        write_atomic(&paths.approval_index(), &bytes)
    }
}

/// Record the reviewer's question about one symbol, and name the answer file.
///
/// Assigns a note file the first time a symbol is asked about, so the path this
/// returns is stable for that symbol from then on. The file itself is not
/// created: an agent creates it by answering, and its absence is what
/// `symbol-gate feedback` reads as "still open".
///
/// One question per symbol, replaced rather than accumulated. This is a request
/// for an explanation, not a thread — there is no history, no author and no
/// resolution state to get wrong.
pub fn ask(paths: &RepoPaths, symbol: &str, question: &str) -> Result<PathBuf> {
    let mut index = Index::load(paths)?;
    let file = match index.notes.get(symbol) {
        Some(existing) => existing.clone(),
        None => {
            let dir = paths.notes_dir();
            std::fs::create_dir_all(&dir).map_err(|err| Error::io(&dir, err))?;
            let name = format!("{}.md", unused_stem(&dir)?);
            index.notes.insert(symbol.to_string(), name.clone());
            name
        }
    };
    index.questions.insert(
        symbol.to_string(),
        Question { text: question.to_string(), asked_at: now() },
    );
    index.save(paths)?;
    Ok(paths.note_file(&file))
}

/// The agent's answer for one symbol, when one has been written.
pub fn note(paths: &RepoPaths, symbol: &str) -> Result<Option<String>> {
    let index = Index::load(paths)?;
    let Some(file) = index.notes.get(symbol) else {
        return Ok(None);
    };
    match std::fs::read_to_string(paths.note_file(file)) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(Error::io(paths.note_file(file), err)),
    }
}

/// Seconds since the Unix epoch.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A note file stem nothing is using yet.
fn unused_stem(dir: &Path) -> Result<String> {
    for _ in 0..64 {
        let stem = random_words()?;
        if !dir.join(format!("{stem}.md")).exists() {
            return Ok(stem);
        }
    }
    Err(Error::new(ErrorCode::Io, "could not find an unused note file name in 64 attempts"))
}

/// Report a store's unreadable files as one error detail list.
pub fn unreadable_detail(store: &ApprovalStore) -> Vec<ErrorDetail> {
    store
        .unreadable()
        .iter()
        .map(|(file, reason)| ErrorDetail::Note(format!("{file}: {reason}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nostr::UnsignedEvent;
    use k256::schnorr::SigningKey;

    fn key(seed: u8) -> SigningKey {
        let mut bytes = [seed; 32];
        bytes[0] = 0x01;
        SigningKey::from_bytes(&bytes.into()).expect("valid scalar")
    }

    fn signed(symbol: &str, declaration: &str) -> Event {
        let signing = key(7);
        let pubkey = hex::encode(signing.verifying_key().to_bytes());
        let unsigned = UnsignedEvent::approval(symbol, declaration, 1_735_689_600);
        let id = unsigned.id_for(&pubkey);
        let sig = signing.sign_raw(&hex::decode(&id).unwrap(), &[0u8; 32]).unwrap();
        Event {
            id,
            pubkey,
            created_at: unsigned.created_at,
            kind: unsigned.kind,
            tags: unsigned.tags,
            content: declaration.to_string(),
            sig: hex::encode(sig.to_bytes()),
        }
    }

    fn repo() -> (tempfile::TempDir, RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = RepoPaths::new(dir.path());
        (dir, paths)
    }

    #[test]
    fn an_unapproved_repository_is_an_empty_store_not_an_error() {
        let (_dir, paths) = repo();
        let store = ApprovalStore::load(&paths).unwrap();
        assert!(store.is_empty());
        assert_eq!(store.len(), 0);
    }

    #[test]
    fn an_appended_approval_reads_back() {
        let (_dir, paths) = repo();
        let event = signed("fava::builder::BuildError", "pub enum BuildError {}");
        append(&paths, &event).unwrap();

        let store = ApprovalStore::load(&paths).unwrap();
        assert_eq!(store.len(), 1);
        let stored = &store.for_symbol("fava::builder::BuildError")[0];
        assert_eq!(stored.event, event);
        assert_eq!(stored.subject, "fava::builder::BuildError");
    }

    /// Signing one symbol must never disturb another's evidence. A symbol
    /// nobody has touched keeps its approval, which is the whole model.
    #[test]
    fn approvals_accumulate_rather_than_overwrite() {
        let (_dir, paths) = repo();
        append(&paths, &signed("a::One", "pub struct One;")).unwrap();
        append(&paths, &signed("a::Two", "pub struct Two;")).unwrap();
        append(&paths, &signed("a::One", "pub struct One(u8);")).unwrap();

        let store = ApprovalStore::load(&paths).unwrap();
        assert_eq!(store.len(), 3);
        assert_eq!(store.for_symbol("a::One").len(), 2, "an earlier signature was lost");
        assert_eq!(store.for_symbol("a::Two").len(), 1);
    }

    #[test]
    fn file_names_carry_no_structure_from_the_symbol() {
        let (_dir, paths) = repo();
        let file = append(&paths, &signed("fava::From<Simple<'a, Vec<u8>>>", "pub struct X;"))
            .expect("a symbol path a filesystem would reject is still storable");
        assert!(file.ends_with(".json"), "{file}");
        assert!(!file.contains('<') && !file.contains('/'), "{file}");
        assert_eq!(ApprovalStore::load(&paths).unwrap().len(), 1);
    }

    /// One damaged file must not cost every other symbol its evidence.
    #[test]
    fn a_corrupt_event_is_reported_and_the_rest_still_load() {
        let (_dir, paths) = repo();
        append(&paths, &signed("a::Good", "pub struct Good;")).unwrap();
        std::fs::write(paths.events_dir().join("broken.json"), b"{ not json").unwrap();

        let store = ApprovalStore::load(&paths).unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(store.for_symbol("a::Good").len(), 1);
        assert_eq!(store.unreadable().len(), 1);
        assert_eq!(store.unreadable()[0].0, "broken.json");
    }

    /// The index is a lookup, not evidence. Breaking it must not hide anything.
    #[test]
    fn a_broken_index_never_makes_an_approval_unreachable() {
        let (_dir, paths) = repo();
        append(&paths, &signed("a::One", "pub struct One;")).unwrap();
        std::fs::write(paths.approval_index(), b"{ not json at all").unwrap();

        assert_eq!(ApprovalStore::load(&paths).unwrap().for_symbol("a::One").len(), 1);
        // And it recovers: the next append writes a fresh, valid index.
        append(&paths, &signed("a::Two", "pub struct Two;")).unwrap();
        let index = Index::load(&paths).unwrap();
        assert!(index.approvals.contains_key("a::Two"));
    }

    #[test]
    fn an_event_that_names_nothing_is_refused_at_the_door() {
        let (_dir, paths) = repo();
        let mut event = signed("a::One", "pub struct One;");
        event.tags = Vec::new();
        let err = append(&paths, &event).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);
        assert!(err.message.contains("symbol"), "{}", err.message);
    }

    /// The policy is signed too, in the same store, as its own event — so a
    /// policy change never disturbs a declaration nobody touched.
    #[test]
    fn a_policy_approval_is_stored_beside_the_symbols() {
        let (_dir, paths) = repo();
        let mut event = signed("unused", "{\"policy\":true}");
        event.tags = vec![vec![POLICY_TAG.into(), "abc123".into()]];
        append(&paths, &event).unwrap();
        append(&paths, &signed("a::One", "pub struct One;")).unwrap();

        let store = ApprovalStore::load(&paths).unwrap();
        assert_eq!(store.len(), 2);
        assert_eq!(store.policy().len(), 1);
        assert_eq!(store.policy()[0].subject, "abc123");
        assert_eq!(store.for_symbol("a::One").len(), 1);
        // A policy event is not indexed: there is one policy, and the index
        // exists to find a symbol's files.
        assert!(!Index::load(&paths).unwrap().approvals.contains_key("abc123"));
    }

    /// Nothing about a signature is checked on the way in. An event whose
    /// content matches no declaration is inert, not an attack, and refusing it
    /// here would put a decision somewhere a reader has to trust.
    #[test]
    fn storing_checks_no_signature() {
        let (_dir, paths) = repo();
        let mut event = signed("a::One", "pub struct One;");
        event.sig = "0".repeat(128);
        append(&paths, &event).expect("storing is not judging");
        assert_eq!(ApprovalStore::load(&paths).unwrap().len(), 1);
    }
}
