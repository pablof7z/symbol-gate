use std::path::PathBuf;

/// Cargo supplies absolute executable paths; Bazel supplies runfile-relative ones.
pub(crate) fn resolve(configured: &str) -> PathBuf {
    let configured = PathBuf::from(configured);
    if configured.is_absolute() {
        return configured;
    }

    if let (Some(runfiles), Some(workspace)) = (
        std::env::var_os("RUNFILES_DIR"),
        std::env::var_os("TEST_WORKSPACE"),
    ) {
        let candidate = PathBuf::from(runfiles).join(workspace).join(&configured);
        if candidate.is_file() {
            return candidate;
        }
    }

    let candidate = std::env::current_exe()
        .expect("locate test executable")
        .parent()
        .expect("test executable has a parent")
        .join(&configured);
    assert!(
        candidate.is_file(),
        "test binary not found at {}",
        candidate.display()
    );
    candidate
}

pub(crate) fn path() -> PathBuf {
    resolve(env!("CARGO_BIN_EXE_symbol-gate"))
}
