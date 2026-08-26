//! The versioned extractor boundary.
//!
//! The core never depends on SCIP types. An extractor is any process that
//! reports which repository files it processed and returns canonical symbol
//! candidates for them.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::canonical::normalize_one_line;
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::policy::{ExtractorConfig, ExtractorProtocol, GeneratedCodePolicy, Policy};
use crate::symbol::{CanonicalNode, SourceLocation};

pub mod native;
pub mod presets;
pub mod scip_adapter;

/// Version of the Symbol Gate extractor contract that external commands target.
pub const EXTRACTOR_CONTRACT_VERSION: u32 = 1;

/// Seconds a version-identification command may run before it is killed.
const VERSION_TIMEOUT_SECS: u64 = 60;

/// How often a running child is polled for completion.
///
/// Short enough that a timeout is enforced promptly, long enough that a
/// long-running index does not spin a core waiting for it.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// How long the pipe readers are given to finish once the child is gone.
///
/// A grandchild that inherited the pipes keeps them open after its parent is
/// killed, so waiting for end of file unconditionally would make the timeout
/// unenforceable. Once the writer closes, end of file arrives immediately, so
/// this only ever costs time in the escaped-grandchild case.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Index path assumed when a `scip` extractor configures no `output_path`.
const DEFAULT_SCIP_OUTPUT: &str = "index.scip";

/// One pre-canonical symbol produced by an extractor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolCandidate {
    /// The canonical node, before policy filtering and label application.
    pub node: CanonicalNode,
    /// Inspection-only source location; never part of canonical identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SourceLocation>,
}

/// What an extractor returned for one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractorOutcome {
    /// Id of the extractor that produced this outcome.
    pub extractor_id: String,
    /// The executable identity observed at run time.
    pub resolved_version: String,
    /// Repository-relative paths the extractor reported processing, sorted.
    pub processed_files: BTreeSet<String>,
    /// Canonical candidates, in extractor order.
    pub candidates: Vec<SymbolCandidate>,
    /// Non-fatal diagnostics the extractor reported.
    pub diagnostics: Vec<String>,
    /// Whether the extractor can report generated-declaration origin.
    pub supports_generated_origin: bool,
}

/// Everything an extractor run needs from the repository and policy.
#[derive(Debug, Clone)]
pub struct ExtractionContext<'a> {
    /// Absolute repository root, used as the process working directory.
    pub root: &'a Path,
    /// Scratch directory for extractor output; never part of scope.
    pub work_dir: PathBuf,
    /// The extractor being run.
    pub config: &'a ExtractorConfig,
    /// The signed policy governing this run.
    pub policy: &'a Policy,
}

/// A source of canonical symbol candidates.
pub trait Extractor {
    /// The configured extractor id.
    fn id(&self) -> &str;

    /// Run the extractor and return its outcome, failing closed on any error.
    fn run(&self, ctx: &ExtractionContext<'_>) -> Result<ExtractorOutcome>;
}

impl Extractor for ExtractorConfig {
    fn id(&self) -> &str {
        &self.id
    }

    fn run(&self, ctx: &ExtractionContext<'_>) -> Result<ExtractorOutcome> {
        // The context carries the configuration that actually governs the run;
        // running one extractor's process under another's context would attach
        // the wrong id and timeout to the result, so refuse rather than guess.
        if ctx.config.id != self.id {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                format!(
                    "extractor `{}` cannot run under a context configured for `{}`",
                    self.id, ctx.config.id
                ),
            )
            .with_detail(ErrorDetail::Extractor(self.id.clone())));
        }
        run(ctx)
    }
}

