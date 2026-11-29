//! Offline holder commands. JSON enters on stdin; no command connects to a node.
use codec::{DecodeAll, Encode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use silt_consensus::{Account, Signer};
use silt_runtime::{economy, holder, sdk, services, Action, SignedTx};
use sp_core::crypto::{AccountId32, Ss58AddressFormat, Ss58Codec};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TxInput {
    genesis: String,
    nonce: u64,
    action: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceProof {
    genesis: String,
    order: String,
    result: String,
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
    if let Ok(raw) = hash(value) {
        return Ok(raw);
    }
    let (account, format) = AccountId32::from_ss58check_with_version(value)?;
    if format != Ss58AddressFormat::custom(42) {
        return Err("expected a prefix-42 account".into());
    }
    Ok(account.into())
}
fn identity(account: Account) -> Value {
    json!({"account": hex::encode(account), "address": AccountId32::new(account).to_ss58check_with_version(Ss58AddressFormat::custom(42))})
}
fn key(path: &str) -> Result<Signer> {
    let mut f = fs::File::open(path)?;
    let mut seed = [0; 32];
    f.read_exact(&mut seed)?;
    if f.read(&mut [0])? != 0 {
        return Err("expected a 32-byte seed".into());
    }
    Ok(Signer::from_seed(&seed))
}
fn keygen(path: &Path) -> Result<Value> {
    let mut seed = [0; 32];
    fs::File::open("/dev/urandom")?.read_exact(&mut seed)?;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(&seed)?;
    f.sync_all()?;
    Ok(identity(Signer::from_seed(&seed).account()))
}
fn input<T: DeserializeOwned>() -> Result<T> {
    // Larger than the node's maximum block, including the hex rendering.
    let mut buf = Vec::new();
    std::io::stdin().take(2_097_153).read_to_end(&mut buf)?;
    if buf.len() > 2_097_152 {
        return Err("input exceeds two MiB".into());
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
    let signer = key(path)?;
    let auth = signer.sign_action(&genesis, &(input.nonce, &action).encode());
    let tx = SignedTx {
        nonce: input.nonce,
        action,
        auth,
    };
    let tx_id = economy::tx_id(&tx);
    let xt = sdk::transaction_extrinsic(tx).encode();
    Ok(
        json!({"account":hex::encode(signer.account()),"genesis":hex::encode(genesis),"nonce":input.nonce,
        "tx_id":hex::encode(tx_id),"extrinsic_hash":format!("0x{}",hex::encode(sp_crypto_hashing::blake2_256(&xt))),
        "extrinsic":format!("0x{}",hex::encode(xt))}),
    )
}
fn run(args: Vec<String>) -> Result<Value> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["keygen", path] => keygen(Path::new(path)),
        ["address", path] => Ok(identity(key(path)?.account())),
        ["decode-address", value] => Ok(identity(raw_account(value)?)),
        ["sign", path] => sign(path, input()?),
        ["query-encode"] => Ok(json!(format!("0x{}",hex::encode(canonical::<holder::Query>(input()?)?.encode())))),
        ["query-decode"] => {
            let raw = bytes(&input::<String>()?)?;
            Ok(serde_json::to_value(holder::Answer::decode_all(&mut &raw[..])?)?)
        }
        ["hash-call"] => Ok(json!(hex::encode(economy::call_hash(&canonical(input()?)?)))),
        ["accept", path] => {
            let req: ServiceProof = input()?;
            let result: services::Commitment = bytes(&req.result)?.try_into().map_err(|_| "invalid result commitment")?;
            if result.len() != 48 { return Err("expected a SHA-384 result".into()); }
            let proof = key(path)?.sign_action(&hash(&req.genesis)?, &services::acceptance(&hash(&req.order)?,&result));
            Ok(serde_json::to_value(proof)?)
        }
        ["service-id", genesis, account, nonce, kind] => {
            let purchase = match *kind { "offer" => false, "order" => true, _ => return Err("expected offer or order".into()) };
            Ok(json!(hex::encode(services::object_id(&hash(genesis)?, &raw_account(account)?, nonce.parse()?, purchase))))
        }
        _ => Err("use keygen FILE, address FILE, decode-address ADDRESS, sign FILE, query-encode, query-decode, hash-call, accept FILE or service-id GENESIS ACCOUNT NONCE offer|order".into()),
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
