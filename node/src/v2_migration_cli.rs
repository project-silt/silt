//! `v2-migration` subcommands: seat-key declarations (silt/V2-MIGRATION.md section 8).
//!
//! A declaration names the ML-DSA-65 seat key a v46 bond's founding seat uses on Silt v2. It
//! carries two signatures over one message (`sp_silt_consensus::v2_declaration`): the old
//! account's v1 key and the seat key's proof of possession. Every genesis builder verifies
//! all declarations with `verify-declarations` before building.

use crate::seat_cli::{KeystoreArgs, h256, open, read_seed, signer};
use serde_json::{Map, Value, json};
use sp_core::crypto::{AccountId32, Ss58Codec};
use sp_silt_consensus::v2_declaration::{self, Declaration};
use std::{collections::BTreeMap, path::PathBuf};

/// Declaration file format.
pub const FORMAT: &str = "silt-v2-seat-key-declaration/1";
/// `verify-declarations` output format.
pub const VERIFIED_FORMAT: &str = "silt-v2-verified-declarations/1";
/// Silt mainnet (v1) genesis hash.
pub const MAINNET_OLD_GENESIS: &str =
    "0x3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b";

#[derive(Debug, Clone, clap::Subcommand)]
pub enum V2MigrationCmd {
    /// Sign the seat key's half of a declaration (its proof of possession) for `account`.
    /// Prints the seat key and the signature; `siltcli seat declare` adds the account's half.
    SignDeclarationPop {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long)]
        key_hash: String,
        /// The bonding v1 account (SS58).
        #[arg(long)]
        account: String,
        /// The old chain's genesis hash.
        #[arg(long, default_value = MAINNET_OLD_GENESIS)]
        old_genesis: String,
    },
    /// Make a complete declaration from a raw v1 seed file (32 bytes hex) and a seat key in
    /// the keystore. Encrypted v1 key files: use `siltcli seat declare` instead.
    Declare {
        #[clap(flatten)]
        ks: KeystoreArgs,
        #[arg(long)]
        key_hash: String,
        #[arg(long, value_name = "FILE")]
        legacy_seed_file: PathBuf,
        #[arg(long, default_value = MAINNET_OLD_GENESIS)]
        old_genesis: String,
        /// Write the declaration here (default: stdout).
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Verify declaration files (each one declaration, or a JSON array of them). Fails on any
    /// invalid declaration, a repeated account or a repeated seat key. Prints the verified
    /// seat keys as JSON.
    VerifyDeclarations {
        #[arg(long, default_value = MAINNET_OLD_GENESIS)]
        old_genesis: String,
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
}

fn hex_fixed<const N: usize>(v: &Value, field: &str) -> Result<[u8; N], String> {
    let s = v
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{field}: missing or not a string"))?;
    let s = s
        .strip_prefix("0x")
        .ok_or_else(|| format!("{field}: must start with 0x"))?;
    let raw = hex::decode(s).map_err(|e| format!("{field}: {e}"))?;
    <[u8; N]>::try_from(raw.as_slice())
        .map_err(|_| format!("{field}: expected {N} bytes, got {}", raw.len()))
}

const FIELDS: [&str; 8] = [
    "format",
    "old_genesis",
    "account",
    "address",
    "account_public_key",
    "seat_key",
    "account_signature",
    "seat_pop",
];

/// Parse one declaration object (strict: known fields only, exact lengths).
pub fn parse(v: &Value) -> Result<Declaration, String> {
    let obj = v.as_object().ok_or("a declaration must be a JSON object")?;
    if let Some(extra) = obj.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        return Err(format!("unknown field {extra:?}"));
    }
    if obj.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(format!("format must be {FORMAT:?}"));
    }
    let d = Declaration {
        old_genesis: hex_fixed(v, "old_genesis")?,
        account: hex_fixed(v, "account")?,
        account_public_key: hex_fixed(v, "account_public_key")?,
        seat_key: hex_fixed(v, "seat_key")?,
        account_signature: hex_fixed(v, "account_signature")?,
        seat_pop: hex_fixed(v, "seat_pop")?,
    };
    if let Some(address) = obj.get("address") {
        let address = address.as_str().ok_or("address: not a string")?;
        let id = AccountId32::from_ss58check(address).map_err(|e| format!("address: {e:?}"))?;
        if <[u8; 32]>::from(id) != d.account {
            return Err("address does not match account".into());
        }
    }
    Ok(d)
}

/// The JSON form of a declaration.
pub fn to_json(d: &Declaration) -> Value {
    json!({
        "format": FORMAT,
        "old_genesis": format!("0x{}", hex::encode(d.old_genesis)),
        "account": format!("0x{}", hex::encode(d.account)),
        "address": AccountId32::new(d.account).to_ss58check(),
        "account_public_key": format!("0x{}", hex::encode(d.account_public_key)),
        "seat_key": format!("0x{}", hex::encode(d.seat_key)),
        "account_signature": format!("0x{}", hex::encode(d.account_signature)),
        "seat_pop": format!("0x{}", hex::encode(d.seat_pop)),
    })
}

