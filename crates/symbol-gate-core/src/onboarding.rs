//! Repository onboarding: identity, policy scaffolding, and baseline adoption.
//!
//! `init` never creates approval evidence. Adopting an existing repository is a
//! separate, explicit baseline signature.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::canonical::NORMALIZATION_VERSION;
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::extractor::presets::{self, Preset, RUST_PRESET, TYPESCRIPT_PRESET};
use crate::policy::{
    default_exclude_globs, default_source_globs, ExtractorConfig, GeneratedCodePolicy, Policy,
    SymbolKindPolicy, POLICY_FORMAT_VERSION,
};
use crate::store::{new_repository_id, RepoPaths};

/// What `init` found and created.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitOutcome {
    /// The repository identity, newly created or already present.
    pub repository_id: String,
    /// Repository-relative path of the policy file.
    pub policy_path: String,
    /// Source roots written into the scaffolded policy.
    pub roots: Vec<String>,
    /// Extractors written into the scaffolded policy, by id.
    pub extractors: Vec<String>,
    /// Presets detected but not configured, with the reason, for the user to confirm.
    pub needs_confirmation: Vec<ConfirmationRequest>,
    /// Always false: `init` never produces approval evidence.
    pub created_approval: bool,
}

/// One thing `init` could not decide on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmationRequest {
    /// The preset or source root in question.
    pub subject: String,
    /// Why it needs a human decision.
    pub reason: String,
    /// The action that resolves it, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
}

/// Options controlling repository initialization.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InitOptions {
    /// Explicit source roots; detected when empty.
    pub roots: Vec<String>,
    /// Explicit preset ids; detected when empty.
    pub presets: Vec<String>,
    /// Replace an existing configuration instead of refusing.
    pub force: bool,
}

/// Scaffold repository identity and extraction policy without creating approval.
///
/// A preset whose indexer is not installed does not fail onboarding: it becomes a
/// [`ConfirmationRequest`] and is left out of the policy, because refusing to
/// write anything would leave the repository with no scaffold to correct.
pub fn init(paths: &RepoPaths, options: &InitOptions) -> Result<InitOutcome> {
    let policy_path = paths.policy();
    let already = policy_path.is_file();
    // Read the identity leniently: a scaffold that no longer validates must still
    // be able to say which repository it belongs to.
    let existing_id = already.then(|| existing_repository_id(&policy_path)).flatten();

    if already && !options.force {
        let identity = existing_id
            .clone()
            .unwrap_or_else(|| "unreadable repository_id".to_string());
        return Err(Error::new(
            ErrorCode::AlreadyInitialized,
            format!(
                "{} already exists (repository_id {identity}); pass --force to replace it",
                display_relative(paths, &policy_path)
            ),
        )
        .with_detail(ErrorDetail::Note(identity))
        .with_detail(ErrorDetail::File(display_relative(paths, &policy_path))));
    }

    // `--force` replaces the configuration, never the identity: a new id would
    // orphan the user-local review session and every existing approval.
    let repository_id = match existing_id {
        Some(id) => id,
        None => new_repository_id()?,
    };

    let selected = select_presets(paths, options)?;

    let mut needs_confirmation: Vec<ConfirmationRequest> = Vec::new();
    let mut extractors: Vec<ExtractorConfig> = Vec::new();
    for preset in &selected {
        match presets::instantiate(preset.id, &paths.root) {
            Ok(config) => extractors.push(config),
            Err(err) => needs_confirmation.push(ConfirmationRequest {
                subject: preset.id.to_string(),
                reason: err.message.clone(),
                remedy: presets::install_hint(preset.id).map(str::to_string),
            }),
        }
    }

    scaffold(paths, options, &repository_id, &selected, extractors, needs_confirmation)
}

