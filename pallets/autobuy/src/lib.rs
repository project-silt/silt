//! # Silt staker auto-buy
//!
//! Opt-in (default 0%): a staker sets, per subnet, a percentage of its staking rewards to
//! spend on that subnet's alpha (silt/NPOS.md section 8).
//!
//! - **Collect.** At each staking payout, `pallet-staking` asks [`Pallet`] (its
//!   `RewardDivert`) for the staker's share; staking mints it into this pallet's pot and it
//!   is recorded as pending per `(subnet, staker)`.
//! - **Pool.** Every `RoundPeriod` blocks a subnet's pending SILT becomes one round: a
//!   single pooled order for all contributors.
//! - **Buy.** The round spends its SILT over `BuyWindow` blocks in small slices on the order
//!   book, as a taker that never rests, never paying more than the order book's TWAP plus
//!   `MaxPremium` (5%). A subnet with no TWAP, or not tradable, buys nothing.
//! - **Split.** When the window ends, the alpha bought is split pro rata to each
//!   contributor's SILT and credited with the staked-by-default rule (`credit_bought`);
//!   unspent SILT carries over to the contributor's next round.
//!
//! Each block handles at most `MaxSubnetsPerBlock` slices and `MaxSettlementsPerBlock`
//! settlements, so `on_initialize` has a fixed weight bound.
//!
//! This pallet is not a consensus, emission, reward or fee rule: it is a trade each staker
//! opts into with its own rewards. Staking pays the same SILT either way (DESIGN.md: no such
//! rule may depend on the alpha price).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;
mod benchmarking;
pub mod weights;
pub use weights::WeightInfo;

use alloc::vec::Vec;
use frame_support::{
    PalletId,
    pallet_prelude::*,
    traits::{
        fungible::{Inspect, Mutate},
        tokens::Preservation,
    },
};
use frame_system::pallet_prelude::*;
use silt_market_interface::{AlphaLedger, Price};
use sp_runtime::{
    Perbill, Percent,
    traits::{AccountIdConversion, UniqueSaturatedInto},
};
use substrate_fixed::types::U64F64;
use subtensor_runtime_common::{AlphaBalance, NetUid, TaoBalance};

const LOG_TARGET: &str = "runtime::silt-autobuy";

/// Most subnets in one staker's plan.
pub const MAX_PLAN: u32 = 8;

/// Buying on a subnet's market, implemented by the runtime with the order book.
pub trait AutoBuyMarket<AccountId> {
    /// The order book's TWAP (SILT rao per alpha rao); 0 before any trade.
    fn twap(netuid: NetUid) -> U64F64;
    /// Whether the subnet's alpha can be traded now.
    fn tradable(netuid: NetUid) -> bool;
    /// The smallest offer the book accepts (SILT rao).
    fn min_amount() -> u64;
    /// Spend up to `silt` of `who`'s SILT on `netuid` alpha at prices no higher than
    /// `limit`, as a taker: what does not fill at once is refunded. The alpha is credited
    /// to `who` as free alpha.
    fn buy(who: &AccountId, netuid: NetUid, silt: u64, limit: Price) -> DispatchResult;
}

/// A subnet's round.
#[derive(Clone, Copy, Debug, Default, Decode, DecodeWithMemTracking, Encode, Eq, MaxEncodedLen, PartialEq, TypeInfo)]
pub struct Round {
    /// SILT pooled for this round.
    pub budget: u64,
    /// SILT spent so far.
    pub spent: u64,
    /// Alpha bought so far.
    pub bought: u64,
    /// Last block that bought (slices are spread from here to `end`).
    pub last: u32,
    /// The buying window ends at this block; then the round settles.
    pub end: u32,
    /// Settling: contributors are being paid out.
    pub settling: bool,
    /// The `Pending` bucket of this round's contributors.
    pub bucket: u8,
}

