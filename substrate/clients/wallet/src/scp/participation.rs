//! Verify a native v39 attendance payment from bonded identities, full block body,
//! and balances independently of the observer's runtime API responses.
use super::*;
use silt_runtime::{sdk::transactions, Extrinsic, RuntimeCall};
use sp_runtime::{
    generic::Preamble,
    traits::{BlakeTwo256, Hash},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Witness {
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
    extrinsics: Vec<String>,
    #[serde(default, rename = "attendancePlan")]
    attendance_plan: bool,
}

fn free(account: &Account) -> Vec<u8> {
    silt_runtime::pallet::Free::<silt_runtime::Runtime>::hashed_key_for(account)
}
fn bond(account: &Account) -> Vec<u8> {
    map_key(b"ScpBondedAt", b"ScpBondedAt", &[account])
}
fn escrow() -> Vec<u8> {
    prefix(b"ScpRewardEscrow", b"ScpRewardEscrow")
}
fn plan_key(account: &Account) -> Vec<u8> {
    map_key(b"SiltRewardBuy", b"Plans", &[account])
}
fn source_key(account: &Account) -> Vec<u8> {
    map_key(b"SiltRewardBuy", b"AttendancePlans", &[account])
}
pub(crate) fn keys(account: &str, others: &[&str], plan: bool) -> Result<Value> {
    let target = public_account(account)?;
    let mut keys = vec![free(&target), escrow(), bond(&target)];
    if plan { keys.extend([plan_key(&target), source_key(&target)]); }
    for other in others {
        let key = bond(&public_account(other)?);
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(json!(keys
        .iter()
        .map(|key| format!("0x{}", hex::encode(key)))
        .collect::<Vec<_>>()))
}

pub(crate) fn verify(trust: &str, height: u32, account: Account, proof: Witness) -> Result<Value> {
    let finality = Finality {
        ancestry: proof.ancestry,
        parent: proof.parent,
        header: proof.header,
        certificate: proof.certificate,
        handoff_certificate: proof.handoff_certificate,
            rotation_certificates: proof.rotation_certificates,
    };
    let (block, anchor) = finality.verify(trust, height)?;
    if height <= LAST_MINED + 1 {
        return Err("no earlier SCP block to pay".into());
    }
    let raw = proof
        .extrinsics
        .iter()
        .map(|x| bytes(x))
        .collect::<Result<Vec<_>>>()?;
    if raw.len() > silt_runtime::MAX_BLOCK_TRANSACTIONS as usize + 2
        || BlakeTwo256::ordered_trie_root(
            raw.clone(),
            silt_runtime::sdk::VERSION.extrinsics_root_state_version(),
        ) != finality.header.extrinsics_root
    {
        return Err("extrinsics do not match the certified header".into());
    }
    let first = Extrinsic::decode_all(
        &mut raw
            .first()
            .ok_or("missing SCP attendance inherent")?
            .as_slice(),
    )?;
    let RuntimeCall::SiltTransactions(transactions::Call::begin_scp { attendance }) =
        first.function
    else {
        return Err("missing SCP attendance inherent".into());
    };
    if !matches!(first.preamble, Preamble::Bare(5)) || attendance.is_empty() {
        return Err("invalid SCP attendance inherent".into());
    }
    let mut signers = Vec::new();
    let parent = finality.parent.hash();
    let previous = height - 1;
    for vote in attendance {
        let who = silt_consensus::verify_scp_attendance(
            &anchor.genesis(),
            previous,
            &parent.0,
            &vote.into(),
        )?;
        if signers.last().is_some_and(|last| *last >= who) {
            return Err("duplicate or out-of-order participation".into());
        }
        signers.push(who);
    }
    let index = signers
        .binary_search(&account)
        .map_err(|_| "wallet did not attend this block")? as u64;
    let mut keys = vec![free(&account), escrow()];
    keys.extend(signers.iter().map(bond));
    let mut after_keys = vec![free(&account), escrow()];
    if proof.attendance_plan {
        keys.extend([plan_key(&account), source_key(&account)]);
        after_keys.extend([plan_key(&account), source_key(&account)]);
    }
    let before = proof.before.read(&finality.parent, &keys)?;
    let after = proof
        .after
        .read(&finality.header, after_keys)?;
    for signer in &signers {
        if !row::<u32>(&before, &bond(signer))?.is_some_and(|at| at <= previous) {
            return Err("unbonded participant".into());
        }
    }
    let (paid_height, available) =
        row::<(u32, u64)>(&before, &escrow())?.ok_or("missing parent escrow")?;
    let (next_height, next_escrow) =
        row::<(u32, u64)>(&after, &escrow())?.ok_or("missing current escrow")?;
    if paid_height != previous || next_height != height {
        return Err("escrow heights differ from authenticated headers".into());
    }
    let len = signers.len() as u64;
    let offset = u64::from(previous - 1) % len;
    let entitlement = available / len + u64::from((index + len - offset) % len < available % len);
    let prior = row::<u64>(&before, &free(&account))?.unwrap_or_default();
    let current = row::<u64>(&after, &free(&account))?.unwrap_or_default();
    let mut reserved = 0;
    if proof.attendance_plan {
        use silt_runtime::reward_buy::Plan;
        if raw.len() != 1 || row::<()>(&before, &source_key(&account))?.is_none()
            || row::<()>(&after, &source_key(&account))?.is_none() {
            return Err("expected an isolated attendance credit to an opted-in plan".into());
        }
        let prior_plan = row::<Plan>(&before, &plan_key(&account))?.ok_or("missing original plan")?;
        let next_plan = row::<Plan>(&after, &plan_key(&account))?.ok_or("missing funded plan")?;
        let fraction = u128::from(entitlement) * u128::from(prior_plan.bps) + u128::from(prior_plan.carry);
        reserved = (fraction / 10_000) as u64;
        reserved = reserved.min(prior_plan.max_spend.checked_sub(prior_plan.pending).ok_or("invalid plan escrow")?);
        if prior_plan.asset != next_plan.asset || prior_plan.bps != next_plan.bps ||
           prior_plan.max_price != next_plan.max_price || prior_plan.max_spend != next_plan.max_spend ||
           prior_plan.last != next_plan.last || prior_plan.pending.checked_add(reserved) != Some(next_plan.pending) ||
           next_plan.carry != (fraction % 10_000) as u16 {
            return Err("attendance purchase escrow or terms differ from the certified credit".into());
        }
    }
    let liquid = entitlement.checked_sub(reserved).ok_or("reservation exceeds attendance")?;
    if prior.checked_add(liquid) != Some(current) {
        return Err("attendance payment differs from wallet balance increase".into());
    }
    Ok(
        json!({"height":height,"block":block,"parent":parent,"paidHeight":paid_height,"account":hex::encode(account),
              "bondedAt":row::<u32>(&before,&bond(&account))?, "signers":len,"parentEscrow":available,"credited":entitlement,
              "liquid":liquid,"reserved":reserved,"before":prior,"after":current,"nextEscrow":next_escrow}),
    )
}
