//! Source-file inventory and extractor coverage classification.
//!
//! Every in-scope source file must be claimed by exactly one configured
//! extractor or explicitly excluded by signed policy. Nothing is silently
//! ignored.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::policy::{Policy, UnindexedFilePolicy};

/// Most structured file details attached to one coverage error.
const MAX_ERROR_DETAILS: usize = 50;

/// Why one file failed coverage classification.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoverageIssue {
    /// The file is in scope but no configured extractor claims it.
    Uncovered {
        /// Repository-relative path.
        path: String,
    },
    /// More than one configured extractor claims the file.
    DuplicateClaim {
        /// Repository-relative path.
        path: String,
        /// Ids of every extractor that claimed it, sorted.
        extractors: Vec<String>,
    },
    /// The claiming extractor never reported processing the file.
    Unindexed {
        /// Repository-relative path.
        path: String,
        /// Id of the extractor that claimed it.
        extractor_id: String,
    },
}

impl CoverageIssue {
    /// The repository-relative path this issue concerns.
    pub fn path(&self) -> &str {
        match self {
            CoverageIssue::Uncovered { path }
            | CoverageIssue::DuplicateClaim { path, .. }
            | CoverageIssue::Unindexed { path, .. } => path,
        }
    }

    /// The error code this issue fails with.
    fn code(&self) -> ErrorCode {
        match self {
            CoverageIssue::Uncovered { .. } => ErrorCode::CoverageUncovered,
            CoverageIssue::DuplicateClaim { .. } => ErrorCode::CoverageDuplicateClaim,
            CoverageIssue::Unindexed { .. } => ErrorCode::CoverageUnindexed,
        }
    }

    /// Human-readable statement of the failure, always naming the file.
    fn message(&self) -> String {
        match self {
            CoverageIssue::Uncovered { path } => {
                format!("in-scope source file `{path}` is claimed by no configured extractor")
            }
            CoverageIssue::DuplicateClaim { path, extractors } => format!(
                "in-scope source file `{path}` is claimed by more than one extractor: {}",
                extractors.join(", ")
            ),
            CoverageIssue::Unindexed { path, extractor_id } => format!(
                "extractor `{extractor_id}` claims `{path}` but never reported processing it"
            ),
        }
    }
}

/// One classified in-scope source file.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FileCoverage {
    /// Repository-relative path with `/` separators.
    pub path: String,
    /// Id of the extractor that claims it.
    pub extractor_id: String,
    /// Whether the extractor reported processing it.
    pub indexed: bool,
}

/// The set of in-scope source files and which extractor claims each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    /// Every in-scope source file, sorted.
    pub source_files: Vec<String>,
    /// Extractor ids claiming each file, sorted per entry.
    pub claims: BTreeMap<String, Vec<String>>,
    /// Paths skipped because a signed exclusion matched, sorted.
    ///
    /// An entry with a trailing `/` is a directory that was pruned wholesale and
    /// never descended into; anything else is one excluded file that was reached.
    pub excluded: Vec<String>,
}