#[frame_support::pallet]
pub mod pallet {
    use super::*;

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    #[pallet::config]
    pub trait Config: frame_system::Config<RuntimeEvent: From<Event<Self>>> {
        type Currency: Inspect<Self::AccountId, Balance = TaoBalance> + Mutate<Self::AccountId>;
        type AlphaLedger: AlphaLedger<Self::AccountId>;
        type Market: AutoBuyMarket<Self::AccountId>;
        /// Blocks between rounds (one staking era, 28,800).
        #[pallet::constant]
        type RoundPeriod: Get<u32>;
        /// Blocks a round spends its SILT over (7,200 = 6 hours).
        #[pallet::constant]
        type BuyWindow: Get<u32>;
        /// The price cap over the TWAP (5%).
        #[pallet::constant]
        type MaxPremium: Get<Perbill>;
        #[pallet::constant]
        type MaxSubnetsPerBlock: Get<u32>;
        #[pallet::constant]
        type MaxSettlementsPerBlock: Get<u32>;
        /// Weight of one slice (an order-book taker buy at the most crossings).
        type SliceWeight: Get<Weight>;
        type WeightInfo: WeightInfo;
    }

    pub const POT_ID: PalletId = PalletId(*b"silt/abu");

    /// Each staker's plan: subnets and the percent of its staking rewards for each.
    #[pallet::storage]
    pub type Plans<T: Config> =
        StorageMap<_, Blake2_128Concat, T::AccountId, BoundedVec<(NetUid, Percent), ConstU32<MAX_PLAN>>>;

    /// SILT per contributor, by subnet and bucket. Diversions go to the subnet's current
    /// `Collecting` bucket; a round takes that bucket whole and the subnet starts collecting
    /// in the other one. A new round opens only after the last one settled, so the two never
    /// mix.
    #[pallet::storage]
    pub type Pending<T: Config> = StorageNMap<
        _,
        (
            NMapKey<Twox64Concat, NetUid>,
            NMapKey<Twox64Concat, u8>,
            NMapKey<Blake2_128Concat, T::AccountId>,
        ),
        u64,
        ValueQuery,
    >;

    #[pallet::storage]
    pub type PendingTotal<T> = StorageDoubleMap<_, Twox64Concat, NetUid, Twox64Concat, u8, u64, ValueQuery>;

    /// The bucket a subnet is collecting into (0 or 1).
    #[pallet::storage]
    pub type Collecting<T> = StorageMap<_, Twox64Concat, NetUid, u8, ValueQuery>;

    /// Subnets with a round under way.
    #[pallet::storage]
    pub type Rounds<T> = StorageMap<_, Twox64Concat, NetUid, Round>;

    /// Where the next block resumes its tour of `Rounds`.
    #[pallet::storage]
    pub type Cursor<T> = StorageValue<_, BoundedVec<u8, ConstU32<128>>, ValueQuery>;

    /// The block the current round period started.
    #[pallet::storage]
    pub type PeriodStart<T> = StorageValue<_, u32, ValueQuery>;

