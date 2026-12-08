// The MIT License (MIT)
// Copyright © 2023 Yuma Rao

// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
// documentation files (the “Software”), to deal in the Software without restriction, including without limitation
// the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software,
// and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

// The above copyright notice and this permission notice shall be included in all copies or substantial portions of
// the Software.

// THE SOFTWARE IS PROVIDED “AS IS”, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
// THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
// THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
// DEALINGS IN THE SOFTWARE.

use super::*;
use subtensor_runtime_common::{NetUid, TaoBalance, Token};
impl<T: Config> Pallet<T> {
    // Silt: root registration and root validator helpers removed with root.

    /// Silt: the SILT burned to register a subnet.
    ///
    /// The cost starts at 1 SILT (`NETWORK_BURN_FLOOR`) and doubles with each registration.
    /// Between registrations it decays linearly from twice the last burn back to the floor
    /// over `NetworkBurnDecayInterval` blocks:
    ///
    /// `cost = max(floor, peak - (peak - floor) * elapsed / interval)`, `peak = 2 * last_burn`.
    ///
    /// Before the first registration (no last-registration block) the cost is the floor. An
    /// interval of 0 means the cost is back at the floor one block after a registration.
    pub fn get_network_burn_cost() -> TaoBalance {
        let floor: u128 = NETWORK_BURN_FLOOR as u128;
        let last_block = Self::get_network_last_registered_block();
        if last_block == 0 {
            return NETWORK_BURN_FLOOR.into();
        }
        let last_burn: u128 = NetworkLastBurnCost::<T>::get().to_u64() as u128;
        let peak: u128 = last_burn.saturating_mul(2).max(floor);
        let elapsed: u128 = Self::get_current_block_as_u64().saturating_sub(last_block) as u128;
        let interval: u128 = NetworkBurnDecayInterval::<T>::get() as u128;
        let cost = if elapsed == 0 {
            peak
        } else if elapsed >= interval {
            floor
        } else {
            let decay = peak
                .saturating_sub(floor)
                .saturating_mul(elapsed)
                .checked_div(interval)
                .unwrap_or(0);
            peak.saturating_sub(decay).max(floor)
        };
        TaoBalance::from(u64::try_from(cost).unwrap_or(u64::MAX))
    }

    pub fn get_network_registered_block(netuid: NetUid) -> u64 {
        NetworkRegisteredAt::<T>::get(netuid)
    }
    pub fn get_registered_subnet_counter(netuid: NetUid) -> u64 {
        RegisteredSubnetCounter::<T>::get(netuid)
    }
    pub fn set_start_call_delay(delay: u64) {
        StartCallDelay::<T>::set(delay);
        Self::deposit_event(Event::StartCallDelaySet(delay));
    }
    pub fn set_network_last_burn(burn: TaoBalance) {
        NetworkLastBurnCost::<T>::set(burn);
    }
    pub fn get_network_last_burn() -> TaoBalance {
        NetworkLastBurnCost::<T>::get()
    }
    pub fn get_network_last_registered_block() -> u64 {
        Self::get_rate_limited_last_block(&RateLimitKey::NetworkLastRegistered)
    }
    pub fn set_network_last_registered_block(block: u64) {
        Self::set_rate_limited_last_block(&RateLimitKey::NetworkLastRegistered, block);
    }
    pub fn set_network_burn_decay_interval(interval: u64) {
        NetworkBurnDecayInterval::<T>::set(interval);
        Self::deposit_event(Event::NetworkLockCostReductionIntervalSet(interval));
    }
    pub fn get_network_burn_decay_interval() -> u64 {
        NetworkBurnDecayInterval::<T>::get()
    }
    pub fn get_rate_limited_last_block(rate_limit_key: &RateLimitKey<T::AccountId>) -> u64 {
        LastRateLimitedBlock::<T>::get(rate_limit_key)
    }
    pub fn set_rate_limited_last_block(rate_limit_key: &RateLimitKey<T::AccountId>, block: u64) {
        LastRateLimitedBlock::<T>::insert(rate_limit_key, block);
    }
    pub fn remove_rate_limited_last_block(rate_limit_key: &RateLimitKey<T::AccountId>) {
        LastRateLimitedBlock::<T>::remove(rate_limit_key);
    }
    // Silt: `get_network_to_prune` removed. Subnets are never pruned.
}
