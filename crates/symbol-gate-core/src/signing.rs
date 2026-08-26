//! Signing and signature verification.
//!
//! Verification is in-process. Signing delegates to a process or hardware-backed
//! key that a coding agent cannot invoke autonomously. Trusted public keys always
//! come from outside candidate repository authority.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ssh_key::{HashAlg, PrivateKey, PublicKey, SshSig};

use crate::approval::SIGNATURE_NAMESPACE;
use crate::error::{Error, ErrorCode, ErrorDetail, Result};
use crate::store::{write_atomic, UserPaths};

/// How often a running signer process is polled for completion.
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/// How long the pipe readers are given to finish once the child is gone.
///
/// A process that inherited the pipes keeps them open after the signer exits,
/// so waiting for end of file unconditionally would make the timeout
/// unenforceable.
const DRAIN_GRACE: Duration = Duration::from_secs(2);

/// Seconds `ssh-keygen` may run before signing fails.
///
/// Generous because a hardware-backed key waits for a physical touch.
const SSH_KEYGEN_TIMEOUT_SECS: u64 = 300;

/// How Symbol Gate obtains a detached signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignerConfig {
    /// `ssh-keygen -Y sign` against a private key file or agent-held key.
    Ssh {
        /// Path to the private key, or a public key when the agent holds the private half.
        key_path: PathBuf,
        /// Whether to sign through `ssh-agent` rather than reading the key file.
        #[serde(default)]
        use_agent: bool,
    },
    /// A caller-supplied command conforming to the external-signer contract.
    ///
    /// The command receives the exact statement bytes on stdin, the namespace in
    /// `SYMBOL_GATE_NAMESPACE`, and the contract version in
    /// `SYMBOL_GATE_SIGNER_CONTRACT`, and writes an armored detached OpenSSH
    /// signature to stdout.
    Command {
        /// Argv of the signer command.
        argv: Vec<String>,
        /// Seconds before the signer is killed and signing fails.
        #[serde(default = "default_signer_timeout")]
        timeout_secs: u64,
    },
}

fn default_signer_timeout() -> u64 {
    300
}

/// Version of the external-signer contract this build implements.
pub const SIGNER_CONTRACT_VERSION: u32 = 1;

/// A source of detached signatures over exact statement bytes.
pub trait Signer {
    /// Sign the exact bytes, returning an armored detached OpenSSH signature.
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>>;

    /// Informational identity of the signing key, for `signer_hint`.
    fn hint(&self) -> Option<String>;
}

/// Build a signer from configuration.
pub fn signer_for(config: &SignerConfig) -> Result<Box<dyn Signer>> {
    match config {
        SignerConfig::Ssh { key_path, use_agent } => {
            Ok(Box::new(SshKeygenSigner::new(key_path, *use_agent)?))
        }
        SignerConfig::Command { argv, timeout_secs } => {
            Ok(Box::new(CommandSigner::new(argv, *timeout_secs)?))
        }
    }
}

/// Signing through the system `ssh-keygen`.
///
/// Symbol Gate never reads a private key itself: the key file path is handed to
/// `ssh-keygen`, which is also the plug-in point for keys Symbol Gate could not
/// use directly. A FIDO security key or a PKCS#11 token is loaded into
/// `ssh-agent` and signed through it with `use_agent`, so the private half stays
/// in hardware and every signature costs a deliberate human touch — which is the
/// property the whole gate rests on.
struct SshKeygenSigner {
    /// Path passed to `ssh-keygen -f`.
    key_arg: PathBuf,
    /// Whether to sign through `ssh-agent` (`-U`).
    use_agent: bool,
    /// The public half, used to check that the signer signed with the right key.
    public_key: PublicKey,
    /// The public key's SHA-256 fingerprint.
    fingerprint: String,
}