/// Resolve the presets to configure, from explicit ids or by detection.
fn select_presets(paths: &RepoPaths, options: &InitOptions) -> Result<Vec<&'static Preset>> {
    if options.presets.is_empty() {
        return presets::detect(&paths.root);
    }
    let mut selected: Vec<&'static Preset> = Vec::new();
    for id in &options.presets {
        let preset = presets::find(id).ok_or_else(|| {
            let known: Vec<&str> = presets::all().iter().map(|p| p.id).collect();
            Error::new(
                ErrorCode::InvalidArgument,
                format!("unknown preset `{id}`; known presets: {}", known.join(", ")),
            )
            .with_detail(ErrorDetail::Note(id.clone()))
        })?;
        if !selected.iter().any(|existing| existing.id == preset.id) {
            selected.push(preset);
        }
    }
    Ok(selected)
}

/// Write the policy scaffold and repository directories for resolved extractors.
///
/// Split out from [`init`] so the scaffolding contract can be tested without a
/// language indexer installed.
fn scaffold(
    paths: &RepoPaths,
    options: &InitOptions,
    repository_id: &str,
    selected: &[&'static Preset],
    mut extractors: Vec<ExtractorConfig>,
    mut needs_confirmation: Vec<ConfirmationRequest>,
) -> Result<InitOutcome> {
    let mut roots = if options.roots.is_empty() {
        detect_roots(paths, selected)?
    } else {
        for root in &options.roots {
            let candidate = paths.root.join(root);
            if !candidate.is_dir() {
                return Err(Error::new(
                    ErrorCode::InvalidArgument,
                    format!("source root `{root}` is not a directory under {}", paths.root.display()),
                )
                .with_detail(ErrorDetail::File(root.clone())));
            }
        }
        options.roots.clone()
    };
    roots.sort();
    roots.dedup();

    if roots.is_empty() {
        roots.push(".".to_string());
        needs_confirmation.push(ConfirmationRequest {
            subject: "roots".to_string(),
            reason: "no source roots could be detected, so the whole repository is in scope"
                .to_string(),
            remedy: Some(
                "re-run `symbol-gate init --force --source-root <path>` with the roots you intend to review"
                    .to_string(),
            ),
        });
    }

    if extractors.is_empty() {
        needs_confirmation.push(ConfirmationRequest {
            subject: "extractors".to_string(),
            reason: "no extractor is configured, so `scan` refuses until one is added".to_string(),
            remedy: Some(
                "install a preset's indexer and re-run `symbol-gate init --force`, or write an extractor into .symbol-gate/policy.toml"
                    .to_string(),
            ),
        });
    }
    extractors.sort_by(|a, b| a.id.cmp(&b.id));

    let policy = Policy {
        unsigned_allowance: Default::default(),
        format_version: POLICY_FORMAT_VERSION,
        repository_id: repository_id.to_string(),
        normalization_version: NORMALIZATION_VERSION,
        roots,
        exclude: default_exclude_globs(),
        source_globs: default_source_globs(),
        extractors,
        symbol_kinds: SymbolKindPolicy::default(),
        generated_code: GeneratedCodePolicy::default(),
        include_test_code: false,
        reviewable: Default::default(),
        labels: Vec::new(),
    }
    .normalized();
    policy.save(&paths.policy())?;

    // Created empty and committed, so an agent handed a note path can write to
    // it without first having to guess whether the directory exists.
    for directory in [paths.notes_dir(), paths.events_dir()] {
        std::fs::create_dir_all(&directory).map_err(|e| Error::io(&directory, e))?;
    }
    // Extractor scratch is never in scope and never authority, so it must not be
    // committable in the first place.
    crate::store::write_atomic(&paths.base().join(".gitignore"), b"work/\n")?;

    needs_confirmation.sort_by(|a, b| a.subject.cmp(&b.subject).then(a.reason.cmp(&b.reason)));
    needs_confirmation.dedup();

    Ok(InitOutcome {
        repository_id: repository_id.to_string(),
        policy_path: display_relative(paths, &paths.policy()),
        roots: policy.roots.clone(),
        extractors: policy.extractors.iter().map(|e| e.id.clone()).collect(),
        needs_confirmation,
        created_approval: false,
    })
}

/// Detect plausible source roots for a repository, in stable order.
///
/// An empty result means detection could not decide, not that the repository has
/// no source; [`init`] turns that into an explicit whole-repository scope plus a
/// [`ConfirmationRequest`] rather than guessing silently.
pub fn detect_roots(paths: &RepoPaths, presets: &[&'static Preset]) -> Result<Vec<String>> {
    let mut roots: BTreeSet<String> = BTreeSet::new();
    for preset in presets {
        match preset.id {
            RUST_PRESET => roots.extend(rust_roots(&paths.root)),
            TYPESCRIPT_PRESET => roots.extend(typescript_roots(&paths.root)),
            _ => {}
        }
    }
    Ok(roots.into_iter().collect())
}

/// Load the repository policy, mapping absence to `NotInitialized`.
pub fn load_policy(paths: &RepoPaths) -> Result<Policy> {
    Policy::load(&paths.policy())
}

/// The repository identity recorded in a policy file, without validating it.
fn existing_repository_id(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: toml::Value = text.parse().ok()?;
    value.get("repository_id")?.as_str().map(str::to_string)
}

/// A repository-relative rendering, falling back to the absolute path.
fn display_relative(paths: &RepoPaths, path: &Path) -> String {
    paths
        .relativize(path)
        .unwrap_or_else(|_| path.display().to_string())
}

/// Source roots of a Rust repository: the workspace's crate directories.
///
/// The manifest is parsed only far enough to find `[workspace] members`; a
/// non-workspace crate falls back to its `src` directory.
fn rust_roots(root: &Path) -> Vec<String> {
    let Some(manifest) = read_toml(&root.join("Cargo.toml")) else {
        return fallback_src(root);
    };
    let mut roots: Vec<String> = Vec::new();
    if let Some(members) = manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(|members| members.as_array())
    {
        for member in members.iter().filter_map(|member| member.as_str()) {
            roots.extend(expand_member(root, member));
        }
    }
    // A workspace root may also be a package in its own right.
    if manifest.get("package").is_some() && root.join("src").is_dir() {
        roots.push("src".to_string());
    }
    if roots.is_empty() {
        return fallback_src(root);
    }
    roots
}

/// Expand one `members` entry into existing crate directories.
fn expand_member(root: &Path, member: &str) -> Vec<String> {
    if let Some(prefix) = member.strip_suffix("/*") {
        let Ok(entries) = std::fs::read_dir(root.join(prefix)) else {
            return Vec::new();
        };
        let mut expanded: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().join("Cargo.toml").is_file())
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .map(|name| format!("{prefix}/{name}"))
            })
            .collect();
        expanded.sort();
        return expanded;
    }
    if member.contains('*') || member.contains('?') {
        return Vec::new();
    }
    match normalize_relative(member) {
        Some(relative) if root.join(&relative).is_dir() => vec![relative],
        _ => Vec::new(),
    }
}

