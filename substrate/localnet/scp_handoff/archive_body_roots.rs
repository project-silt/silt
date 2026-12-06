// Check every exported body with Substrate's ordered extrinsics trie, using only public data.
use sp_runtime::{
    traits::{BlakeTwo256, Hash},
    StateVersion,
};
use std::io::{self, BufRead};

fn unhex(s: &str) -> Vec<u8> {
    let raw = s.strip_prefix("0x").expect("expected hex");
    assert_eq!(raw.len() % 2, 0);
    (0..raw.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&raw[i..i + 2], 16).unwrap())
        .collect()
}

fn main() {
    let mut checked = 0u64;
    let mut v0_only = 0;
    let mut v1_only = 0;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_ascii_whitespace();
        assert_eq!(fields.next().unwrap().parse::<u64>().unwrap(), checked);
        let root = unhex(fields.next().unwrap());
        let body: Vec<Vec<u8>> = fields.map(unhex).collect();
        let v0 = BlakeTwo256::ordered_trie_root(body.clone(), StateVersion::V0);
        let v1 = BlakeTwo256::ordered_trie_root(body, StateVersion::V1);
        let matches = (root == v0.as_bytes(), root == v1.as_bytes());
        assert!(
            matches.0 || matches.1,
            "block {checked} has a different body"
        );
        if !matches.0 {
            v1_only += 1;
        }
        if !matches.1 {
            v0_only += 1;
        }
        checked += 1;
    }
    assert!(checked > 0);
    println!("{{\"rootsVerified\":{checked},\"uniqueV0\":{v0_only},\"uniqueV1\":{v1_only}}}");
}
