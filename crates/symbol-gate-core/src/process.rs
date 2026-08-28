//! Running external commands under a timeout, with bounded output capture.
//!
//! Symbol Gate shells out to two kinds of untrusted process: language indexers
//! named by the repository's policy, and the reviewer's own signer. Both need
//! the same three guarantees — the pipes are drained so a chatty child cannot
//! deadlock, the deadline is enforced against the wall clock even when the child
//! spawns helpers that outlive it, and capture is bounded so a runaway process
//! cannot exhaust memory. They live here once so a fix cannot land in one copy
//! and miss the other.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::error::{Error, ErrorCode, Result};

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

/// Most bytes retained from one captured stream.
///
/// Beyond this the reader keeps draining — so the child is never blocked on a
/// full pipe — but discards what it reads and counts it. Without a cap, a
/// process printing in a loop buffers gigabytes before its deadline expires.
pub const MAX_CAPTURED_BYTES: usize = 64 * 1024 * 1024;

/// Most bytes of standard error quoted into an error message.
const STDERR_EXCERPT_BYTES: usize = 2000;

/// Captured result of a child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    /// Exit code, or `None` when the process was killed by a signal or timeout.
    pub status: Option<i32>,
    /// Whether the process was killed for exceeding its timeout.
    pub timed_out: bool,
    /// Whether captured output hit [`MAX_CAPTURED_BYTES`] and lost bytes.
    pub truncated: bool,
    /// Bytes read and discarded past the cap; non-zero exactly when `truncated`.
    pub discarded_bytes: u64,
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
    ///
    /// The cap lands on a character boundary: the captured bytes are arbitrary
    /// UTF-8 from an untrusted process, and slicing a multi-byte character in
    /// half would panic on the one path whose whole job is to report a failure.
    pub fn stderr_excerpt(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        let trimmed = text.trim();
        if trimmed.len() <= STDERR_EXCERPT_BYTES {
            return trimmed.to_string();
        }
        let end = (0..=STDERR_EXCERPT_BYTES)
            .rev()
            .find(|index| trimmed.is_char_boundary(*index))
            .unwrap_or(0);
        format!("{}…", &trimmed[..end])
    }
}

/// One command to run, and how to classify its failures.
#[derive(Debug, Clone)]
pub struct Invocation<'a> {
    /// Program and arguments; `argv[0]` is the executable.
    pub argv: &'a [String],
    /// Working directory, or `None` to inherit this process's.
    pub cwd: Option<&'a Path>,
    /// Environment variables added to the inherited environment, in order.
    ///
    /// Later entries win, so a caller can supply defaults first and let
    /// policy-supplied values override them.
    pub env: &'a [(String, String)],
    /// Bytes to write to the child's stdin, or `None` to close it.
    pub stdin: Option<&'a [u8]>,
    /// Seconds before the child is killed; `0` disables the deadline entirely.
    ///
    /// Only internal callers may pass `0`: `Policy::validate` rejects a zero
    /// extractor timeout so that repository contents cannot ask for a process
    /// that never gets killed.
    pub timeout_secs: u64,
    /// Error code for a process that cannot be spawned or waited on.
    pub failure_code: ErrorCode,
    /// Noun naming the process in failure messages, such as `extractor`.
    pub role: &'a str,
    /// Guidance appended to a spawn failure, such as how to install the tool.
    pub spawn_hint: Option<&'a str>,
}

