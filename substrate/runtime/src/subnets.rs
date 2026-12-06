//! Each subnet issues its own alpha through task settlement or its selected epoch policy.
use crate::{Account, Runtime};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::{pallet_prelude::*, storage::transactional::with_transaction_opaque_err};
use scale_info::TypeInfo;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha384};
use sp_runtime::TransactionOutcome;

#[cfg(feature = "subnet-start-wire")]
pub mod lifecycle;
#[cfg(feature = "serving-wire")]
pub mod identity;
mod policy;
pub use policy::{Assignment, Digest48, Instruction, Output, Policy, Reviewers, RulesText, Split};
mod rounds;
pub use rounds::{
    enable_parallel_work, last_round, parallel_work_enabled, round, Jobs, Round, RoundSettlement,
    Scores,
};

/// The registered ticker identifies a subnet and its alpha, such as VEC or SCI.
pub type AssetId = BoundedVec<u8, ConstU32<12>>;
pub const GRAIN_UNIT: u64 = 1_000_000_000;
const DECAY_BLOCKS: u32 = 9_600;

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum FeeAsset {
    Silt,
    Subnet,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Admission {
    Open,
    Fee {
        asset: FeeAsset,
        amount: u64,
        capacity: Option<u32>,
    },
    Pow {
        bits: u8,
        capacity: Option<u32>,
    },
}
impl Admission {
    fn capacity(&self) -> Option<u32> {
        match self {
            Self::Open => None,
            Self::Fee { capacity, .. } | Self::Pow { capacity, .. } => *capacity,
        }
    }
    fn validate(&self, occupied: u32) -> Result<(), String> {
        if self.capacity().is_some_and(|n| n == 0 || n < occupied) {
            return Err("insufficient miner capacity".into());
        }
        match self {
            Self::Fee { amount: 0, .. } => Err("miner admission fee must be positive".into()),
            Self::Pow { bits, .. } if !(1..=32).contains(bits) => {
                Err("invalid admission difficulty".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Rules {
    pub policy: Policy,
    pub split: Split,
    pub admission: Admission,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Task {
    pub id: u64,
    pub version: u32,
    pub worker: Account,
    pub deadline: u32,
    pub assignment: Assignment,
    pub bounty: u64,
    pub fee_per_vote: u64,
    pub review_escrow: u64,
    pub result: Option<Output>,
    pub votes: BoundedVec<(Account, bool), ConstU32<31>>,
}

#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum Verdict {
    Accepted,
    Rejected,
    Expired,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Settlement {
    pub id: u64,
    pub version: u32,
    pub worker: Account,
    pub result: Option<Output>,
    pub verdict: Verdict,
    pub height: u32,
    pub minted: u64,
    pub bounty: u64,
    pub miner_reward: u64,
    pub reviewer_reward: u64,
    pub owner_reward: u64,
    pub ballot_fees: u64,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub struct Subnet {
    pub owner: Account,
    pub born: u32,
    pub registration_burn: u64,
    pub lot_size: u64,
    pub fixed: bool,
    pub version: u32,
    pub rules: Rules,
    pub occupied: u32,
    pub issued: u64,
    pub sequence: u64,
    pub active: Option<Task>,
    pub last: Option<Settlement>,
}

#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    Encode,
    Decode,
    DecodeWithMemTracking,
    TypeInfo,
    Serialize,
    Deserialize,
)]
pub enum SubnetCall {
    Register {
        id: AssetId,
        rules: Rules,
        fixed: bool,
        lot_size: u64,
        max_burn: u64,
        bootstrap_miner: Option<Account>,
    },
    Transfer {
        id: AssetId,
        to: Account,
        amount: u64,
    },
    Edit {
        id: AssetId,
        version: u32,
        rules: Rules,
    },
    Freeze {
        id: AssetId,
        version: u32,
    },
    Join {
        id: AssetId,
        version: u32,
        proof_nonce: Option<u64>,
    },
    Leave {
        id: AssetId,
        version: u32,
    },
    Open {
        id: AssetId,
        version: u32,
        worker: Account,
        deadline: u32,
        assignment: Assignment,
        bounty: u64,
        fee_per_vote: u64,
    },
    Submit {
        id: AssetId,
        task: u64,
        output: Output,
    },
    Vote {
        id: AssetId,
        task: u64,
        artifact: Digest48,
        approve: bool,
    },
    Expire {
        id: AssetId,
        task: u64,
    },
    OpenRound {
        id: AssetId,
        version: u32,
        submit_until: u32,
        review_until: u32,
        jobs: Jobs,
    },
    SubmitRound {
        id: AssetId,
        version: u32,
        round: u64,
        terms: Digest48,
        output: Output,
    },
    VoteRound {
        id: AssetId,
        version: u32,
        round: u64,
        terms: Digest48,
        scores: Scores,
    },
    CloseRound {
        id: AssetId,
        version: u32,
        round: u64,
        terms: Digest48,
    },
    #[codec(index = 32)]
    RegisterUid { id: AssetId, version: u32, proof_nonce: Option<u64>, coldkey: Option<Account>, max_admission: u64 },
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 33)]
    RegisterNetwork { hotkey: Account, max_burn: u64 },
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 34)]
    StartCall { netuid: u64 },
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 35)]
    RegisterNamedNetwork { hotkey: Account, id: AssetId, rules: Rules, fixed: bool, lot_size: u64, max_burn: u64 },
    #[cfg(feature = "subnet-start-wire")]
    #[codec(index = 36)]
    BurnedRegister { netuid: u64, hotkey: Account, version: u32, max_burn: u64 },
    #[cfg(feature = "serving-wire")]
    #[codec(index = 37)]
    RegisterNetworkWithIdentity { hotkey: Account, max_burn: u64, named: Option<identity::NamedNetwork>, identity: Option<identity::Identity> },
    #[cfg(feature = "serving-wire")]
    #[codec(index = 38)]
    SetSubnetIdentity { netuid: u64, identity: identity::Identity },
    #[cfg(feature = "serving-wire")]
    #[codec(index = 39)]
    SetSubnetOwnerHotkey { netuid: u64, hotkey: Account },
}