    /// While opening this period's rounds: where to resume in `PendingTotal`.
    #[pallet::storage]
    pub type OpenCursor<T> = StorageValue<_, Option<BoundedVec<u8, ConstU32<128>>>, ValueQuery>;

    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        /// Mint the existential deposit into the pot, so diverted rewards below it are never
        /// lost. The genesis builder must count it in `subtensorModule.balancesIssuance`
        /// (like the seats pot's).
        pub endow_pot: bool,
        #[serde(skip)]
        pub _phantom: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            // The pot exists from genesis, so diverted rewards below the existential deposit
            // are never lost.
            let pot = Pallet::<T>::pot();
            if self.endow_pot && T::Currency::balance(&pot) < T::Currency::minimum_balance() {
                let _ = T::Currency::mint_into(&pot, T::Currency::minimum_balance());
            }
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        PlanSet { who: T::AccountId, plan: Vec<(NetUid, Percent)> },
        Diverted { who: T::AccountId, netuid: NetUid, silt: u64 },
        RoundStarted { netuid: NetUid, budget: u64, end: u32 },
        Bought { netuid: NetUid, silt: u64, alpha: u64 },
        RoundSettled { netuid: NetUid, spent: u64, bought: u64, carried: u64 },
        Credited { who: T::AccountId, netuid: NetUid, alpha: u64, staked_to: Option<T::AccountId>, carried: u64 },
    }

    #[pallet::error]
    pub enum Error<T> {
        /// The percentages add up to more than 100%.
        PlanOver100,
        /// A subnet appears twice.
        DuplicateSubnet,
        /// More than 8 subnets.
        PlanTooLong,
    }

    #[pallet::hooks]
    impl<T: Config> Hooks<BlockNumberFor<T>> for Pallet<T> {
        fn on_initialize(n: BlockNumberFor<T>) -> Weight {
            Self::on_block(n.unique_saturated_into())
        }
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Set the caller's plan: up to 8 `(subnet, percent of staking rewards)`, at most
        /// 100% in total. An empty plan opts out. It applies from the next payout.
        #[pallet::call_index(0)]
        #[pallet::weight(T::WeightInfo::set_plan())]
        pub fn set_plan(origin: OriginFor<T>, plan: Vec<(NetUid, Percent)>) -> DispatchResult {
            let who = ensure_signed(origin)?;
            let bounded: BoundedVec<_, ConstU32<MAX_PLAN>> =
                plan.clone().try_into().map_err(|_| Error::<T>::PlanTooLong)?;
            let total: u32 = bounded.iter().map(|(_, p)| u32::from(p.deconstruct())).sum();
            ensure!(total <= 100, Error::<T>::PlanOver100);
            let mut seen: Vec<NetUid> = bounded.iter().map(|(n, _)| *n).collect();
            seen.sort();
            seen.dedup();
            ensure!(seen.len() == bounded.len(), Error::<T>::DuplicateSubnet);
            let bounded: BoundedVec<_, ConstU32<MAX_PLAN>> =
                BoundedVec::truncate_from(bounded.into_iter().filter(|(_, p)| !p.is_zero()).collect());
            if bounded.is_empty() {
                Plans::<T>::remove(&who);
            } else {
                Plans::<T>::insert(&who, bounded);
            }
            Self::deposit_event(Event::PlanSet { who, plan });
            Ok(())
        }
    }
}

impl<T: Config> Pallet<T> {
    pub fn pot() -> T::AccountId {
        POT_ID.into_account_truncating()
    }

    /// The share of a payout to divert, recorded as pending per subnet.
    pub fn divert(stash: &T::AccountId, amount: TaoBalance) -> Option<(T::AccountId, TaoBalance)> {
        let plan = Plans::<T>::get(stash)?;
        let amount = u64::from(amount);
        let mut total = 0u64;
        for (netuid, percent) in plan {
            let part = percent.mul_floor(amount);
            if part == 0 {
                continue;
            }
            let bucket = Collecting::<T>::get(netuid);
            Pending::<T>::mutate((netuid, bucket, stash), |p| *p = p.saturating_add(part));
            PendingTotal::<T>::mutate(netuid, bucket, |p| *p = p.saturating_add(part));
            total = total.saturating_add(part);
            Self::deposit_event(Event::Diverted { who: stash.clone(), netuid, silt: part });
        }
        (total > 0).then(|| (Self::pot(), TaoBalance::from(total)))
    }

    /// `TWAP × (1 + MaxPremium)` as a price `n / d`, rounded down; `None` without a TWAP.
    pub fn price_cap(twap: U64F64) -> Option<Price> {
        if twap == U64F64::from_num(0) {
            return None;
        }
        let premium = U64F64::from_num(T::MaxPremium::get().deconstruct())
            .saturating_div(U64F64::from_num(Perbill::one().deconstruct()));
        let cap = twap.saturating_add(twap.saturating_mul(premium));
        let mut d: u32 = 1_000_000_000;
        loop {
            let n = cap.saturating_mul(U64F64::from_num(d)).to_num::<u64>();
            if n <= u64::from(u32::MAX) {
                return Price::new(u32::try_from(n).ok()?, d);
            }
            if d == 1 {
                return None;
            }
            d /= 10;
        }
    }