impl Inventory {
    /// Walk the policy's roots and classify every file.
    ///
    /// A file is in scope when it lives under a root, matches a source glob, and
    /// matches no exclusion. Symlinks are not followed, and paths outside the
    /// repository root are rejected.
    pub fn build(root: &Path, policy: &Policy) -> Result<Inventory> {
        let exclude_set = compile_globs(&policy.exclude)?;
        let source_set = compile_globs(&policy.source_globs)?;
        // One compiled set per extractor, in sorted-id order so claim lists come
        // out sorted without a second pass.
        let mut extractors: Vec<(&str, GlobSet)> = Vec::with_capacity(policy.extractors.len());
        for extractor in &policy.extractors {
            extractors.push((extractor.id.as_str(), compile_globs(&extractor.claims)?));
        }
        extractors.sort_by(|a, b| a.0.cmp(b.0));

        // Sets, not vectors: overlapping roots must not double-count a file.
        let mut source_files: BTreeSet<String> = BTreeSet::new();
        let mut excluded: BTreeSet<String> = BTreeSet::new();
        let mut claims: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for declared_root in &policy.roots {
            let base = resolve_root(root, declared_root)?;
            // Pruning, not filtering: an excluded directory is never descended
            // into, so a warm `target/` or a `node_modules/` does not cost a
            // full walk on every scan and every verify. The directory is still
            // recorded, so the report says what was skipped without enumerating
            // it; excluded *files* outside a pruned directory are still reached
            // and recorded one by one below.
            let pruned: std::cell::RefCell<BTreeSet<String>> =
                std::cell::RefCell::new(BTreeSet::new());
            let walk = walkdir::WalkDir::new(&base).follow_links(false).into_iter().filter_entry(
                |entry| match pruned_directory(entry, root, &exclude_set) {
                    Some(path) => {
                        pruned.borrow_mut().insert(path);
                        false
                    }
                    None => true,
                },
            );
            for entry in walk {
                let entry = entry.map_err(walk_error)?;
                let file_type = entry.file_type();
                // A symlink is never source: following one leaves the repository's
                // own file set, and its target is either already walked or outside.
                if file_type.is_symlink() || !file_type.is_file() {
                    continue;
                }
                let relative = entry.path().strip_prefix(root).map_err(|_| {
                    Error::new(
                        ErrorCode::PolicyInvalid,
                        format!(
                            "{} is outside repository root {}",
                            entry.path().display(),
                            root.display()
                        ),
                    )
                })?;
                let path = crate::store::to_slash(relative);

                if exclude_set.is_match(&path) {
                    excluded.insert(path);
                    continue;
                }
                if !source_set.is_match(&path) {
                    continue;
                }
                let ids: Vec<String> = extractors
                    .iter()
                    .filter(|(_, set)| set.is_match(&path))
                    .map(|(id, _)| (*id).to_string())
                    .collect();
                source_files.insert(path.clone());
                claims.insert(path, ids);
            }
            excluded.extend(pruned.into_inner());
        }

        Ok(Inventory {
            source_files: source_files.into_iter().collect(),
            claims,
            excluded: excluded.into_iter().collect(),
        })
    }

    /// Files claimed by exactly one extractor, keyed by extractor id.
    pub fn claimed_by(&self, extractor_id: &str) -> BTreeSet<&str> {
        self.claims
            .iter()
            .filter(|(_, ids)| ids.len() == 1 && ids[0] == extractor_id)
            .map(|(path, _)| path.as_str())
            .collect()
    }

    /// Coverage issues detectable before extractors run.
    pub fn static_issues(&self) -> Vec<CoverageIssue> {
        let mut issues = Vec::new();
        for (path, ids) in &self.claims {
            match ids.len() {
                0 => issues.push(CoverageIssue::Uncovered { path: path.clone() }),
                1 => {}
                _ => issues.push(CoverageIssue::DuplicateClaim {
                    path: path.clone(),
                    extractors: ids.clone(),
                }),
            }
        }
        issues
    }
}

/// Compile one glob list into a single matcher, naming the offending pattern.
pub(crate) fn compile_globs(patterns: &[String]) -> Result<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    for pattern in patterns {
        let glob = Glob::new(pattern).map_err(|e| {
            Error::new(ErrorCode::PolicyInvalid, format!("invalid glob `{pattern}`: {e}"))
                .with_detail(ErrorDetail::Note(pattern.clone()))
        })?;
        builder.add(glob);
    }
    builder
        .build()
        .map_err(|e| Error::new(ErrorCode::PolicyInvalid, format!("cannot compile globs: {e}")))
}

/// Resolve a declared root against the repository root, refusing escapes.
///
/// Rejection is textual rather than by canonicalization, so a root that merely
/// contains links is still walked as its declared path. The root itself may not
/// be a symlink: `walkdir` follows a symlinked root regardless of
/// `follow_links(false)` (its `follow_root_links` option defaults to true), so
/// `src -> /etc` would otherwise pull files from outside the repository into the
/// inventory under fabricated repository-relative paths.
fn resolve_root(root: &Path, declared: &str) -> Result<PathBuf> {
    let escape = || {
        Error::new(
            ErrorCode::PolicyInvalid,
            format!("policy root `{declared}` escapes the repository root"),
        )
        .with_detail(ErrorDetail::File(declared.to_string()))
    };
    let relative = Path::new(declared);
    let mut base = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => base.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(escape())
            }
        }
    }
    let metadata = std::fs::symlink_metadata(&base).map_err(|_| {
        Error::new(
            ErrorCode::PolicyInvalid,
            format!("policy root `{declared}` does not exist under {}", root.display()),
        )
        .with_detail(ErrorDetail::File(declared.to_string()))
    })?;
    if metadata.file_type().is_symlink() {
        return Err(Error::new(
            ErrorCode::PolicyInvalid,
            format!("policy root `{declared}` is a symlink; a source root must be a real directory"),
        )
        .with_detail(ErrorDetail::File(declared.to_string())));
    }
    Ok(base)
}

