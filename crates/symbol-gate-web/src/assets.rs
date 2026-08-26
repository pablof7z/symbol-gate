//! The static frontend bundle, embedded in the binary.
//!
//! `build.rs` walks `frontend/dist` and generates the table this module serves
//! from. There is no filesystem here: the table is the whole world, so a request
//! path either names an entry in it or names nothing. That is what makes path
//! traversal a non-question rather than a canonicalization problem — but the
//! validation below still rejects traversal shapes outright, so a crafted path
//! can never reach the lookup and match an entry by accident.
//!
//! When `frontend/dist` was absent at build time the table is empty and
//! [`is_embedded`] reports false. The caller is expected to surface that as a
//! plain error rather than serve a blank page.

use crate::http::response::{Response, Status};

include!(concat!(env!("OUT_DIR"), "/embedded_assets.rs"));

/// The Content Security Policy sent on every HTML response.
///
/// The single copy of the policy in `docs/REVIEW-API.md`. No `unsafe-inline`
/// and no remote host: the bundle is same-origin and self-contained, so nothing
/// the browser executes can come from anywhere else.
pub const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; \
style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; \
base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// The single-page application shell, served for `/` and for deep links.
pub const INDEX_PATH: &str = "/index.html";

/// `Cache-Control` for the shell and for anything without a content hash.
pub const CACHE_CONTROL_VOLATILE: &str = "no-store";

/// `Cache-Control` for a content-hashed asset, whose bytes can never change.
pub const CACHE_CONTROL_IMMUTABLE: &str = "public, max-age=31536000, immutable";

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

impl Asset {
    /// The strong, quoted entity tag for these exact bytes.
    pub fn etag(&self) -> String {
        format!("\"{}\"", self.digest)
    }

    /// Whether this asset is served as HTML, and so carries the CSP.
    pub fn is_html(&self) -> bool {
        self.content_type.starts_with("text/html")
    }

    /// The `Cache-Control` value for this asset.
    ///
    /// The shell is never cached: a stale shell talking to a new API is exactly
    /// the silent-misrender failure the protocol is built to prevent. A
    /// content-hashed asset can be cached forever because its name changes with
    /// its bytes.
    pub fn cache_control(&self) -> &'static str {
        if self.is_html() || !is_content_hashed(self.path) {
            CACHE_CONTROL_VOLATILE
        } else {
            CACHE_CONTROL_IMMUTABLE
        }
    }
}

/// Look up an embedded asset by request path.
///
/// `path` is the request target's path component only: no query string, no
/// fragment, already percent-decoded by the HTTP layer. `/` and any extensionless
/// path resolve to the shell so browser deep links work; a path that names a file
/// and is not embedded is a genuine miss, so a broken deploy fails visibly
/// instead of answering a missing script with HTML.
pub fn get(path: &str) -> Option<&'static Asset> {
    resolve(ASSETS, path)
}

/// Whether a production bundle was embedded in this build.
pub fn is_embedded() -> bool {
    !ASSETS.is_empty()
}

/// Resolve a request path against an explicit table.
///
/// Separate from [`get`] so the resolution rules are testable against a
/// hand-built table; a developer build has no `frontend/dist` and therefore an
/// empty `ASSETS`.
fn resolve<'a>(table: &'a [Asset], path: &str) -> Option<&'a Asset> {
    if !is_safe_request_path(path) {
        return None;
    }
    // The API namespace is routed before assets ever see it; never let a shell
    // response stand in for a missing endpoint.
    if path == "/api" || path.starts_with("/api/") {
        return None;
    }

    if let Some(asset) = lookup(table, path) {
        return Some(asset);
    }
    if path == "/" || !looks_like_file(path) {
        return lookup(table, INDEX_PATH);
    }
    None
}

/// Exact match against the table.
///
/// Linear rather than binary: `build.rs` emits sorted entries, but this must
/// also be correct for a hand-built table, and a frontend bundle is a few dozen
/// files.
fn lookup<'a>(table: &'a [Asset], path: &str) -> Option<&'a Asset> {
    table.iter().find(|asset| asset.path == path)
}

/// Whether a request path may be looked up at all.
///
/// Fails closed on every traversal shape rather than trying to normalize one:
/// there is nothing to normalize against, and a rejected path is always the
/// safe answer.
fn is_safe_request_path(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    if path.contains("..") || path.contains('\\') {
        return false;
    }
    // Control characters cannot appear in an embedded path (build.rs rejects
    // them), so a path carrying one is either malformed or crafted.
    !path.chars().any(|ch| ch.is_control())
}

/// Whether the last path segment names a file rather than an application route.
fn looks_like_file(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|segment| segment.contains('.'))
}

/// Whether a file name carries a build-tool content hash.
///
/// Deliberately conservative: guessing wrong towards "hashed" would cache a
/// mutable file for a year, while guessing wrong towards "not hashed" only
/// forgoes caching on a loopback connection. A hash is recognised as a trailing
/// `-`-delimited segment of at least eight alphanumeric characters mixing
/// letters and digits, which is Vite's default `name-<hash>.ext` shape.
fn is_content_hashed(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = name.split('.').next().unwrap_or(name);
    let Some((_, candidate)) = stem.rsplit_once('-') else {
        return false;
    };
    candidate.len() >= 8
        && candidate.chars().all(|c| c.is_ascii_alphanumeric())
        && candidate.chars().any(|c| c.is_ascii_digit())
        && candidate.chars().any(|c| c.is_ascii_alphabetic())
}

