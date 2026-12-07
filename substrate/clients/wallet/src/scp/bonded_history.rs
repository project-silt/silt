//! Authenticate each private v43 child with the roster committed by its finalized parent.
use super::*;
use silt_runtime::sdk::scp::bonded::{roster_storage_key, Certificate, Roster};
use std::io::BufRead;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    header: Header,
    certificate: Value,
    parent_roster: Option<ReadProof>,
}

pub(crate) fn verify(path: &str, target: u32, mut reader: impl BufRead) -> Result<Value> {
    let anchor = load_anchor(path)?;
    if target <= LAST_MINED {
        return Err("expected a post-handoff height".into());
    }
    let mut parent: Option<Header> = None;
    let mut hash = H256::from(anchor.terminal());
    let mut line = Vec::new();
    for height in LAST_MINED + 1..=target {
        line.clear();
        const LIMIT: u64 = 4 * 1024 * 1024;
        let size = (&mut reader).take(LIMIT + 1).read_until(b'\n', &mut line)?;
        if size == 0 || size as u64 > LIMIT {
            return Err("missing or oversized bonded history record".into());
        }
        let entry: Entry = serde_json::from_slice(&line)?;
        if entry.header.number != height || entry.header.parent_hash != hash {
            return Err("broken bonded SCP ancestry".into());
        }
        let child = entry.header.hash();
        if let Some(previous) = &parent {
            let key = roster_storage_key();
            let rows = entry
                .parent_roster
                .ok_or("missing parent roster proof")?
                .read(previous, [key])?;
            let roster = row::<Roster>(&rows, &key)?.ok_or("no voting roster in parent state")?;
            let raw = bytes(
                entry
                    .certificate
                    .as_str()
                    .ok_or("expected compact certificate hex")?,
            )?;
            let votes = Certificate::decode_all(&mut &raw[..])?;
            roster.verify(&anchor.genesis(), &hash.0, height, &child.0, &votes)?;
        } else {
            if entry.parent_roster.is_some() {
                return Err("unexpected roster proof at handoff".into());
            }
            anchor.verify(height, &child.0, &serde_json::to_vec(&entry.certificate)?)?;
        }
        hash = child;
        parent = Some(entry.header);
    }
    if !reader.fill_buf()?.is_empty() {
        return Err("unexpected records after target".into());
    }
    Ok(
        json!({"height": target, "block": hash, "stateRoot": parent.unwrap().state_root,
        "certificatesChecked": target - LAST_MINED, "genesis": hex::encode(anchor.genesis())}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccountWitness {
    header: Header,
    state: ReadProof,
}

fn account_keys(account: &Account, rotation: bool) -> Vec<Vec<u8>> {
    let mut keys = vec![
        roster_storage_key().to_vec(),
        prefix(b"ScpVoteCredits", b"ScpVoteCredits"),
        map_key(b"ScpBondedAt", b"ScpBondedAt", &[account]),
        silt_runtime::pallet::Free::<silt_runtime::Runtime>::hashed_key_for(account),
    ];
    if rotation {
        for name in [b"ScpVotingChange".as_slice(), b"ScpCurrentVotingKey", b"ScpVotingOwner"] {
            keys.push(map_key(name, name, &[account]));
        }
    }
    keys
}

pub(crate) fn keys(account: Account, rotation: bool) -> Value {
    json!(account_keys(&account, rotation).into_iter().map(|k| format!("0x{}", hex::encode(k))).collect::<Vec<_>>())
}

// The caller supplies the hash returned by the bonded-history verifier.
pub(crate) fn account_rows(
    block: &str,
    account: Account,
    witness: AccountWitness,
    rotation: bool,
) -> Result<Value> {
    if bytes(block)? != witness.header.hash().as_bytes() {
        return Err("account header differs from the verified block".into());
    }
    let keys = account_keys(&account, rotation);
    let rows = witness.state.read(&witness.header, &keys)?;
    let raw = |key: &[u8]| -> Result<Option<String>> {
        Ok(rows
            .get(key)
            .ok_or("missing authenticated account row")?
            .as_ref()
            .map(|v| format!("0x{}", hex::encode(v))))
    };
    let mut result = json!({"roster":raw(&keys[0])?, "credits":raw(&keys[1])?,
        "bondedAt":row::<u32>(&rows,&keys[2])?, "freeGrains":row::<u64>(&rows,&keys[3])?.unwrap_or(0)});
    if rotation {
        result["votingChange"] = json!(raw(&keys[4])?);
        result["currentVotingKey"] = json!(raw(&keys[5])?);
        result["votingOwner"] = json!(raw(&keys[6])?);
    }
    Ok(result)
}
