//! Owner-controlled issuance for networks registered under runtime v35.
//! Legacy network storage layout and its historical issuance clock remain intact.
use super::*;

pub const START_DELAY: u32 = 0;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Registration {
    pub netuid: u64,
    pub asset: AssetId,
    pub registered_at: u32,
    pub hotkey: Account,
}

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct StartSchedule {
    pub netuid: u64,
    pub asset: AssetId,
    pub owner: Account,
    pub registered_at: u32,
    pub start_call_delay: u32,
    pub earliest_start_block: u32,
    pub first_emission_block: Option<u32>,
    pub legacy: bool,
    /// Eligible allowance awaiting the next settlement.
    pub pending_emission: u64,
    /// Lifetime eligible allowance, including settled, pending and lapsed amounts.
    pub gross_emission: u64,
    /// Gross ledger issuance from settled epochs, including explicit burns.
    pub settled_emission: u64,
    /// Allowance consumed by completed epochs without a payout or explicit burn.
    pub lapsed_emission: u64,
}

#[cfg(feature = "subnet-start-v35")]
mod active {
    use super::*;
    use crate::epochs::{Config, Mode};

    // Finney SubtensorModule at block 9,657,172.

    #[derive(Clone, Copy, Encode, Decode, TypeInfo)]
    enum Launch {
        Registered,
        Started(u32),
        Task,
    }
    #[frame_support::storage_alias]
    type NetworkLaunch = StorageMap<SiltSubnets, Blake2_128Concat, AssetId, Launch>;
    #[frame_support::storage_alias]
    type LastNetworkByOwner = StorageMap<SiltSubnets, Blake2_128Concat, Account, Registration>;

    #[frame_support::storage_alias]
    type RegistrationReceipts =
        StorageDoubleMap<SiltSubnets, Blake2_128Concat, Account, Twox64Concat, u64, Registration>;

    fn symbol(netuid: u64) -> AssetId {
        if netuid <= 999_999_999 {
            return alloc::format!("SN-{netuid}")
                .into_bytes()
                .try_into()
                .expect("at most 12 bytes");
        }
        // A leading dash keeps the full-width encoding disjoint from user tickers
        // and decimal SN- identifiers. Eleven base64 digits hold all 64 bits.
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut suffix = netuid;
        let mut bytes = [b'-'; 12];
        for digit in bytes[1..].iter_mut().rev() {
            *digit = alphabet[(suffix & 63) as usize];
            suffix >>= 6;
        }
        bytes.to_vec().try_into().expect("12-byte symbol")
    }

    pub(in crate::subnets) fn register_network(
        ctx: &WorkContext<'_>,
        hotkey: &Account,
        max_burn: u64,
    ) -> Result<(), String> {
        let netuid = LastNetuid::get()
            .checked_add(1)
            .ok_or("subnet netuid space exhausted")?;
        let config = Config {
            mode: Mode::Yuma,
            tempo: 360,
            permits: 64,
            activity_cutoff: 5000,
            bonds_moving_average: 900_000,
            kappa: 32_767,
            bonds_penalty: u16::MAX,
        };
        let rules = Rules {
            policy: Policy::Epoch { config },
            split: Split {
                miner: 4100,
                reviewers: 4100,
                owner: 1800,
            },
            admission: Admission::Open,
        };
        register_owner(ctx, hotkey, symbol(netuid), rules, false, 1, max_burn)
    }

    pub(in crate::subnets) fn register_named(
        ctx: &WorkContext<'_>,
        hotkey: &Account,
        id: &AssetId,
        rules: &Rules,
        fixed: bool,
        lot_size: u64,
        max_burn: u64,
    ) -> Result<(), String> {
        if !valid_ticker(id) {
            return Err("invalid subnet ticker".into());
        }
        if !matches!(rules.policy, Policy::Epoch { .. }) {
            return Err("owner-started networks require an epoch policy".into());
        }
        register_owner(
            ctx,
            hotkey,
            id.clone(),
            rules.clone(),
            fixed,
            lot_size,
            max_burn,
        )
    }

    fn register_owner(
        ctx: &WorkContext<'_>,
        hotkey: &Account,
        asset: AssetId,
        rules: Rules,
        fixed: bool,
        lot_size: u64,
        max_burn: u64,
    ) -> Result<(), String> {
        let bootstrap_miner = (!matches!(rules.admission, Admission::Open)).then_some(*hotkey);
        super::super::register(
            ctx,
            &SubnetCall::Register {
                id: asset.clone(),
                rules,
                fixed,
                lot_size,
                max_burn,
                bootstrap_miner,
            },
            true,
        )?;
        crate::epochs::enroll_owner(&asset, ctx.actor, hotkey, ctx.height)?;
        NetworkLaunch::insert(&asset, Launch::Registered);
        let receipt = Registration {
            netuid: Netuids::get(&asset).ok_or("missing assigned netuid")?,
            asset,
            registered_at: ctx.height,
            hotkey: *hotkey,
        };
        let nonce = crate::NextNonce::<Runtime>::get(ctx.actor);
        RegistrationReceipts::insert(ctx.actor, nonce, &receipt);
        LastNetworkByOwner::insert(ctx.actor, receipt);
        Ok(())
    }