/// Run one configured extractor, dispatching on its protocol.
pub fn run(ctx: &ExtractionContext<'_>) -> Result<ExtractorOutcome> {
    std::fs::create_dir_all(&ctx.work_dir).map_err(|e| Error::io(&ctx.work_dir, e))?;

    let resolved = resolve_version(ctx.config, ctx.root)?;
    if resolved != ctx.config.pinned_version {
        // The pinned version is part of the signed policy digest, so a drifted
        // executable is a policy change, not an extraction detail.
        return Err(Error::new(
            ErrorCode::PolicyChanged,
            format!(
                "extractor `{}` resolved to `{}` but the signed policy pins `{}`; \
                 an extractor upgrade changes the policy digest and requires explicit reapproval",
                ctx.config.id, resolved, ctx.config.pinned_version
            ),
        )
        .with_detail(ErrorDetail::Extractor(ctx.config.id.clone())));
    }

    let outcome = match ctx.config.protocol {
        ExtractorProtocol::Scip => run_scip(ctx, &resolved)?,
        ExtractorProtocol::Native => run_native(ctx, &resolved)?,
    };
    finish(ctx, outcome)
}

/// Run a SCIP-protocol extractor and convert the index it wrote.
fn run_scip(ctx: &ExtractionContext<'_>, resolved: &str) -> Result<ExtractorOutcome> {
    let index_path = scip_index_path(ctx);

    // A stale index from an earlier run, or one committed to the repository, is
    // attacker-controlled evidence. Never consume a file this run did not write.
    match std::fs::remove_file(&index_path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(Error::io(&index_path, e)),
    }

    let out = run_command_with_timeout(
        &ctx.config.command,
        ctx.root,
        &ctx.config.env,
        ctx.config.timeout_secs,
    )?;
    require_success(ctx.config, &out)?;

    let bytes = std::fs::read(&index_path).map_err(|e| {
        Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "extractor `{}` wrote no SCIP index at {}: {e}",
                ctx.config.id,
                index_path.display()
            ),
        )
        .with_detail(ErrorDetail::Extractor(ctx.config.id.clone()))
        .with_detail(ErrorDetail::File(index_path.display().to_string()))
    })?;

    scip_adapter::convert_index(&bytes, ctx.config, resolved)
}

/// Run a native-protocol extractor and parse the document it printed.
fn run_native(ctx: &ExtractionContext<'_>, resolved: &str) -> Result<ExtractorOutcome> {
    let out = run_command_with_timeout(
        &ctx.config.command,
        ctx.root,
        &ctx.config.env,
        ctx.config.timeout_secs,
    )?;
    require_success(ctx.config, &out)?;
    native::parse(ctx, &out.stdout, resolved)
}

/// Absolute path of the SCIP index a `scip` extractor is expected to write.
fn scip_index_path(ctx: &ExtractionContext<'_>) -> PathBuf {
    let configured = ctx
        .config
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or(DEFAULT_SCIP_OUTPUT);
    let path = Path::new(configured);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        ctx.root.join(path)
    }
}

/// Reject a timed-out or unsuccessful extractor process.
fn require_success(config: &ExtractorConfig, out: &CommandOutput) -> Result<()> {
    if out.timed_out {
        return Err(Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "extractor `{}` exceeded its {}s timeout and was killed: {}",
                config.id,
                config.timeout_secs,
                out.stderr_excerpt()
            ),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone())));
    }
    if !out.is_success() {
        let status = match out.status {
            Some(code) => format!("exit status {code}"),
            None => "termination by signal".to_string(),
        };
        return Err(Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "extractor `{}` failed with {status}: {}",
                config.id,
                out.stderr_excerpt()
            ),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone())));
    }
    Ok(())
}

/// Check an outcome against policy and canonicalize its reported paths.
fn finish(ctx: &ExtractionContext<'_>, mut outcome: ExtractorOutcome) -> Result<ExtractorOutcome> {
    if ctx.policy.generated_code == GeneratedCodePolicy::Require
        && !outcome.supports_generated_origin
    {
        // Claiming completeness an extractor cannot deliver would silently hide
        // every generated declaration from review.
        return Err(Error::new(
            ErrorCode::CoverageUnsupported,
            format!(
                "policy requires generated-declaration origin but extractor `{}` cannot report it",
                ctx.config.id
            ),
        )
        .with_detail(ErrorDetail::Extractor(ctx.config.id.clone())));
    }

    outcome.extractor_id = ctx.config.id.clone();
    let mut processed = BTreeSet::new();
    for raw in std::mem::take(&mut outcome.processed_files) {
        processed.insert(repository_relative(ctx.config, &raw)?);
    }
    outcome.processed_files = processed;
    Ok(outcome)
}

