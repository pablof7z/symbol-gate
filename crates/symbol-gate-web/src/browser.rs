//! Opening the platform browser at the review URL.
//!
//! The URL handed to this module carries the session token in its fragment, and
//! it is handed to a process launcher. Both facts make it the one string in this
//! crate that is validated before it is used rather than after: it is passed as
//! a single argument, never interpolated into a shell command line, and it must
//! be a loopback `http://127.0.0.1:` URL made only of printable ASCII.

use std::process::{Command, Stdio};

use symbol_gate_core::{Error, ErrorCode, Result};

/// The only URL prefix this module will launch.
const LOOPBACK_PREFIX: &str = "http://127.0.0.1:";

/// Open the default browser at `url`, or report why it could not be opened.
///
/// Failing to open a browser never fails the review session. The caller is
/// expected to render the returned error as a note, print the review URL, and
/// continue serving — a reviewer who opens the URL by hand gets exactly the same
/// session.
///
/// The child is detached: its stdio is redirected to null so a browser's
/// diagnostics can never interleave with this process's `--json` stdout, and it
/// is not waited on.
pub fn open(url: &str) -> Result<()> {
    validate_url(url)?;

    let mut command = platform_command()?;
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    command.spawn().map(|_child| ()).map_err(|e| {
        Error::new(
            ErrorCode::Io,
            format!("could not launch the platform browser: {e}"),
        )
        .with_source(e)
    })
}

/// The platform's browser launcher, with any fixed arguments already applied.
///
/// An unrecognized platform is a specific error rather than a guess: spawning a
/// command that happens to exist under a familiar name is how a URL carrying a
/// session token ends up somewhere unintended.
#[cfg(target_os = "macos")]
fn platform_command() -> Result<Command> {
    Ok(Command::new("open"))
}

#[cfg(target_os = "linux")]
fn platform_command() -> Result<Command> {
    Ok(Command::new("xdg-open"))
}

#[cfg(target_os = "windows")]
fn platform_command() -> Result<Command> {
    // `start` is a `cmd` builtin; the empty string is the window title, which
    // `start` would otherwise take the URL to be.
    let mut command = Command::new("cmd");
    command.arg("/C").arg("start").arg("");
    Ok(command)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn platform_command() -> Result<Command> {
    Err(Error::new(
        ErrorCode::InvalidArgument,
        "no known browser launcher for this platform; open the review URL manually",
    ))
}

/// Reject any URL that is not a printable-ASCII loopback review URL.
///
/// The predicate: the string begins with `http://127.0.0.1:`, is followed by at
/// least one decimal digit, every character is printable ASCII (`0x21..=0x7e`,
/// which excludes NUL, every control character, and every whitespace character
/// including the non-ASCII ones), and the port digits end at the string's end or
/// at `/`, `?`, or `#`.
fn validate_url(url: &str) -> Result<()> {
    let reject = |reason: &str| {
        Err(Error::new(
            ErrorCode::InvalidArgument,
            format!("refusing to open a browser at an unusable URL: {reason}"),
        ))
    };

    let Some(rest) = url.strip_prefix(LOOPBACK_PREFIX) else {
        return reject("not a http://127.0.0.1: loopback URL");
    };
    if url.chars().any(|c| !matches!(c, '\u{21}'..='\u{7e}')) {
        return reject("contains whitespace, a control character, or a non-ASCII character");
    }

    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 {
        return reject("no port");
    }
    match rest[digits..].chars().next() {
        None | Some('/') | Some('?') | Some('#') => Ok(()),
        Some(_) => reject("port is not followed by a path, query, or fragment"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_review_url_is_accepted() {
        for url in [
            "http://127.0.0.1:8080",
            "http://127.0.0.1:8080/",
            "http://127.0.0.1:53341/#t=Zm9vYmFyYmF6",
            "http://127.0.0.1:53341/index.html#t=Zm9vYmFyYmF6",
            "http://127.0.0.1:1?x=1",
        ] {
            assert!(validate_url(url).is_ok(), "{url:?} should be accepted");
        }
    }

    #[test]
    fn everything_that_is_not_a_loopback_review_url_is_rejected() {
        let rejected = [
            "file:///etc/passwd",
            "http://evil.example/",
            "https://127.0.0.1:8080/",
            "http://127.0.0.1.evil.example:8080/",
            "http://localhost:8080/",
            "http://127.0.0.2:8080/",
            "http://127.0.0.1/",
            "http://127.0.0.1:/",
            "http://127.0.0.1:1/x\n",
            "http://127.0.0.1:1/x\r\nHost: evil",
            "http://127.0.0.1:1/x y",
            "http://127.0.0.1:1/x\u{0}",
            "http://127.0.0.1:1/x\u{7f}",
            "http://127.0.0.1:1/x\u{a0}",
            "http://127.0.0.1:8080@evil.example/",
            "",
            "-http://127.0.0.1:8080/",
        ];
        for url in rejected {
            let error = validate_url(url).expect_err(&format!("{url:?} should be rejected"));
            assert_eq!(error.code, ErrorCode::InvalidArgument, "for {url:?}");
        }
    }

    /// `open` is validation followed by a spawn, so a rejected URL cannot reach
    /// a process launcher. Asserted here rather than by launching a browser.
    #[test]
    fn open_rejects_before_it_would_spawn() {
        for url in [
            "file:///etc/passwd",
            "http://evil.example/",
            "http://127.0.0.1:1/x\n",
            "http://127.0.0.1:1/x y",
            "http://127.0.0.1:1/x\u{0}",
        ] {
            let error = open(url).expect_err(&format!("{url:?} should be rejected"));
            assert_eq!(error.code, ErrorCode::InvalidArgument, "for {url:?}");
        }
    }
}