impl SshKeygenSigner {
    fn new(key_path: &Path, use_agent: bool) -> Result<Self> {
        let text = std::fs::read_to_string(key_path).map_err(|e| {
            Error::new(
                ErrorCode::InvalidArgument,
                format!("cannot read signing key {}: {e}", key_path.display()),
            )
            .with_detail(ErrorDetail::File(key_path.display().to_string()))
            .with_source(e)
        })?;

        let sibling = sibling_public_key(key_path);
        let sibling_key = std::fs::read_to_string(&sibling)
            .ok()
            .and_then(|t| PublicKey::from_openssh(t.trim()).ok());

        let (key_arg, public_key) = match PublicKey::from_openssh(text.trim()) {
            Ok(public) => (key_path.to_path_buf(), public),
            Err(_) => match (use_agent, sibling_key) {
                // `-U` tells ssh-keygen the named file is a public key whose
                // private half the agent holds, so a private key path is wrong.
                (true, Some(public)) => (sibling, public),
                (true, None) => {
                    return Err(Error::new(
                        ErrorCode::InvalidArgument,
                        format!(
                            "signing through ssh-agent needs a public key: {} is not an OpenSSH \
                             public key and {} does not exist",
                            key_path.display(),
                            sibling.display()
                        ),
                    )
                    .with_detail(ErrorDetail::File(key_path.display().to_string())))
                }
                (false, Some(public)) => (key_path.to_path_buf(), public),
                (false, None) => {
                    // Fall back to the public half carried in the private key
                    // container, which is cleartext even when the key is
                    // encrypted. Parsing it reveals no secret material.
                    let public = PrivateKey::from_openssh(&text)
                        .map(|key| key.public_key().clone())
                        .map_err(|e| {
                            Error::new(
                                ErrorCode::InvalidArgument,
                                format!(
                                    "{} is neither an OpenSSH public key nor a readable OpenSSH \
                                     private key: {e}",
                                    key_path.display()
                                ),
                            )
                            .with_detail(ErrorDetail::File(key_path.display().to_string()))
                            .with_source(e)
                        })?;
                    (key_path.to_path_buf(), public)
                }
            },
        };

        let fingerprint = public_key.fingerprint(HashAlg::Sha256).to_string();
        Ok(Self { key_arg, use_agent, public_key, fingerprint })
    }
}

impl Signer for SshKeygenSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        // `-Y sign` writes the armored signature to stdout when the message came
        // from standard input, so no temporary file carries the statement.
        let mut argv = vec![
            "ssh-keygen".to_string(),
            "-Y".to_string(),
            "sign".to_string(),
            "-n".to_string(),
            SIGNATURE_NAMESPACE.to_string(),
            "-f".to_string(),
            self.key_arg.display().to_string(),
        ];
        if self.use_agent {
            argv.push("-U".to_string());
        }
        argv.push("-".to_string());

        let run = run_with_stdin(&argv, message, &[], SSH_KEYGEN_TIMEOUT_SECS)?;
        require_signer_success(&argv, &run)?;
        let signature = run.stdout;
        check_own_output(&signature, message, Some(&self.public_key))?;
        Ok(signature)
    }

    fn hint(&self) -> Option<String> {
        Some(self.fingerprint.clone())
    }
}

/// The conventional public key path beside a private key.
fn sibling_public_key(key_path: &Path) -> PathBuf {
    let mut name = key_path.as_os_str().to_os_string();
    name.push(".pub");
    PathBuf::from(name)
}

/// Signing through a caller-supplied external command.
struct CommandSigner {
    argv: Vec<String>,
    timeout_secs: u64,
}

impl CommandSigner {
    fn new(argv: &[String], timeout_secs: u64) -> Result<Self> {
        if argv.is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidArgument,
                "external signer argv is empty",
            ));
        }
        Ok(Self { argv: argv.to_vec(), timeout_secs })
    }
}

impl Signer for CommandSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>> {
        let env = [
            ("SYMBOL_GATE_NAMESPACE".to_string(), SIGNATURE_NAMESPACE.to_string()),
            (
                "SYMBOL_GATE_SIGNER_CONTRACT".to_string(),
                SIGNER_CONTRACT_VERSION.to_string(),
            ),
        ];
        let run = run_with_stdin(&self.argv, message, &env, self.timeout_secs)?;
        require_signer_success(&self.argv, &run)?;
        let signature = run.stdout;
        // The configured key is unknown for an external signer, so the strongest
        // available check is that the returned signature verifies under our
        // namespace, against its own embedded key, over exactly these bytes.
        check_own_output(&signature, message, None)?;
        Ok(signature)
    }

    fn hint(&self) -> Option<String> {
        self.argv.first().cloned()
    }
}

/// Reject a signer run that did not exit cleanly.
fn require_signer_success(argv: &[String], run: &CommandRun) -> Result<()> {
    let program = argv.first().map(String::as_str).unwrap_or("signer");
    if run.timed_out {
        return Err(Error::new(
            ErrorCode::SignerFailed,
            format!(
                "signer `{program}` was killed for exceeding its timeout{}",
                stderr_suffix(&run.stderr)
            ),
        ));
    }
    match run.status {
        Some(0) => Ok(()),
        Some(code) => Err(Error::new(
            ErrorCode::SignerFailed,
            format!("signer `{program}` exited {code}{}", stderr_suffix(&run.stderr)),
        )),
        None => Err(Error::new(
            ErrorCode::SignerFailed,
            format!(
                "signer `{program}` was terminated by a signal{}",
                stderr_suffix(&run.stderr)
            ),
        )),
    }
}