/// Canonicalize an extractor-reported path to a `/`-separated relative path.
///
/// A path that escapes the repository is a coverage claim Symbol Gate cannot
/// honor, so it fails rather than being clamped into scope.
fn repository_relative(config: &ExtractorConfig, raw: &str) -> Result<String> {
    let reject = |reason: &str| {
        Err(Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "extractor `{}` reported processing `{raw}`, which is {reason}",
                config.id
            ),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone()))
        .with_detail(ErrorDetail::File(raw.to_string())))
    };

    let mut parts: Vec<String> = Vec::new();
    for component in Path::new(raw.trim()).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
            Component::ParentDir => return reject("outside the repository root"),
            Component::RootDir | Component::Prefix(_) => return reject("an absolute path"),
        }
    }
    if parts.is_empty() {
        return reject("not a file path");
    }
    Ok(parts.join("/"))
}

/// Observe the extractor executable's version identity.
///
/// Returns the pinned version unchanged when no `version_command` is configured.
pub fn resolve_version(config: &ExtractorConfig, root: &Path) -> Result<String> {
    if config.version_command.is_empty() {
        return Ok(config.pinned_version.clone());
    }

    let out = run_command_with_timeout(
        &config.version_command,
        root,
        &config.env,
        VERSION_TIMEOUT_SECS,
    )?;
    if !out.is_success() {
        let status = if out.timed_out {
            format!("timed out after {VERSION_TIMEOUT_SECS}s")
        } else {
            match out.status {
                Some(code) => format!("exited with status {code}"),
                None => "was terminated by a signal".to_string(),
            }
        };
        return Err(Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "version command for extractor `{}` {status}: {}",
                config.id,
                out.stderr_excerpt()
            ),
        )
        .with_detail(ErrorDetail::Extractor(config.id.clone())));
    }

    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(normalize_one_line)
        .find(|line| !line.is_empty())
        .ok_or_else(|| {
            Error::new(
                ErrorCode::ExtractionFailed,
                format!(
                    "version command for extractor `{}` printed no version line",
                    config.id
                ),
            )
            .with_detail(ErrorDetail::Extractor(config.id.clone()))
        })
}

/// Run a command with a timeout, returning its exit status, stdout, and stderr.
pub fn run_command_with_timeout(
    argv: &[String],
    cwd: &Path,
    env: &[(String, String)],
    timeout_secs: u64,
) -> Result<CommandOutput> {
    let (program, args) = argv.split_first().ok_or_else(|| {
        Error::new(ErrorCode::InvalidArgument, "command argv is empty")
    })?;

    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in env {
        command.env(name, value);
    }

    let mut child = command.spawn().map_err(|e| {
        Error::new(
            ErrorCode::ExtractionFailed,
            format!(
                "cannot run `{program}`: {e}; install it or correct the extractor command in the policy"
            ),
        )
        .with_source(e)
    })?;

    // Both pipes must be drained concurrently: a child that fills a pipe buffer
    // blocks on write forever while the parent waits for it to exit. The readers
    // append into shared buffers so that whatever arrived before a timeout is
    // still reportable without waiting for end of file.
    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stdout_drain = spawn_drain(stdout, Arc::clone(&stdout_buf));
    let stderr_drain = spawn_drain(stderr, Arc::clone(&stderr_buf));

    let deadline =
        (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                return Err(Error::new(
                    ErrorCode::ExtractionFailed,
                    format!("cannot wait for `{program}`: {e}"),
                )
                .with_source(e))
            }
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let _ = child.kill();
            let _ = child.wait();
            timed_out = true;
            break None;
        }
        std::thread::sleep(POLL_INTERVAL);
    };

    Ok(CommandOutput {
        status: status.and_then(|s| s.code()),
        timed_out,
        stdout: collect(stdout_drain, &stdout_buf),
        stderr: collect(stderr_drain, &stderr_buf),
    })
}