/// Run a command to completion, a timeout, or a spawn failure.
pub fn run(invocation: &Invocation<'_>) -> Result<CommandOutput> {
    let Invocation { argv, role, failure_code, .. } = *invocation;

    let (program, args) = argv.split_first().ok_or_else(|| {
        Error::new(ErrorCode::InvalidArgument, format!("{role} argv is empty"))
    })?;

    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(if invocation.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = invocation.cwd {
        command.current_dir(cwd);
    }
    for (name, value) in invocation.env {
        command.env(name, value);
    }

    let mut child = command.spawn().map_err(|e| {
        let hint = invocation.spawn_hint.map(|h| format!("; {h}")).unwrap_or_default();
        Error::new(failure_code, format!("cannot run {role} `{program}`: {e}{hint}"))
            .with_source(e)
    })?;

    // stdin, stdout, and stderr must all move concurrently: a child that fills a
    // pipe buffer blocks on write forever while the parent waits for it to exit.
    let feed = invocation.stdin.map(|bytes| {
        let mut stdin = child.stdin.take().expect("stdin was piped");
        let payload = bytes.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&payload);
            let _ = stdin.flush();
            drop(stdin);
        })
    });

    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let discarded = Arc::new(AtomicU64::new(0));
    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stdout_drain = spawn_drain(stdout, Arc::clone(&stdout_buf), Arc::clone(&discarded));
    let stderr_drain = spawn_drain(stderr, Arc::clone(&stderr_buf), Arc::clone(&discarded));

    let deadline = (invocation.timeout_secs > 0)
        .then(|| Instant::now() + Duration::from_secs(invocation.timeout_secs));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                return Err(Error::new(
                    failure_code,
                    format!("cannot wait for {role} `{program}`: {e}"),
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

    // The writer is already unblocked once the child is gone; a child that never
    // read its input leaves it finishing with a broken pipe.
    if let Some(feed) = feed {
        let _ = feed.join();
    }

    let stdout = collect(stdout_drain, &stdout_buf);
    let stderr = collect(stderr_drain, &stderr_buf);
    let discarded_bytes = discarded.load(Ordering::Relaxed);

    Ok(CommandOutput {
        status: status.and_then(|s| s.code()),
        timed_out,
        truncated: discarded_bytes > 0,
        discarded_bytes,
        stdout,
        stderr,
    })
}

/// Run a command with stdin closed, failing as an extraction error.
///
/// The shape every extractor call site uses; signers go through [`run`] because
/// they are fed their payload on stdin and fail with a different code.
pub fn run_command_with_timeout(
    argv: &[String],
    cwd: &Path,
    env: &[(String, String)],
    timeout_secs: u64,
) -> Result<CommandOutput> {
    run(&Invocation {
        argv,
        cwd: Some(cwd),
        env,
        stdin: None,
        timeout_secs,
        failure_code: ErrorCode::ExtractionFailed,
        role: "extractor",
        spawn_hint: Some("install it or correct the extractor command in the policy"),
    })
}

/// Read a child pipe into a shared buffer, discarding and counting past the cap.
///
/// Draining continues after the cap so the child is never blocked on a full
/// pipe; only the retained bytes are bounded.
fn spawn_drain<R: Read + Send + 'static>(
    mut reader: R,
    sink: Arc<Mutex<Vec<u8>>>,
    discarded: Arc<AtomicU64>,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let Ok(mut buf) = sink.lock() else { break };
                    let room = MAX_CAPTURED_BYTES.saturating_sub(buf.len());
                    let kept = n.min(room);
                    buf.extend_from_slice(&chunk[..kept]);
                    if kept < n {
                        discarded.fetch_add((n - kept) as u64, Ordering::Relaxed);
                    }
                }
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

#[cfg(test)]
/// Shared across the crate's test modules: `extractor` drives the same runner
/// and needs the same script fixtures, and two copies would drift.
pub(crate) mod tests {
    use super::*;

