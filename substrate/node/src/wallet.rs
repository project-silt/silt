//! Holder tools use local keys and the node's public interface exclusively.
pub(super) mod preflight;
use super::{http, Result};
use codec::Encode;
use serde_json::{json, Value};
use silt_consensus::Signer;
use silt_runtime::{economy, services, Action, EconomicCall, FeePayment, Genesis, SignedTx};
use sp_core::{
    crypto::{AccountId32, Ss58AddressFormat, Ss58Codec},
    Blake2Hasher, H256,
};
use sp_runtime::{
    generic::Digest,
    traits::{BlakeTwo256, Hash, Header},
};
use sp_state_machine::InMemoryBackend;
use std::{collections::BTreeMap, fs};

fn domain(path: &str) -> Result<[u8; 32]> {
    let spec: Genesis = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let version = sp_core::storage::StateVersion::V1;
    let trie =
        InMemoryBackend::<Blake2Hasher>::from((silt_runtime::genesis_storage(&spec)?, version));
    Ok(silt_runtime::Header::new(
        0,
        BlakeTwo256::ordered_trie_root(Vec::new(), version),
        *trie.root(),
        H256::zero(),
        Digest::default(),
    )
    .hash()
    .0)
}
fn load(path: &str) -> Result<Signer> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    Ok(Signer::from_seed(
        &bytes
            .try_into()
            .map_err(|_| "key must contain a 32-byte seed")?,
    ))
}
fn address(account: [u8; 32]) -> String {
    AccountId32::new(account).to_ss58check_with_version(Ss58AddressFormat::custom(42))
}
fn parse_account(value: &str) -> Result<[u8; 32]> {
    if value.trim_start_matches("0x").len() == 64 {
        return super::account(value.trim_start_matches("0x"));
    }
    let (id, fmt) =
        AccountId32::from_ss58check_with_version(value).map_err(|_| "invalid account address")?;
    if fmt != Ss58AddressFormat::custom(42) {
        return Err("use a prefix-42 address".into());
    }
    Ok(id.into())
}
fn raw_json<T: serde::de::DeserializeOwned>(value: &str) -> Result<T> {
    serde_json::from_str(value).map_err(|e| e.to_string())
}

