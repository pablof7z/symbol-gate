//! Generates the embedded static asset table from `frontend/dist`.
//!
//! The production frontend is compiled into the binary so a review session is a
//! single self-contained process: no asset directory to locate, and no file the
//! reviewer's environment can substitute between the build and the request. The
//! table this emits is the whole world `assets.rs` serves from; nothing is read
//! from disk at runtime.
//!
//! A missing `frontend/dist` is deliberately not a build failure. A Rust
//! developer must be able to `cargo build` without a Node toolchain; the table
//! is then empty and `assets::is_embedded()` reports false.
//!
//! No build-dependencies: SHA-256 is implemented below against `std` alone and
//! self-tested on every build, so this crate's build graph stays empty.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // A wrong digest silently mislabels every ETag, so the hash proves itself
    // before it is used. The vectors cover both padding paths.
    sha256_self_test();

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is always set by cargo"),
    );
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crate lives at <repo>/crates/symbol-gate-web")
        .to_path_buf();
    let frontend_dir = repo_root.join("frontend");
    let dist_dir = frontend_dir.join("dist");

    // Watch the deepest directory that exists: creating `dist` changes
    // `frontend`'s mtime, so a first `npm run build` still triggers a rebuild.
    if dist_dir.is_dir() {
        rerun_if_changed(&dist_dir);
    } else if frontend_dir.is_dir() {
        rerun_if_changed(&frontend_dir);
    } else {
        rerun_if_changed(&dist_dir);
    }
    println!("cargo:rerun-if-changed=build.rs");

    let mut assets: Vec<Entry> = Vec::new();
    if dist_dir.is_dir() {
        collect(&dist_dir, &dist_dir, &mut assets);
        // Request path is the sort key so the generated file is byte-identical
        // for identical input regardless of directory read order.
        assets.sort_by(|a, b| a.request_path.cmp(&b.request_path));
        if assets.is_empty() {
            println!(
                "cargo:warning=frontend/dist exists but contains no servable files; \
                 the embedded bundle will be empty"
            );
        }
    } else {
        println!(
            "cargo:warning=frontend/dist not found; building without an embedded frontend \
             bundle. Run `npm --prefix frontend ci && npm --prefix frontend run build` to \
             produce it, then rebuild."
        );
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is always set by cargo"));
    let out_path = out_dir.join("embedded_assets.rs");
    fs::write(&out_path, render(&assets))
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_path.display()));
}

/// One file destined for the embedded table.
struct Entry {
    request_path: String,
    content_type: &'static str,
    source_path: PathBuf,
    digest: String,
}

fn rerun_if_changed(path: &Path) {
    let display = path.display().to_string();
    // A newline would forge a second cargo directive; such a path cannot be
    // expressed to cargo at all, so fail loudly rather than emit it.
    assert!(
        !display.contains('\n') && !display.contains('\r'),
        "path contains a line break and cannot be tracked by cargo: {display:?}"
    );
    println!("cargo:rerun-if-changed={display}");
}

/// Recursively collect servable files under `dir`, with request paths rooted at `root`.
fn collect(root: &Path, dir: &Path, out: &mut Vec<Entry>) {
    rerun_if_changed(dir);

    let mut children: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("failed to read an entry of {}: {e}", dir.display()))
                .path()
        })
        .collect();
    children.sort();

    for path in children {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            panic!("{} has a non-UTF-8 name and cannot be embedded", path.display());
        };

        // Build metadata such as Vite's `.vite/manifest.json` is not part of the
        // served surface, and `.DS_Store` never is.
        if name.starts_with('.') {
            println!(
                "cargo:warning=skipping dot-entry {} (not served)",
                display_relative(root, &path)
            );
            continue;
        }

        let meta = fs::symlink_metadata(&path)
            .unwrap_or_else(|e| panic!("failed to stat {}: {e}", path.display()));
        if meta.file_type().is_symlink() {
            // A symlink's target is outside the reproducible input set and could
            // point anywhere on the build machine.
            println!(
                "cargo:warning=skipping symlink {} (not embedded)",
                display_relative(root, &path)
            );
            continue;
        }

        reject_unsafe_segment(name, &path);

        if meta.is_dir() {
            collect(root, &path, out);
            continue;
        }
        if !meta.is_file() {
            continue;
        }

        rerun_if_changed(&path);
        let bytes =
            fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        out.push(Entry {
            request_path: request_path(root, &path),
            content_type: content_type_for(name),
            source_path: path,
            digest: sha256_hex(&bytes),
        });
    }
}