/// Render captured stderr for an error message, or nothing when it is empty.
fn stderr_suffix(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(": {trimmed}")
    }
}

/// Check that a signer's own output is a usable signature over the exact message.
///
/// A signer runs outside this process and may be handed different bytes than it
/// reports signing, or be configured for the wrong key or namespace. Verifying
/// the result before returning it means a stored signature that fails
/// verification is always a tampering finding, never a signing accident.
fn check_own_output(
    signature: &[u8],
    message: &[u8],
    expected: Option<&PublicKey>,
) -> Result<()> {
    let sig = SshSig::from_pem(signature).map_err(|e| {
        Error::new(
            ErrorCode::SignerFailed,
            format!("signer did not return an armored OpenSSH signature: {e}"),
        )
        .with_source(e)
    })?;

    if sig.namespace() != SIGNATURE_NAMESPACE {
        return Err(Error::new(
            ErrorCode::SignerFailed,
            format!(
                "signer produced a signature under namespace `{}` instead of `{SIGNATURE_NAMESPACE}`",
                sig.namespace()
            ),
        ));
    }

    let signing_key = PublicKey::new(sig.public_key().clone(), "");
    if let Some(expected) = expected {
        if expected.key_data() != sig.public_key() {
            return Err(Error::new(
                ErrorCode::SignerFailed,
                format!(
                    "signer signed with key {} instead of the configured key {}",
                    signing_key.fingerprint(HashAlg::Sha256),
                    expected.fingerprint(HashAlg::Sha256)
                ),
            ));
        }
    }

    signing_key
        .verify(SIGNATURE_NAMESPACE, message, &sig)
        .map_err(|e| {
            Error::new(
                ErrorCode::SignerFailed,
                format!(
                    "the signature the signer returned does not verify over the bytes it was \
                     given: {e}"
                ),
            )
            .with_source(e)
        })
}

/// Captured result of a signer process.
struct CommandRun {
    /// Exit code, or `None` when the process was killed by a signal or timeout.
    status: Option<i32>,
    /// Whether the process was killed for exceeding its timeout.
    timed_out: bool,
    /// Captured standard output.
    stdout: Vec<u8>,
    /// Captured standard error.
    stderr: Vec<u8>,
}

