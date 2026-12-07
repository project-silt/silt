//! Offline verification for a fixed private SCP roster. Keys, target height and
//! wallet identity come from the caller. Peers supply only headers and proofs.
use super::{bytes, json, public_account, Account, DecodeAll, Encode, Result, Value};
use codec::{Compact, Decode};
use serde::Deserialize;
use silt_consensus::scp::Anchor;
use silt_runtime::{delegation, epochs, subnets, Header};
use sp_core::{Blake2Hasher, H256, U256};
use sp_crypto_hashing::{blake2_128, twox_128};
use sp_state_machine::read_proof_check;
use sp_trie::StorageProof;
use std::{collections::HashMap, fs::File, io::Read};
#[cfg(feature = "private-scp-bonded")]
pub(crate) mod bonded_history;
mod history;
#[cfg(feature = "private-scp-native")]
pub(crate) mod participation;
pub(crate) use history::verify_history;

const LAST_MINED: u32 = 400_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Finality {
    #[serde(default)]
    ancestry: Vec<Header>,
    parent: Header,
    header: Header,
    certificate: Value,
    #[serde(default, rename = "handoffCertificate")]
    handoff_certificate: Option<Value>,
    #[serde(default, rename = "rotationCertificates")]
    rotation_certificates: Vec<Value>,
}
fn load_anchor(path: &str) -> Result<Anchor> {
    let mut raw = Vec::new();
    File::open(path)?.take(1_048_577).read_to_end(&mut raw)?;
    if raw.len() > 1_048_576 {
        return Err("SCP trust file exceeds size limit".into());
    }
    Ok(Anchor::from_json(&raw)?)
}
#[cfg(feature = "private-scp-native")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GenesisWitness {
    header: Header,
    state: ReadProof,
}
#[cfg(feature = "private-scp-native")]
pub(crate) fn anchor_key() -> Value {
    json!(format!(
        "0x{}",
        hex::encode(silt_runtime::sdk::scp::roster_storage_key())
    ))
}
#[cfg(feature = "private-scp-native")]
pub(crate) fn verify_anchor(path: &str, proof: GenesisWitness) -> Result<Value> {
    let anchor = load_anchor(path)?;
    let genesis = proof.header.hash();
    if proof.header.number != 0
        || !proof.header.parent_hash.is_zero()
        || genesis.0 != anchor.genesis()
    {
        return Err("genesis header differs from trusted network".into());
    }
    let key = silt_runtime::sdk::scp::roster_storage_key();
    let rows = proof.state.read(&proof.header, [key])?;
    if row::<[u8; 32]>(&rows, &key)? != Some(anchor.roster_commitment()) {
        return Err("genesis state does not authorize this SCP roster configuration".into());
    }
    Ok(
        json!({"genesis":genesis,"stateRoot":proof.header.state_root,"rosterCommitment":hex::encode(anchor.roster_commitment()),"successorHeight":anchor.successor_height()}),
    )
}
#[cfg(feature = "private-scp-native")]
pub(crate) fn verify_transition(path: &str, proof: GenesisWitness) -> Result<Value> {
    verify_transition_for(&load_anchor(path)?, proof)
}
#[cfg(feature = "private-scp-native")]
fn verify_transition_for(anchor: &Anchor, proof: GenesisWitness) -> Result<Value> {
    use silt_runtime::sdk::pow_bridge::{Transition, MIGRATION};
    if proof.header.number != LAST_MINED || proof.header.hash().0 != anchor.terminal() {
        return Err("expected the independently pinned terminal PoW header".into());
    }
    let rows = proof.state.read(&proof.header, [MIGRATION])?;
    let plan =
        row::<Transition>(&rows, MIGRATION)?.ok_or("missing authenticated PoW transition")?;
    if plan.genesis != anchor.genesis()
        || plan.roster != anchor.roster_commitment()
        || plan.parent_height >= LAST_MINED
        || plan.parent_hash == [0; 32]
    {
        return Err("mined transition disagrees with wallet trust".into());
    }
    Ok(
        json!({"genesis":hex::encode(plan.genesis),"terminal":proof.header.hash(),
        "parentHeight":plan.parent_height,"migrationParent":hex::encode(plan.parent_hash),
        "rosterCommitment":hex::encode(plan.roster)}),
    )
}

