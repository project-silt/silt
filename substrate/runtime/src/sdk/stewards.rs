//! Two current release keys approve one exact, delayed action. Each newly
//! appointed steward also confirms control of its key before the roster changes.
use super::*;
use frame_support::weights::Weight;
use sp_core::H256;
use sp_runtime::transaction_validity::UnknownTransaction;

const NOTICE_BLOCKS: u32 = 57_600;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub members: [Account; 3],
    pub notice_blocks: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, MaxEncodedLen, TypeInfo)]
pub struct State {
    pub members: [Account; 3],
    pub notice_blocks: u32,
    pub generation: u64,
    pub nonce: u64,
}

fn valid_members(members: &[Account; 3]) -> bool {
    members[0] != [0; 32] && members[0] < members[1] && members[1] < members[2]
}

impl State {
    fn validate_config(members: &[Account; 3], notice: u32) -> Result<(), &'static str> {
        let minimum = if cfg!(feature = "localnet-steward-notice") {
            3
        } else {
            NOTICE_BLOCKS
        };
        if !cfg!(feature = "release-stewards-v26") || !valid_members(members) || notice < minimum {
            return Err("invalid release steward configuration");
        }
        Ok(())
    }

    pub(super) fn found(config: Config) -> Result<Self, &'static str> {
        Self::validate_config(&config.members, config.notice_blocks)?;
        Ok(Self {
            members: config.members,
            notice_blocks: config.notice_blocks,
            generation: 0,
            nonce: 0,
        })
    }
}

pub(super) fn launch_parameters(
    mut parameters: serde_json::Value,
) -> Result<(serde_json::Value, Option<State>), String> {
    let fields = parameters
        .as_object_mut()
        .ok_or("expected genesis parameters")?;
    let authority = fields
        .remove("release_stewards")
        .map(|raw| {
            let config = serde_json::from_value(raw).map_err(|e| e.to_string())?;
            State::found(config).map_err(String::from)
        })
        .transpose()?;
    if authority.is_some() && fields.contains_key("scheduled_upgrade") {
        return Err("use one release authority at genesis".into());
    }
    Ok((parameters, authority))
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
    Serialize,
    Deserialize,
)]
#[serde(deny_unknown_fields)]
pub enum Change {
    Rotate {
        members: [Account; 3],
        earliest_height: u32,
    },
    Upgrade {
        code_hash: H256,
        spec_version: u32,
        earliest_height: u32,
    },
    Cancel {
        proposal_hash: H256,
    },
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    MaxEncodedLen,
    TypeInfo,
    Serialize,
    Deserialize,
)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub spec_version: u32,
    pub generation: u64,
    pub nonce: u64,
    pub change: Change,
}

pub fn signing_payload(intent: &Intent) -> Vec<u8> {
    (b"silt/sdk/release-stewards/v1".as_slice(), intent).encode()
}

pub fn proposal_hash(intent: &Intent) -> H256 {
    sp_io::hashing::blake2_256(&intent.encode()).into()
}

pub fn accept_payload(proposal: H256) -> Vec<u8> {
    (b"silt/sdk/release-stewards/accept/v1".as_slice(), proposal).encode()
}

pub fn approval_extrinsic(intent: Intent, votes: [Vote; 2]) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::approve_release { intent, votes },
    ))
}

pub fn accept_extrinsic(proposal: H256, vote: Vote) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::accept_steward { proposal, vote },
    ))
}

pub fn rotation_extrinsic(proposal: H256) -> Extrinsic {
    Extrinsic::new_bare(RuntimeCall::SiltTransactions(
        transactions::Call::activate_rotation { proposal },
    ))
}

pub(super) fn approval_weight() -> Weight {
    // Two ML-DSA-65 checks. The consensus stage charges 10 ms per proof.
    Weight::from_parts(40_000_000_000, 48 * 1024)
}
pub(super) fn rotation_weight() -> Weight {
    Weight::from_parts(6_000_000_000, 24 * 1024)
}