    /// Write an executable `/bin/sh` script and return its path.
    #[cfg(unix)]
    pub(crate) fn write_script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|p| (*p).to_string()).collect()
    }

    fn output(stderr: &str) -> CommandOutput {
        CommandOutput {
            status: Some(1),
            timed_out: false,
            truncated: false,
            discarded_bytes: 0,
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    #[test]
    fn stderr_excerpt_truncates_on_a_character_boundary() {
        // Regression for B1: the cap used to be a raw byte slice, so a multi-byte
        // character straddling it panicked on the one path that exists to report
        // a failure — turning exit code 3 into a 101 panic.
        let mut noisy = "a".repeat(STDERR_EXCERPT_BYTES - 1);
        noisy.push('é');
        assert!(noisy.len() > STDERR_EXCERPT_BYTES);
        assert!(!noisy.is_char_boundary(STDERR_EXCERPT_BYTES));

        let excerpt = output(&noisy).stderr_excerpt();
        assert!(excerpt.ends_with('…'));
        assert_eq!(excerpt.chars().count(), STDERR_EXCERPT_BYTES);
    }

    #[test]
    fn stderr_excerpt_survives_every_boundary_offset() {
        // Every alignment of a 2-, 3-, and 4-byte character across the cap.
        for filler in 0..8 {
            for wide in ['é', '☃', '🙂'] {
                let mut text = "a".repeat(STDERR_EXCERPT_BYTES - filler);
                text.push(wide);
                text.push_str(&"b".repeat(16));
                // The point is that it does not panic and stays whole; the
                // ellipsis is appended after the cut, so it is 3 bytes over.
                let excerpt = output(&text).stderr_excerpt();
                assert!(excerpt.ends_with('…'));
                assert!(excerpt.len() <= STDERR_EXCERPT_BYTES + '…'.len_utf8());
            }
        }
    }

    #[test]
    fn stderr_excerpt_keeps_short_output_whole() {
        assert_eq!(output("  boom  ").stderr_excerpt(), "boom");
        assert_eq!(output("").stderr_excerpt(), "");
        assert_eq!(output("héllo").stderr_excerpt(), "héllo");
    }

    #[test]
    #[cfg(unix)]
    fn capture_is_bounded_and_reports_what_it_discarded() {
        // Regression for S1: an unbounded `Vec` let a looping child buffer
        // gigabytes before its deadline ever fired.
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "loud.sh", "yes AAAA");
        let out =
            run_command_with_timeout(&argv(&[script.to_str().unwrap()]), dir.path(), &[], 2)
                .unwrap();

        assert!(out.timed_out, "the writer should have been killed by the deadline");
        assert!(out.truncated);
        assert!(out.discarded_bytes > 0);
        assert!(
            out.stdout.len() <= MAX_CAPTURED_BYTES,
            "retained {} bytes, cap is {MAX_CAPTURED_BYTES}",
            out.stdout.len()
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_child_is_never_blocked_by_the_cap() {
        // Draining continues past the cap, so a child that writes more than the
        // cap and then exits still exits — it is not wedged on a full pipe.
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(
            dir.path(),
            "chatty.sh",
            "awk 'BEGIN{for(i=0;i<20000;i++) print \"0123456789\"}'; echo done",
        );
        let out =
            run_command_with_timeout(&argv(&[script.to_str().unwrap()]), dir.path(), &[], 60)
                .unwrap();
        assert!(out.is_success());
        assert!(!out.truncated, "220KB is far below the cap");
        assert!(String::from_utf8_lossy(&out.stdout).ends_with("done\n"));
    }

    #[test]
    #[cfg(unix)]
    fn stdin_is_fed_when_supplied_and_closed_otherwise() {
        let dir = tempfile::tempdir().unwrap();
        let script = write_script(dir.path(), "cat.sh", "cat");

        let fed = run(&Invocation {
            argv: &argv(&[script.to_str().unwrap()]),
            cwd: Some(dir.path()),
            env: &[],
            stdin: Some(b"payload"),
            timeout_secs: 10,
            failure_code: ErrorCode::ExtractionFailed,
            role: "signer",
            spawn_hint: None,
        })
        .unwrap();
        assert_eq!(fed.stdout, b"payload");

        let closed =
            run_command_with_timeout(&argv(&[script.to_str().unwrap()]), dir.path(), &[], 10)
                .unwrap();
        assert!(closed.is_success());
        assert!(closed.stdout.is_empty());
    }

    #[test]
    fn an_empty_argv_names_the_role() {
        let err = run(&Invocation {
            argv: &[],
            cwd: None,
            env: &[],
            stdin: None,
            timeout_secs: 1,
            failure_code: ErrorCode::ExtractionFailed,
            role: "signer",
            spawn_hint: None,
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert_eq!(err.message, "signer argv is empty");
    }

    #[test]
    fn a_spawn_failure_carries_the_caller_s_code_and_hint() {
        let err = run(&Invocation {
            argv: &argv(&["symbol-gate-no-such-executable"]),
            cwd: None,
            env: &[],
            stdin: None,
            timeout_secs: 1,
            failure_code: ErrorCode::ExtractionFailed,
            role: "signer",
            spawn_hint: None,
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::ExtractionFailed);
        assert!(err.message.starts_with("cannot run signer `symbol-gate-no-such-executable`"));
    }
}
