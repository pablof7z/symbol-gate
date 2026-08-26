//! The static frontend bundle, embedded in the binary.
//!
//! Owned by worker W-ASSETS. Placeholder: W-ASSETS replaces this file wholesale.

/// One embedded file from the production frontend build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    /// Request path this asset answers, always beginning with `/`.
    pub path: &'static str,
    /// The `Content-Type` to serve it with.
    pub content_type: &'static str,
    /// The file's exact bytes.
    pub bytes: &'static [u8],
    /// Lowercase hex SHA-256 of `bytes`, used as a strong `ETag`.
    pub digest: &'static str,
}

/// Look up an embedded asset by request path.
pub fn get(path: &str) -> Option<&'static Asset> {
    let _ = path;
    todo!("W-ASSETS: resolve against the generated table, with `/` serving index.html")
}

/// Whether a production bundle was embedded in this build.
pub fn is_embedded() -> bool {
    todo!("W-ASSETS: report whether the generated table is non-empty")
}