fn state() -> Result<State, &'static str> {
    if !cfg!(feature = "release-stewards-v26") || !TerminalPow::<Runtime>::exists() {
        return Err("release governance requires a configured NPoS chain");
    }
    let st =
        transactions::ReleaseStewards::<Runtime>::get().ok_or("release governance disabled")?;
    // Raw chain specs and migrated snapshots bypass the JSON genesis builder.
    State::validate_config(&st.members, st.notice_blocks)?;
    Ok(st)
}

fn voter(vote: &Vote) -> Result<Account, &'static str> {
    if vote.public_key.len() != 1952 || vote.signature.len() != 3309 {
        return Err("expected an ML-DSA-65 release proof");
    }
    Ok(silt_consensus::account_id(&vote.public_key))
}

fn check_approval(intent: &Intent, votes: &[Vote; 2], height: u32) -> Result<State, &'static str> {
    let mut st = state()?;
    if (intent.spec_version, intent.generation, intent.nonce)
        != (VERSION.spec_version, st.generation, st.nonce)
    {
        return Err("stale release authority, runtime or nonce");
    }
    let pending = transactions::StewardProposal::<Runtime>::get();
    let earliest = match &intent.change {
        Change::Cancel { proposal_hash: id } => {
            if !pending
                .as_ref()
                .is_some_and(|(intent, _)| proposal_hash(intent) == *id)
            {
                return Err("cancel requires the named pending proposal");
            }
            None
        }
        Change::Rotate {
            members,
            earliest_height,
        } => {
            if !valid_members(members) || *members == st.members || st.generation == u64::MAX {
                return Err("invalid replacement roster");
            }
            Some(*earliest_height)
        }
        Change::Upgrade {
            code_hash,
            spec_version,
            earliest_height,
        } => {
            if *code_hash == H256::zero() || *spec_version <= VERSION.spec_version {
                return Err("invalid runtime upgrade target");
            }
            Some(*earliest_height)
        }
    };
    if let Some(earliest) = earliest {
        if pending.is_some() || transactions::ScheduledUpgrade::<Runtime>::exists() {
            return Err("release proposal already pending");
        }
        if earliest
            < height
                .checked_add(st.notice_blocks)
                .ok_or("notice height overflow")?
        {
            return Err("release notice too short");
        }
    }
    let left = voter(&votes[0])?;
    let right = voter(&votes[1])?;
    if left == right || !st.members.contains(&left) || !st.members.contains(&right) {
        return Err("two distinct current release stewards required");
    }
    let genesis = System::block_hash(0).0;
    let message = signing_payload(intent);
    for vote in votes {
        silt_consensus::verify_action(&genesis, &message, vote)?;
    }
    st.nonce = st.nonce.checked_add(1).ok_or("release nonce exhausted")?;
    Ok(st)
}

// These fee-free, permissioned calls still count against normal body limits.
// FRAME validates and charges their declared execution and proof weight.
fn include(bytes: usize) -> Result<(), &'static str> {
    let mut block = transactions::Current::<Runtime>::get().ok_or("missing block stage")?;
    if block.stage != Stage::Pos || block.upgraded {
        return Err("release operation requires an ordinary NPoS block");
    }
    let count = block
        .transactions
        .checked_add(1)
        .ok_or("governance body limit")?;
    let size = block.bytes as usize + bytes;
    if count as usize > MAX_BLOCK_TRANSACTIONS
        || size + codec::Compact(count).encoded_size() > MAX_BLOCK_TX_BYTES
    {
        return Err("governance body limit");
    }
    block.transactions = count;
    block.bytes = size as u32;
    transactions::Current::<Runtime>::put(block);
    Ok(())
}