pub fn run(args: &[String]) -> Result<()> {
    let (command, other) = args.split_first().ok_or("expected wallet command")?;
    if other.len() % 2 != 0 {
        return Err("each wallet option requires a value".into());
    }
    let mut options = BTreeMap::new();
    for pair in other.chunks_exact(2) {
        if options.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err("duplicate wallet option".into());
        }
    }
    let read = |key: &str| {
        options
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing {key}"))
    };
    let port = || {
        read("--port")?
            .parse::<u16>()
            .map_err(|_| "invalid port".to_string())
    };
    let nonce = || {
        read("--nonce")?
            .parse::<u64>()
            .map_err(|_| "invalid nonce".to_string())
    };
    let value = match command.as_str() {
        "address" => {
            let a = load(read("--key")?)?.account();
            json!({"address":address(a),"account":hex::encode(a)})
        }
        "rotation-proof" | "verify-rotation" => {
            let genesis = domain(read("--genesis")?)?;
            let stash = parse_account(read("--stash")?)?;
            let nonce = nonce()?;
            if command == "rotation-proof" {
                let key = load(read("--key")?)?;
                let payload =
                    silt_runtime::staking::rotation_payload(&stash, &key.account(), nonce);
                json!({"genesis":hex::encode(genesis),"stash":hex::encode(stash),"nonce":nonce,
                    "key":hex::encode(key.account()),"proof":key.sign_action(&genesis,&payload)})
            } else {
                let key = parse_account(read("--new-account")?)?;
                let payload = silt_runtime::staking::rotation_payload(&stash, &key, nonce);
                let proof = raw_json(read("--proof")?)?;
                if silt_consensus::verify_action(&genesis, &payload, &proof)? != key {
                    return Err("incorrect rotation proof".into());
                }
                json!(true)
            }
        }
        "decode-address" => json!(hex::encode(parse_account(read("--address")?)?)),
        "genesis" => json!(hex::encode(domain(read("--genesis")?)?)),
        "hash-call" => json!(hex::encode(economy::call_hash(&raw_json::<EconomicCall>(
            read("--call")?
        )?))),
        "service-id" => json!(hex::encode(services::object_id(
            &domain(read("--genesis")?)?,
            &parse_account(read("--account")?)?,
            nonce()?,
            match read("--kind")? {
                "offer" => false,
                "order" => true,
                _ => return Err("expected offer or order".into()),
            }
        ))),
        "access" | "verify-access" => {
            let order = super::account(read("--order")?)?;
            let challenge = super::account(read("--challenge")?)?;
            let payload = (b"silt-service-download-v1", order, challenge).encode();
            let g = domain(read("--genesis")?)?;
            if command == "access" {
                json!(load(read("--key")?)?.sign_action(&g, &payload))
            } else {
                let vote = raw_json(read("--vote")?)?;
                if silt_consensus::verify_action(&g, &payload, &vote)?
                    != parse_account(read("--buyer")?)?
                {
                    return Err("download authorization belongs to another buyer".into());
                }
                json!(true)
            }
        }
        "verify-acceptance" => {
            let order = super::account(read("--order")?)?;
            let raw = hex::decode(read("--result")?).map_err(|_| "invalid result digest")?;
            if raw.len() != 48 {
                return Err("expected SHA-384 result commitment".into());
            }
            let digest: services::Commitment = raw.try_into().map_err(|_| "wrong result size")?;
            let payload = services::acceptance(&order, &digest);
            if silt_consensus::verify_action(
                &domain(read("--genesis")?)?,
                &payload,
                &raw_json(read("--vote")?)?,
            )? != parse_account(read("--buyer")?)?
            {
                return Err("invalid buyer acceptance".into());
            }
            json!(true)
        }
        "preflight" => {
            let p = port()?;
            let actor = parse_account(read("--account")?)?;
            let action: Action = raw_json(read("--action")?)?;
            let height = http::get(p, "/chain")?["finalized"]
                .as_u64()
                .ok_or("node omitted finalized height")?;
            let preview = http::post(
                p,
                &format!("/preflight/{height}/{}", hex::encode(actor)),
                &action.encode(),
            )?;
            if preview["genesis"] != hex::encode(domain(read("--genesis")?)?) {
                return Err("preview belongs to another genesis".into());
            }
            preview
        }
        "attest-file" | "accept-file" | "verify-file" => {
            use sha2::{Digest as _, Sha384};
            let genesis = domain(read("--genesis")?)?;
            let order = super::account(read("--order")?)?;
            let mut artifact = fs::File::open(read("--file")?).map_err(|e| e.to_string())?;
            let mut hash = Sha384::new();
            std::io::copy(&mut artifact, &mut hash).map_err(|e| e.to_string())?;
            let digest: services::Commitment = hash
                .finalize()
                .to_vec()
                .try_into()
                .map_err(|_| "digest size")?;
            let attestation = services::provider_attestation(&order, &digest);
            let value = if command == "attest-file" {
                Some(load(read("--key")?)?.sign_action(&genesis, &attestation))
            } else {
                let provider = parse_account(read("--provider")?)?;
                let vote = raw_json(read("--attestation")?)?;
                if silt_consensus::verify_action(&genesis, &attestation, &vote)? != provider {
                    return Err("delivery was not signed by the expected provider".into());
                }
                if command == "verify-file" {
                    None
                } else {
                    Some(
                        load(read("--key")?)?
                            .sign_action(&genesis, &services::acceptance(&order, &digest)),
                    )
                }
            };
            json!({"digest":hex::encode(&digest),"vote":value})
        }
        "accept" => {
            let signer = load(read("--key")?)?;
            let order = super::account(read("--order")?)?;
            let bytes = hex::decode(read("--result")?).map_err(|_| "invalid result commitment")?;
            if bytes.len() != 48 {
                return Err("result must be a 48-byte SHA-384 digest".into());
            }
            let digest = bytes.try_into().map_err(|_| "invalid result size")?;
            json!(signer.sign_action(
                &domain(read("--genesis")?)?,
                &services::acceptance(&order, &digest)
            ))
        }
        "quote" => {
            let ticker = read("--asset")?;
            if ticker.is_empty()
                || ticker.len() > 12
                || !ticker
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Err("invalid asset ticker".into());
            }
            let a = parse_account(read("--account")?)?;
            let min_price: u64 = read("--min-price")?.parse().map_err(|_| "invalid price")?;
            http::get(
                port()?,
                &format!("/fee-quote/{ticker}/{}/{min_price}", hex::encode(a)),
            )?
        }
        "sign" => {
            let genesis = domain(read("--genesis")?)?;
            let signer = load(read("--key")?)?;
            let nonce = nonce()?;
            let action: Action = raw_json(read("--action")?)?;
            let fee_limits = match &action {
                Action::Paid { fee, .. } => fee.clone(),
                _ => FeePayment::Native,
            };
            let auth = signer.sign_action(&genesis, &(nonce, &action).encode());
            let signed = SignedTx {
                nonce,
                action,
                auth,
            };
            json!({"address":address(signer.account()),"genesis":hex::encode(genesis),"scale":hex::encode(signed.encode()),
                "tx_id":hex::encode(economy::tx_id(&signed)),"signed":signed,"fee_payment":fee_limits,"grains_per_unit":1_000_000_000u64})
        }
        "submit" => {
            let wire = hex::decode(read("--scale")?.trim_start_matches("0x"))
                .map_err(|_| "invalid SCALE hex")?;
            http::post(port()?, "/transaction", &wire)?
        }
        "receipt" => {
            let h = read("--height")?
                .parse::<u32>()
                .map_err(|_| "invalid receipt height")?;
            let id = super::account(read("--tx-id")?)?;
            let p = port()?;
            let chain = http::get(p, "/chain")?;
            if chain["finalized"].as_u64().unwrap_or(0) < u64::from(h) {
                return Err("receipt height is not finalized".into());
            }
            let block = http::get(p, &format!("/block/{h}"))?;
            let response = http::get(p, &format!("/economy/{h}"))?;
            let receipt = response["receipts"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["tx"] == json!(id)))
                .ok_or("no matching receipt at this height")?;
            json!({"height":h,"block_hash":block["hash"],"state_root":block["stateRoot"],"tx_id":hex::encode(id),"receipt":receipt})
        }
        "metadata" => {
            let spec = options
                .get("--genesis")
                .map(|path| {
                    fs::read(path)
                        .map_err(|e| e.to_string())
                        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string()))
                })
                .transpose()?;
            metadata(spec.as_ref())?
        }
        _ => return Err("unknown wallet command".into()),
    };
    println!(
        "{}",
        serde_json::to_string(&value).map_err(|e| e.to_string())?
    );
    Ok(())
}
pub fn metadata(spec: Option<&Genesis>) -> Result<Value> {
    let mut registry = scale_info::Registry::new();
    let tx = registry
        .register_type(&scale_info::meta_type::<SignedTx>())
        .id;
    let registry: scale_info::PortableRegistry = registry.into();
    Ok(
        json!({"encoding":"SCALE","ss58":42,"decimals":9,"transaction_type_id":tx,
        "transaction_registry_scale":hex::encode(registry.encode()),"signature":"ML-DSA-65",
        "frame_metadata":format!("0x{}",hex::encode(silt_runtime::frame_metadata(spec)?))}),
    )
}