fn display_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

/// Reject any name that cannot appear safely in a request path or a Rust literal.
///
/// Escaping would let such a name through, but a file name carrying a quote, a
/// backslash, a control character, a separator, or a URL delimiter has no
/// legitimate place in a frontend bundle, and every downstream consumer would
/// have to re-reason about it. Fail the build instead.
fn reject_unsafe_segment(name: &str, path: &Path) {
    for ch in name.chars() {
        let unsafe_char = matches!(ch, '"' | '\\' | '\0' | '/' | '#' | '?' | '%')
            || ch.is_control()
            || ch.is_whitespace();
        if unsafe_char {
            panic!(
                "{} contains {ch:?}, which cannot appear in an embedded request path; \
                 rename the file",
                path.display()
            );
        }
    }
    assert!(name != "." && name != "..", "refusing to embed {}", path.display());
}

/// `<root>/assets/index-abc.js` becomes `/assets/index-abc.js`.
fn request_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).expect("collect only descends inside root");
    let mut out = String::new();
    for component in relative.components() {
        let segment = component
            .as_os_str()
            .to_str()
            .expect("non-UTF-8 names are rejected earlier");
        out.push('/');
        out.push_str(segment);
    }
    out
}

/// Fixed extension-to-MIME table. Content is never sniffed.
fn content_type_for(name: &str) -> &'static str {
    let extension = name.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// Render the generated Rust source. A pure function of `assets`.
fn render(assets: &[Entry]) -> String {
    let mut out = String::new();
    out.push_str("// @generated by crates/symbol-gate-web/build.rs -- do not edit.\n");
    out.push_str(
        "// Regenerate by rebuilding this crate after `npm --prefix frontend run build`.\n\n",
    );
    out.push_str("/// Every file of the production frontend build, sorted by request path.\n");
    out.push_str("static ASSETS: &[Asset] = &[\n");
    for asset in assets {
        let include = escape_rust_string(&asset.source_path.display().to_string());
        out.push_str("    Asset {\n");
        let _ = writeln!(out, "        path: \"{}\",", asset.request_path);
        let _ = writeln!(out, "        content_type: \"{}\",", asset.content_type);
        let _ = writeln!(out, "        bytes: include_bytes!(\"{include}\"),");
        let _ = writeln!(out, "        digest: \"{}\",", asset.digest);
        out.push_str("    },\n");
    }
    out.push_str("];\n");
    out
}

/// Escape a host path for use inside a Rust string literal.
///
/// Request paths are rejected rather than escaped, but the `include_bytes!`
/// argument is a build-machine path we do not control -- on Windows it is full
/// of backslashes.
fn escape_rust_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' | '\0' => panic!("build path contains {ch:?} and cannot be embedded"),
            _ => out.push(ch),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4), std only.
// ---------------------------------------------------------------------------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }

        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ ((!v[4]) & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for (slot, value) in h.iter_mut().zip(v) {
            *slot = slot.wrapping_add(value);
        }
    }

    let mut out = String::with_capacity(64);
    for word in h {
        let _ = write!(out, "{word:08x}");
    }
    out
}

/// FIPS 180-4 vectors covering the empty input, a single block, a 56-byte input
/// whose padding overflows into a second block, and a multi-block input.
fn sha256_self_test() {
    const VECTORS: [(&str, &str); 4] = [
        ("", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        ("abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
        (
            "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1",
        ),
    ];
    for (input, expected) in VECTORS {
        assert_eq!(
            sha256_hex(input.as_bytes()),
            expected,
            "SHA-256 self-test failed for a {}-byte input",
            input.len()
        );
    }
}