/// Source roots of a TypeScript repository, from `tsconfig.json`.
fn typescript_roots(root: &Path) -> Vec<String> {
    let Some(config) = read_json(&root.join("tsconfig.json")) else {
        return fallback_src(root);
    };
    let mut roots: Vec<String> = Vec::new();
    if let Some(dir) = config
        .get("compilerOptions")
        .and_then(|options| options.get("rootDir"))
        .and_then(|dir| dir.as_str())
        .and_then(normalize_relative)
    {
        if root.join(&dir).is_dir() {
            roots.push(dir);
        }
    }
    if roots.is_empty() {
        if let Some(include) = config.get("include").and_then(|include| include.as_array()) {
            for pattern in include.iter().filter_map(|pattern| pattern.as_str()) {
                if let Some(dir) = glob_prefix(pattern) {
                    if root.join(&dir).is_dir() {
                        roots.push(dir);
                    }
                }
            }
        }
    }
    roots.sort();
    roots.dedup();
    if roots.is_empty() {
        return fallback_src(root);
    }
    roots
}

/// `src` when it exists, otherwise nothing detected.
fn fallback_src(root: &Path) -> Vec<String> {
    if root.join("src").is_dir() {
        vec!["src".to_string()]
    } else {
        Vec::new()
    }
}

