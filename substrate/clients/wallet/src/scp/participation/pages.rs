//! Select the original pot and receipt commitment from the certified block or its parent trie.
use super::*;
use silt_runtime::sdk::scp::pages::Seal;
use sp_crypto_hashing::{sha2_256, twox_64};

pub(super) fn queue_key() -> Vec<u8> {
    prefix(b"ScpQueue", b"ScpQueue")
}

pub(super) fn round_key(height: u32) -> Vec<u8> {
    let encoded = height.to_le_bytes();
    [
        prefix(b"ScpRound", b"ScpRound").as_slice(),
        &twox_64(&encoded),
        &encoded,
    ]
    .concat()
}

// SCALE layout of the runtime's ScpRound storage value.
#[derive(Decode)]
pub(super) struct Round {
    pub(super) parent: [u8; 32],
    pub(super) total: u64,
    pub(super) count: u32,
    pub(super) offset: u32,
    root: [u8; 32],
    last: Option<Account>,
}

pub(super) fn verify(
    before: &ProvedRows,
    previous: u32,
    parent: [u8; 32],
    escrow: u64,
    paid: u32,
    signers: &[Account],
    tail: [u8; 32],
    seal: Option<Seal>,
) -> Result<Round> {
    let queue = row::<(u32, u32)>(before, &queue_key())?;
    let round = if paid == previous && queue.is_none() {
        // The finality certificate covers the complete block, including this seal.
        let seal = seal.ok_or("missing certified attendance seal")?;
        Round {
            parent,
            total: escrow,
            count: seal.count,
            offset: 0,
            root: seal.root,
            last: None,
        }
    } else {
        if paid <= LAST_MINED
            || paid >= previous
            || !queue.is_some_and(|(first, last)| first == paid && paid <= last)
        {
            return Err("wrong outstanding attendance round".into());
        }
        row::<Round>(before, &round_key(paid))?.ok_or("missing authenticated attendance round")?
    };
    let remaining = round
        .count
        .checked_sub(round.offset)
        .ok_or("invalid attendance offset")?;
    let size = u32::try_from(signers.len())?;
    if size == 0 || size != remaining.min(64) || round.last.is_some_and(|last| last >= signers[0]) {
        return Err("invalid attendance page size or ordering".into());
    }
    let end = sha2_256(b"silt-scp/attendance-end/v1");
    let root = signers.iter().rev().fold(tail, |next, owner| {
        sha2_256(&[b"silt-scp/attendance-entry/v1\0".as_slice(), owner, &next].concat())
    });
    if root != round.root || (size == remaining) != (tail == end) {
        return Err("attendance page differs from the certified receipt commitment".into());
    }
    Ok(round)
}