impl SubnetCall {
    pub fn requires_parallel_work(&self) -> bool {
        matches!(
            self,
            Self::OpenRound { .. }
                | Self::SubmitRound { .. }
                | Self::VoteRound { .. }
                | Self::CloseRound { .. }
        )
    }
}

#[frame_support::storage_alias]
type Networks = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, Subnet>;
#[frame_support::storage_alias]
pub(crate) type Netuids = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, u64>;
#[frame_support::storage_alias]
pub(crate) type Symbols = StorageMap<SiltSubnets, Twox64Concat, u64, AssetId>;
#[frame_support::storage_alias]
pub(crate) type LastNetuid = StorageValue<SiltSubnets, u64, ValueQuery>;
#[frame_support::storage_alias]
type IndexCursor = StorageValue<SiltSubnets, AssetId>;
#[frame_support::storage_alias]
type Indexed = StorageValue<SiltSubnets, ()>;
#[frame_support::storage_alias]
pub(crate) type Burned = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, u64, ValueQuery>;
#[frame_support::storage_alias]
type Holdings = StorageDoubleMap<
    SiltSubnets,
    Blake2_128Concat,
    AssetId,
    Blake2_128Concat,
    Account,
    u64,
    ValueQuery,
>;
#[frame_support::storage_alias]
type Miners =
    StorageDoubleMap<SiltSubnets, Blake2_128Concat, AssetId, Blake2_128Concat, Account, ()>;
#[frame_support::storage_alias]
type LastRegistration = StorageValue<SiltSubnets, (u32, u64)>;

pub fn get(id: &AssetId) -> Option<Subnet> {
    Networks::get(id)
}

fn assign_netuid(id: &AssetId, _born: Option<u32>) -> Result<(), String> {
    let netuid = LastNetuid::get().checked_add(1).ok_or("subnet netuid space exhausted")?;
    LastNetuid::put(netuid);
    Netuids::insert(id, netuid);
    Symbols::insert(netuid, id);
    #[cfg(feature = "serving-v36")]
    crate::subtensor_compat::record_network(netuid, id, _born);
    Ok(())
}

/// On upgraded chains, index one previously registered ticker per staking block.
/// Fresh registrations receive their permanent ID in their own transaction.
pub(crate) fn index_pending() -> bool {
    !Indexed::exists()
}

pub(crate) fn index_existing() {
    if !index_pending() {
        return;
    }
    let mut remaining = match IndexCursor::get() {
        Some(id) => Networks::iter_keys_from_key(id),
        None => Networks::iter_keys(),
    };
    if let Some(id) = remaining.next() {
        if !Netuids::contains_key(&id) && assign_netuid(&id, None).is_err() { return; }
        IndexCursor::put(id);
    } else {
        IndexCursor::kill();
        Indexed::put(());
    }
}

pub(crate) fn role_entitlements(split: Split, amount: u64) -> [u64; 3] {
    policy::entitlements(split, amount)
}