/// The recordable path of a directory excluded wholesale, or `None` to descend.
///
/// Only directories are pruned, and only when an exclusion matches the directory
/// itself. `**/target/**` names a directory's *contents*, so the trailing-slash
/// form is probed too; a file-shaped pattern such as `**/*.log` matches neither
/// and correctly prunes nothing. The returned path keeps its trailing slash so a
/// report can tell "this directory was skipped" from "this file was excluded".
fn pruned_directory(
    entry: &walkdir::DirEntry,
    root: &Path,
    exclude: &GlobSet,
) -> Option<String> {
    // Depth 0 is the declared root: pruning it would silently empty the scope.
    if entry.depth() == 0 || !entry.file_type().is_dir() {
        return None;
    }
    let relative = entry.path().strip_prefix(root).ok()?;
    let path = crate::store::to_slash(relative);
    let directory = format!("{path}/");
    (exclude.is_match(&path) || exclude.is_match(&directory)).then_some(directory)
}

/// A walk failure is an I/O failure: scope must never be silently truncated.
fn walk_error(err: walkdir::Error) -> Error {
    let path = err.path().map(Path::to_path_buf);
    let message = match &path {
        Some(path) => format!("cannot walk {}: {err}", path.display()),
        None => format!("cannot walk source roots: {err}"),
    };
    let error = Error::new(ErrorCode::Io, message);
    match path {
        Some(path) => error.with_detail(ErrorDetail::File(path.display().to_string())),
        None => error,
    }
}

/// The result of classifying every in-scope file against extractor output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoverageReport {
    /// Every in-scope source file with its claiming extractor, sorted by path.
    pub files: Vec<FileCoverage>,
    /// Every coverage failure, sorted.
    pub issues: Vec<CoverageIssue>,
}

impl CoverageReport {
    /// Combine the static inventory with what each extractor reported processing.
    pub fn build(
        inventory: &Inventory,
        processed: &BTreeMap<String, BTreeSet<String>>,
        policy: &Policy,
    ) -> CoverageReport {
        let mut files = Vec::with_capacity(inventory.source_files.len());
        let mut issues = Vec::new();
        let empty: Vec<String> = Vec::new();

        for path in &inventory.source_files {
            let mut ids = inventory.claims.get(path).unwrap_or(&empty).clone();
            ids.sort();
            match ids.len() {
                0 => {
                    // No claiming extractor, so no id can honestly be reported;
                    // the row still exists so callers can enumerate every file.
                    files.push(FileCoverage {
                        path: path.clone(),
                        extractor_id: String::new(),
                        indexed: false,
                    });
                    issues.push(CoverageIssue::Uncovered { path: path.clone() });
                }
                1 => {
                    let id = ids[0].clone();
                    let indexed = was_processed(processed, &id, path);
                    files.push(FileCoverage {
                        path: path.clone(),
                        extractor_id: id.clone(),
                        indexed,
                    });
                    if !indexed && unindexed_policy(policy, &id) == UnindexedFilePolicy::Fail {
                        issues.push(CoverageIssue::Unindexed {
                            path: path.clone(),
                            extractor_id: id,
                        });
                    }
                }
                _ => {
                    // Ambiguous ownership is itself the failure; the first id keeps
                    // the row stable rather than asserting who owns the file.
                    let first = ids[0].clone();
                    files.push(FileCoverage {
                        path: path.clone(),
                        extractor_id: first.clone(),
                        indexed: was_processed(processed, &first, path),
                    });
                    issues.push(CoverageIssue::DuplicateClaim {
                        path: path.clone(),
                        extractors: ids,
                    });
                }
            }
        }

        files.sort();
        issues.sort();
        CoverageReport { files, issues }
    }

    /// Fail closed when any coverage issue exists.
    pub fn ensure_complete(&self) -> Result<()> {
        let Some(first) = self.issues.first() else {
            return Ok(());
        };
        let mut message = first.message();
        if self.issues.len() > 1 {
            message.push_str(&format!(" ({} coverage failures in total)", self.issues.len()));
        }
        let mut error = Error::new(first.code(), message).with_details(
            self.issues
                .iter()
                .take(MAX_ERROR_DETAILS)
                .map(|issue| ErrorDetail::File(issue.path().to_string())),
        );
        if self.issues.len() > MAX_ERROR_DETAILS {
            error = error.with_detail(ErrorDetail::Note(format!(
                "{} further coverage failures not listed",
                self.issues.len() - MAX_ERROR_DETAILS
            )));
        }
        Err(error)
    }
}