/// Read a child pipe into a shared buffer until end of file or a read error.
fn spawn_drain<R: Read + Send + 'static>(
    mut reader: R,
    sink: Arc<Mutex<Vec<u8>>>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => match sink.lock() {
                    Ok(mut buf) => buf.extend_from_slice(&chunk[..n]),
                    Err(_) => break,
                },
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    })
}

/// Take a reader's captured bytes, waiting only up to [`DRAIN_GRACE`] for it.
///
/// A reader still running past the grace period is abandoned rather than joined,
/// so an escaped grandchild holding the pipe cannot stall the caller.
fn collect(handle: JoinHandle<()>, sink: &Mutex<Vec<u8>>) -> Vec<u8> {
    let deadline = Instant::now() + DRAIN_GRACE;
    while !handle.is_finished() && Instant::now() < deadline {
        std::thread::sleep(POLL_INTERVAL);
    }
    if handle.is_finished() {
        let _ = handle.join();
    }
    match sink.lock() {
        Ok(buf) => buf.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// Captured result of a child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Exit code, or `None` when the process was killed by a signal or timeout.
    pub status: Option<i32>,
    /// Whether the process was killed for exceeding its timeout.
    pub timed_out: bool,
    /// Captured standard output.
    pub stdout: Vec<u8>,
    /// Captured standard error.
    pub stderr: Vec<u8>,
}

impl CommandOutput {
    /// Whether the process exited successfully within its timeout.
    pub fn is_success(&self) -> bool {
        !self.timed_out && self.status == Some(0)
    }

    /// Standard error decoded lossily, trimmed, and capped for error messages.
    pub fn stderr_excerpt(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        let trimmed = text.trim();
        if trimmed.len() <= 2000 {
            trimmed.to_string()
        } else {
            format!("{}…", &trimmed[..2000])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{
        default_exclude_globs, default_source_globs, SymbolKindPolicy, UnindexedFilePolicy,
        POLICY_FORMAT_VERSION,
    };

    /// Test fixtures shared with `native`, which builds the same contexts.
    pub(super) fn sample_config(id: &str) -> ExtractorConfig {
        ExtractorConfig {
            id: id.into(),
            language: "rust".into(),
            preset: None,
            protocol: ExtractorProtocol::Native,
            command: Vec::new(),
            version_command: Vec::new(),
            pinned_version: "test 1.0.0".into(),
            output_path: None,
            claims: vec!["**/*.rs".into()],
            timeout_secs: 30,
            unindexed_files: UnindexedFilePolicy::Fail,
            env: Vec::new(),
        }
    }

    pub(super) fn sample_policy(config: &ExtractorConfig) -> Policy {
        Policy {
            format_version: POLICY_FORMAT_VERSION,
            repository_id: "sg-test".into(),
            normalization_version: crate::canonical::NORMALIZATION_VERSION,
            roots: vec!["src".into()],
            exclude: default_exclude_globs(),
            source_globs: default_source_globs(),
            extractors: vec![config.clone()],
            symbol_kinds: SymbolKindPolicy::default(),
            generated_code: GeneratedCodePolicy::Exclude,
            labels: Vec::new(),
        }
    }

    /// Write an executable `/bin/sh` script and return its path.
    #[cfg(unix)]
    pub(super) fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| (*p).to_string()).collect()
    }

    #[test]
    #[cfg(unix)]
    fn successful_command_captures_both_streams() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "ok.sh", "echo out; echo err >&2; exit 0");
        let out = run_command_with_timeout(
            &argv(&[script.to_str().unwrap()]),
            dir.path(),
            &[],
            10,
        )
        .unwrap();
        assert!(out.is_success());
        assert!(!out.timed_out);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "out");
        assert_eq!(out.stderr_excerpt(), "err");
    }

    #[test]
    #[cfg(unix)]
    fn environment_is_added_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "env.sh", "echo \"$SG_TEST_VAR\"; echo \"${PATH:+haspath}\"");
        let out = run_command_with_timeout(
            &argv(&[script.to_str().unwrap()]),
            dir.path(),
            &[("SG_TEST_VAR".to_string(), "present".to_string())],
            10,
        )
        .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("present"), "{text}");
        assert!(text.contains("haspath"), "inherited PATH was cleared: {text}");
    }

    #[test]
    #[cfg(unix)]
    fn a_command_past_its_timeout_is_killed() {
        let dir = tempfile::tempdir().unwrap();
        // `sleep` is a grandchild that inherits the pipes and outlives the shell
        // being killed; the timeout must still be enforced against the wall clock.
        let script = write_script(dir.path(), "slow.sh", "echo starting; sleep 30");
        let started = Instant::now();
        let out =
            run_command_with_timeout(&argv(&[script.to_str().unwrap()]), dir.path(), &[], 1)
                .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.status, None);
        assert!(!out.is_success());
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "returned only after {:?}",
            started.elapsed()
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("starting"));
    }

    #[test]
    #[cfg(unix)]
    fn large_output_does_not_deadlock() {
        let dir = tempfile::tempdir().unwrap();
        // Well past a 64KiB pipe buffer on both streams at once.
        let script = write_script(
            dir.path(),
            "loud.sh",
            "awk 'BEGIN{for(i=0;i<20000;i++) print \"0123456789\"}'\n\
             awk 'BEGIN{for(i=0;i<20000;i++) print \"0123456789\"}' >&2",
        );
        let out = run_command_with_timeout(
            &argv(&[script.to_str().unwrap()]),
            dir.path(),
            &[],
            60,
        )
        .unwrap();
        assert!(out.is_success());
        assert!(out.stdout.len() > 200_000, "stdout was {}", out.stdout.len());
        assert!(out.stderr.len() > 200_000, "stderr was {}", out.stderr.len());
    }

    #[test]
    fn a_missing_executable_fails_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_command_with_timeout(
            &argv(&["symbol-gate-no-such-executable"]),
            dir.path(),
            &[],
            10,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("symbol-gate-no-such-executable"), "{}", err.message);
        assert!(err.message.contains("install it"), "{}", err.message);
    }

    #[test]
    fn an_empty_argv_is_an_invalid_argument() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_command_with_timeout(&[], dir.path(), &[], 10).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    fn no_version_command_resolves_to_the_pinned_version() {
        let dir = tempfile::tempdir().unwrap();
        let config = sample_config("rust");
        assert_eq!(resolve_version(&config, dir.path()).unwrap(), "test 1.0.0");
    }

    #[test]
    #[cfg(unix)]
    fn version_is_the_first_non_empty_normalized_line() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "ver.sh", "echo; echo '   test   1.0.0  '; echo other");
        let mut config = sample_config("rust");
        config.version_command = argv(&[script.to_str().unwrap()]);
        assert_eq!(resolve_version(&config, dir.path()).unwrap(), "test 1.0.0");
    }

    #[test]
    #[cfg(unix)]
    fn a_failing_version_command_fails_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "badver.sh", "echo boom >&2; exit 3");
        let mut config = sample_config("rust");
        config.version_command = argv(&[script.to_str().unwrap()]);
        let err = resolve_version(&config, dir.path()).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("rust"), "{}", err.message);
    }

    #[test]
    #[cfg(unix)]
    fn version_drift_from_the_pin_is_a_policy_change() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "ver.sh", "echo 'test 2.0.0'");
        let mut config = sample_config("rust");
        config.version_command = argv(&[script.to_str().unwrap()]);
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let err = run(&ctx).unwrap_err();
        assert_eq!(err.code, ErrorCode::PolicyChanged);
        assert!(err.message.contains("test 2.0.0"), "{}", err.message);
        assert!(err.message.contains("test 1.0.0"), "{}", err.message);
        assert!(err.message.contains("reapproval"), "{}", err.message);
        assert!(ctx.work_dir.is_dir(), "work dir was not created");
    }

    #[test]
    #[cfg(unix)]
    fn a_stale_scip_index_is_never_consumed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.scip"), b"attacker supplied").unwrap();
        // Exits non-zero without writing an index, so the run must fail rather
        // than fall back to the pre-existing file.
        let script = write_script(dir.path(), "noop.sh", "exit 7");
        let mut config = sample_config("rust");
        config.protocol = ExtractorProtocol::Scip;
        config.command = argv(&[script.to_str().unwrap()]);
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let err = run(&ctx).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(!dir.path().join("index.scip").exists(), "stale index survived");
    }

    #[test]
    fn processed_paths_are_normalized_and_escapes_rejected() {
        let config = sample_config("rust");
        assert_eq!(repository_relative(&config, "./src/lib.rs").unwrap(), "src/lib.rs");
        assert_eq!(repository_relative(&config, "src//a/./b.rs").unwrap(), "src/a/b.rs");
        for bad in ["/etc/passwd", "../outside.rs", "src/../../x.rs", "", "."] {
            let err = repository_relative(&config, bad).unwrap_err();
            assert_eq!(err.code, ErrorCode::ExtractionFailed, "accepted {bad:?}");
        }
    }

    #[test]
    #[cfg(unix)]
    fn required_generated_origin_the_extractor_lacks_is_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let document = serde_json::json!({
            "contract_version": EXTRACTOR_CONTRACT_VERSION,
            "tool_version": "test 1.0.0",
            "processed_files": ["src/lib.rs"],
            "candidates": [],
            "supports_generated_origin": false,
        })
        .to_string();
        let script = write_script(dir.path(), "native.sh", &format!("cat <<'SGEOF'\n{document}\nSGEOF"));
        let mut config = sample_config("rust");
        config.command = argv(&[script.to_str().unwrap()]);
        let mut policy = sample_policy(&config);
        policy.generated_code = GeneratedCodePolicy::Require;
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let err = run(&ctx).unwrap_err();
        assert_eq!(err.code, ErrorCode::CoverageUnsupported);
        assert!(err.message.contains("rust"), "{}", err.message);

        // The same run passes once the policy stops requiring what it cannot give.
        policy.generated_code = GeneratedCodePolicy::Exclude;
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let outcome = run(&ctx).unwrap();
        assert_eq!(outcome.extractor_id, "rust");
        assert_eq!(outcome.resolved_version, "test 1.0.0");
        assert_eq!(outcome.processed_files.iter().cloned().collect::<Vec<_>>(), ["src/lib.rs"]);
    }

    #[test]
    #[cfg(unix)]
    fn a_failing_native_command_fails_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "fail.sh", "echo 'indexer crashed' >&2; exit 2");
        let mut config = sample_config("rust");
        config.command = argv(&[script.to_str().unwrap()]);
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let err = run(&ctx).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("indexer crashed"), "{}", err.message);
        assert!(err.message.contains("exit status 2"), "{}", err.message);
    }

    #[test]
    #[cfg(unix)]
    fn a_native_command_past_its_timeout_fails_extraction() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "hang.sh", "sleep 30");
        let mut config = sample_config("rust");
        config.command = argv(&[script.to_str().unwrap()]);
        config.timeout_secs = 1;
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        let err = run(&ctx).unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.contains("timeout"), "{}", err.message);
    }

    #[test]
    fn the_default_scip_output_path_is_repository_relative() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = sample_config("rust");
        config.protocol = ExtractorProtocol::Scip;
        let policy = sample_policy(&config);
        let ctx = ExtractionContext {
            root: dir.path(),
            work_dir: dir.path().join("work"),
            config: &config,
            policy: &policy,
        };
        assert_eq!(scip_index_path(&ctx), dir.path().join("index.scip"));

        let mut config = config.clone();
        config.output_path = Some("out/idx.scip".into());
        let ctx = ExtractionContext { config: &config, ..ctx };
        assert_eq!(scip_index_path(&ctx), dir.path().join("out/idx.scip"));
    }
}