    pub fn registration_receipt(owner: &Account, nonce: u64) -> Option<Registration> {
        RegistrationReceipts::get(owner, nonce)
    }

    pub(in crate::subnets) fn mark_task(asset: &AssetId) {
        NetworkLaunch::insert(asset, Launch::Task);
    }

    pub(in crate::subnets) fn validate_policy(
        asset: &AssetId,
        policy: &Policy,
    ) -> Result<(), String> {
        match (NetworkLaunch::get(asset), policy) {
            (Some(Launch::Task), Policy::Epoch { .. }) => {
                Err("register an owner-started network for an epoch policy".into())
            }
            (Some(Launch::Registered | Launch::Started(_)), p)
                if !matches!(p, Policy::Epoch { .. }) =>
            {
                Err("owner-started networks require an epoch policy".into())
            }
            _ => Ok(()),
        }
    }

    pub fn last_registration(owner: &Account) -> Option<Registration> {
        LastNetworkByOwner::get(owner)
    }

    pub(crate) fn awaiting_start(asset: &AssetId) -> bool {
        matches!(NetworkLaunch::get(asset), Some(Launch::Registered))
    }

    pub(in crate::subnets) fn start(
        actor: &Account,
        netuid: u64,
        height: u32,
    ) -> Result<(), String> {
        let asset = Symbols::get(netuid).ok_or("unknown subnet netuid")?;
        let net = get(&asset).ok_or("unknown subnet")?;
        if actor != &net.owner {
            return Err("current subnet owner signature required".into());
        }
        match NetworkLaunch::get(&asset) {
            None | Some(Launch::Task) => {
                return Err("this subnet follows its original emission schedule".into())
            }
            Some(Launch::Started(_)) => return Err("subnet emissions already started".into()),
            Some(Launch::Registered) => {}
        }
        if height < net.born.saturating_add(START_DELAY) {
            return Err("subnet start delay has not elapsed".into());
        }
        let first = height
            .checked_add(1)
            .ok_or("first emission height overflow")?;
        crate::epochs::start_registered(&asset, netuid, net.born, height)?;
        NetworkLaunch::insert(&asset, Launch::Started(first));
        Ok(())
    }

    // Every network ages from registration. Waiting to start forfeits the
    // intervening allowances and never moves a subnet's halving boundary.
    fn accrued(born: u32, first: u32, height: u32) -> u64 {
        if height < first {
            return 0;
        }
        crate::issued_through(height - born) - crate::issued_through(first - 1 - born)
    }

    pub(crate) fn epoch_allowances(
        asset: &AssetId,
        born: u32,
        from: u32,
        to: u32,
    ) -> Option<(u64, u64)> {
        match NetworkLaunch::get(asset)? {
            Launch::Started(first) => Some((accrued(born, first, from), accrued(born, first, to))),
            Launch::Registered => Some((0, 0)),
            Launch::Task => None,
        }
    }

    pub fn schedule(netuid: u64, height: u32) -> Option<StartSchedule> {
        let asset = Symbols::get(netuid)?;
        let net = get(&asset)?;
        let launch = NetworkLaunch::get(&asset);
        let first = match launch {
            Some(Launch::Started(first)) => Some(first),
            _ => None,
        };
        let legacy = matches!(launch, None | Some(Launch::Task));
        let allowance = |at: u32| {
            first
                .filter(|f| *f <= at)
                .map_or(0, |f| accrued(net.born, f, at))
        };
        // The last processed epoch consumes its allowance even when nobody
        // qualifies. Lapsed allowances cannot be issued in a future period.
        let processed = crate::epochs::last_closed(&asset).map_or(0, allowance);
        let pending = if legacy {
            0
        } else {
            allowance(height).saturating_sub(processed)
        };
        let gross = if legacy {
            net.issued
        } else {
            allowance(height)
        };
        Some(StartSchedule {
            netuid,
            asset,
            owner: net.owner,
            registered_at: net.born,
            start_call_delay: START_DELAY,
            earliest_start_block: net.born.saturating_add(START_DELAY),
            first_emission_block: first,
            legacy,
            pending_emission: pending,
            gross_emission: gross,
            settled_emission: net.issued,
            lapsed_emission: processed.saturating_sub(net.issued),
        })
    }
}
#[cfg(feature = "subnet-start-v35")]
pub(crate) use active::{awaiting_start, epoch_allowances};
#[cfg(feature = "subnet-start-v35")]
pub use active::{last_registration, registration_receipt, schedule};
#[cfg(feature = "subnet-start-v35")]
pub(super) use active::{mark_task, register_named, register_network, start, validate_policy};