pub(crate) fn record_epoch_issuance(id: &AssetId, amount: u64, burned: u64) -> Result<(), String> {
    Networks::try_mutate(id, |entry| {
        let net = entry.as_mut().ok_or("unknown subnet")?;
        if !matches!(net.rules.policy, Policy::Epoch { .. }) {
            return Err("epoch issuance requires an epoch policy".into());
        }
        net.issued = net
            .issued
            .checked_add(amount)
            .filter(|n| *n <= silt_election::MAX_ISSUED_GRAINS)
            .ok_or("subnet issuance cap")?;
        if burned > 0 {
            Burned::try_mutate(id, |total| {
                *total = total
                    .checked_add(burned)
                    .filter(|n| *n <= net.issued && burned <= amount)
                    .ok_or("subnet burn exceeds issuance")?;
                Ok::<_, String>(())
            })?;
        }
        Ok(())
    })
}

pub(crate) fn apply_epoch_config(
    id: &AssetId,
    expected: u32,
    config: crate::epochs::Config,
) -> Result<(), String> {
    Networks::try_mutate(id, |entry| {
        let net = entry.as_mut().ok_or("unknown subnet")?;
        if net.fixed || net.version != expected || !matches!(net.rules.policy, Policy::Epoch { .. })
        {
            return Err("epoch configuration no longer authorized".into());
        }
        net.version = expected
            .checked_add(1)
            .ok_or("subnet policy version exhausted")?;
        net.rules.policy = Policy::Epoch { config };
        Ok(())
    })
}
/// Off-chain enumeration. Block execution only touches the addressed subnet.
pub fn entries() -> impl Iterator<Item = (AssetId, Subnet)> {
    Networks::iter()
}
#[derive(Serialize)]
pub struct AssetPage {
    pub ids: Vec<AssetId>,
    pub next_after: Option<AssetId>,
}

/// Storage-key order is stable at a fixed finalized state. The cursor identifies
/// the last returned ticker and the next page starts strictly after that key.
pub fn page(after: Option<&AssetId>, limit: u32) -> Result<AssetPage, String> {
    if !(1..=64).contains(&limit) {
        return Err("subnet page size must be between 1 and 64".into());
    }
    let mut keys = match after {
        Some(previous) if Networks::contains_key(previous) => {
            Networks::iter_keys_from_key(previous)
        }
        Some(_) => return Err("unknown subnet cursor".into()),
        None => Networks::iter_keys(),
    };
    let ids: Vec<_> = keys.by_ref().take(limit as usize).collect();
    let next_after = keys.next().and_then(|_| ids.last().cloned());
    Ok(AssetPage { ids, next_after })
}

pub fn balances(id: &AssetId) -> Vec<(Account, u64)> {
    Holdings::iter_prefix(id).collect()
}
pub fn exists(id: &AssetId) -> bool {
    Networks::contains_key(id)
}
pub fn lot_size(id: &AssetId) -> Result<u64, String> {
    Ok(get(id).ok_or("unknown subnet")?.lot_size)
}
pub fn balance(id: &AssetId, owner: &Account) -> u64 {
    Holdings::get(id, owner)
}
pub fn admitted(id: &AssetId, miner: &Account) -> bool {
    Miners::contains_key(id, miner)
}
/// Gate memberships carry no token principal. UID eviction releases its work key's gate
/// only after checking that no separately assigned job still needs it.
pub(crate) fn release_epoch_gate(id: &AssetId, key: &Account) -> Result<(), String> {
    if !admitted(id, key) { return Ok(()); }
    Networks::try_mutate(id, |entry| {
        let net = entry.as_mut().ok_or("unknown subnet")?;
        if net.active.as_ref().is_some_and(|t| t.worker == *key) || rounds::assigned(id, key) {
            return Err("participant is assigned to an open task".into());
        }
        net.occupied = net.occupied.checked_sub(1).ok_or("miner membership mismatch")?;
        Miners::remove(id, key);
        Ok(())
    })
}

pub fn debit(id: &AssetId, owner: &Account, amount: u64) -> Result<(), String> {
    if !exists(id) {
        return Err("unknown subnet asset".into());
    }
    if amount == 0 {
        return Ok(());
    }
    let next = balance(id, owner)
        .checked_sub(amount)
        .ok_or("insufficient subnet balance")?;
    if next == 0 {
        Holdings::remove(id, owner);
    } else {
        Holdings::insert(id, owner, next);
    }
    Ok(())
}
pub fn credit(id: &AssetId, owner: &Account, amount: u64) -> Result<(), String> {
    if !exists(id) {
        return Err("unknown subnet asset".into());
    }
    if amount == 0 {
        return Ok(());
    }
    let next = balance(id, owner)
        .checked_add(amount)
        .ok_or("subnet balance overflow")?;
    Holdings::insert(id, owner, next);
    Ok(())
}

