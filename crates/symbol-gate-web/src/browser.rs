//! Opening the platform browser at the review URL.
//!
//! Owned by worker W-ASSETS. Placeholder: W-ASSETS replaces this file wholesale.

use symbol_gate_core::Result;

/// Open the default browser at `url`, or report why it could not be opened.
///
/// Failing to open a browser never fails the review session: the URL is printed
/// and the reviewer can open it themselves.
pub fn open(url: &str) -> Result<()> {
    let _ = url;
    todo!("W-ASSETS: platform open command, with the URL passed as one argument")
}