    fn on_block(now: u32) -> Weight {
        let db = T::DbWeight::get();
        let mut weight = db.reads(3);
        // A new period: turn pending SILT into rounds (a few subnets per block).
        if now.saturating_sub(PeriodStart::<T>::get()) >= T::RoundPeriod::get() || now == 0 {
            PeriodStart::<T>::put(now);
            OpenCursor::<T>::put(Some(BoundedVec::default()));
        }
        let mut budget = T::MaxSubnetsPerBlock::get();
        weight = weight.saturating_add(Self::open_rounds(now, &mut budget));
        weight.saturating_add(Self::tour_rounds(now, budget))
    }

    /// Start rounds for subnets with pending SILT, resuming from `OpenCursor`.
    fn open_rounds(now: u32, budget: &mut u32) -> Weight {
        let Some(cursor) = OpenCursor::<T>::get() else { return Weight::zero() };
        let mut iter = if cursor.is_empty() {
            PendingTotal::<T>::iter()
        } else {
            PendingTotal::<T>::iter_from(cursor.into_inner())
        };
        let mut weight = Weight::zero();
        while *budget > 0 {
            let Some((netuid, bucket, total)) = iter.next() else {
                OpenCursor::<T>::put(None::<BoundedVec<u8, ConstU32<128>>>);
                return weight;
            };
            *budget = budget.saturating_sub(1);
            weight = weight.saturating_add(T::WeightInfo::open_round());
            // Only the collecting bucket opens; a subnet still buying or settling joins the
            // next period.
            if total == 0 || bucket != Collecting::<T>::get(netuid) || Rounds::<T>::contains_key(netuid) {
                continue;
            }
            PendingTotal::<T>::remove(netuid, bucket);
            Collecting::<T>::insert(netuid, 1u8.saturating_sub(bucket));
            let end = now.saturating_add(T::BuyWindow::get());
            Rounds::<T>::insert(
                netuid,
                Round { budget: total, spent: 0, bought: 0, last: now, end, settling: false, bucket },
            );
            Self::deposit_event(Event::RoundStarted { netuid, budget: total, end });
        }
        let raw = iter.last_raw_key().to_vec();
        OpenCursor::<T>::put(Some(BoundedVec::truncate_from(raw)));
        weight
    }

    /// Visit up to `budget` rounds: buy a slice, or settle contributors.
    fn tour_rounds(now: u32, mut budget: u32) -> Weight {
        let db = T::DbWeight::get();
        let mut weight = Weight::zero();
        let cursor = Cursor::<T>::get();
        let mut iter = if cursor.is_empty() {
            Rounds::<T>::iter()
        } else {
            Rounds::<T>::iter_from(cursor.into_inner())
        };
        let mut wrapped = false;
        while budget > 0 {
            let (netuid, round) = match iter.next() {
                Some(x) => x,
                None if !wrapped => {
                    wrapped = true;
                    iter = Rounds::<T>::iter();
                    continue;
                }
                None => break,
            };
            budget = budget.saturating_sub(1);
            weight = weight.saturating_add(if round.settling || now >= round.end {
                Self::settle(netuid, round)
            } else {
                Self::buy_slice(netuid, round, now)
            });
        }
        Cursor::<T>::put(BoundedVec::truncate_from(iter.last_raw_key().to_vec()));
        weight.saturating_add(db.reads_writes(1, 1))
    }