/// The complete response headers for serving `asset`.
///
/// Everything a caller must send, in one place, so no route can forget the
/// policy or the nosniff header. HTML additionally carries the CSP; nothing
/// else needs it, and sending it on a script would be noise.
pub fn headers(asset: &Asset) -> Vec<(&'static str, String)> {
    let mut headers = vec![
        ("Content-Type", asset.content_type.to_string()),
        ("ETag", asset.etag()),
        ("Cache-Control", asset.cache_control().to_string()),
        ("X-Content-Type-Options", "nosniff".to_string()),
        ("Referrer-Policy", "no-referrer".to_string()),
    ];
    if asset.is_html() {
        headers.push(("Content-Security-Policy", CONTENT_SECURITY_POLICY.to_string()));
    }
    headers
}

/// Whether an `If-None-Match` header lets us answer `304 Not Modified`.
///
/// Accepts the list form and the weak form, because a proxy or an extension may
/// rewrite what the browser sent. `*` matches because we always hold the
/// representation.
pub fn is_not_modified(asset: &Asset, if_none_match: Option<&str>) -> bool {
    let Some(header) = if_none_match else {
        return false;
    };
    let etag = asset.etag();
    header.split(',').any(|candidate| {
        let candidate = candidate.trim();
        let candidate = candidate.strip_prefix("W/").unwrap_or(candidate);
        candidate == "*" || candidate == etag
    })
}