pub(super) fn approve(intent: &Intent, votes: &[Vote; 2]) -> Result<(), &'static str> {
    let height = System::block_number();
    let st = check_approval(intent, votes, height)?;
    include(intent.encoded_size() + votes.encoded_size() + 8)?;
    match intent.change {
        Change::Cancel { proposal_hash } => {
            transactions::StewardProposal::<Runtime>::kill();
            transactions::StewardAcceptances::<Runtime>::kill();
            transactions::ScheduledUpgrade::<Runtime>::kill();
            transactions::Pallet::<Runtime>::deposit_event(transactions::Event::ReleaseCancelled {
                proposal: proposal_hash,
            });
        }
        _ => {
            if let Change::Upgrade {
                code_hash,
                spec_version,
                earliest_height,
            } = intent.change
            {
                transactions::ScheduledUpgrade::<Runtime>::put(upgrade::Plan {
                    code_hash,
                    spec_version,
                    earliest_height,
                });
            }
            transactions::StewardProposal::<Runtime>::put((intent, height));
            transactions::Pallet::<Runtime>::deposit_event(transactions::Event::ReleaseApproved {
                proposal: proposal_hash(intent),
                height,
            });
        }
    }
    transactions::ReleaseStewards::<Runtime>::put(st);
    Ok(())
}

fn pending_intent(st: &State) -> Result<Intent, &'static str> {
    let (intent, approved) =
        transactions::StewardProposal::<Runtime>::get().ok_or("no release proposal")?;
    let earliest = match &intent.change {
        Change::Rotate {
            members,
            earliest_height,
        } if valid_members(members) && members != &st.members => *earliest_height,
        Change::Upgrade {
            spec_version,
            code_hash,
            earliest_height,
        } if *spec_version > VERSION.spec_version && *code_hash != H256::zero() => *earliest_height,
        _ => return Err("invalid pending release"),
    };
    if intent.spec_version != VERSION.spec_version
        || intent.generation != st.generation
        || intent.nonce.checked_add(1) != Some(st.nonce)
        || approved == 0
        || earliest
            < approved
                .checked_add(st.notice_blocks)
                .ok_or("notice height overflow")?
    {
        return Err("pending release does not match authority or notice");
    }
    Ok(intent)
}

#[cfg(feature = "release-stewards-v26")]
pub(super) fn check_scheduled_plan(plan: &upgrade::Plan) -> Result<(), &'static str> {
    if !transactions::ReleaseStewards::<Runtime>::exists() {
        return Ok(()); // an explicitly one-use chain
    }
    let intent = pending_intent(&state()?)?;
    match intent.change {
        Change::Upgrade {
            code_hash,
            spec_version,
            earliest_height,
        } if (code_hash, spec_version, earliest_height)
            == (plan.code_hash, plan.spec_version, plan.earliest_height) =>
        {
            Ok(())
        }
        _ => Err("scheduled code does not match approved steward release"),
    }
}

fn pending_rotation(st: &State) -> Result<(Intent, [Account; 3], u32), &'static str> {
    let intent = pending_intent(st)?;
    if let Change::Rotate {
        members,
        earliest_height,
    } = intent.change
    {
        Ok((intent, members, earliest_height))
    } else {
        Err("expected a pending rotation")
    }
}

fn check_accept(id: H256, vote: &Vote) -> Result<(u8, Account), &'static str> {
    let st = state()?;
    let (intent, members, _) = pending_rotation(&st)?;
    let member = voter(vote)?;
    if proposal_hash(&intent) != id || st.members.contains(&member) {
        return Err("expected consent from an incoming steward for this rotation");
    }
    let index = members
        .iter()
        .position(|m| *m == member)
        .ok_or("not an incoming steward")?;
    let accepted = transactions::StewardAcceptances::<Runtime>::get();
    let bit = 1 << index;
    if accepted & bit != 0 {
        return Err("steward already accepted");
    }
    silt_consensus::verify_action(&System::block_hash(0).0, &accept_payload(id), vote)?;
    Ok((accepted | bit, member))
}

