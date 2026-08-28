//! First-party extractor presets.
//!
//! Presets are convenience only: the core accepts any conforming extractor, and
//! a preset expands into an ordinary [`ExtractorConfig`] recorded in the signed
//! policy.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::policy::{ExtractorConfig, ExtractorProtocol, UnindexedFilePolicy};
use crate::store::REPO_DIR;

/// Identifier of the Rust preset.
pub const RUST_PRESET: &str = "rust-analyzer-scip";

/// Identifier of the TypeScript/JavaScript preset.
pub const TYPESCRIPT_PRESET: &str = "scip-typescript";

/// Seconds a preset indexer may run before scanning fails closed.
///
/// Matches the policy default: both indexers finish a small crate in seconds,
/// but a cold `cargo metadata` or a large TypeScript project legitimately takes
/// minutes, and a timeout here is a hard scan failure rather than a warning.
const PRESET_TIMEOUT_SECS: u64 = 900;

/// Directory entries never descended into when detecting presets.
///
/// Build output and vendored dependencies carry manifests of their own; treating
/// `node_modules/*/package.json` as a marker would make detection meaningless.
const UNDETECTED_DIRS: &[&str] = &[".git", "dist", "node_modules", "target", "vendor"];

/// Upper bound on immediate subdirectories examined by [`detect`].
///
/// Detection is an `init` convenience, not a scope decision, so it is capped
/// rather than allowed to probe an arbitrarily wide repository root. The cap
/// applies to the sorted names, not to the order `read_dir` returned them in:
/// which subdirectories fall inside it must not depend on the filesystem.
const MAX_DETECT_SUBDIRECTORIES: usize = 512;

/// A first-party preset's identity and default configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    /// Stable preset identifier recorded in the policy.
    pub id: &'static str,
    /// Default extractor id when the preset is instantiated.
    pub default_extractor_id: &'static str,
    /// Language identifier the preset produces symbols for.
    pub language: &'static str,
    /// Human-readable description shown by `init`.
    pub description: &'static str,
}

/// Every first-party preset, in stable order.
pub fn all() -> &'static [Preset] {
    &[
        Preset {
            id: RUST_PRESET,
            default_extractor_id: "rust",
            language: "rust",
            description: "Rust workspaces indexed with `rust-analyzer scip`",
        },
        Preset {
            id: TYPESCRIPT_PRESET,
            default_extractor_id: "typescript",
            language: "typescript",
            description: "TypeScript and JavaScript projects indexed with `scip-typescript`",
        },
    ]
}

/// Look up a preset by id.
pub fn find(id: &str) -> Option<&'static Preset> {
    all().iter().find(|preset| preset.id == id)
}

/// How to obtain the indexer a preset drives, or `None` for an unknown id.
///
/// `init` prints this verbatim when instantiation fails because the tool is
/// missing, so it must be a command the user can run, not a description.
pub fn install_hint(id: &str) -> Option<&'static str> {
    match id {
        RUST_PRESET => Some(
            "install it with `rustup component add rust-analyzer`, or from \
             https://rust-analyzer.github.io/. On a rustup installation `rust-analyzer` is a \
             shim that resolves per directory: the component must be present for the toolchain \
             this repository selects (its `rust-toolchain.toml`, else the default toolchain).",
        ),
        TYPESCRIPT_PRESET => Some(
            "install Node.js 18 or newer so that `npx` is on PATH; `npx` fetches \
             @sourcegraph/scip-typescript from npm on first use. To avoid a network fetch per \
             machine, install it locally with \
             `npm install --save-dev @sourcegraph/scip-typescript`.",
        ),
        _ => None,
    }
}

/// Expand a preset into a concrete extractor configuration.
///
/// The pinned version is observed from the local toolchain so that a later
/// upgrade shows up as a policy change rather than a silent surface shift.
pub fn instantiate(id: &str, root: &Path) -> Result<ExtractorConfig> {
    let preset = find(id).ok_or_else(|| {
        let known: Vec<&str> = all().iter().map(|preset| preset.id).collect();
        Error::new(
            ErrorCode::InvalidArgument,
            format!("unknown extractor preset `{id}`; known presets: {}", known.join(", ")),
        )
    })?;

    let mut config = template(preset);

    // Observed through the same code path `scan` uses, so the string recorded in
    // the policy is byte-for-byte what a later run compares against. Computing it
    // any other way would make every scan report a spurious version drift.
    config.pinned_version = super::resolve_version(&config, root).map_err(|err| {
        let hint = install_hint(preset.id).unwrap_or("");
        Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "preset `{}` cannot identify its indexer: {}; {hint}",
                preset.id, err.message
            ),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone()))
        .with_detail(ErrorDetail::Note(config.version_command.join(" ")))
    })?;

    Ok(config)
}