/// Run a command with bytes on stdin, capturing output under a timeout.
///
/// Deliberately not `extractor::run_command_with_timeout`: signers are fed the
/// statement on stdin, extractors are run with stdin closed, and the two live on
/// opposite sides of the trust boundary.
fn run_with_stdin(
    argv: &[String],
    stdin_bytes: &[u8],
    env: &[(String, String)],
    timeout_secs: u64,
) -> Result<CommandRun> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| Error::new(ErrorCode::InvalidArgument, "signer argv is empty"))?;

    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in env {
        command.env(name, value);
    }

    let mut child = command.spawn().map_err(|e| {
        Error::new(
            ErrorCode::SignerFailed,
            format!("cannot run signer `{program}`: {e}"),
        )
        .with_source(e)
    })?;

    // stdin, stdout, and stderr must all move concurrently: a signer that fills
    // a pipe buffer blocks forever while the parent waits for it to exit.
    let mut stdin = child.stdin.take().expect("stdin was piped");
    let payload = stdin_bytes.to_vec();
    let feed = std::thread::spawn(move || {
        let _ = stdin.write_all(&payload);
        let _ = stdin.flush();
        drop(stdin);
    });

    let stdout = child.stdout.take().expect("stdout was piped");
    let stderr = child.stderr.take().expect("stderr was piped");
    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stdout_drain = spawn_drain(stdout, Arc::clone(&stdout_buf));
    let stderr_drain = spawn_drain(stderr, Arc::clone(&stderr_buf));

    let deadline = (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(e) => {
                return Err(Error::new(
                    ErrorCode::SignerFailed,
                    format!("cannot wait for signer `{program}`: {e}"),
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

    // The writer is already unblocked once the child is gone; a signer that never
    // read its input leaves it finishing with a broken pipe.
    let _ = feed.join();

    Ok(CommandRun {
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

/// A public key Symbol Gate will accept approvals from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedKey {
    /// The OpenSSH public key line.
    pub openssh: String,
    /// The key's OpenSSH SHA-256 fingerprint.
    pub fingerprint: String,
    /// Where the key was loaded from, for honest reporting.
    pub source: String,
}

/// The set of externally supplied keys approval may come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedKeys {
    /// Accepted keys, in load order.
    pub keys: Vec<TrustedKey>,
}

impl TrustedKeys {
    /// Load keys from an explicit path, which may be a single key or an
    /// `authorized_keys`-style list.
    ///
    /// Blank lines and `#` comments are skipped; any other unparseable line is a
    /// failure rather than a silent omission, because a trust file one line
    /// shorter than its author believes is a security hole.
    pub fn from_path(path: &Path) -> Result<TrustedKeys> {
        let bytes = crate::store::read_file(path)?;
        parse_trusted_keys(&bytes, path)
    }

    /// Load keys from the user-local trust store.
    ///
    /// This store lives under `SYMBOL_GATE_HOME` or the platform data directory,
    /// outside every repository. Nothing a candidate repository contains can add
    /// to it, rename it, or point verification at a different file: a key named
    /// by repository contents has no authority, and that separation is the only
    /// reason a signature means anything here.
    ///
    /// A missing store is [`ErrorCode::TrustedKeyMissing`], never an empty set:
    /// verifying against no keys would succeed at checking nothing.
    pub fn from_user_store(user: &crate::store::UserPaths) -> Result<TrustedKeys> {
        let path = user.trust_store();
        match std::fs::read(&path) {
            Ok(bytes) => parse_trusted_keys(&bytes, &path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Error::new(
                ErrorCode::TrustedKeyMissing,
                format!(
                    "no user-local trust store at {}; add an approver's public key there or pass \
                     --trusted-key",
                    path.display()
                ),
            )
            .with_detail(ErrorDetail::File(path.display().to_string()))),
            Err(e) => Err(Error::io(&path, e)),
        }
    }

    /// Whether any key is present.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// Parse an `authorized_keys`-style document into trusted keys.
fn parse_trusted_keys(bytes: &[u8], path: &Path) -> Result<TrustedKeys> {
    let display = path.display().to_string();
    let text = std::str::from_utf8(bytes).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("{display} is not valid UTF-8 and cannot be a trusted key file: {e}"),
        )
        .with_detail(ErrorDetail::File(display.clone()))
        .with_source(e)
    })?;

    // A private key here is a caller mistake with an expensive failure mode:
    // handing the file to anything else would leak it. Refuse before parsing.
    if text.contains("PRIVATE KEY-----") {
        return Err(Error::new(
            ErrorCode::InvalidArgument,
            format!(
                "{display} is a private key; pass the matching `.pub` public key instead. \
                 Symbol Gate never needs a private key to verify."
            ),
        )
        .with_detail(ErrorDetail::File(display)));
    }

    let mut keys = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let source = format!("{display}:{}", index + 1);
        let key = PublicKey::from_openssh(line).map_err(|e| {
            Error::new(
                ErrorCode::InvalidArgument,
                format!("{source}: not an OpenSSH public key: {e}"),
            )
            .with_detail(ErrorDetail::File(display.clone()))
            .with_source(e)
        })?;
        keys.push(TrustedKey {
            openssh: line.to_string(),
            fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
            source,
        });
    }

    if keys.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            format!("{display} contains no usable public keys"),
        )
        .with_detail(ErrorDetail::File(display)));
    }
    Ok(TrustedKeys { keys })
}

/// The outcome of checking a detached signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureCheck {
    /// The signing key's OpenSSH SHA-256 fingerprint.
    pub fingerprint: String,
    /// The namespace the signature was made under.
    pub namespace: String,
    /// Where the trusted key came from.
    pub trusted_key_source: String,
}