impl Finality {
    fn verify(&self, path: &str, height: u32) -> Result<(H256, Anchor)> {
        let anchor = load_anchor(path)?;
        if height <= LAST_MINED || self.header.number != height || self.ancestry.len() > 2048 {
            return Err("unexpected SCP target height or ancestry length".into());
        }
        let mut expected = H256::from(anchor.terminal());
        let mut current = LAST_MINED;
        // The certified child hash commits to every header on this ancestry.
        // At the first SCP block, the supplied parent is the terminal PoW header.
        if height == LAST_MINED + 1 {
            if !self.ancestry.is_empty()
                || self.parent.number != current
                || self.parent.hash() != expected
            {
                return Err("parent differs from trusted terminal PoW header".into());
            }
        } else {
            for header in self.ancestry.iter().chain([&self.parent]) {
                current = current.checked_add(1).ok_or("SCP height overflow")?;
                if header.number != current || header.parent_hash != expected {
                    return Err("SCP ancestry does not extend the pinned terminal block".into());
                }
                expected = header.hash();
            }
        }
        if current.checked_add(1) != Some(height) || self.header.parent_hash != expected {
            return Err("SCP candidate does not extend its authenticated parent".into());
        }
        let transitions: Vec<_> = anchor.rotations().take_while(|start| *start <= height).collect();
        let mut proofs = self.handoff_certificate.iter().chain(self.rotation_certificates.iter());
        for start in transitions {
            let certificate = proofs.next().ok_or("missing previous quorum certificate at transition")?;
            let boundary = self.ancestry.iter().chain([&self.parent])
                .find(|header| header.number.checked_add(1) == Some(start))
                .ok_or("missing ancestor at quorum transition")?;
            anchor.verify(boundary.number, &boundary.hash().0, &serde_json::to_vec(certificate)?)?;
        }
        if proofs.next().is_some() { return Err("unexpected quorum transition certificate".into()); }
        let hash = self.header.hash();
        anchor.verify(height, &hash.0, &serde_json::to_vec(&self.certificate)?)?;
        Ok((hash, anchor))
    }
}