/// Detect which presets apply to a repository, in stable order.
///
/// Only `root` and its immediate subdirectories are examined, which covers the
/// common monorepo layout without the cost — or the false positives — of a full
/// tree walk.
pub fn detect(root: &Path) -> Result<Vec<&'static Preset>> {
    let dirs = detection_dirs(root)?;
    Ok(all()
        .iter()
        .filter(|preset| {
            markers(preset.id)
                .iter()
                .any(|marker| dirs.iter().any(|dir| dir.join(marker).is_file()))
        })
        .collect())
}

/// The directories [`detect`] looks for marker files in, in a stable order.
fn detection_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(root).map_err(|e| Error::io(root, e))?;

    // Sorted by name: `read_dir` order is filesystem-dependent, and detection
    // results feed a policy the user is asked to approve.
    let mut names: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|e| Error::io(root, e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || UNDETECTED_DIRS.contains(&name.as_str()) {
            continue;
        }
        let file_type = entry.file_type().map_err(|e| Error::io(entry.path(), e))?;
        // Deliberately not following symlinks: a link out of the repository is
        // not a subproject of it.
        if !file_type.is_dir() {
            continue;
        }
        names.insert(name);
    }

    // The cap is applied after sorting, never during collection: taking the
    // first 512 names `read_dir` happened to yield made detection depend on
    // filesystem order, so two runs over one tree could propose different
    // presets — in a policy the user is then asked to approve.
    let mut dirs = vec![root.to_path_buf()];
    dirs.extend(
        names
            .into_iter()
            .take(MAX_DETECT_SUBDIRECTORIES)
            .map(|name| root.join(name)),
    );
    Ok(dirs)
}

/// Marker file names whose presence indicates a preset applies.
fn markers(id: &str) -> &'static [&'static str] {
    match id {
        RUST_PRESET => &["Cargo.toml"],
        TYPESCRIPT_PRESET => &["package.json", "tsconfig.json"],
        _ => &[],
    }
}

/// Repository-relative path a preset's index is written to.
///
/// Derived from [`REPO_DIR`] so it always matches `RepoPaths::work_dir()`, which
/// the extractor runner creates before the command runs and treats as scratch.
fn work_output(name: &str) -> String {
    format!("{REPO_DIR}/work/{name}.scip")
}