/// Verify a detached OpenSSH signature over exact message bytes.
///
/// Enforces the `symbol-gate-v1` namespace and accepts only keys in `trusted`.
/// A cryptographically valid signature from an untrusted key fails as untrusted,
/// not as invalid.
pub fn verify_detached(
    message: &[u8],
    signature: &[u8],
    trusted: &TrustedKeys,
) -> Result<SignatureCheck> {
    if trusted.is_empty() {
        return Err(Error::new(
            ErrorCode::TrustedKeyMissing,
            "no trusted public key was supplied; verification against an empty trusted set \
             would check nothing",
        ));
    }

    let sig = SshSig::from_pem(signature).map_err(|e| {
        Error::new(
            ErrorCode::SignatureInvalid,
            format!("signature is not a readable armored OpenSSH signature: {e}"),
        )
        .with_source(e)
    })?;

    // Namespace separation is what stops a signature the user made for another
    // protocol — `git`, `file`, another tool's namespace — from approving a
    // symbol surface. The bytes may be identical; the intent was not.
    if sig.namespace() != SIGNATURE_NAMESPACE {
        return Err(Error::new(
            ErrorCode::SignatureInvalid,
            format!(
                "signature was made under namespace `{}`, not `{SIGNATURE_NAMESPACE}`; a \
                 signature made for another purpose cannot approve a symbol surface",
                sig.namespace()
            ),
        ));
    }

    let signer_fingerprint = sig.public_key().fingerprint(HashAlg::Sha256).to_string();

    let mut matched: Option<(&TrustedKey, PublicKey)> = None;
    for trusted_key in &trusted.keys {
        let public = parse_trusted_key(trusted_key)?;
        if public.key_data() == sig.public_key() {
            matched = Some((trusted_key, public));
            break;
        }
    }

    let Some((trusted_key, public)) = matched else {
        // Try every trusted key anyway so the reported verdict is the one the
        // cryptography actually supports rather than an inference from the
        // fingerprint index. None can succeed — `verify` compares key data
        // first — but a future key type with a different equality would be
        // caught here rather than silently rejected.
        for candidate in &trusted.keys {
            let public = parse_trusted_key(candidate)?;
            if public.verify(SIGNATURE_NAMESPACE, message, &sig).is_ok() {
                return Ok(SignatureCheck {
                    fingerprint: candidate.fingerprint.clone(),
                    namespace: sig.namespace().to_string(),
                    trusted_key_source: candidate.source.clone(),
                });
            }
        }
        return Err(Error::new(
            ErrorCode::SignerUntrusted,
            format!(
                "signature is valid in form but was made by key {signer_fingerprint}, which is \
                 not among the {} trusted key(s)",
                trusted.keys.len()
            ),
        )
        .with_detail(ErrorDetail::Note(signer_fingerprint)));
    };

    public
        .verify(SIGNATURE_NAMESPACE, message, &sig)
        .map_err(|e| {
            Error::new(
                ErrorCode::SignatureInvalid,
                format!(
                    "signature by trusted key {signer_fingerprint} does not verify over these \
                     exact bytes: {e}"
                ),
            )
            .with_source(e)
        })?;

    Ok(SignatureCheck {
        fingerprint: signer_fingerprint,
        namespace: sig.namespace().to_string(),
        trusted_key_source: trusted_key.source.clone(),
    })
}

/// Re-parse a loaded trusted key, which every loader has already validated.
fn parse_trusted_key(key: &TrustedKey) -> Result<PublicKey> {
    PublicKey::from_openssh(&key.openssh).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("trusted key from {} is not an OpenSSH public key: {e}", key.source),
        )
        .with_source(e)
    })
}

/// The OpenSSH SHA-256 fingerprint of a public key line.
pub fn fingerprint(openssh_public_key: &str) -> Result<String> {
    let key = PublicKey::from_openssh(openssh_public_key.trim()).map_err(|e| {
        Error::new(
            ErrorCode::InvalidArgument,
            format!("not an OpenSSH public key: {e}"),
        )
        .with_source(e)
    })?;
    Ok(key.fingerprint(HashAlg::Sha256).to_string())
}

/// Read the persisted signer configuration from user-local state.
///
/// Absence is `Ok(None)`; a file that exists but cannot be understood is an
/// error, because silently falling back to "no signer configured" would hide a
/// hardware-key configuration the user believes is in force.
pub fn load_signer_config(user: &crate::store::UserPaths) -> Result<Option<SignerConfig>> {
    let path = user.signer_config();
    match std::fs::read(&path) {
        Ok(bytes) => {
            let config: SignerConfig = serde_json::from_slice(&bytes).map_err(|e| {
                Error::new(
                    ErrorCode::Malformed,
                    format!("{}: malformed signer configuration: {e}", path.display()),
                )
                .with_detail(ErrorDetail::File(path.display().to_string()))
                .with_source(e)
            })?;
            Ok(Some(config))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::io(&path, e)),
    }
}