    fn buy_slice(netuid: NetUid, mut round: Round, now: u32) -> Weight {
        let weight = T::SliceWeight::get();
        let remaining = round.budget.saturating_sub(round.spent);
        // Spread what is left evenly over the visits left before `end` (the block that
        // settles): with a visit every `gap` blocks, that is ceil((end - now) / gap) visits,
        // so the last visit before `end` spends everything left.
        let gap = now.saturating_sub(round.last).max(1);
        let visits_left = round.end.saturating_sub(now).div_ceil(gap).max(1);
        let mut slice = remaining / u64::from(visits_left);
        let min = T::Market::min_amount();
        if slice < min {
            slice = min.min(remaining);
        }
        round.last = now;
        let pot = Self::pot();
        let cap = if T::Market::tradable(netuid) { Self::price_cap(T::Market::twap(netuid)) } else { None };
        if let (Some(cap), true) = (cap, slice >= min && slice > 0) {
            let silt_before = u64::from(T::Currency::reducible_balance(&pot, Preservation::Preserve, frame_support::traits::tokens::Fortitude::Polite));
            let alpha_before = u64::from(T::AlphaLedger::free_alpha(&pot, netuid));
            match T::Market::buy(&pot, netuid, slice, cap) {
                Ok(()) => {
                    let silt_after = u64::from(T::Currency::reducible_balance(&pot, Preservation::Preserve, frame_support::traits::tokens::Fortitude::Polite));
                    let alpha_after = u64::from(T::AlphaLedger::free_alpha(&pot, netuid));
                    let spent = silt_before.saturating_sub(silt_after);
                    let got = alpha_after.saturating_sub(alpha_before);
                    round.spent = round.spent.saturating_add(spent);
                    round.bought = round.bought.saturating_add(got);
                    if spent > 0 {
                        Self::deposit_event(Event::Bought { netuid, silt: spent, alpha: got });
                    }
                }
                Err(e) => log::debug!(target: LOG_TARGET, "auto-buy slice on {netuid:?} not placed: {e:?}"),
            }
        }
        Rounds::<T>::insert(netuid, round);
        weight
    }

    /// Pay up to `MaxSettlementsPerBlock` contributors of a finished round: alpha pro rata
    /// to their SILT, and the unspent SILT carried into their next round.
    fn settle(netuid: NetUid, mut round: Round) -> Weight {
        let weight = T::WeightInfo::settle(T::MaxSettlementsPerBlock::get());
        if !round.settling {
            round.settling = true;
            Rounds::<T>::insert(netuid, round);
            Self::deposit_event(Event::RoundSettled {
                netuid,
                spent: round.spent,
                bought: round.bought,
                carried: round.budget.saturating_sub(round.spent),
            });
            return weight;
        }
        let pot = Self::pot();
        let unspent = round.budget.saturating_sub(round.spent);
        let next = Collecting::<T>::get(netuid);
        let batch: Vec<(T::AccountId, u64)> = Pending::<T>::iter_prefix((netuid, round.bucket))
            .take(T::MaxSettlementsPerBlock::get() as usize)
            .collect();
        if batch.is_empty() {
            Rounds::<T>::remove(netuid);
            return weight;
        }
        let mut carried_total = 0u64;
        for (who, contribution) in batch {
            Pending::<T>::remove((netuid, round.bucket, &who));
            let alpha = mul_div(round.bought, contribution, round.budget);
            let carried = mul_div(unspent, contribution, round.budget);
            let mut staked_to = None;
            if alpha > 0 && T::AlphaLedger::withdraw_free(&pot, netuid, AlphaBalance::from(alpha)).is_ok() {
                match T::AlphaLedger::credit_bought(&who, None, netuid, AlphaBalance::from(alpha)) {
                    Ok(h) => staked_to = h,
                    Err(_) => {
                        let _ = T::AlphaLedger::deposit_free(&who, netuid, AlphaBalance::from(alpha));
                    }
                }
            }
            if carried > 0 {
                Pending::<T>::mutate((netuid, next, &who), |p| *p = p.saturating_add(carried));
                carried_total = carried_total.saturating_add(carried);
            }
            Self::deposit_event(Event::Credited { who, netuid, alpha, staked_to, carried });
        }
        PendingTotal::<T>::mutate(netuid, next, |p| *p = p.saturating_add(carried_total));
        weight
    }
}

/// `a × b / c`, rounded down (0 when `c` is 0).
pub fn mul_div(a: u64, b: u64, c: u64) -> u64 {
    if c == 0 {
        return 0;
    }
    u64::try_from(u128::from(a).saturating_mul(u128::from(b)) / u128::from(c)).unwrap_or(u64::MAX)
}

impl<T: Config> pallet_staking::RewardDivert<T::AccountId, TaoBalance> for Pallet<T> {
    fn divert(stash: &T::AccountId, amount: TaoBalance) -> Option<(T::AccountId, TaoBalance)> {
        Pallet::<T>::divert(stash, amount)
    }
}