/// The static half of a preset's configuration, before the version is observed.
fn template(preset: &Preset) -> ExtractorConfig {
    match preset.id {
        RUST_PRESET => {
            let output = work_output("rust");
            ExtractorConfig {
                id: preset.default_extractor_id.to_string(),
                language: preset.language.to_string(),
                preset: Some(preset.id.to_string()),
                protocol: ExtractorProtocol::Scip,
                // `rust-analyzer scip <path>` defaults its output to `index.scip`
                // in the working directory; `--output` redirects it into scratch
                // so indexing never leaves a stray artifact in the repository.
                command: vec![
                    "rust-analyzer".into(),
                    "scip".into(),
                    ".".into(),
                    "--output".into(),
                    output.clone(),
                ],
                version_command: vec!["rust-analyzer".into(), "--version".into()],
                pinned_version: String::new(),
                output_path: Some(output),
                claims: vec!["**/*.rs".into()],
                timeout_secs: PRESET_TIMEOUT_SECS,
                // Observed with rust-analyzer 1.96.0: a `src/empty.rs` containing
                // only a comment, reached by a `mod empty;` declaration, still
                // appears as a Document in the index. A claimed `.rs` file that is
                // missing from the index therefore means rust-analyzer never saw
                // it — an unreferenced module, an excluded crate, a build failure —
                // and that is exactly the silent gap the coverage check exists to
                // catch, so it fails rather than being waved through.
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }
        }
        TYPESCRIPT_PRESET => {
            let output = work_output("typescript");
            ExtractorConfig {
                id: preset.default_extractor_id.to_string(),
                language: preset.language.to_string(),
                preset: Some(preset.id.to_string()),
                protocol: ExtractorProtocol::Scip,
                // `npx` runs a `scip-typescript` already in `node_modules/.bin`
                // when the repository depends on it, and fetches it otherwise.
                // `--infer-tsconfig` lets a package.json-only project index at all
                // and is a no-op when a tsconfig.json is present; `--no-progress-bar`
                // keeps the captured output free of terminal control sequences.
                command: vec![
                    "npx".into(),
                    "--yes".into(),
                    "@sourcegraph/scip-typescript".into(),
                    "index".into(),
                    "--infer-tsconfig".into(),
                    "--no-progress-bar".into(),
                    "--output".into(),
                    output.clone(),
                ],
                version_command: vec![
                    "npx".into(),
                    "--yes".into(),
                    "@sourcegraph/scip-typescript".into(),
                    "--version".into(),
                ],
                pinned_version: String::new(),
                output_path: Some(output),
                claims: vec![
                    "**/*.ts".into(),
                    "**/*.tsx".into(),
                    "**/*.js".into(),
                    "**/*.jsx".into(),
                    "**/*.mjs".into(),
                ],
                timeout_secs: PRESET_TIMEOUT_SECS,
                // Observed with scip-typescript 0.4.0: `src/empty.ts` containing
                // only a comment, and a `.js` file containing only a comment under
                // `--infer-tsconfig`, both appear as Documents in the index. A
                // claimed file absent from the index means the project's tsconfig
                // never included it, which is a coverage gap, not an empty file.
                unindexed_files: UnindexedFilePolicy::Fail,
                env: Vec::new(),
            }
        }
        // `instantiate` resolves the id through `find` first, so this is
        // unreachable unless a preset is added to `all()` without a template.
        other => unreachable!("no template for preset `{other}`"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical::NORMALIZATION_VERSION;
    use crate::policy::{
        default_exclude_globs, default_source_globs, GeneratedCodePolicy, Policy,
        SymbolKindPolicy, POLICY_FORMAT_VERSION,
    };

    /// Whether a program resolves on `PATH`, so indexer tests can skip cleanly.
    fn on_path(program: &str) -> bool {
        std::env::var_os("PATH")
            .map(|paths| {
                std::env::split_paths(&paths).any(|dir| dir.join(program).is_file())
            })
            .unwrap_or(false)
    }

    fn touch(dir: &Path, name: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), b"{}\n").unwrap();
    }

    fn policy_with(extractor: ExtractorConfig) -> Policy {
        Policy {
            unsigned_allowance: Default::default(),
            include_test_code: false,
            reviewable: Default::default(),
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-presets-test".into(),
            normalization_version: NORMALIZATION_VERSION,
            roots: vec![".".into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![extractor],
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            labels: Vec::new(),
        }
    }

    /// Instantiate, or return `None` after reporting why the indexer was skipped.
    fn try_instantiate(id: &str, root: &Path) -> Option<ExtractorConfig> {
        let program = template(find(id).unwrap()).version_command[0].clone();
        if !on_path(&program) {
            eprintln!("skipping preset `{id}`: `{program}` is not on PATH");
            return None;
        }
        match instantiate(id, root) {
            Ok(config) => Some(config),
            Err(err) if err.code == ErrorCode::ExtractionFailed => {
                eprintln!("skipping preset `{id}`: {}", err.message);
                None
            }
            Err(err) => panic!("preset `{id}` failed unexpectedly: {err}"),
        }
    }

    #[test]
    fn find_resolves_both_presets_and_rejects_unknown() {
        assert_eq!(find(RUST_PRESET).unwrap().language, "rust");
        assert_eq!(find(TYPESCRIPT_PRESET).unwrap().language, "typescript");
        assert!(find("go-scip").is_none());
        assert!(find("").is_none());
    }

    #[test]
    fn install_hints_exist_for_every_preset() {
        for preset in all() {
            assert!(install_hint(preset.id).is_some(), "no hint for `{}`", preset.id);
        }
        assert!(install_hint("go-scip").is_none());
    }

    #[test]
    fn output_path_matches_the_extractor_work_directory() {
        // Guards against `REPO_DIR` or the work-directory layout drifting away
        // from the path baked into the preset command.
        let root = Path::new("/repo");
        let paths = crate::store::RepoPaths::new(root);
        for preset in all() {
            let config = template(preset);
            let output = config.output_path.clone().unwrap();
            assert!(
                config.command.contains(&output),
                "preset `{}` does not pass its output path to the indexer",
                preset.id
            );
            let absolute = root.join(&output);
            assert_eq!(
                absolute.parent().unwrap(),
                paths.work_dir(),
                "preset `{}` writes outside the extractor work directory",
                preset.id
            );
        }
    }

    #[test]
    fn detect_finds_rust_from_a_cargo_manifest() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "Cargo.toml");
        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![RUST_PRESET]);
    }

    #[test]
    fn detect_finds_typescript_from_a_package_manifest() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "package.json");
        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![TYPESCRIPT_PRESET]);
    }

    #[test]
    fn detect_finds_typescript_from_a_tsconfig_alone() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "tsconfig.json");
        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![TYPESCRIPT_PRESET]);
    }

    #[test]
    fn detect_reports_both_in_a_mixed_repository_in_stable_order() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "package.json");
        touch(dir.path(), "Cargo.toml");
        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![RUST_PRESET, TYPESCRIPT_PRESET]);
    }

    #[test]
    fn detect_sees_immediate_subdirectories() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("engine"), "Cargo.toml");
        touch(&dir.path().join("web"), "tsconfig.json");
        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![RUST_PRESET, TYPESCRIPT_PRESET]);
    }

    #[test]
    fn detect_ignores_vendored_and_hidden_directories() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("node_modules").join("left-pad"), "package.json");
        touch(&dir.path().join("node_modules"), "package.json");
        touch(&dir.path().join("target"), "Cargo.toml");
        touch(&dir.path().join(".cache"), "Cargo.toml");
        assert!(detect(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn detect_does_not_descend_two_levels() {
        let dir = tempfile::tempdir().unwrap();
        touch(&dir.path().join("a").join("b"), "Cargo.toml");
        assert!(detect(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn detection_applies_its_cap_after_sorting() {
        // Regression for S8: the cap used to stop collection at whatever 512
        // names `read_dir` yielded first, so two runs over one tree could propose
        // different presets — in a policy the user is then asked to approve.
        let dir = tempfile::tempdir().unwrap();
        let overflow = MAX_DETECT_SUBDIRECTORIES + 8;
        for index in 0..overflow {
            std::fs::create_dir(dir.path().join(format!("dir-{index:04}"))).unwrap();
        }
        // First in sorted order, so always inside the cap.
        touch(&dir.path().join("dir-0000"), "Cargo.toml");
        // Past the cap in sorted order, so deterministically outside it.
        touch(&dir.path().join(format!("dir-{:04}", overflow - 1)), "tsconfig.json");

        let found: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(found, vec![RUST_PRESET]);
        // The decisive property: the same answer every time, not a coin flip on
        // directory order.
        for _ in 0..3 {
            let again: Vec<&str> = detect(dir.path()).unwrap().iter().map(|p| p.id).collect();
            assert_eq!(again, found);
        }
    }

    #[test]
    fn detect_finds_nothing_in_an_empty_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert!(detect(dir.path()).unwrap().is_empty());
    }

    #[test]
    fn detect_fails_closed_on_an_unreadable_root() {
        let dir = tempfile::tempdir().unwrap();
        let err = detect(&dir.path().join("absent")).unwrap_err();
        assert_eq!(err.code, ErrorCode::Io);
    }

    #[test]
    fn instantiate_rejects_an_unknown_preset() {
        let dir = tempfile::tempdir().unwrap();
        let err = instantiate("go-scip", dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains(RUST_PRESET), "{}", err.message);
        assert!(err.message.contains(TYPESCRIPT_PRESET), "{}", err.message);
    }

    #[test]
    fn instantiate_rust_yields_a_valid_policy() {
        // The crate's own directory is a real Rust project, so the rustup shim
        // resolves the same toolchain a user would get here.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let Some(config) = try_instantiate(RUST_PRESET, root) else { return };

        assert_eq!(config.id, "rust");
        assert_eq!(config.language, "rust");
        assert_eq!(config.preset.as_deref(), Some(RUST_PRESET));
        assert_eq!(config.protocol, ExtractorProtocol::Scip);
        assert_eq!(config.claims, vec!["**/*.rs".to_string()]);
        assert!(
            config.pinned_version.starts_with("rust-analyzer "),
            "unexpected version line: {}",
            config.pinned_version
        );
        policy_with(config).validate().unwrap();
    }

    #[test]
    fn instantiate_typescript_yields_a_valid_policy() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "package.json");
        let Some(config) = try_instantiate(TYPESCRIPT_PRESET, dir.path()) else { return };

        assert_eq!(config.id, "typescript");
        assert_eq!(config.language, "typescript");
        assert_eq!(config.preset.as_deref(), Some(TYPESCRIPT_PRESET));
        assert_eq!(config.protocol, ExtractorProtocol::Scip);
        assert!(config.claims.contains(&"**/*.tsx".to_string()));
        assert!(config.claims.contains(&"**/*.mjs".to_string()));
        assert!(!config.pinned_version.is_empty());
        policy_with(config).validate().unwrap();
    }

    #[test]
    fn instantiate_reports_how_to_install_a_missing_indexer() {
        // A root whose PATH lookup cannot succeed is impractical to arrange, so
        // this asserts the wiring the failure path depends on instead.
        let dir = tempfile::tempdir().unwrap();
        for preset in all() {
            let config = template(preset);
            assert!(!config.version_command.is_empty());
            let hint = install_hint(preset.id).unwrap();
            assert!(hint.contains("install"), "hint for `{}` is not actionable", preset.id);
        }
        // An unknown id never reaches the install path at all.
        assert_eq!(
            instantiate("nope", dir.path()).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}