/// Independent, per-market accounting for replay or audit tools. External escrow
/// includes tokens held by the exchange, service orders or any other custodian.
pub fn audit(id: &AssetId, external_escrow: u64) -> Result<(), String> {
    let subnet = get(id).ok_or("unknown subnet")?;
    let task_escrow = subnet
        .active
        .as_ref()
        .map_or(0, |t| u128::from(t.bounty) + u128::from(t.review_escrow));
    let liquid: u128 = Holdings::iter_prefix_values(id).map(u128::from).sum();
    crate::delegation::audit(id)?;
    let staked = crate::delegation::token_escrow(id);
    if liquid
        + task_escrow
        + u128::from(external_escrow)
        + u128::from(staked)
        + u128::from(Burned::get(id))
        != u128::from(subnet.issued)
    {
        return Err("subnet holdings disagree with issuance".into());
    }
    Ok(())
}

pub fn registration_price(height: u32) -> Result<u64, String> {
    let Some((last, paid)) = LastRegistration::get() else {
        return Ok(GRAIN_UNIT);
    };
    let elapsed = height
        .checked_sub(last)
        .ok_or("registration height went backward")?;
    let decay = u128::from(paid) * u128::from(elapsed) / u128::from(DECAY_BLOCKS);
    let price = (u128::from(paid) * 2)
        .saturating_sub(decay)
        .max(u128::from(GRAIN_UNIT));
    price
        .try_into()
        .map_err(|_| "registration price overflow".into())
}

fn valid_ticker(id: &AssetId) -> bool {
    id.len() >= 2
        && id[0].is_ascii_uppercase()
        && id.as_slice() != b"SILT"
        && id
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

pub fn admission_hash(
    genesis: &[u8; 32],
    id: &AssetId,
    who: &Account,
    version: u32,
    account_nonce: u64,
    proof_nonce: u64,
) -> [u8; 48] {
    Sha384::new()
        .chain_update(b"silt-native/miner-admission/v1\0")
        .chain_update((genesis, id, who, version, account_nonce, proof_nonce).encode())
        .finalize()
        .into()
}

#[cfg(feature = "key-migration-wire")]
pub(crate) fn change_owner(asset: &AssetId, successor: &Account) -> Result<(), String> {
    Networks::try_mutate(asset, |entry| {
        let net = entry.as_mut().ok_or("unknown subnet")?;
        if net.active.is_some() || rounds::is_open(asset) || crate::epochs::pending(asset).is_some()
            || crate::epochs::weights_change_pending(asset) {
            return Err("finish open work and pending policy changes before transferring ownership".into());
        }
        // The handover gives the successor exactly the same authority, including frozen rules.
        crate::epochs::transfer_owner_permit(asset, &net.owner, successor)?;
        net.owner = *successor;
        Ok(())
    })
}

fn can_freeze(id: &AssetId, net: &Subnet) -> bool {
    if net.issued != 0
        || !matches!(
            net.rules.admission,
            Admission::Fee {
                asset: FeeAsset::Subnet,
                ..
            }
        )
    {
        return true;
    }
    let reviewers = net
        .rules
        .policy
        .voters()
        .iter()
        .filter(|who| admitted(id, who))
        .count() as u32;
    net.occupied > reviewers
}

struct WorkContext<'a> {
    actor: &'a Account,
    genesis: &'a [u8; 32],
    height: u32,
}

fn pay_admission(id: &AssetId, payer: &Account, owner: &Account, asset: FeeAsset, amount: u64) -> Result<(), String> {
    match asset {
        FeeAsset::Silt => {
            crate::debit_free(payer, amount)?;
            crate::add_balance(owner, amount)
        }
        FeeAsset::Subnet => {
            debit(id, payer, amount)?;
            credit(id, owner, amount)
        }
    }
}

pub fn dispatch(
    actor: &Account,
    genesis: &[u8; 32],
    height: u32,
    call: &SubnetCall,
) -> Result<(), String> {
    // Every storage effect of a failed business call rolls back, independently
    // of the enclosing transaction's nonce and already secured execution fee.
    with_transaction_opaque_err(|| {
        let result = apply(
            &WorkContext {
                actor,
                genesis,
                height,
            },
            call,
        );
        if result.is_ok() {
            TransactionOutcome::Commit(result)
        } else {
            TransactionOutcome::Rollback(result)
        }
    })
    .map_err(|_| "subnet storage transaction unavailable".to_string())?
}

