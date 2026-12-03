//! Offline review, approval and assembly for the release committee.
use super::{canonical, hash, identity, keys, Result};
use codec::{DecodeAll, Encode};
use serde::Deserialize;
use serde_json::{json, Value};
use silt_consensus::{verify_action, Vote};
use silt_runtime::sdk::{
    self,
    stewards::{self, Change, Intent},
};
use std::{fs::File, io::Read, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    #[serde(default)]
    wallet_password: String,
    genesis: String,
    intent: Intent,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assembly {
    genesis: String,
    intent: Intent,
    proofs: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicIdentity {
    account: String,
    address: String,
}

pub fn founding_config(public: [PublicIdentity; 3]) -> Result<Value> {
    let mut members = [[0u8; 32]; 3];
    for (slot, record) in members.iter_mut().zip(public) {
        *slot = hash(&record.account)?;
        if *slot == [0; 32] || identity(*slot)["address"] != record.address {
            return Err(
                "public account and prefix-42 address must match each steward's export".into(),
            );
        }
    }
    members.sort_unstable();
    if members.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(
            "founding release governance requires three different ML-DSA identities".into(),
        );
    }
    Ok(json!({"release_stewards":{"members":members,"notice_blocks":57_600}}))
}

struct Review {
    genesis: [u8; 32],
    intent: Intent,
    description: Value,
}

impl Review {
    fn from_request(request: Request) -> Result<Self> {
        let genesis = hash(&request.genesis)?;
        let intent = request.intent;
        if genesis == [0; 32] || intent.spec_version == 0 {
            return Err("expected a nonzero genesis hash and current runtime version".into());
        }
        let description = match &intent.change {
            Change::Rotate {
                members,
                earliest_height,
            } => {
                if *earliest_height == 0
                    || members.contains(&[0; 32])
                    || !members.windows(2).all(|p| p[0] < p[1])
                {
                    return Err("rotation requires a positive height and three distinct, sorted, nonzero public account IDs".into());
                }
                json!({"operation":"Rotate", "members":members.iter().copied().map(identity).collect::<Vec<_>>(),"earliest_height":earliest_height})
            }
            Change::Upgrade {
                code_hash,
                spec_version,
                earliest_height,
            } => {
                if code_hash.is_zero()
                    || *spec_version <= intent.spec_version
                    || *earliest_height == 0
                {
                    return Err("upgrade requires a code hash, a higher successor version and a positive activation height".into());
                }
                json!({"operation":"Upgrade","code_hash":code_hash,"successor_version":spec_version,"earliest_height":earliest_height})
            }
            Change::Cancel { proposal_hash } => {
                if proposal_hash.is_zero() {
                    return Err("cancellation requires the queued proposal hash".into());
                }
                json!({"operation":"Cancel","cancelled_proposal_hash":proposal_hash})
            }
        };
        Ok(Self {
            genesis,
            intent,
            description,
        })
    }

    fn details(&self) -> Value {
        json!({"genesis":format!("0x{}",hex::encode(self.genesis)),
            "intent":self.intent, "proposal_hash":stewards::proposal_hash(&self.intent),
            "review":self.description})
    }
}

pub fn inspect(request: Request) -> Result<Value> {
    Ok(Review::from_request(request)?.details())
}

pub fn sign(path: &str, mut request: Request) -> Result<Value> {
    let password = zeroize::Zeroizing::new(core::mem::take(&mut request.wallet_password));
    let reviewed = Review::from_request(request)?;
    let payload = stewards::signing_payload(&reviewed.intent);
    let (account, proof) = keys::sign_ml(path, &password, &reviewed.genesis, &payload)?;
    let mut output = reviewed.details();
    output["account"] = hex::encode(account).into();
    output["proof"] = serde_json::to_value(proof)?;
    Ok(output)
}

pub fn accept(path: &str, mut request: Request) -> Result<Value> {
    let password = zeroize::Zeroizing::new(core::mem::take(&mut request.wallet_password));
    let reviewed = Review::from_request(request)?;
    let Change::Rotate { members, .. } = &reviewed.intent.change else {
        return Err("an incoming steward can accept only a rotation".into());
    };
    let proposal = stewards::proposal_hash(&reviewed.intent);
    let (account, vote) = keys::sign_ml(
        path,
        &password,
        &reviewed.genesis,
        &stewards::accept_payload(proposal),
    )?;
    if !members.contains(&account) {
        return Err("this account is absent from the proposed committee".into());
    }
    let mut output = reviewed.details();
    output["account"] = hex::encode(account).into();
    add_wire(&mut output, stewards::accept_extrinsic(proposal, vote));
    Ok(output)
}

fn add_wire(output: &mut Value, extrinsic: sdk::Extrinsic) {
    let bytes = extrinsic.encode();
    output["extrinsic"] = format!("0x{}", hex::encode(&bytes)).into();
    output["extrinsic_hash"] =
        format!("0x{}", hex::encode(sp_crypto_hashing::blake2_256(&bytes))).into();
}

pub fn assemble(input: Assembly) -> Result<Value> {
    let reviewed = Review::from_request(Request {
        wallet_password: String::new(),
        genesis: input.genesis,
        intent: input.intent,
    })?;
    let votes: [Vote; 2] = canonical(input.proofs)?;
    let payload = stewards::signing_payload(&reviewed.intent);
    let a = verify_action(&reviewed.genesis, &payload, &votes[0])?;
    let b = verify_action(&reviewed.genesis, &payload, &votes[1])?;
    if a == b {
        return Err("approval needs two distinct ML-DSA keys".into());
    }
    let mut output = reviewed.details();
    add_wire(
        &mut output,
        stewards::approval_extrinsic(reviewed.intent, votes),
    );
    output["signers"] = json!([identity(a), identity(b)]);
    Ok(output)
}

pub fn rotation(proposal: &str) -> Result<Value> {
    let id = sp_core::H256(hash(proposal)?);
    if id.is_zero() {
        return Err("expected a nonzero rotation proposal hash".into());
    }
    let mut output = json!({"proposal_hash":id});
    add_wire(&mut output, stewards::rotation_extrinsic(id));
    Ok(output)
}

pub fn storage_keys() -> Value {
    use sp_crypto_hashing::twox_128;
    let key = |name: &[u8]| {
        format!(
            "0x{}",
            hex::encode([twox_128(b"SiltTransactions"), twox_128(name)].concat())
        )
    };
    json!({"state":key(b"ReleaseStewards"),"proposal":key(b"StewardProposal"),"acceptances":key(b"StewardAcceptances")})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredState {
    state: Value,
    proposal: Value,
    acceptances: Value,
}

fn decoded<T: DecodeAll>(value: Value) -> Result<Option<T>> {
    if value.is_null() {
        return Ok(None);
    }
    let raw = super::bytes(
        value
            .as_str()
            .ok_or("expected hex-encoded storage or null")?,
    )?;
    Ok(Some(T::decode_all(&mut &raw[..])?))
}

pub fn decode_state(raw: StoredState) -> Result<Value> {
    let state: Option<stewards::State> = decoded(raw.state)?;
    let queued: Option<(Intent, u32)> = decoded(raw.proposal)?;
    let accepted = decoded::<u8>(raw.acceptances)?.unwrap_or_default();
    if accepted > 7 || (accepted != 0 && queued.is_none()) || (state.is_none() && queued.is_some())
    {
        return Err("inconsistent release steward storage snapshot".into());
    }
    let Some(state) = state else {
        return Ok(json!(null));
    };
    let proposal = queued.map(|(intent, approved_height)| json!({
        "proposal_hash": stewards::proposal_hash(&intent), "intent":intent, "approved_height":approved_height}));
    Ok(
        json!({"members":state.members.iter().copied().map(identity).collect::<Vec<_>>(),
        "notice_blocks":state.notice_blocks,"generation":state.generation,"nonce":state.nonce,
        "proposal":proposal,"accepted_mask":accepted}),
    )
}

pub fn code_hash(path: &Path) -> Result<Value> {
    const MAX: usize = 3 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?
        .take((MAX + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > MAX {
        return Err("runtime file must contain between 1 byte and 3 MiB".into());
    }
    Ok(
        json!({"size_bytes":bytes.len(), "code_hash":format!("0x{}",hex::encode(sp_crypto_hashing::blake2_256(&bytes)))}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Signer;

    fn rotation_request() -> Value {
        json!({"genesis":format!("0x{}",hex::encode([1;32])),
            "intent":{"spec_version":26,"generation":1,"nonce":7,
                      "change":{"Rotate":{"members":vec![[1u8;32],[2u8;32],[3u8;32]], "earliest_height":200}}}})
    }

    #[test]
    fn each_release_approval_binds_the_exact_chain_and_committee_change() {
        let request = rotation_request();
        let checked =
            Review::from_request(serde_json::from_value(request.clone()).unwrap()).unwrap();
        let snapshot = checked.details();
        assert_eq!(snapshot["review"]["members"][0], identity([1; 32]));
        let payload = stewards::signing_payload(&checked.intent);
        let a = Signer::from_seed(&[11; 32]).sign_action(&checked.genesis, &payload);
        let b = Signer::from_seed(&[22; 32]).sign_action(&checked.genesis, &payload);
        let mut approval = request.clone();
        approval["proofs"] = json!([a, b]);
        let combine = |v: Value| assemble(serde_json::from_value(v).unwrap());
        let combined = combine(approval.clone()).unwrap();
        assert_eq!(combined["proposal_hash"], snapshot["proposal_hash"]);
        let xt = super::super::bytes(combined["extrinsic"].as_str().unwrap()).unwrap();
        assert_eq!(
            combined["extrinsic_hash"],
            format!("0x{}", hex::encode(sp_crypto_hashing::blake2_256(&xt)))
        );
        let mut other = approval.clone();
        other["genesis"] = hex::encode([4; 32]).into();
        assert!(combine(other).is_err());
        for (key, value) in [("spec_version", 27), ("generation", 2), ("nonce", 8)] {
            let mut other = approval.clone();
            other["intent"][key] = value.into();
            assert!(combine(other).is_err());
        }
        let mut later = approval.clone();
        later["intent"]["change"]["Rotate"]["earliest_height"] = 201.into();
        assert!(combine(later).is_err());
        let mut duplicate = approval.clone();
        duplicate["proofs"][1] = duplicate["proofs"][0].clone();
        assert!(combine(duplicate).is_err());
    }

    #[test]
    fn inspection_rejects_ambiguous_or_unusable_rotation_requests() {
        let request = rotation_request();
        let mut duplicate = request.clone();
        duplicate["intent"]["change"]["Rotate"]["members"][0] = json!(vec![2u8; 32]);
        assert!(inspect(serde_json::from_value(duplicate).unwrap()).is_err());
        let mut unknown = request.clone();
        unknown["intent"]["change"]["Rotate"]["displayed_but_ignored"] = true.into();
        assert!(serde_json::from_value::<Request>(unknown).is_err());
        let duplicate_height = serde_json::to_string(&request).unwrap().replace(
            "\"earliest_height\":200",
            "\"earliest_height\":100,\"earliest_height\":200",
        );
        assert!(serde_json::from_str::<Request>(&duplicate_height).is_err());
    }

    #[test]
    fn genesis_checks_each_public_receipt_before_sorting_accounts() {
        let public = json!([identity([9; 32]), identity([1; 32]), identity([3; 32])]);
        let config = founding_config(serde_json::from_value(public.clone()).unwrap()).unwrap();
        assert_eq!(
            config["release_stewards"]["members"][0],
            json!(vec![1u8; 32])
        );
        assert_eq!(config["release_stewards"]["notice_blocks"], 57_600);
        let mut wrong = public.clone();
        wrong[0]["address"] = wrong[1]["address"].clone();
        assert!(founding_config(serde_json::from_value(wrong).unwrap()).is_err());
        let mut duplicate = public;
        duplicate[0] = duplicate[1].clone();
        assert!(founding_config(serde_json::from_value(duplicate).unwrap()).is_err());
    }
}