/// Whether one extractor reported indexing one repository-relative path.
fn was_processed(
    processed: &BTreeMap<String, BTreeSet<String>>,
    extractor_id: &str,
    path: &str,
) -> bool {
    processed.get(extractor_id).is_some_and(|set| set.contains(path))
}

/// The unindexed-file treatment of one extractor; an unknown id fails closed.
fn unindexed_policy(policy: &Policy, extractor_id: &str) -> UnindexedFilePolicy {
    policy
        .extractors
        .iter()
        .find(|extractor| extractor.id == extractor_id)
        .map(|extractor| extractor.unindexed_files)
        .unwrap_or(UnindexedFilePolicy::Fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::canonical::NORMALIZATION_VERSION;
    use crate::policy::{
        default_exclude_globs, default_source_globs, ExtractorConfig, ExtractorProtocol,
        GeneratedCodePolicy, SymbolKindPolicy, POLICY_FORMAT_VERSION,
    };

    fn extractor(id: &str, claims: &[&str]) -> ExtractorConfig {
        ExtractorConfig {
            id: id.into(),
            language: id.into(),
            preset: None,
            protocol: ExtractorProtocol::Native,
            command: vec!["true".into()],
            version_command: Vec::new(),
            pinned_version: "1.0.0".into(),
            output_path: None,
            claims: claims.iter().map(|c| (*c).to_string()).collect(),
            timeout_secs: 900,
            unindexed_files: UnindexedFilePolicy::Fail,
            env: Vec::new(),
        }
    }

    fn policy(roots: &[&str], extractors: Vec<ExtractorConfig>) -> Policy {
        Policy {
            unsigned_allowance: Default::default(),
            include_test_code: false,
            reviewable: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-test".into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: roots.iter().map(|r| (*r).to_string()).collect(),
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors,
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            labels: Vec::new(),
        }
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn processed(pairs: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
        pairs
            .iter()
            .map(|(id, paths)| {
                ((*id).to_string(), paths.iter().map(|p| (*p).to_string()).collect())
            })
            .collect()
    }

    #[test]
    fn double_star_glob_matches_nested_and_bare_names() {
        // The whole inventory rests on this: a repository-relative path with no
        // directory component must still match `**/*.rs`.
        let set = compile_globs(&["**/*.rs".to_string()]).unwrap();
        assert!(set.is_match("a/b/c.rs"));
        assert!(set.is_match("c.rs"));
        assert!(!set.is_match("c.py"));
    }

    #[test]
    fn malformed_glob_is_policy_invalid_and_names_the_pattern() {
        let err = compile_globs(&["**/[".to_string()]).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
        assert!(err.message.contains("**/["), "{}", err.message);
    }

    #[test]
    fn claimed_file_is_covered() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
        assert_eq!(inventory.claims["src/lib.rs"], vec!["rust".to_string()]);

        let report = CoverageReport::build(
            &inventory,
            &processed(&[("rust", &["src/lib.rs"])]),
            &policy,
        );
        assert_eq!(
            report.files,
            vec![FileCoverage {
                path: "src/lib.rs".into(),
                extractor_id: "rust".into(),
                indexed: true,
            }]
        );
        assert!(report.issues.is_empty());
        report.ensure_complete().unwrap();
    }

    #[test]
    fn unclaimed_source_file_is_uncovered_and_named() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        write(dir.path(), "src/tool.py", "def a(): pass");
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert!(inventory.claims["src/tool.py"].is_empty());
        assert_eq!(
            inventory.static_issues(),
            vec![CoverageIssue::Uncovered { path: "src/tool.py".into() }]
        );

        let report =
            CoverageReport::build(&inventory, &processed(&[("rust", &["src/lib.rs"])]), &policy);
        let err = report.ensure_complete().unwrap_err();
        assert_eq!(err.code, ErrorCode::CoverageUncovered);
        assert!(err.message.contains("src/tool.py"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::File("src/tool.py".into())));
        // Every in-scope file is still enumerable, uncovered ones included.
        assert_eq!(report.files.len(), 2);
        assert_eq!(report.files[1].extractor_id, "");
    }

    #[test]
    fn two_claiming_extractors_are_a_duplicate_claim() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.ts", "export const a = 1;");
        let policy = policy(
            &["src"],
            vec![extractor("ts", &["**/*.ts"]), extractor("alt", &["src/**"])],
        );

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.claims["src/a.ts"], vec!["alt".to_string(), "ts".to_string()]);

        let report = CoverageReport::build(&inventory, &BTreeMap::new(), &policy);
        assert_eq!(
            report.issues,
            vec![CoverageIssue::DuplicateClaim {
                path: "src/a.ts".into(),
                extractors: vec!["alt".into(), "ts".into()],
            }]
        );
        assert_eq!(report.files[0].extractor_id, "alt");
        let err = report.ensure_complete().unwrap_err();
        assert_eq!(err.code, ErrorCode::CoverageDuplicateClaim);
        assert!(err.message.contains("src/a.ts"), "{}", err.message);
    }

    #[test]
    fn unindexed_file_fails_unless_policy_allows_it() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.rs", "fn a() {}");
        write(dir.path(), "src/b.rs", "");
        let strict = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &strict).unwrap();
        let reported = processed(&[("rust", &["src/a.rs"])]);

        let report = CoverageReport::build(&inventory, &reported, &strict);
        assert_eq!(
            report.issues,
            vec![CoverageIssue::Unindexed {
                path: "src/b.rs".into(),
                extractor_id: "rust".into(),
            }]
        );
        let err = report.ensure_complete().unwrap_err();
        assert_eq!(err.code, ErrorCode::CoverageUnindexed);
        assert!(err.message.contains("src/b.rs"), "{}", err.message);

        let mut lenient = strict.clone();
        lenient.extractors[0].unindexed_files = UnindexedFilePolicy::AllowUnreported;
        let report = CoverageReport::build(&inventory, &reported, &lenient);
        assert!(report.issues.is_empty());
        report.ensure_complete().unwrap();
        // The omission stays visible even though it is accepted.
        assert_eq!(
            report.files[1],
            FileCoverage { path: "src/b.rs".into(), extractor_id: "rust".into(), indexed: false }
        );
    }

    #[test]
    fn excluded_files_never_reach_claims() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        write(dir.path(), "src/target/debug/build.rs", "fn generated() {}");
        write(dir.path(), "src/node_modules/dep/index.js", "module.exports = 1;");
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
        assert_eq!(inventory.claims.len(), 1);
        // Pruned wholesale, so the report names the directories rather than
        // enumerating a tree it deliberately never walked.
        assert_eq!(
            inventory.excluded,
            vec!["src/node_modules/".to_string(), "src/target/".to_string()]
        );
    }

    #[test]
    fn an_excluded_file_outside_a_pruned_directory_is_still_named() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        write(dir.path(), "src/generated.rs", "fn g() {}");
        let mut policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);
        policy.exclude.push("**/generated.rs".into());
        policy = policy.normalized();

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
        assert!(inventory.excluded.contains(&"src/generated.rs".to_string()));
    }

    #[test]
    #[cfg(unix)]
    fn excluded_directories_are_never_descended_into() {
        // Regression for S7. Proved by making descent *fail*: an unreadable
        // directory under `src/target/` makes the walk error out, so a build that
        // succeeds is a build that never looked inside.
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        let unreadable = dir.path().join("src/target/debug/locked");
        std::fs::create_dir_all(&unreadable).unwrap();
        std::fs::write(unreadable.join("x.rs"), "fn x() {}").unwrap();
        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o000)).unwrap();

        // Root ignores the mode bits, which would make this assert nothing.
        if std::fs::read_dir(&unreadable).is_ok() {
            std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o755))
                .unwrap();
            eprintln!("skipping: this process can read a 0o000 directory");
            return;
        }

        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);
        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
        assert_eq!(inventory.excluded, vec!["src/target/".to_string()]);

        std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_symlinked_root_is_rejected() {
        // Regression for S6: `walkdir` follows a symlinked root regardless of
        // `follow_links(false)`, so `src -> outside` would pull files from beyond
        // the repository into the inventory under fabricated relative paths.
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "outside/secret.rs", "fn secret() {}");
        std::os::unix::fs::symlink(dir.path().join("outside"), dir.path().join("src"))
            .unwrap();
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let err = Inventory::build(dir.path(), &policy).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
        assert!(err.message.contains("symlink"), "{}", err.message);
        assert!(err.message.contains("src"), "{}", err.message);
    }

    #[test]
    fn non_source_files_are_neither_claimed_nor_an_issue() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        write(dir.path(), "src/README.md", "# docs");
        write(dir.path(), "src/data.json", "{}");
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
        assert!(!inventory.claims.contains_key("src/README.md"));
        assert!(inventory.excluded.is_empty());

        let report =
            CoverageReport::build(&inventory, &processed(&[("rust", &["src/lib.rs"])]), &policy);
        assert!(report.issues.is_empty());
    }

    #[test]
    fn inventory_is_identical_across_runs_and_creation_orders() {
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);
        let names = ["src/z.rs", "src/a.rs", "src/m/inner.rs", "src/b/c/d.rs"];

        let forward = tempfile::tempdir().unwrap();
        for name in names {
            write(forward.path(), name, "fn a() {}");
        }
        let backward = tempfile::tempdir().unwrap();
        for name in names.iter().rev() {
            write(backward.path(), name, "fn a() {}");
        }

        let first = Inventory::build(forward.path(), &policy).unwrap();
        let second = Inventory::build(forward.path(), &policy).unwrap();
        let reordered = Inventory::build(backward.path(), &policy).unwrap();
        assert_eq!(first, second);
        assert_eq!(first, reordered);
        assert_eq!(
            first.source_files,
            vec![
                "src/a.rs".to_string(),
                "src/b/c/d.rs".to_string(),
                "src/m/inner.rs".to_string(),
                "src/z.rs".to_string(),
            ]
        );
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&reordered).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        write(dir.path(), "outside/secret.rs", "fn secret() {}");
        std::os::unix::fs::symlink(dir.path().join("outside"), dir.path().join("src/linked"))
            .unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("outside/secret.rs"),
            dir.path().join("src/alias.rs"),
        )
        .unwrap();
        let policy = policy(&["src"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/lib.rs".to_string()]);
    }

    #[test]
    fn missing_root_is_policy_invalid_and_names_the_root() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        let policy = policy(&["src", "crates"], vec![extractor("rust", &["**/*.rs"])]);

        let err = Inventory::build(dir.path(), &policy).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyInvalid);
        assert!(err.message.contains("crates"), "{}", err.message);
        assert!(err.details.contains(&ErrorDetail::File("crates".into())));
    }

    #[test]
    fn roots_may_not_escape_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "fn a() {}");
        for escape in ["../elsewhere", "/etc", "src/../../elsewhere"] {
            let policy = policy(&[escape], vec![extractor("rust", &["**/*.rs"])]);
            let err = Inventory::build(dir.path(), &policy).unwrap_err();
            assert_eq!(err.code, ErrorCode::PolicyInvalid, "{escape}");
            assert!(err.message.contains(escape), "{}", err.message);
        }
    }

    #[test]
    fn overlapping_roots_do_not_duplicate_a_file() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/inner/a.rs", "fn a() {}");
        let policy = policy(&["src", "src/inner"], vec![extractor("rust", &["**/*.rs"])]);

        let inventory = Inventory::build(dir.path(), &policy).unwrap();
        assert_eq!(inventory.source_files, vec!["src/inner/a.rs".to_string()]);
    }

    #[test]
    fn error_details_are_capped_with_a_count_of_the_rest() {
        let issues: Vec<CoverageIssue> = (0..MAX_ERROR_DETAILS + 7)
            .map(|i| CoverageIssue::Uncovered { path: format!("src/f{i:03}.py") })
            .collect();
        let report = CoverageReport { files: Vec::new(), issues };
        let err = report.ensure_complete().unwrap_err();
        assert_eq!(err.details.len(), MAX_ERROR_DETAILS + 1);
        assert_eq!(err.details[MAX_ERROR_DETAILS], ErrorDetail::Note("7 further coverage failures not listed".into()));
    }

    #[test]
    fn first_issue_by_sorted_order_decides_the_code() {
        // Uncovered outranks both other classes, whatever the paths are.
        let report = CoverageReport {
            files: Vec::new(),
            issues: {
                let mut issues = vec![
                    CoverageIssue::Unindexed {
                        path: "a.rs".into(),
                        extractor_id: "rust".into(),
                    },
                    CoverageIssue::Uncovered { path: "z.py".into() },
                ];
                issues.sort();
                issues
            },
        };
        assert_eq!(report.ensure_complete().unwrap_err().code, ErrorCode::CoverageUncovered);
    }
}