/// Build the complete response for an already-resolved asset.
///
/// A conditional request that still matches gets `304` with the validators and
/// the security headers but no body, which is what a cache revalidation needs.
pub fn response(asset: &Asset, if_none_match: Option<&str>) -> Response {
    let not_modified = is_not_modified(asset, if_none_match);
    let status = if not_modified { Status::NotModified } else { Status::Ok };
    let mut response = Response::new(status);
    for (name, value) in headers(asset) {
        // A 304 must not carry a representation, and Content-Type describes one.
        if not_modified && name == "Content-Type" {
            continue;
        }
        response = response.header(name, value);
    }
    if not_modified {
        response
    } else {
        response.body(asset.bytes.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INDEX: Asset = Asset {
        path: "/index.html",
        content_type: "text/html; charset=utf-8",
        bytes: b"<!doctype html>",
        digest: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    };
    const HASHED_JS: Asset = Asset {
        path: "/assets/index-B7fK2p9x.js",
        content_type: "text/javascript; charset=utf-8",
        bytes: b"export{}",
        digest: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    };
    const PLAIN_SVG: Asset = Asset {
        path: "/logo.svg",
        content_type: "image/svg+xml",
        bytes: b"<svg/>",
        digest: "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    };

    static TABLE: &[Asset] = &[INDEX, HASHED_JS, PLAIN_SVG];

    #[test]
    fn traversal_and_malformed_paths_are_rejected() {
        for path in [
            "/../secret",
            "/assets/../../etc/passwd",
            "/..",
            "..",
            "/assets\\index.js",
            "\\index.html",
            "/index.html\0",
            "/index\0.html",
            "index.html",
            "",
            "//evil.example/index.html\\",
            // What the HTTP layer hands us after decoding `%2e%2e`.
            "/assets/../index.html",
        ] {
            assert!(resolve(TABLE, path).is_none(), "{path:?} must not resolve");
        }
    }

    #[test]
    fn a_percent_decoded_nul_never_reaches_the_table() {
        // The HTTP layer decodes `%00` before we see it; the decoded form is
        // what must be refused.
        let decoded = "/index.html\u{0}";
        assert!(!is_safe_request_path(decoded));
        assert!(resolve(TABLE, decoded).is_none());
    }

    #[test]
    fn root_and_deep_links_resolve_to_the_shell() {
        assert_eq!(resolve(TABLE, "/"), Some(&INDEX));
        assert_eq!(resolve(TABLE, "/index.html"), Some(&INDEX));
        assert_eq!(resolve(TABLE, "/review"), Some(&INDEX));
        assert_eq!(resolve(TABLE, "/symbol/crate/module/Type"), Some(&INDEX));
    }

    #[test]
    fn a_missing_file_is_a_miss_not_the_shell() {
        assert!(resolve(TABLE, "/assets/index-Missing1.js").is_none());
        assert!(resolve(TABLE, "/assets/index-B7fK2p9x.css").is_none());
        assert!(resolve(TABLE, "/favicon.ico").is_none());
    }

    #[test]
    fn the_api_namespace_never_falls_back_to_the_shell() {
        assert!(resolve(TABLE, "/api/v1/session").is_none());
        assert!(resolve(TABLE, "/api").is_none());
    }

    #[test]
    fn an_existing_asset_resolves_exactly() {
        assert_eq!(resolve(TABLE, "/assets/index-B7fK2p9x.js"), Some(&HASHED_JS));
        assert_eq!(resolve(TABLE, "/logo.svg"), Some(&PLAIN_SVG));
    }

    #[test]
    fn cache_control_follows_content_hashing() {
        assert_eq!(INDEX.cache_control(), "no-store");
        assert_eq!(HASHED_JS.cache_control(), "public, max-age=31536000, immutable");
        assert_eq!(PLAIN_SVG.cache_control(), "no-store");
    }

    #[test]
    fn content_hash_detection_is_conservative() {
        assert!(is_content_hashed("/assets/index-B7fK2p9x.js"));
        assert!(is_content_hashed("/assets/index-B7fK2p9x.js.map"));
        assert!(!is_content_hashed("/assets/index.js"));
        assert!(!is_content_hashed("/assets/symbol-tree.js"));
        assert!(!is_content_hashed("/assets/index-short.js"));
        assert!(!is_content_hashed("/index.html"));
    }

    #[test]
    fn headers_are_complete_and_html_carries_the_policy() {
        let index: Vec<&str> = headers(&INDEX).iter().map(|(name, _)| *name).collect();
        assert_eq!(
            index,
            [
                "Content-Type",
                "ETag",
                "Cache-Control",
                "X-Content-Type-Options",
                "Referrer-Policy",
                "Content-Security-Policy",
            ]
        );

        let js = headers(&HASHED_JS);
        assert!(js.iter().all(|(name, _)| *name != "Content-Security-Policy"));
        assert!(js.contains(&("X-Content-Type-Options", "nosniff".to_string())));
        assert!(js.contains(&("Referrer-Policy", "no-referrer".to_string())));
        assert!(js.contains(&(
            "ETag",
            "\"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\"".to_string()
        )));
    }

    #[test]
    fn conditional_requests_match_only_the_current_etag() {
        assert!(is_not_modified(&INDEX, Some(&INDEX.etag())));
        assert!(is_not_modified(&INDEX, Some(&format!("W/{}", INDEX.etag()))));
        assert!(is_not_modified(&INDEX, Some("*")));
        assert!(is_not_modified(&INDEX, Some(&format!("\"other\", {}", INDEX.etag()))));

        assert!(!is_not_modified(&INDEX, None));
        assert!(!is_not_modified(&INDEX, Some(&HASHED_JS.etag())));
        assert!(!is_not_modified(&INDEX, Some("\"other\"")));
        // The bare digest is not an entity tag.
        assert!(!is_not_modified(&INDEX, Some(INDEX.digest)));
    }

    #[test]
    fn a_matching_conditional_request_yields_304_without_a_body() {
        let fresh = response(&HASHED_JS, None);
        assert_eq!(fresh.status, Status::Ok);
        assert_eq!(fresh.body, HASHED_JS.bytes);
        assert_eq!(fresh.headers.get("Content-Type").map(String::as_str), Some(HASHED_JS.content_type));

        let cached = response(&HASHED_JS, Some(&HASHED_JS.etag()));
        assert_eq!(cached.status, Status::NotModified);
        assert!(cached.body.is_empty());
        assert!(!cached.headers.contains_key("Content-Type"));
        assert_eq!(cached.headers.get("ETag"), Some(&HASHED_JS.etag()));
        assert_eq!(
            cached.headers.get("Cache-Control").map(String::as_str),
            Some(CACHE_CONTROL_IMMUTABLE)
        );
    }

    /// Pinned character for character against `docs/REVIEW-API.md` § Content
    /// Security Policy. Written out literally so drift fails here rather than in
    /// a browser console.
    #[test]
    fn csp_matches_the_wire_contract() {
        assert_eq!(
            CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"
        );
    }

    #[test]
    fn an_absent_bundle_is_reported_not_faked() {
        // `frontend/dist` is absent in a plain Rust build; when it is present
        // both sides of this must still agree.
        assert_eq!(is_embedded(), !ASSETS.is_empty());
        if !is_embedded() {
            assert!(get("/").is_none());
            assert!(get("/index.html").is_none());
        } else {
            assert!(get("/").is_some(), "an embedded bundle must contain {INDEX_PATH}");
        }
    }

    /// Cross-checks `build.rs`'s hand-written SHA-256 against the audited `sha2`
    /// implementation. Vacuous without a bundle, load-bearing with one.
    #[test]
    fn embedded_digests_are_real_sha256() {
        use sha2::{Digest, Sha256};
        for asset in ASSETS {
            let expected = hex::encode(Sha256::digest(asset.bytes));
            assert_eq!(asset.digest, expected, "wrong digest for {}", asset.path);
        }
    }

    #[test]
    fn embedded_paths_are_sorted_unique_and_safe() {
        let mut previous: Option<&str> = None;
        for asset in ASSETS {
            assert!(is_safe_request_path(asset.path), "unsafe embedded path {}", asset.path);
            if let Some(previous) = previous {
                assert!(previous < asset.path, "table is not sorted at {}", asset.path);
            }
            previous = Some(asset.path);
        }
    }
}
