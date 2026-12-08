use super::*;
use crate::coinbase::tao::CreditOf;
use frame_support::traits::Imbalance;

impl<T: Config> Pallet<T> {
    /// Mints this block's SILT emission: `subsidy(silt_height)` from the block-height
    /// halving schedule ([`crate::coinbase::halving`]), clipped so [`SiltMinted`] never
    /// exceeds `issued_through(silt_height)` or the 21M cap. The minted amount is added to
    /// [`SiltMinted`], which burns never lower.
    pub fn get_block_emission() -> CreditOf<T> {
        let silt = Self::silt_block_subsidy();
        if silt == 0 {
            return CreditOf::<T>::zero();
        }
        let credit = Self::mint_tao(silt.into());
        let minted: u64 = credit.peek().into();
        SiltMinted::<T>::mutate(|total| *total = total.saturating_add(minted));
        credit
    }

    /// This block's SILT emission (no minting). Silt: by block height, not by issuance.
    pub fn calculate_block_emission() -> Result<TaoBalance, &'static str> {
        Ok(Self::silt_block_subsidy().into())
    }
}