pub(crate) fn verify_header(path: &str, height: u32, proof: Finality) -> Result<Value> {
    let (hash, _) = proof.verify(path, height)?;
    Ok(json!({"height": height, "block": hash, "stateRoot": proof.header.state_root}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadProof {
    at: H256,
    proof: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PayoutProof {
    #[serde(default)]
    ancestry: Vec<Header>,
    parent: Header,
    header: Header,
    certificate: Value,
    #[serde(default, rename = "handoffCertificate")]
    handoff_certificate: Option<Value>,
    #[serde(default, rename = "rotationCertificates")]
    rotation_certificates: Vec<Value>,
    before: ReadProof,
    after: ReadProof,
}

fn prefix(pallet: &[u8], item: &[u8]) -> Vec<u8> {
    [twox_128(pallet), twox_128(item)].concat()
}
fn map_key(pallet: &[u8], item: &[u8], parts: &[&[u8]]) -> Vec<u8> {
    let mut key = prefix(pallet, item);
    for part in parts {
        key.extend_from_slice(&blake2_128(part));
        key.extend_from_slice(part);
    }
    key
}
type ProvedRows = HashMap<Vec<u8>, Option<Vec<u8>>>;
fn row<T: Decode>(rows: &ProvedRows, key: &[u8]) -> Result<Option<T>> {
    let raw = rows.get(key).ok_or("missing authenticated storage key")?;
    Ok(raw
        .as_ref()
        .map(|s| T::decode_all(&mut &s[..]))
        .transpose()?)
}

pub(crate) struct Payout {
    asset: subnets::AssetId,
    cold: Account,
    operator: Account,
}
// Each name describes one runtime row used to reconstruct one wallet position.
struct Keys {
    network: Vec<u8>,
    epoch: Vec<u8>,
    owner: Vec<u8>,
    holding: Vec<u8>,
    pool: Vec<u8>,
    member: Vec<u8>,
    compact_member: Vec<u8>,
    migrated: Vec<u8>,
    reserved: Vec<u8>,
}
impl Keys {
    fn all(&self) -> [&[u8]; 9] {
        [
            &self.network,
            &self.epoch,
            &self.owner,
            &self.holding,
            &self.pool,
            &self.member,
            &self.compact_member,
            &self.migrated,
            &self.reserved,
        ]
    }
    fn read(&self, header: &Header, witness: ReadProof) -> Result<ProvedRows> {
        witness.read(header, self.all())
    }
}
impl ReadProof {
    fn read<I, K>(self, header: &Header, keys: I) -> Result<ProvedRows>
    where
        I: IntoIterator<Item = K>,
        K: AsRef<[u8]>,
    {
        if self.at != header.hash() || self.proof.len() > 8192 {
            return Err("read proof block or size is invalid".into());
        }
        let nodes = self
            .proof
            .iter()
            .map(|raw| bytes(raw))
            .collect::<Result<Vec<_>>>()?;
        let proof = StorageProof::new_with_duplicate_nodes_check(nodes)
            .map_err(|_| "duplicate trie proof node")?;
        read_proof_check::<Blake2Hasher, _>(header.state_root, proof, keys)
            .map_err(|e| format!("invalid state trie proof: {e}").into())
    }
}
impl Payout {
    pub(crate) fn new(asset: &str, cold: &str, operator: &str) -> Result<Self> {
        let asset = asset
            .as_bytes()
            .to_vec()
            .try_into()
            .map_err(|_| "invalid subnet symbol")?;
        Ok(Self {
            asset,
            cold: public_account(cold)?,
            operator: public_account(operator)?,
        })
    }
    fn keys(&self) -> Keys {
        let a = self.asset.encode();
        let pair = (self.operator, self.cold).encode();
        Keys {
            network: map_key(b"SiltSubnets", b"Networks", &[&a]),
            epoch: map_key(b"SiltEpochs", b"Epochs", &[&a]),
            owner: map_key(b"SiltKeys", b"Operators", &[&a, &self.operator]),
            holding: map_key(b"SiltSubnets", b"Holdings", &[&a, &self.cold]),
            pool: map_key(b"SiltDelegation", b"Pools", &[&a, &self.operator]),
            member: map_key(b"SiltDelegation", b"Members", &[&a, &pair]),
            compact_member: map_key(b"SiltDelegation", b"MemberSharesV2", &[&a, &pair]),
            migrated: prefix(b"SiltDelegation", b"MemberLayoutComplete"),
            reserved: map_key(b"SiltDelegation", b"ExitShares", &[&a, &pair]),
        }
    }
    pub(crate) fn keys_json(&self) -> Value {
        json!(self
            .keys()
            .all()
            .iter()
            .map(|k| format!("0x{}", hex::encode(k)))
            .collect::<Vec<_>>())
    }
    fn account_balance(&self, keys: &Keys, rows: &ProvedRows) -> Result<u128> {
        let compact: Option<(Compact<u128>, Compact<u128>, Compact<u128>)> =
            row(rows, &keys.compact_member)?;
        let shares = match compact {
            Some((shares, _, _)) => shares.0,
            None if row::<()>(rows, &keys.migrated)?.is_none() => {
                row::<delegation::Member>(rows, &keys.member)?
                    .unwrap_or_default()
                    .shares
            }
            None => 0,
        };
        let available = shares
            .checked_sub(row::<u128>(rows, &keys.reserved)?.unwrap_or_default())
            .ok_or("invalid reserved shares")?;
        let stake = match row::<delegation::Validator>(rows, &keys.pool)? {
            Some(pool) if pool.shares >= available && pool.shares > 0 => {
                (U256::from(pool.stake) * U256::from(available) / U256::from(pool.shares)).low_u64()
            }
            _ if available == 0 => 0,
            _ => return Err("inconsistent wallet and pool shares".into()),
        };
        Ok(u128::from(stake) + u128::from(row::<u64>(rows, &keys.holding)?.unwrap_or_default()))
    }
    pub(crate) fn verify(&self, trust: &str, height: u32, proof: PayoutProof) -> Result<Value> {
        let finality = Finality {
            ancestry: proof.ancestry,
            parent: proof.parent,
            header: proof.header,
            certificate: proof.certificate,
            handoff_certificate: proof.handoff_certificate,
            rotation_certificates: proof.rotation_certificates,
        };
        let (block, _) = finality.verify(trust, height)?;
        let keys = self.keys();
        let parent = keys.read(&finality.parent, proof.before)?;
        let child = keys.read(&finality.header, proof.after)?;
        let before = self.account_balance(&keys, &parent)?;
        let after = self.account_balance(&keys, &child)?;
        let payout = row::<epochs::State>(&child, &keys.epoch)?
            .and_then(|e| e.last)
            .ok_or("missing paid subnet epoch")?;
        let previous = row::<epochs::State>(&parent, &keys.epoch)?.and_then(|e| e.last);
        if previous.is_some_and(|p| p.through >= payout.through) || payout.through > height {
            return Err("no new epoch payout at the requested height".into());
        }
        let subnet =
            row::<subnets::Subnet>(&parent, &keys.network)?.ok_or("unknown subnet at parent")?;
        // The settlement refers to a stable operator ID. Bind it to its coldkey.
        let owner = row::<(Account, Option<Account>)>(&parent, &keys.owner)?
            .map_or(self.operator, |(cold, _)| cold);
        if owner != self.cold {
            return Err("wrong wallet for this operator".into());
        }
        let (_, mining, dividend) = payout
            .payouts
            .iter()
            .find(|(who, _, _)| who == &self.operator)
            .copied()
            .unwrap_or((self.operator, 0, 0));
        let owner_reward = if subnet.owner == self.cold {
            payout.owner_reward
        } else {
            0
        };
        let recorded = u128::from(mining) + u128::from(dividend) + u128::from(owner_reward);
        if recorded == 0 || before.checked_add(recorded) != Some(after) {
            return Err("paid amount does not match this wallet position increase".into());
        }
        Ok(
            json!({"height":height,"block":block,"parent":finality.parent.hash(),"asset":String::from_utf8(self.asset.to_vec())?,
            "cold":hex::encode(self.cold),"operator":hex::encode(self.operator),"before":before,"after":after,
            "mining":mining,"grossDividend":dividend,"epochThrough":payout.through,"ownerReward":owner_reward,"credited":recorded}),
        )
    }
}

#[cfg(test)]
mod tests;