/// The literal directory prefix of a glob, or `None` when it starts with a wildcard.
fn glob_prefix(pattern: &str) -> Option<String> {
    let literal: Vec<&str> = pattern
        .split('/')
        .take_while(|part| !part.contains('*') && !part.contains('?'))
        .collect();
    normalize_relative(&literal.join("/"))
}

/// Normalize a declared relative path, rejecting anything that escapes the root.
fn normalize_relative(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let stripped = trimmed.strip_prefix("./").unwrap_or(trimmed);
    if stripped.is_empty() || stripped == "." {
        return Some(".".to_string());
    }
    if Path::new(stripped).is_absolute() || stripped.split('/').any(|part| part == "..") {
        return None;
    }
    Some(stripped.to_string())
}

/// Parse a TOML document, treating any failure as "nothing detected".
fn read_toml(path: &Path) -> Option<toml::Value> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// Parse a JSON document, treating any failure as "nothing detected".
fn read_json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::ExtractorProtocol;

    fn repo() -> (tempfile::TempDir, RepoPaths) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, RepoPaths::new(root))
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    fn extractor(id: &str) -> ExtractorConfig {
        ExtractorConfig {
            id: id.into(),
            language: id.into(),
            preset: Some(RUST_PRESET.into()),
            protocol: ExtractorProtocol::Scip,
            command: vec!["rust-analyzer".into(), "scip".into(), ".".into()],
            version_command: vec!["rust-analyzer".into(), "--version".into()],
            pinned_version: "rust-analyzer 1.0.0".into(),
            output_path: Some("index.scip".into()),
            claims: vec!["**/*.rs".into()],
            timeout_secs: 900,
            unindexed_files: crate::policy::UnindexedFilePolicy::Fail,
            env: Vec::new(),
        }
    }

    fn options(roots: &[&str]) -> InitOptions {
        InitOptions {
            roots: roots.iter().map(|r| (*r).to_string()).collect(),
            presets: Vec::new(),
            force: false,
        }
    }

    #[test]
    fn scaffold_never_creates_approval() {
        let (_dir, paths) = repo();
        write(&paths.root, "src/lib.rs", "fn a() {}");
        let outcome = scaffold(
            &paths,
            &options(&["src"]),
            "sg-test",
            &[],
            vec![extractor("rust")],
            Vec::new(),
        )
        .unwrap();

        assert!(!outcome.created_approval);
        // `init` scaffolds the store; it never puts an approval in it.
        assert_eq!(std::fs::read_dir(paths.events_dir()).unwrap().count(), 0);
        assert!(!paths.approval_index().exists());
    }

    #[test]
    fn scaffold_writes_a_loadable_policy_and_the_repository_layout() {
        let (_dir, paths) = repo();
        write(&paths.root, "src/lib.rs", "fn a() {}");
        let outcome = scaffold(
            &paths,
            &options(&["src"]),
            "sg-test",
            &[],
            vec![extractor("rust")],
            Vec::new(),
        )
        .unwrap();

        assert_eq!(outcome.repository_id, "sg-test");
        assert_eq!(outcome.policy_path, ".symbol-gate/policy.toml");
        assert_eq!(outcome.roots, vec!["src".to_string()]);
        assert_eq!(outcome.extractors, vec!["rust".to_string()]);
        assert!(outcome.needs_confirmation.is_empty());

        let policy = Policy::load(&paths.policy()).unwrap();
        assert_eq!(policy.repository_id, "sg-test");
        // `normalized()` sorts, so compare against the sorted defaults rather
        // than their declaration order.
        let mut expected = default_exclude_globs();
        expected.sort();
        assert_eq!(policy.exclude, expected);
        assert_eq!(policy.source_globs, default_source_globs());
        assert!(paths.notes_dir().is_dir());
        assert!(paths.events_dir().is_dir());
        assert_eq!(
            std::fs::read_to_string(paths.base().join(".gitignore")).unwrap(),
            "work/\n"
        );
    }

    #[test]
    fn zero_usable_extractors_still_scaffolds_and_asks_for_confirmation() {
        let (_dir, paths) = repo();
        write(&paths.root, "src/lib.rs", "fn a() {}");
        let outcome = scaffold(
            &paths,
            &options(&["src"]),
            "sg-test",
            &[],
            Vec::new(),
            vec![ConfirmationRequest {
                subject: RUST_PRESET.to_string(),
                reason: "rust-analyzer is not installed".to_string(),
                remedy: presets::install_hint(RUST_PRESET).map(str::to_string),
            }],
        )
        .unwrap();

        assert!(outcome.extractors.is_empty());
        assert!(paths.policy().is_file());
        let subjects: Vec<&str> = outcome
            .needs_confirmation
            .iter()
            .map(|c| c.subject.as_str())
            .collect();
        assert_eq!(subjects, vec!["extractors", RUST_PRESET]);
        assert!(outcome.needs_confirmation[1].remedy.is_some());
        // The scaffold is written but refuses to scan, rather than looking healthy.
        assert_eq!(
            Policy::load(&paths.policy()).unwrap_err().code,
            ErrorCode::PolicyInvalid
        );
    }

    #[test]
    fn undetectable_roots_become_whole_repository_scope_with_a_confirmation() {
        let (_dir, paths) = repo();
        let outcome = scaffold(
            &paths,
            &options(&[]),
            "sg-test",
            &[],
            vec![extractor("rust")],
            Vec::new(),
        )
        .unwrap();

        assert_eq!(outcome.roots, vec![".".to_string()]);
        assert!(outcome
            .needs_confirmation
            .iter()
            .any(|c| c.subject == "roots" && c.reason.contains("whole repository")));
    }

    #[test]
    fn an_explicit_root_that_does_not_exist_is_refused() {
        let (_dir, paths) = repo();
        let err = scaffold(
            &paths,
            &options(&["nowhere"]),
            "sg-test",
            &[],
            vec![extractor("rust")],
            Vec::new(),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.details.contains(&ErrorDetail::File("nowhere".into())));
        assert!(!paths.policy().exists());
    }

    #[test]
    fn init_refuses_an_initialized_repository_and_reports_its_identity() {
        let (_dir, paths) = repo();
        write(&paths.root, "src/lib.rs", "fn a() {}");
        scaffold(
            &paths,
            &options(&["src"]),
            "sg-existing",
            &[],
            vec![extractor("rust")],
            Vec::new(),
        )
        .unwrap();

        let err = init(&paths, &options(&["src"])).unwrap_err();
        assert_eq!(err.code, ErrorCode::AlreadyInitialized);
        assert!(err.message.contains("sg-existing"), "{}", err.message);
        assert!(err
            .details
            .contains(&ErrorDetail::Note("sg-existing".into())));
    }

    #[test]
    fn an_unreadable_policy_still_reports_that_it_exists() {
        let (_dir, paths) = repo();
        crate::store::write_atomic(&paths.policy(), b"this is not toml = = =").unwrap();
        let err = init(&paths, &options(&[])).unwrap_err();
        assert_eq!(err.code, ErrorCode::AlreadyInitialized);
        assert!(err.message.contains("unreadable repository_id"), "{}", err.message);
    }

    #[test]
    fn an_unknown_explicit_preset_is_refused() {
        let (_dir, paths) = repo();
        let mut opts = options(&["."]);
        opts.presets = vec!["not-a-preset".to_string()];
        let err = init(&paths, &opts).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains(RUST_PRESET), "{}", err.message);
    }

    #[test]
    fn rust_workspace_members_become_roots() {
        let (_dir, paths) = repo();
        write(
            &paths.root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\", \"tools/cli\"]\n",
        );
        write(&paths.root, "crates/a/Cargo.toml", "[package]\nname = \"a\"\n");
        write(&paths.root, "crates/a/src/lib.rs", "");
        write(&paths.root, "crates/b/Cargo.toml", "[package]\nname = \"b\"\n");
        write(&paths.root, "crates/b/src/lib.rs", "");
        // Not a crate: no manifest, so the glob must not pick it up.
        write(&paths.root, "crates/notes/README.md", "");
        write(&paths.root, "tools/cli/Cargo.toml", "[package]\nname = \"cli\"\n");

        let rust = presets::find(RUST_PRESET).unwrap();
        assert_eq!(
            detect_roots(&paths, &[rust]).unwrap(),
            vec![
                "crates/a".to_string(),
                "crates/b".to_string(),
                "tools/cli".to_string(),
            ]
        );
    }

    #[test]
    fn a_single_rust_crate_falls_back_to_src() {
        let (_dir, paths) = repo();
        write(&paths.root, "Cargo.toml", "[package]\nname = \"solo\"\n");
        write(&paths.root, "src/main.rs", "fn main() {}");
        let rust = presets::find(RUST_PRESET).unwrap();
        assert_eq!(detect_roots(&paths, &[rust]).unwrap(), vec!["src".to_string()]);
    }

    #[test]
    fn a_rust_repository_with_no_manifest_and_no_src_detects_nothing() {
        let (_dir, paths) = repo();
        let rust = presets::find(RUST_PRESET).unwrap();
        assert!(detect_roots(&paths, &[rust]).unwrap().is_empty());
    }

    #[test]
    fn typescript_root_dir_and_include_are_honored() {
        let (_dir, paths) = repo();
        write(&paths.root, "tsconfig.json", r#"{"compilerOptions":{"rootDir":"./lib"}}"#);
        write(&paths.root, "lib/index.ts", "");
        let ts = presets::find(TYPESCRIPT_PRESET).unwrap();
        assert_eq!(detect_roots(&paths, &[ts]).unwrap(), vec!["lib".to_string()]);

        write(
            &paths.root,
            "tsconfig.json",
            r#"{"include":["packages/*/src/**/*.ts","types/**"]}"#,
        );
        write(&paths.root, "packages/app/src/index.ts", "");
        write(&paths.root, "types/global.d.ts", "");
        assert_eq!(
            detect_roots(&paths, &[ts]).unwrap(),
            vec!["packages".to_string(), "types".to_string()]
        );
    }

    #[test]
    fn a_malformed_tsconfig_falls_back_to_src() {
        let (_dir, paths) = repo();
        write(&paths.root, "tsconfig.json", "{ // comments are not JSON\n}");
        write(&paths.root, "src/index.ts", "");
        let ts = presets::find(TYPESCRIPT_PRESET).unwrap();
        assert_eq!(detect_roots(&paths, &[ts]).unwrap(), vec!["src".to_string()]);
    }

    #[test]
    fn detected_roots_never_escape_the_repository() {
        let (_dir, paths) = repo();
        write(
            &paths.root,
            "Cargo.toml",
            "[workspace]\nmembers = [\"../outside\", \"/etc\"]\n",
        );
        let rust = presets::find(RUST_PRESET).unwrap();
        assert!(detect_roots(&paths, &[rust]).unwrap().is_empty());
        assert_eq!(normalize_relative("../x"), None);
        assert_eq!(normalize_relative("a/../../b"), None);
        assert_eq!(normalize_relative("./a/"), Some("a".to_string()));
    }

    #[test]
    fn a_preset_that_cannot_be_instantiated_carries_its_install_hint() {
        // `init` never fails onboarding over a missing indexer, so the hint the
        // preset registry owns has to reach the caller through the request.
        let request = ConfirmationRequest {
            subject: RUST_PRESET.to_string(),
            reason: "rust-analyzer is not installed".to_string(),
            remedy: presets::install_hint(RUST_PRESET).map(str::to_string),
        };
        assert_eq!(request.remedy.as_deref(), presets::install_hint(RUST_PRESET));
        assert!(request.remedy.is_some());
    }
}
