//! Offline holder commands. JSON enters on stdin; no command connects to a node.
mod keys;
#[cfg(feature = "private-scp")]
mod validator_signer;
#[cfg(feature = "private-scp")]
mod scp;
mod stewards;
mod work;

use codec::{DecodeAll, Encode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use silt_consensus::{Account, Signer};
use silt_runtime::account_auth::sr25519_account;
#[cfg(feature = "historical-sr25519")]
use silt_runtime::account_auth::sr25519_action_payload;
use silt_runtime::{economy, holder, sdk, services, Action, SignedTx};
use sp_core::crypto::{AccountId32, Ss58AddressFormat, Ss58Codec};
use std::{env, fs, io::Read, path::Path};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TxInput {
    genesis: String,
    nonce: u64,
    action: Value,
    #[serde(default)]
    wallet_password: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceProof {
    genesis: String,
    order: String,
    result: String,
    #[serde(default)]
    wallet_password: String,
}

#[cfg(feature = "historical-sr25519")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SrImport {
    uri: String,
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PasswordInput {
    password: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionProofInput {
    genesis: String,
    stash: String,
    nonce: u64,
}

#[cfg(feature = "historical-sr25519")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalSignature {
    genesis: String,
    nonce: u64,
    action: Value,
    public_key: String,
    signature: String,
}

fn bytes(value: &str) -> Result<Vec<u8>> {
    Ok(hex::decode(value.strip_prefix("0x").unwrap_or(value))?)
}
fn hash(value: &str) -> Result<[u8; 32]> {
    bytes(value)?
        .try_into()
        .map_err(|_| "expected a 32-byte hash".into())
}
fn raw_account(value: &str) -> Result<Account> {
    if let Some(address) = value.strip_prefix("bittensor:") {
        return Ok(sr25519_account(&bittensor_public(address)?));
    }
    public_account(value)
}
fn public_account(value: &str) -> Result<Account> {
    if let Ok(raw) = hash(value) {
        return Ok(raw);
    }
    let (account, format) = AccountId32::from_ss58check_with_version(value)?;
    if format != Ss58AddressFormat::custom(42) {
        return Err("expected a prefix-42 account".into());
    }
    Ok(account.into())
}
fn bittensor_public(value: &str) -> Result<Account> {
    let public = public_account(value)?;
    if public == [0; 32] {
        return Err("invalid sr25519 identity key".into());
    }
    Ok(public)
}
fn identity(account: Account) -> Value {
    json!({"account": hex::encode(account), "address": AccountId32::new(account).to_ss58check_with_version(Ss58AddressFormat::custom(42))})
}
fn keygen(path: &Path) -> Result<Value> {
    let mut seed = zeroize::Zeroizing::new([0; 32]);
    fs::File::open("/dev/urandom")?.read_exact(seed.as_mut())?;
    keys::write_key(path, seed.as_ref())?;
    Ok(identity(Signer::from_seed(&seed).account()))
}
fn input<T: DeserializeOwned>() -> Result<T> {
    limited_input(2 * 1024 * 1024)
}
fn limited_input<T: DeserializeOwned>(limit: usize) -> Result<T> {
    let mut buf = zeroize::Zeroizing::new(Vec::new());
    std::io::stdin()
        .take((limit + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > limit {
        return Err("wallet input exceeds byte limit".into());
    }
    Ok(serde_json::from_slice(&buf)?)
}
fn canonical<T: Serialize + DeserializeOwned>(value: Value) -> Result<T> {
    let parsed = serde_json::from_value::<T>(value.clone())?;
    if serde_json::to_value(&parsed)? != value {
        return Err("unknown or noncanonical input fields".into());
    }
    Ok(parsed)
}
fn sign(path: &str, input: TxInput) -> Result<Value> {
    let genesis = hash(&input.genesis)?;
    let action: Action = canonical(input.action)?;
    let password = zeroize::Zeroizing::new(input.wallet_password);
    let (account, auth) = keys::sign(path, &password, &genesis, &(input.nonce, &action).encode())?;
    #[cfg(feature = "historical-sr25519")]
    if auth.public_key.len() == 32 {
        ensure_sr_action(&action)?;
    }
    Ok(envelope(
        account,
        genesis,
        SignedTx {
            nonce: input.nonce,
            action,
            auth,
        },
    ))
}

#[cfg(feature = "historical-sr25519")]
fn ensure_sr_action(action: &Action) -> Result<()> {
    if silt_runtime::account_auth::requires_native_account(action) {
        return Err("chain validator bonds require an ML-DSA account".into());
    }
    Ok(())
}

#[cfg(feature = "historical-sr25519")]
fn assemble_sr(input: ExternalSignature) -> Result<Value> {
    use sp_core::{sr25519, Pair};
    let genesis = hash(&input.genesis)?;
    let action: Action = canonical(input.action)?;
    ensure_sr_action(&action)?;
    let public = hash(&input.public_key)?;
    let signature: [u8; 64] = bytes(&input.signature)?
        .try_into()
        .map_err(|_| "expected a 64-byte sr25519 signature")?;
    let payload = sr25519_action_payload(&genesis, &(input.nonce, &action).encode());
    if public == [0; 32]
        || !sr25519::Pair::verify(
            &sr25519::Signature::from_raw(signature),
            &payload,
            &sr25519::Public::from_raw(public),
        )
    {
        return Err("invalid sr25519 signature for this transaction".into());
    }
    let auth = silt_consensus::Vote {
        public_key: public.to_vec(),
        signature: signature.to_vec(),
    };
    Ok(envelope(
        sr25519_account(&public),
        genesis,
        SignedTx {
            nonce: input.nonce,
            action,
            auth,
        },
    ))
}

fn envelope(account: Account, genesis: [u8; 32], tx: SignedTx) -> Value {
    let nonce = tx.nonce;
    let tx_id = economy::tx_id(&tx);
    let xt = sdk::transaction_extrinsic(tx).encode();
    json!({"account":hex::encode(account),"genesis":hex::encode(genesis),"nonce":nonce,
        "tx_id":hex::encode(tx_id),"extrinsic_hash":format!("0x{}",hex::encode(sp_crypto_hashing::blake2_256(&xt))),
        "extrinsic":format!("0x{}",hex::encode(xt))})
}
fn run(args: Vec<String>) -> Result<Value> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        #[cfg(feature = "private-scp")]
        ["scp-sign-encrypted", path, journal] => validator_signer::sign(path, Path::new(journal), input()?),
        ["keygen", path] | ["keygen-session", path] => keygen(Path::new(path)),
        ["keygen-encrypted", path] => {
            let req: PasswordInput = limited_input(32768)?;
            keys::create_encrypted(Path::new(path), &zeroize::Zeroizing::new(req.password))
        }
        ["export-ml-public", path] => {
            let req: PasswordInput = limited_input(32768)?;
            keys::export_public(path, &zeroize::Zeroizing::new(req.password))
        }
        ["protect-legacy", source, destination] => {
            let req: PasswordInput = input()?;
            keys::protect_raw(source, Path::new(destination), &zeroize::Zeroizing::new(req.password))
        }
        ["verify-backup", path] => {
            let req: PasswordInput = input()?;
            keys::verify_backup(path, &zeroize::Zeroizing::new(req.password))
        }
        #[cfg(feature = "private-scp-native")]
        ["verify-scp-transition", trust] => scp::verify_transition(trust, limited_input(2 * 1024 * 1024)?),
        #[cfg(feature = "private-scp-bonded")]
        ["verify-scp-bonded-history", trust, height] => scp::bonded_history::verify(trust, height.parse()?, std::io::stdin().lock()),
        #[cfg(feature = "private-scp-bonded")]
        ["scp-bonded-account-keys", account] => Ok(scp::bonded_history::keys(public_account(account)?, false)),
        #[cfg(feature = "private-scp-bonded")]
        ["verify-scp-bonded-account-state", block, account] => scp::bonded_history::account_rows(block, public_account(account)?, limited_input(4 * 1024 * 1024)?, false),
        #[cfg(feature = "private-scp-rotation")]
        ["scp-rotation-account-keys", account] => Ok(scp::bonded_history::keys(public_account(account)?, true)),
        #[cfg(feature = "private-scp-rotation")]
        ["verify-scp-rotation-account-state", block, account] => scp::bonded_history::account_rows(block, public_account(account)?, limited_input(4 * 1024 * 1024)?, true),
        #[cfg(feature = "private-scp-bonded")]
        ["scp-bonded-roster-key"] => Ok(json!(format!("0x{}", hex::encode(silt_runtime::sdk::scp::bonded::roster_storage_key())))),
        #[cfg(feature = "private-scp")]
        ["verify-scp-history", trust, height] => scp::verify_history(trust, height.parse()?, std::io::stdin().lock()),
        #[cfg(feature = "private-scp-native")]
        ["scp-anchor-key"] => Ok(scp::anchor_key()),
        #[cfg(feature = "private-scp-native")]
        ["verify-scp-anchor", trust] => scp::verify_anchor(trust, limited_input(2 * 1024 * 1024)?),
        #[cfg(feature = "private-scp-native")]
        ["scp-participation-keys", account, others @ ..] => scp::participation::keys(account, others, false),
        #[cfg(feature = "private-scp-native")]
        ["scp-attendance-plan-keys", account, others @ ..] => scp::participation::keys(account, others, true),
        #[cfg(feature = "private-scp-native")]
        ["verify-scp-participation", trust, height, account] => scp::participation::verify(trust, height.parse()?, public_account(account)?, limited_input(16 * 1024 * 1024)?),
        #[cfg(feature = "private-scp")]
        ["verify-scp-header", trust, height] => scp::verify_header(trust, height.parse()?, limited_input(16 * 1024 * 1024)?),
        #[cfg(feature = "private-scp")]
        ["scp-payout-keys", asset, cold, operator] => Ok(scp::Payout::new(asset, cold, operator)?.keys_json()),
        #[cfg(feature = "private-scp")]
        ["verify-scp-payout", trust, height, asset, cold, operator] => {
            scp::Payout::new(asset, cold, operator)?.verify(trust, height.parse()?, limited_input(16 * 1024 * 1024)?)
        }
        ["work-sign", path] => work::sign(path, limited_input(65536)?),
        ["work-verify"] => work::verify(limited_input(16384)?),
        ["session-proof", path] => {
            let req: SessionProofInput = input()?;
            let genesis = hash(&req.genesis)?;
            let key = hash(keys::inspect(path)?["account"].as_str().ok_or("missing account")?)?;
            let payload = silt_runtime::staking::rotation_payload(&hash(&req.stash)?, &key, req.nonce);
            let (_, proof) = keys::sign_ml(path, "", &genesis, &payload)?;
            Ok(json!({"key":key, "proof":proof}))
        }
        #[cfg(feature = "historical-sr25519")]
        ["import-sr25519", path] => {
            let req: SrImport = input().map_err(|_| "expected a JSON object with uri and password on stdin")?;
            keys::import_sr(&zeroize::Zeroizing::new(req.uri), &zeroize::Zeroizing::new(req.password), Path::new(path))
        }
        #[cfg(not(feature = "historical-sr25519"))]
        ["import-sr25519", _] | ["assemble-sr25519"] | ["sr-signing-payload"] =>
            Err("classical signing requires the historical-sr25519 wallet build for silt-sdk v31 or earlier".into()),
        ["address", path] => keys::inspect(path),
        ["decode-address", value] => match value.strip_prefix("bittensor:") {
            Some(address) => Ok(keys::sr_identity(&bittensor_public(address)?)),
            None => Ok(identity(public_account(value)?)),
        },
        ["encode-addresses"] => {
            let accounts: Vec<Account> = input()?;
            let prefix = Ss58AddressFormat::custom(42);
            let addresses: Vec<_> = accounts.into_iter().map(|account| {
                AccountId32::new(account).to_ss58check_with_version(prefix)
            }).collect();
            Ok(json!(addresses))
        }
        ["sign", path] => sign(path, input()?),
        ["steward-inspect"] => stewards::inspect(limited_input(16_384)?),
        ["steward-genesis"] => stewards::founding_config(limited_input(4_096)?),
        ["steward-sign", path] => stewards::sign(path, limited_input(16_384)?),
        ["steward-accept", path] => stewards::accept(path, limited_input(16_384)?),
        ["steward-assemble"] => stewards::assemble(limited_input(128 * 1024)?),
        ["steward-execute-rotation", proposal] => stewards::rotation(proposal),
        ["steward-hash-code", path] => stewards::code_hash(Path::new(path)),
        ["steward-storage"] => Ok(stewards::storage_keys()),
        ["steward-decode-state"] => stewards::decode_state(limited_input(16_384)?),
        #[cfg(feature = "historical-sr25519")]
        ["sr-signing-payload"] => {
            let req: TxInput = input()?;
            let action: Action = canonical(req.action)?;
            ensure_sr_action(&action)?;
            let payload = sr25519_action_payload(&hash(&req.genesis)?, &(req.nonce, action).encode());
            Ok(json!({"payload":format!("0x{}",hex::encode(payload))}))
        }
        #[cfg(feature = "historical-sr25519")]
        ["assemble-sr25519"] => assemble_sr(input()?),
        ["query-encode"] => Ok(json!(format!("0x{}",hex::encode(canonical::<holder::Query>(input()?)?.encode())))),
        ["query-decode"] => {
            // Holder responses can exceed a block as the metagraph grows; align
            // the read-only decoder with the clients' eight-MiB JSON-RPC ceiling.
            let raw = bytes(&limited_input::<String>(8 * 1024 * 1024)?)?;
            Ok(serde_json::to_value(holder::Answer::decode_all(&mut &raw[..])?)?)
        }
        ["hash-call"] => Ok(json!(hex::encode(economy::call_hash(&canonical(input()?)?)))),
        ["accept", path] => {
            let req: ServiceProof = input()?;
            let result: services::Commitment = bytes(&req.result)?.try_into().map_err(|_| "invalid result commitment")?;
            if result.len() != 48 { return Err("expected a SHA-384 result".into()); }
            let password = zeroize::Zeroizing::new(req.wallet_password);
            let (_, proof) = keys::sign(path, &password, &hash(&req.genesis)?, &services::acceptance(&hash(&req.order)?,&result))?;
            Ok(serde_json::to_value(proof)?)
        }
        ["service-id", genesis, account, nonce, kind] => {
            let purchase = match *kind { "offer" => false, "order" => true, _ => return Err("expected offer or order".into()) };
            Ok(json!(hex::encode(services::object_id(&hash(genesis)?, &raw_account(account)?, nonce.parse()?, purchase))))
        }
        _ => Err("use keygen-encrypted FILE, protect-legacy RAW NEW_FILE, verify-backup FILE, keygen-session FILE, session-proof FILE, work-sign FILE, work-verify, keygen FILE, address FILE, decode-address ADDRESS, encode-addresses, sign FILE, query-encode, query-decode, hash-call, accept FILE, service-id GENESIS ACCOUNT NONCE offer|order, steward-genesis, steward-inspect, steward-sign FILE, steward-accept FILE, steward-assemble, steward-execute-rotation PROPOSAL_HASH, steward-hash-code WASM, steward-storage or steward-decode-state".into()),
    }
}
fn main() {
    match run(env::args().skip(1).collect()) {
        Ok(value) => println!("{value}"),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(not(feature = "historical-sr25519"))]
    #[test]
    fn ordinary_wallet_refuses_classical_commands_before_reading_secret_input() {
        for args in [vec!["import-sr25519", "unused"], vec!["sr-signing-payload"], vec!["assemble-sr25519"]] {
            let error = run(args.into_iter().map(str::to_owned).collect()).unwrap_err();
            assert!(error.to_string().contains("historical-sr25519 wallet build"));
        }
    }

    #[cfg(feature = "historical-sr25519")]
    use sp_core::{sr25519, Pair};

    #[cfg(feature = "historical-sr25519")]
    #[test]
    fn external_signer_assembly_binds_genesis_nonce_action_and_public_key() {
        let key = sr25519::Pair::from_seed(&[11; 32]);
        let genesis = [23; 32];
        let nonce = 19;
        let transfer = Action::Transfer {
            to: [7; 32],
            amount: 10,
        };
        let payload = sr25519_action_payload(&genesis, &(nonce, &transfer).encode());
        let signed = key.sign(&payload);
        let request = || ExternalSignature {
            genesis: hex::encode(genesis),
            nonce,
            action: serde_json::to_value(&transfer).unwrap(),
            public_key: hex::encode(key.public().0),
            signature: hex::encode(signed.0),
        };
        let result = assemble_sr(request()).unwrap();
        assert_eq!(
            result["account"],
            hex::encode(sr25519_account(&key.public().0))
        );
        assert!(result["extrinsic"].as_str().unwrap().starts_with("0x"));
        assert!(assemble_sr(ExternalSignature {
            nonce: nonce + 1,
            ..request()
        })
        .is_err());
        assert!(assemble_sr(ExternalSignature {
            genesis: hex::encode([44; 32]),
            ..request()
        })
        .is_err());
        assert!(assemble_sr(ExternalSignature {
            public_key: hex::encode([0; 32]),
            ..request()
        })
        .is_err());
        assert!(assemble_sr(ExternalSignature {
            action: serde_json::to_value(Action::Bond { amount: 1 }).unwrap(),
            ..request()
        })
        .is_err());
    }
}
