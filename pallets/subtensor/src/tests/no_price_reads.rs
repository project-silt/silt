//! Silt (Dec 10, binding): no consensus, emission, reward, fee or staking rule reads an alpha
//! price, and there are no gamma credits (silt/DESIGN.md, silt/AUTOBUY-REMOVAL.md, audit
//! O-H1). This test fails if a price read or gamma code comes back into the non-test source
//! of pallet-subtensor, pallet-admin-utils or the runtime.
//!
//! It is a plain text scan: comments are ignored, and so are test files (`tests/`
//! directories, `mock.rs`, and files whose name contains `test`).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};

/// Tokens that must not appear in non-test code. `twap` is matched case-insensitively.
const FORBIDDEN: &[&str] = &["alpha_price", "PriceOracle", "twap", "Gamma"];

/// Identifiers allowed to contain a forbidden token. `ProxyType::GammaSpend` is a deprecated
/// proxy type that allows nothing; it is kept only so later proxy-type indices stay stable.
// `remove_gamma_storage::RemoveGammaAndTwapStorage`: the one-shot cleanup that deletes the
// removed items' keys (rc10), named where the runtime lists it in `Migrations`.
const ALLOWED: &[&str] = &["GammaSpend", "remove_gamma_storage::RemoveGammaAndTwapStorage"];

/// `relative` is the file's path below its scanned source root.
fn is_test_file(relative: &Path) -> bool {
    let name = relative
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    name == "mock.rs"
        // The one-shot cleanup names the removed items' storage keys in order to delete them.
        || name == "remove_gamma_storage.rs"
        || name.contains("test")
        || relative
            .components()
            .any(|c| c.as_os_str() == "tests" || c.as_os_str() == "test")
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The code part of a line: everything before a `//` comment.
fn code_of(line: &str) -> &str {
    line.split("//").next().unwrap_or_default()
}

fn violations_in(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut found = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let mut code = code_of(line).to_string();
        for allowed in ALLOWED {
            code = code.replace(allowed, "");
        }
        let lower = code.to_lowercase();
        for token in FORBIDDEN {
            let hit = if *token == "twap" {
                lower.contains(token)
            } else {
                code.contains(token)
            };
            if hit {
                found.push(format!(
                    "{}:{}: `{token}` in `{}`",
                    path.display(),
                    number + 1,
                    line.trim()
                ));
            }
        }
    }
    found
}

#[test]
fn no_protocol_code_reads_a_price_or_has_gamma() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let roots = [
        manifest.join("src"),
        manifest.join("../admin-utils/src"),
        manifest.join("../../runtime/src"),
    ];
    let mut checked = Vec::new();
    for root in &roots {
        assert!(root.is_dir(), "missing source dir {}", root.display());
        let mut files = Vec::new();
        rust_files(root, &mut files);
        checked.extend(
            files
                .into_iter()
                .filter(|p| !is_test_file(p.strip_prefix(root).unwrap_or(p))),
        );
    }
    assert!(checked.len() > 50, "scanned too few files: {}", checked.len());
    let violations: Vec<String> = checked.iter().flat_map(|p| violations_in(p)).collect();
    assert!(
        violations.is_empty(),
        "price reads or gamma code found in protocol source:\n{}",
        violations.join("\n")
    );
}

#[test]
fn the_scan_catches_a_price_read() {
    let dir = std::env::temp_dir().join(format!("silt-no-price-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("probe.rs");
    std::fs::write(
        &file,
        "// a comment may say alpha_price\nlet p = T::PriceOracle::alpha_price(n);\nlet t = OrderBook::TWAP;\nProxyType::GammaSpend;\n",
    )
    .unwrap();
    let found = violations_in(&file);
    std::fs::remove_dir_all(&dir).unwrap();
    // Line 2 has two tokens, line 3 one; the comment and the allowed identifier are skipped.
    assert_eq!(found.len(), 3, "{found:?}");
}