/// Verify a set of declarations; returns `account hex -> seat key hex`, sorted by account.
pub fn verify_all(
    old_genesis: &[u8; 32],
    declarations: &[(String, Value)],
) -> Result<BTreeMap<String, String>, String> {
    let mut by_account = BTreeMap::new();
    let mut seat_keys = BTreeMap::new();
    for (origin, v) in declarations {
        let d = parse(v).map_err(|e| format!("{origin}: {e}"))?;
        d.verify(old_genesis)
            .map_err(|e| format!("{origin}: invalid declaration: {e:?}"))?;
        let account = format!("0x{}", hex::encode(d.account));
        let key = format!("0x{}", hex::encode(d.seat_key));
        if let Some(prev) = seat_keys.insert(key.clone(), account.clone()) {
            return Err(format!("{origin}: seat key already declared for {prev}"));
        }
        if by_account.insert(account.clone(), key).is_some() {
            return Err(format!("{origin}: account {account} declared twice"));
        }
    }
    Ok(by_account)
}

fn write_out(out: &Option<PathBuf>, v: &Value) -> Result<(), String> {
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?
    );
    match out {
        Some(path) => std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display())),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}

/// Run a `v2-migration` subcommand.
pub fn run(
    cmd: &V2MigrationCmd,
    chain_id: impl Fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    match cmd {
        V2MigrationCmd::SignDeclarationPop {
            ks,
            key_hash,
            account,
            old_genesis,
        } => {
            let s = signer(&open(ks, &chain_id)?, key_hash)?;
            let who =
                AccountId32::from_ss58check(account).map_err(|e| format!("account: {e:?}"))?;
            let genesis = h256(old_genesis)?.0;
            let seat_key: [u8; 1952] = s
                .public()
                .public
                .as_slice()
                .try_into()
                .map_err(|_| "seat key is not 1,952 bytes")?;
            let account: [u8; 32] = who.into();
            let pop = s.sign(
                v2_declaration::SEAT_POP_CONTEXT,
                &v2_declaration::message(&genesis, &account, &seat_key),
            );
            write_out(
                &None,
                &json!({
                    "seat_key": format!("0x{}", hex::encode(seat_key)),
                    "seat_pop": format!("0x{}", hex::encode(pop.0)),
                }),
            )
        }
        V2MigrationCmd::Declare {
            ks,
            key_hash,
            legacy_seed_file,
            old_genesis,
            out,
        } => {
            let s = signer(&open(ks, &chain_id)?, key_hash)?;
            let genesis = h256(old_genesis)?.0;
            let seat_key: [u8; 1952] = s
                .public()
                .public
                .as_slice()
                .try_into()
                .map_err(|_| "seat key is not 1,952 bytes")?;
            let (account, account_public_key, account_signature) =
                v2_declaration::sign_account(&read_seed(legacy_seed_file)?, &genesis, &seat_key)?;
            let seat_pop = s
                .sign(
                    v2_declaration::SEAT_POP_CONTEXT,
                    &v2_declaration::message(&genesis, &account, &seat_key),
                )
                .0;
            let d = Declaration {
                old_genesis: genesis,
                account,
                account_public_key,
                seat_key,
                account_signature,
                seat_pop,
            };
            d.verify(&genesis)
                .map_err(|e| format!("made an invalid declaration: {e:?}"))?;
            write_out(out, &to_json(&d))
        }
        V2MigrationCmd::VerifyDeclarations {
            old_genesis,
            out,
            files,
        } => {
            let genesis = h256(old_genesis)?.0;
            let mut all = Vec::new();
            for path in files {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                let v: Value =
                    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
                match v {
                    Value::Array(items) => {
                        for (i, item) in items.into_iter().enumerate() {
                            all.push((format!("{}[{i}]", path.display()), item));
                        }
                    }
                    other => all.push((path.display().to_string(), other)),
                }
            }
            let verified = verify_all(&genesis, &all)?;
            let keys: Map<String, Value> = verified
                .into_iter()
                .map(|(a, k)| (a, Value::String(k)))
                .collect();
            write_out(
                out,
                &json!({
                    "format": VERIFIED_FORMAT,
                    "old_genesis": format!("0x{}", hex::encode(genesis)),
                    "count": keys.len(),
                    "seat_keys": keys,
                }),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    const G: [u8; 32] = [0x3b; 32];

    fn decl(account_seed: u8, seat_seed: u8) -> Value {
        to_json(&Declaration::sign(G, &[account_seed; 32], &[seat_seed; 32]).unwrap())
    }

    #[test]
    fn json_round_trip_and_strict_fields() {
        let v = decl(1, 2);
        let d = parse(&v).unwrap();
        assert_eq!(to_json(&d), v);
        let mut extra = v.clone();
        extra["note"] = json!("x");
        assert!(parse(&extra).is_err());
        let mut short = v.clone();
        short["seat_key"] = json!("0x00");
        assert!(parse(&short).is_err());
        let mut wrong_address = v.clone();
        wrong_address["address"] = decl(3, 4)["address"].clone();
        assert!(parse(&wrong_address).is_err());
    }

    #[test]
    fn verify_all_rejects_invalid_and_duplicates() {
        let a = decl(1, 2);
        let b = decl(3, 4);
        let ok = verify_all(&G, &[("a".into(), a.clone()), ("b".into(), b.clone())]).unwrap();
        assert_eq!(ok.len(), 2);
        assert!(verify_all(&[0; 32], &[("a".into(), a.clone())]).is_err());
        assert!(verify_all(&G, &[("a".into(), a.clone()), ("a2".into(), decl(1, 5))]).is_err());
        // The same seat key under two accounts (second one cannot have a valid PoP anyway).
        assert!(verify_all(&G, &[("a".into(), a.clone()), ("c".into(), decl(6, 2))]).is_err());
        let mut tampered = b.clone();
        tampered["seat_key"] = a["seat_key"].clone();
        assert!(verify_all(&G, &[("t".into(), tampered)]).is_err());
    }
}
