//! Public dev seat keys (W7 R-M3). Their seeds are `dev_seed(name)` for names that appear in
//! this repository's presets, scripts and tests, so anyone can recompute them. A real chain
//! must never use one: a dev key as a validator key lets anyone produce and finalize blocks.
//!
//! [`DEV_SEAT_NAMES`] builds the list; [`DEV_SEAT_KEY_HASHES`] is it as sorted key hashes, a
//! constant so the runtime can check it without ML-DSA key generation. A test recomputes it.

use alloc::{format, string::String, vec::Vec};

/// Every dev seat name used in this repository (with the `//` prefix `dev_seed` takes).
pub fn dev_seat_names() -> Vec<String> {
    let mut names: Vec<String> = [
        "Alice", "Bob", "Charlie", "Dave", "Eve", "Ferdie", "One", "Two", "Three", "Four", "Five", "Six",
        "Seven", "Eight", "Emergency", "c", "other", "commit-sender",
    ]
    .iter()
    .map(|n| format!("//{n}"))
    .collect();
    names.extend((1..=8).map(|i| format!("//A13-{i}")));
    for node in 1..=6 {
        names.extend((1..=4).map(|seat| format!("//Node{node}-Seat{seat}")));
    }
    names.extend((0..64).map(|i| format!("//Test{i}")));
    names.extend((0..200).map(|i| format!("//Sim{i}")));
    names
}

/// True if `key_hash` is the key hash of a public dev seat key.
pub fn is_dev_seat_key(key_hash: &crate::KeyHash) -> bool {
    DEV_SEAT_KEY_HASHES.binary_search(&key_hash.0).is_ok()
}

include!("dev_key_hashes.rs");