/// Persist signer configuration to user-local state.
pub fn save_signer_config(user: &UserPaths, config: &SignerConfig) -> Result<()> {
    let bytes = crate::canonical::to_canonical_bytes(config)?;
    write_atomic(&user.signer_config(), &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &[u8] = b"{\"format_version\":1,\"repository_id\":\"sg-aaaa\"}";

    /// Skip a test that needs the system `ssh-keygen` when there is none.
    macro_rules! need_ssh_keygen {
        () => {
            if Command::new("ssh-keygen").output().is_err() {
                eprintln!("skipping: ssh-keygen is not available on this machine");
                return;
            }
        };
    }

    /// Generate a throwaway unencrypted ed25519 key pair, returning the private path.
    fn generate_key(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        let out = Command::new("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "symbol-gate-test", "-q", "-f"])
            .arg(&path)
            .output()
            .expect("ssh-keygen runs");
        assert!(
            out.status.success(),
            "ssh-keygen failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        path
    }

    fn public_text(key_path: &Path) -> String {
        std::fs::read_to_string(sibling_public_key(key_path)).unwrap()
    }

    /// Write a trust file containing the given public key lines.
    fn trust_file(dir: &Path, name: &str, lines: &[&str]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, lines.join("\n")).unwrap();
        path
    }

    fn ssh_signer(key_path: &Path) -> Box<dyn Signer> {
        signer_for(&SignerConfig::Ssh {
            key_path: key_path.to_path_buf(),
            use_agent: false,
        })
        .unwrap()
    }

    /// Sign bytes directly with `ssh-keygen` under an arbitrary namespace.
    fn sign_raw(key_path: &Path, namespace: &str, message: &[u8]) -> Vec<u8> {
        let argv: Vec<String> = [
            "ssh-keygen",
            "-Y",
            "sign",
            "-n",
            namespace,
            "-f",
            &key_path.display().to_string(),
            "-",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let run = run_with_stdin(&argv, message, &[], 60).unwrap();
        assert_eq!(run.status, Some(0), "{}", String::from_utf8_lossy(&run.stderr));
        run.stdout
    }

    #[test]
    fn sign_and_verify_round_trip() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&key).trim()]);

        let signer = ssh_signer(&key);
        let signature = signer.sign(MESSAGE).unwrap();
        let trusted = TrustedKeys::from_path(&trust).unwrap();

        let check = verify_detached(MESSAGE, &signature, &trusted).unwrap();
        assert_eq!(check.namespace, SIGNATURE_NAMESPACE);
        assert_eq!(check.fingerprint, fingerprint(&public_text(&key)).unwrap());
        assert!(check.fingerprint.starts_with("SHA256:"), "{}", check.fingerprint);
        assert_eq!(check.trusted_key_source, format!("{}:1", trust.display()));
        assert_eq!(signer.hint(), Some(check.fingerprint));
    }

    #[test]
    fn a_single_flipped_byte_fails_verification() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&key).trim()]);
        let signature = ssh_signer(&key).sign(MESSAGE).unwrap();
        let trusted = TrustedKeys::from_path(&trust).unwrap();

        let mut tampered = MESSAGE.to_vec();
        let last = tampered.len() - 2;
        tampered[last] ^= 0x01;

        let err = verify_detached(&tampered, &signature, &trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(err.message.contains("exact bytes"), "{}", err.message);
    }

    #[test]
    fn a_signature_from_another_namespace_is_rejected() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&key).trim()]);
        let trusted = TrustedKeys::from_path(&trust).unwrap();

        // Cryptographically valid, made by a trusted key, over the exact bytes —
        // and still not an approval, because it was made for something else.
        let signature = sign_raw(&key, "file", MESSAGE);
        let err = verify_detached(MESSAGE, &signature, &trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignatureInvalid);
        assert!(err.message.contains("`file`"), "{}", err.message);
        assert!(err.message.contains(SIGNATURE_NAMESPACE), "{}", err.message);
    }

    #[test]
    fn a_valid_signature_from_an_untrusted_key_is_untrusted() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let signing = generate_key(dir.path(), "signer");
        let other = generate_key(dir.path(), "other");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&other).trim()]);

        let signature = ssh_signer(&signing).sign(MESSAGE).unwrap();
        let trusted = TrustedKeys::from_path(&trust).unwrap();

        let err = verify_detached(MESSAGE, &signature, &trusted).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerUntrusted);
        let signer_fingerprint = fingerprint(&public_text(&signing)).unwrap();
        assert!(err.message.contains(&signer_fingerprint), "{}", err.message);
        assert!(
            err.details.contains(&ErrorDetail::Note(signer_fingerprint)),
            "{:?}",
            err.details
        );
    }

    #[test]
    fn an_empty_trusted_set_never_verifies() {
        let err = verify_detached(MESSAGE, b"-----BEGIN SSH SIGNATURE-----", &TrustedKeys::default())
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::TrustedKeyMissing);
    }

    #[test]
    fn a_private_key_is_not_a_trusted_key_file() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");

        let err = TrustedKeys::from_path(&key).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains("private key"), "{}", err.message);
        assert!(err.message.contains(".pub"), "{}", err.message);
    }

    #[test]
    fn a_garbled_signature_is_invalid() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&key).trim()]);
        let trusted = TrustedKeys::from_path(&trust).unwrap();
        let signature = ssh_signer(&key).sign(MESSAGE).unwrap();

        let truncated = &signature[..signature.len() / 2];
        assert_eq!(
            verify_detached(MESSAGE, truncated, &trusted).unwrap_err().code,
            ErrorCode::SignatureInvalid
        );
        assert_eq!(
            verify_detached(MESSAGE, b"not a signature at all", &trusted).unwrap_err().code,
            ErrorCode::SignatureInvalid
        );

        let mut corrupted = signature.clone();
        let middle = corrupted.len() / 2;
        corrupted[middle] = if corrupted[middle] == b'A' { b'B' } else { b'A' };
        assert_eq!(
            verify_detached(MESSAGE, &corrupted, &trusted).unwrap_err().code,
            ErrorCode::SignatureInvalid
        );
    }

    #[test]
    fn trusted_key_files_skip_blanks_and_comments() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let first = generate_key(dir.path(), "a");
        let second = generate_key(dir.path(), "b");
        let path = dir.path().join("trusted_keys");
        std::fs::write(
            &path,
            format!(
                "# an approver\n\n{}\n\n# another\n{}\n",
                public_text(&first).trim(),
                public_text(&second).trim()
            ),
        )
        .unwrap();

        let trusted = TrustedKeys::from_path(&path).unwrap();
        assert_eq!(trusted.keys.len(), 2);
        assert_eq!(trusted.keys[0].source, format!("{}:3", path.display()));
        assert_eq!(trusted.keys[1].source, format!("{}:6", path.display()));
        assert_eq!(trusted.keys[0].fingerprint, fingerprint(&public_text(&first)).unwrap());
    }

    #[test]
    fn a_trust_file_with_no_keys_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = trust_file(dir.path(), "trusted_keys", &["# nothing here", "", "   "]);
        assert_eq!(
            TrustedKeys::from_path(&path).unwrap_err().code,
            ErrorCode::TrustedKeyMissing
        );
    }

    #[test]
    fn an_unparseable_trust_line_fails_rather_than_being_skipped() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let path = trust_file(
            dir.path(),
            "trusted_keys",
            &[public_text(&key).trim(), "ssh-ed25519 not-base64 broken"],
        );
        let err = TrustedKeys::from_path(&path).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
        assert!(err.message.contains(":2"), "{}", err.message);
    }

    #[test]
    fn a_missing_user_trust_store_is_trusted_key_missing() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("state") };
        assert_eq!(
            TrustedKeys::from_user_store(&user).unwrap_err().code,
            ErrorCode::TrustedKeyMissing
        );
    }

    #[test]
    fn the_user_trust_store_loads_like_any_other_key_file() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let user = UserPaths { root: dir.path().join("state") };
        std::fs::create_dir_all(&user.root).unwrap();
        std::fs::write(user.trust_store(), public_text(&key)).unwrap();

        let trusted = TrustedKeys::from_user_store(&user).unwrap();
        assert_eq!(trusted.keys.len(), 1);
        assert_eq!(trusted.keys[0].fingerprint, fingerprint(&public_text(&key)).unwrap());
    }

    #[test]
    fn fingerprints_reject_non_keys() {
        assert_eq!(
            fingerprint("hello").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            fingerprint("ssh-ed25519 AAAA!!!! c").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn fingerprints_agree_with_ssh_keygen() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let out = Command::new("ssh-keygen")
            .arg("-lf")
            .arg(sibling_public_key(&key))
            .output()
            .unwrap();
        let reported = String::from_utf8(out.stdout).unwrap();
        let expected = reported.split_whitespace().nth(1).unwrap();
        assert_eq!(fingerprint(&public_text(&key)).unwrap(), expected);
    }

    #[test]
    fn an_external_command_signer_round_trips() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let trust = trust_file(dir.path(), "trusted_keys", &[public_text(&key).trim()]);

        let argv: Vec<String> = [
            "ssh-keygen",
            "-Y",
            "sign",
            "-n",
            SIGNATURE_NAMESPACE,
            "-f",
            &key.display().to_string(),
            "-",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let signer =
            signer_for(&SignerConfig::Command { argv, timeout_secs: 60 }).unwrap();
        assert_eq!(signer.hint().as_deref(), Some("ssh-keygen"));

        let signature = signer.sign(MESSAGE).unwrap();
        let trusted = TrustedKeys::from_path(&trust).unwrap();
        assert_eq!(
            verify_detached(MESSAGE, &signature, &trusted).unwrap().fingerprint,
            fingerprint(&public_text(&key)).unwrap()
        );
    }

    #[test]
    fn a_signer_returning_a_non_signature_fails() {
        let signer = signer_for(&SignerConfig::Command {
            argv: vec!["cat".into()],
            timeout_secs: 60,
        })
        .unwrap();
        let err = signer.sign(MESSAGE).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("armored OpenSSH signature"), "{}", err.message);
    }

    /// A signer handed one message must not return a signature over another.
    #[test]
    fn a_signer_that_signs_different_bytes_fails() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let script = format!(
            "cat > /dev/null; printf 'other bytes' | ssh-keygen -Y sign -n {SIGNATURE_NAMESPACE} -f {} - 2>/dev/null",
            key.display()
        );
        let signer = signer_for(&SignerConfig::Command {
            argv: vec!["sh".into(), "-c".into(), script],
            timeout_secs: 60,
        })
        .unwrap();

        let err = signer.sign(MESSAGE).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("does not verify"), "{}", err.message);
    }

    /// A signature under the wrong namespace is caught before it is ever stored.
    #[test]
    fn a_signer_using_the_wrong_namespace_fails() {
        need_ssh_keygen!();
        let dir = tempfile::tempdir().unwrap();
        let key = generate_key(dir.path(), "id");
        let script = format!(
            "ssh-keygen -Y sign -n file -f {} - 2>/dev/null",
            key.display()
        );
        let signer = signer_for(&SignerConfig::Command {
            argv: vec!["sh".into(), "-c".into(), script],
            timeout_secs: 60,
        })
        .unwrap();

        let err = signer.sign(MESSAGE).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("namespace `file`"), "{}", err.message);
    }

    #[test]
    fn a_failing_signer_reports_its_stderr() {
        let signer = signer_for(&SignerConfig::Command {
            argv: vec!["sh".into(), "-c".into(), "echo boom >&2; exit 7".into()],
            timeout_secs: 60,
        })
        .unwrap();
        let err = signer.sign(MESSAGE).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("exited 7"), "{}", err.message);
        assert!(err.message.contains("boom"), "{}", err.message);
    }

    #[test]
    fn a_hanging_signer_is_killed_at_its_timeout() {
        let signer = signer_for(&SignerConfig::Command {
            argv: vec!["sh".into(), "-c".into(), "sleep 30".into()],
            timeout_secs: 1,
        })
        .unwrap();
        let err = signer.sign(MESSAGE).unwrap_err();
        assert_eq!(err.code, ErrorCode::SignerFailed);
        assert!(err.message.contains("timeout"), "{}", err.message);
    }

    #[test]
    fn an_empty_signer_argv_is_rejected() {
        assert_eq!(
            signer_for(&SignerConfig::Command { argv: Vec::new(), timeout_secs: 60 })
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn an_unreadable_signing_key_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");
        assert_eq!(
            signer_for(&SignerConfig::Ssh { key_path: missing, use_agent: false })
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );

        let junk = dir.path().join("junk");
        std::fs::write(&junk, "not a key").unwrap();
        assert_eq!(
            signer_for(&SignerConfig::Ssh { key_path: junk, use_agent: false })
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn signer_config_round_trips_through_user_state() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("state") };
        assert!(load_signer_config(&user).unwrap().is_none());

        let config = SignerConfig::Ssh {
            key_path: PathBuf::from("/keys/id_ed25519"),
            use_agent: true,
        };
        save_signer_config(&user, &config).unwrap();
        assert_eq!(load_signer_config(&user).unwrap(), Some(config));

        let command = SignerConfig::Command {
            argv: vec!["my-signer".into(), "--sign".into()],
            timeout_secs: 42,
        };
        save_signer_config(&user, &command).unwrap();
        assert_eq!(load_signer_config(&user).unwrap(), Some(command));
    }

    #[test]
    fn a_malformed_signer_config_is_reported_not_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserPaths { root: dir.path().join("state") };
        std::fs::create_dir_all(&user.root).unwrap();
        std::fs::write(user.signer_config(), b"{ not json").unwrap();
        let err = load_signer_config(&user).unwrap_err();
        assert_eq!(err.code, ErrorCode::Malformed);

        std::fs::write(user.signer_config(), br#"{"kind":"telepathy"}"#).unwrap();
        assert_eq!(load_signer_config(&user).unwrap_err().code, ErrorCode::Malformed);
    }
}