fn register(ctx: &WorkContext<'_>, call: &SubnetCall, owner_registration: bool) -> Result<(), String> {
    let SubnetCall::Register { id, rules, fixed, lot_size, max_burn, bootstrap_miner } = call else {
        return Err("registration parameters required".into());
    };
    let actor = ctx.actor;
    let height = ctx.height;
    if (!owner_registration && !valid_ticker(id)) || exists(id) {
        return Err("invalid or registered subnet ticker".into());
    }
    if *lot_size == 0 || GRAIN_UNIT % lot_size != 0 {
        return Err("lot size must divide one token".into());
    }
    rules.policy.validate(rules.split)?;
    rules
        .admission
        .validate(u32::from(bootstrap_miner.is_some()))?;
    if let Some(miner) = bootstrap_miner {
        if !owner_registration && !matches!(
            rules.admission,
            Admission::Fee {
                asset: FeeAsset::Subnet,
                ..
            }
        ) {
            return Err(
                "bootstrap miner requires admission payable in this subnet token".into(),
            );
        }
        Miners::insert(id, miner, ());
    }
    let price = registration_price(height)?;
    if price > *max_burn {
        return Err("registration exceeds signed maximum burn".into());
    }
    let net = Subnet {
        owner: *actor,
        born: height,
        registration_burn: price,
        lot_size: *lot_size,
        fixed: *fixed,
        version: 1,
        rules: rules.clone(),
        occupied: u32::from(bootstrap_miner.is_some()),
        issued: 0,
        sequence: 0,
        active: None,
        last: None,
    };
    if *fixed && !can_freeze(id, &net) {
        return Err(
            "unissued own-token admission requires an eligible bootstrap miner".into(),
        );
    }
    crate::burn_free(actor, price)?;
    LastRegistration::put((height, price));
    Networks::insert(id, net);
    assign_netuid(id, Some(height))?;
    if let Policy::Epoch { config } = &rules.policy {
        crate::epochs::initialize(id, height, config, !owner_registration)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn register_historical_fixture(actor: &Account, genesis: &[u8; 32], height: u32, call: &SubnetCall) -> Result<(), String> {
    if matches!(call, SubnetCall::Register { .. }) {
        return with_transaction_opaque_err(|| {
            let result = register(&WorkContext { actor, genesis, height }, call, false);
            if result.is_ok() { TransactionOutcome::Commit(result) } else { TransactionOutcome::Rollback(result) }
        }).map_err(|_| "subnet storage transaction unavailable".to_string())?;
    }
    dispatch(actor, genesis, height, call)
}

fn apply(ctx: &WorkContext<'_>, call: &SubnetCall) -> Result<(), String> {
    use SubnetCall::*;
    let actor = ctx.actor;
    let height = ctx.height;
    match call {
        #[cfg(feature = "serving-v36")]
        SetSubnetOwnerHotkey { netuid, hotkey } =>
            crate::epochs::owner_hotkey::set(actor, *netuid, hotkey, height),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        SetSubnetOwnerHotkey { .. } => Err("setting the owner hotkey requires runtime v36".into()),
        #[cfg(feature = "serving-v36")]
        RegisterNetworkWithIdentity { hotkey, max_burn, named, identity } =>
            identity::register(ctx, hotkey, *max_burn, named.as_ref(), identity.as_ref()),
        #[cfg(feature = "serving-v36")]
        SetSubnetIdentity {netuid, identity} => identity::set(actor, *netuid, identity),
        #[cfg(all(feature = "serving-wire", not(feature = "serving-v36")))]
        RegisterNetworkWithIdentity { .. } | SetSubnetIdentity { .. } => Err("subnet identity requires runtime v36".into()),
        #[cfg(not(feature = "subnet-start-v35"))]
        Register { .. } => register(ctx, call, false),
        #[cfg(feature = "subnet-start-v35")]
        Register { id, rules, .. } => {
            if matches!(rules.policy, Policy::Epoch { .. }) {
                return Err("use RegisterNetwork or RegisterNamedNetwork for an epoch subnet".into());
            }
            register(ctx, call, false)?;
            lifecycle::mark_task(id);
            Ok(())
        }
        #[cfg(feature = "subnet-start-v35")]
        RegisterNetwork { hotkey, max_burn } => lifecycle::register_network(ctx, hotkey, *max_burn),
        #[cfg(feature = "subnet-start-v35")]
        RegisterNamedNetwork { hotkey, id, rules, fixed, lot_size, max_burn } =>
            lifecycle::register_named(ctx, hotkey, id, rules, *fixed, *lot_size, *max_burn),
        #[cfg(feature = "subnet-start-v35")]
        StartCall { netuid } => lifecycle::start(actor, *netuid, height),
        #[cfg(all(feature = "subnet-start-wire", not(feature = "subnet-start-v35")))]
        RegisterNetwork { .. } | RegisterNamedNetwork { .. } | StartCall { .. } => Err("owner network activation requires runtime v35".into()),
        Transfer { id, to, amount } => {
            if *amount == 0 {
                return Err("zero subnet transfer".into());
            }
            debit(id, actor, *amount)?;
            credit(id, to, *amount)
        }
        Edit { id, version, .. } | Freeze { id, version } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            if net.version != *version
                || net.fixed
                || net.owner != *actor
                || net.active.is_some()
                || rounds::is_open(id)
                || crate::epochs::pending(id).is_some()
                || crate::epochs::weights_change_pending(id)
            {
                return Err(
                    "policy change requires the current version of an idle, owner-editable subnet"
                        .into(),
                );
            }
            if let Edit { rules, .. } = call {
                #[cfg(feature = "subnet-start-v35")]
                lifecycle::validate_policy(id, &rules.policy)?;
                rules.policy.validate(rules.split)?;
                rules.admission.validate(net.occupied)?;
                match (&net.rules.policy, &rules.policy) {
                    (Policy::Epoch { .. }, Policy::Epoch { config }) => {
                        crate::epochs::reconfigure(id, height, config)?
                    }
                    (Policy::Epoch { .. }, _) => crate::epochs::deactivate(id, height)?,
                    (_, Policy::Epoch { config }) => crate::epochs::activate(id, height, config)?,
                    _ => {}
                }
                net.rules = rules.clone();
            } else {
                if !can_freeze(id, &net) {
                    return Err("unissued own-token admission requires an eligible miner".into());
                }
                net.fixed = true;
            }
            net.version = net
                .version
                .checked_add(1)
                .ok_or("subnet policy version exhausted")?;
            Networks::insert(id, net);
            Ok(())
        }
        #[cfg(feature = "subnet-start-v35")]
        BurnedRegister { netuid, hotkey, version, max_burn } => {
            let id = Symbols::get(netuid).ok_or("unknown subnet netuid")?;
            let net = get(&id).ok_or("unknown subnet")?;
            if net.version != *version || !matches!(net.rules.policy, Policy::Epoch { .. }) {
                return Err("current epoch subnet version required".into());
            }
            crate::epochs::ensure_current(&id, height)?;
            if crate::epochs::enrolled(&id, hotkey) {
                return Err("hotkey is already enrolled".into());
            }
            if !admitted(&id, hotkey) {
                match &net.rules.admission {
                    Admission::Open => {}
                    Admission::Pow { .. } => return Err("the hotkey must first satisfy proof-of-work admission".into()),
                    Admission::Fee { asset, amount, capacity } => {
                        if *amount > *max_burn {
                            return Err("admission fee exceeds the signed maximum".into());
                        }
                        if capacity.is_some_and(|limit| net.occupied >= limit) {
                            crate::epochs::roster::make_gate_room(&id, height, &net.owner)?;
                        }
                        pay_admission(&id, actor, &net.owner, *asset, *amount)?;
                        Networks::try_mutate(&id, |entry| -> Result<(), String> {
                            let current = entry.as_mut().ok_or("unknown subnet")?;
                            if capacity.is_some_and(|limit| current.occupied >= limit) {
                                return Err("subnet admission is full".into());
                            }
                            current.occupied = current.occupied.checked_add(1).ok_or("miner slots exhausted")?;
                            Ok(())
                        })?;
                        Miners::insert(&id, hotkey, ());
                    }
                }
            }
            crate::epochs::enroll_for_coldkey(&id, actor, hotkey, height)
        }
        #[cfg(all(feature = "subnet-start-wire", not(feature = "subnet-start-v35")))]
        BurnedRegister { .. } => Err("coldkey registration requires runtime v35".into()),
        RegisterUid { id, version, proof_nonce, coldkey, max_admission } => {
            let net = get(id).ok_or("unknown subnet")?;
            if net.version != *version || !matches!(net.rules.policy, Policy::Epoch { .. }) {
                return Err("current epoch subnet version required".into());
            }
            crate::epochs::ensure_current(id, height)?;
            if coldkey.is_none() && crate::epochs::enrolled(id, actor) {
                return Err("epoch account already enrolled".into());
            }
            if !matches!(net.rules.admission, Admission::Open) && !admitted(id, actor) {
                if matches!(net.rules.admission, Admission::Fee {amount, ..} if amount > *max_admission) {
                    return Err("admission fee exceeds the signed maximum".into());
                }
                if let Some(previous) = coldkey.and_then(|cold| crate::epochs::rotating_from(id, &cold, actor)) {
                    // Rotation reuses this UID's own gate and never displaces a different miner.
                    release_epoch_gate(id, &previous)?;
                } else if net.rules.admission.capacity().is_some_and(|n| net.occupied >= n) {
                    crate::epochs::roster::make_gate_room(id, height, &net.owner)?;
                }
                apply(ctx, &Join { id: id.clone(), version: *version, proof_nonce: *proof_nonce })?;
            } else if proof_nonce.is_some() {
                return Err("unexpected admission proof".into());
            }
            let enrollment = match coldkey {
                Some(coldkey) => crate::epochs::EpochCall::AcceptHotkey { asset: id.clone(), coldkey: *coldkey },
                None => crate::epochs::EpochCall::Enroll { asset: id.clone() },
            };
            crate::epochs::dispatch(actor, height, &enrollment)
        }
        Join {
            id,
            version,
            proof_nonce,
        } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            if net.version != *version
                || admitted(id, actor)
                || net
                    .rules
                    .admission
                    .capacity()
                    .is_some_and(|n| net.occupied >= n)
            {
                return Err("stale admission, occupied slot or full subnet".into());
            }
            match &net.rules.admission {
                Admission::Open => return Err("open admission requires no registration".into()),
                Admission::Fee { asset, amount, .. } if proof_nonce.is_none() =>
                    pay_admission(id, actor, &net.owner, *asset, *amount)?,
                Admission::Pow { bits, .. } => {
                    let nonce = proof_nonce.ok_or("missing proof nonce")?;
                    let digest = admission_hash(
                        ctx.genesis,
                        id,
                        actor,
                        *version,
                        crate::NextNonce::<Runtime>::get(actor),
                        nonce,
                    );
                    let prefix =
                        u32::from_be_bytes(digest[..4].try_into().expect("four digest bytes"));
                    if prefix.leading_zeros() < u32::from(*bits) {
                        return Err("insufficient admission work".into());
                    }
                }
                _ => return Err("unexpected admission proof".into()),
            }
            net.occupied = net.occupied.checked_add(1).ok_or("miner slots exhausted")?;
            Miners::insert(id, actor, ());
            Networks::insert(id, net);
            Ok(())
        }
        Leave { id, version } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            if net.version != *version
                || !admitted(id, actor)
                || net.active.as_ref().is_some_and(|t| t.worker == *actor)
                || rounds::assigned(id, actor)
                || crate::epochs::enrolled(id, actor)
            {
                return Err("cannot leave this miner slot".into());
            }
            net.occupied = net
                .occupied
                .checked_sub(1)
                .ok_or("miner membership mismatch")?;
            Miners::remove(id, actor);
            // A fixed gate payable only in this never-issued asset has no
            // other way to admit its first worker. No funds are bonded here.
            if net.fixed && !can_freeze(id, &net) {
                return Err("the last bootstrap slot must remain until first issuance".into());
            }
            Networks::insert(id, net);
            Ok(())
        }
        Open {
            id,
            version,
            worker,
            deadline,
            assignment,
            bounty,
            fee_per_vote,
        } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            if matches!(net.rules.policy, Policy::Epoch { .. })
                || net.owner != *actor
                || net.version != *version
                || net.active.is_some()
                || rounds::is_open(id)
                || rounds::paid_at(id, height)
                || *deadline <= height
                || *deadline - height > 4096
                || net
                    .last
                    .as_ref()
                    .is_some_and(|s| s.verdict == Verdict::Accepted && s.height == height)
            {
                return Err("unavailable task, wrong owner, deadline or policy version".into());
            }
            if !matches!(net.rules.admission, Admission::Open) && !admitted(id, worker) {
                return Err("worker requires miner admission".into());
            }
            let expected = net.rules.policy.expected(assignment)?;
            let reviewers = net.rules.policy.voters();
            if reviewers.contains(worker) || (expected.is_some() && *fee_per_vote != 0) {
                return Err("invalid reviewer or fee on objective task".into());
            }
            let review_escrow = (*fee_per_vote)
                .checked_mul(reviewers.len() as u64)
                .ok_or("review escrow overflow")?;
            debit(
                id,
                actor,
                (*bounty)
                    .checked_add(review_escrow)
                    .ok_or("task escrow overflow")?,
            )?;
            net.sequence = net
                .sequence
                .checked_add(1)
                .ok_or("task sequence exhausted")?;
            net.active = Some(Task {
                id: net.sequence,
                version: *version,
                worker: *worker,
                deadline: *deadline,
                assignment: assignment.clone(),
                bounty: *bounty,
                fee_per_vote: *fee_per_vote,
                review_escrow,
                result: None,
                votes: Default::default(),
            });
            Networks::insert(id, net);
            Ok(())
        }
        Submit { id, task, .. } | Vote { id, task, .. } | Expire { id, task } => {
            let mut net = get(id).ok_or("unknown subnet")?;
            let mut work = net
                .active
                .take()
                .filter(|t| t.id == *task)
                .ok_or("unknown active task")?;
            let verdict = match call {
                Expire { .. } if height > work.deadline => Some(Verdict::Expired),
                Expire { .. } => return Err("task is still open".into()),
                _ if height > work.deadline => return Err("task deadline passed".into()),
                Submit { output, .. } => {
                    if work.worker != *actor || work.result.is_some() {
                        return Err("worker or submission unavailable".into());
                    }
                    let accepted = match (net.rules.policy.expected(&work.assignment)?, output) {
                        (Some(expected), Output::Integer(value)) if expected == *value => {
                            Some(Verdict::Accepted)
                        }
                        (None, Output::Artifact(digest)) if digest.len() == 48 => None,
                        _ => return Err("incorrect work result".into()),
                    };
                    work.result = Some(output.clone());
                    accepted
                }
                Vote {
                    artifact, approve, ..
                } => {
                    let Policy::Review {
                        reviewers,
                        threshold,
                        ..
                    } = &net.rules.policy
                    else {
                        return Err("expected review policy".into());
                    };
                    if !reviewers.contains(actor)
                        || work.result.as_ref() != Some(&Output::Artifact(artifact.clone()))
                        || work.votes.iter().any(|(who, _)| who == actor)
                    {
                        return Err("ineligible, duplicate, or unbound ballot".into());
                    }
                    work.votes
                        .try_push((*actor, *approve))
                        .map_err(|_| "too many votes")?;
                    work.review_escrow = work
                        .review_escrow
                        .checked_sub(work.fee_per_vote)
                        .ok_or("review escrow mismatch")?;
                    credit(id, actor, work.fee_per_vote)?;
                    let approvals = work.votes.iter().filter(|(_, yes)| *yes).count();
                    let required = usize::from(*threshold);
                    if approvals >= required {
                        Some(Verdict::Accepted)
                    } else if work.votes.len() - approvals > reviewers.len() - required {
                        Some(Verdict::Rejected)
                    } else {
                        None
                    }
                }
                _ => unreachable!("dispatch matched an active-task action"),
            };
            if let Some(verdict) = verdict {
                settle(id, &mut net, work, height, verdict)?;
            } else {
                net.active = Some(work);
            }
            Networks::insert(id, net);
            Ok(())
        }
        OpenRound { .. } | SubmitRound { .. } | VoteRound { .. } | CloseRound { .. } => {
            rounds::apply(ctx, call)
        }
    }
}

