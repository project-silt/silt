//! Read the last epoch at the requested block, attributing work to its stake owner.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Encode, Decode, TypeInfo, Serialize)]
pub struct Income {
    pub through: u32,
    pub scheduled: u64,
    pub issued: u64,
    pub owner_reward: u64,
    pub burned: u64,
    pub participant_total: u64,
    pub miner_income: u64,
}

pub fn read(asset: &AssetId, account: &Account) -> Option<Income> {
    let receipt = state(asset)?.last?;
    let mut participant_total = 0u64;
    let mut miner_income = 0u64;
    for (operator, mined, dividend) in receipt.payouts {
        participant_total = participant_total.checked_add(mined)?.checked_add(dividend)?;
        // This is the same immutable coldkey used by delegation::credit_miner_reward,
        // including after hotkey retirement and when it stakes with another validator.
        if mined > 0 && operator_roles(asset, &operator).0 == *account {
            miner_income = miner_income.checked_add(mined)?;
        }
    }
    Some(Income {
        through: receipt.through,
        scheduled: receipt.scheduled,
        issued: receipt.issued,
        owner_reward: receipt.owner_reward,
        burned: LastBurn::get(asset),
        participant_total,
        miner_income,
    })
}