pub(super) fn accept(id: H256, vote: &Vote) -> Result<(), &'static str> {
    let (accepted, member) = check_accept(id, vote)?;
    include(32 + vote.encoded_size() + 8)?;
    transactions::StewardAcceptances::<Runtime>::put(accepted);
    transactions::Pallet::<Runtime>::deposit_event(transactions::Event::StewardAccepted {
        proposal: id,
        member,
    });
    Ok(())
}

fn check_rotation(id: H256, height: u32) -> Result<State, &'static str> {
    let mut st = state()?;
    let (intent, members, earliest) = pending_rotation(&st)?;
    let accepted = transactions::StewardAcceptances::<Runtime>::get();
    if proposal_hash(&intent) != id {
        return Err("incorrect rotation identifier");
    }
    if height < earliest
        || members
            .iter()
            .enumerate()
            .any(|(i, m)| !st.members.contains(m) && accepted & (1 << i) == 0)
    {
        return Err("rotation needs full notice and all incoming stewards' consent");
    }
    st.generation = st
        .generation
        .checked_add(1)
        .ok_or("release generation exhausted")?;
    st.members = members;
    Ok(st)
}

pub(super) fn activate(proposal: H256) -> Result<(), &'static str> {
    let st = check_rotation(proposal, System::block_number())?;
    include(40)?;
    let generation = st.generation;
    transactions::ReleaseStewards::<Runtime>::put(st);
    transactions::StewardProposal::<Runtime>::kill();
    transactions::StewardAcceptances::<Runtime>::kill();
    transactions::Pallet::<Runtime>::deposit_event(transactions::Event::RotationActivated {
        proposal,
        generation,
    });
    Ok(())
}

fn next_height() -> Result<u32, InvalidTransaction> {
    System::block_number()
        .checked_add(1)
        .ok_or(InvalidTransaction::ExhaustsResources)
}

pub(super) fn validate_approval(intent: &Intent, votes: &[Vote; 2]) -> TransactionValidity {
    // SDK pools briefly ban a transaction hash after Invalid. A proposal signed
    // for a future authority state can be retried when that state is reached.
    if cfg!(feature = "release-stewards-v26") {
        if let Some(st) = transactions::ReleaseStewards::<Runtime>::get() {
            if !TerminalPow::<Runtime>::exists()
                || intent.generation > st.generation
                || intent.nonce > st.nonce
                || intent.spec_version > VERSION.spec_version
            {
                return UnknownTransaction::CannotLookup.into();
            }
        }
    }
    check_approval(intent, votes, next_height()?).map_err(|_| InvalidTransaction::Call)?;
    ValidTransaction::with_tag_prefix("silt/release-approval")
        .and_provides((intent.generation, intent.nonce))
        .longevity(64)
        .build()
}

pub(super) fn validate_accept(id: H256, vote: &Vote) -> TransactionValidity {
    if cfg!(feature = "release-stewards-v26")
        && transactions::ReleaseStewards::<Runtime>::exists()
        && voter(vote).is_ok()
        && !transactions::StewardProposal::<Runtime>::get()
            .is_some_and(|(intent, _)| proposal_hash(&intent) == id)
    {
        return UnknownTransaction::CannotLookup.into();
    }
    let (_, member) = check_accept(id, vote).map_err(|_| InvalidTransaction::Call)?;
    ValidTransaction::with_tag_prefix("silt/release-consent")
        .and_provides((id, member))
        .longevity(64)
        .build()
}

pub(super) fn validate_rotation(id: H256) -> TransactionValidity {
    if !cfg!(feature = "release-stewards-v26")
        || !transactions::ReleaseStewards::<Runtime>::exists()
    {
        return InvalidTransaction::Call.into();
    }
    // This call names a unique proposal. Early relay never bans the only
    // possible encoding of its permissionless activation.
    check_rotation(id, next_height()?).map_err(|_| UnknownTransaction::CannotLookup)?;
    ValidTransaction::with_tag_prefix("silt/release-rotate")
        .and_provides(id)
        .longevity(64)
        .build()
}

#[cfg(test)]
mod tests;