fn claim_budget(id: &AssetId, net: &mut Subnet, height: u32) -> Result<[u64; 3], String> {
    if matches!(net.rules.policy, Policy::Epoch { .. }) || crate::epochs::closed_at(id, height) {
        return Err("subnet allowance belongs to an epoch".into());
    }
    if net
        .last
        .as_ref()
        .is_some_and(|s| s.verdict == Verdict::Accepted && s.height == height)
        || rounds::paid_at(id, height)
    {
        return Err("subnet height allowance already claimed".into());
    }
    let age = height
        .checked_sub(net.born)
        .and_then(|d| d.checked_add(1))
        .ok_or("invalid subnet age")?;
    let reward = crate::subsidy(age);
    let after = net
        .issued
        .checked_add(reward)
        .filter(|v| *v <= silt_election::MAX_ISSUED_GRAINS)
        .ok_or("subnet issuance cap")?;
    let old = policy::entitlements(net.rules.split, net.issued);
    let new = policy::entitlements(net.rules.split, after);
    net.issued = after;
    Ok([new[0] - old[0], new[1] - old[1], new[2] - old[2]])
}

fn settle(
    id: &AssetId,
    net: &mut Subnet,
    mut work: Task,
    height: u32,
    verdict: Verdict,
) -> Result<(), String> {
    let accepted = verdict == Verdict::Accepted;
    let old = policy::entitlements(net.rules.split, net.issued);
    let [miner, owner, reviewers] = if accepted {
        claim_budget(id, net, height)?
    } else {
        [0; 3]
    };
    credit(id, &work.worker, miner)?;
    credit(id, &net.owner, owner)?;
    if reviewers > 0 {
        let count = work.votes.len() as u64;
        if count == 0 {
            return Err("reviewer rewards require a ballot".into());
        }
        work.votes.as_mut().sort_unstable_by_key(|(who, _)| *who);
        for offset in 0..count {
            let position = ((old[2] % count + offset) % count) as usize;
            credit(
                id,
                &work.votes[position].0,
                reviewers / count + u64::from(offset < reviewers % count),
            )?;
        }
    }
    credit(
        id,
        if accepted { &work.worker } else { &net.owner },
        work.bounty,
    )?;
    credit(id, &net.owner, work.review_escrow)?;
    net.last = Some(Settlement {
        id: work.id,
        worker: work.worker,
        version: work.version,
        result: work.result,
        verdict,
        height,
        minted: miner + owner + reviewers,
        bounty: work.bounty,
        miner_reward: miner,
        owner_reward: owner,
        reviewer_reward: reviewers,
        ballot_fees: work
            .fee_per_vote
            .checked_mul(work.votes.len() as u64)
            .ok_or("review fee overflow")?,
    });
    Ok(())
}

#[cfg(test)]
mod tests;
