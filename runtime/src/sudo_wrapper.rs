use codec::{Decode, DecodeWithMemTracking, Encode};
use frame_support::dispatch::{DispatchInfo, PostDispatchInfo};
use frame_support::traits::IsSubType;
use frame_system::Config;
use pallet_sudo::Call as SudoCall;
use scale_info::TypeInfo;
use sp_runtime::impl_tx_ext_default;
use sp_runtime::traits::{
    AsSystemOriginSigner, DispatchInfoOf, Dispatchable, Implication, TransactionExtension,
    ValidateResult,
};
use sp_runtime::transaction_validity::{InvalidTransaction, TransactionSource};
use sp_std::marker::PhantomData;
use subtensor_macros::freeze_struct;

#[freeze_struct("99dce71278b36b44")]
#[derive(Default, Encode, Decode, DecodeWithMemTracking, Clone, Eq, PartialEq, TypeInfo)]
pub struct SudoTransactionExtension<T: Config + Send + Sync + TypeInfo>(pub PhantomData<T>);

impl<T: Config + Send + Sync + TypeInfo> sp_std::fmt::Debug for SudoTransactionExtension<T> {
    #[cfg(feature = "std")]
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "SudoTransactionExtension",)
    }
    #[cfg(not(feature = "std"))]
    fn fmt(&self, _: &mut core::fmt::Formatter) -> core::fmt::Result {
        Ok(())
    }
}

impl<T: Config + Send + Sync + TypeInfo> SudoTransactionExtension<T> {
    pub fn new() -> Self {
        Self(Default::default())
    }
}

impl<T: Config + Send + Sync + TypeInfo + pallet_sudo::Config<RuntimeCall = crate::RuntimeCall>>
    TransactionExtension<<T as Config>::RuntimeCall> for SudoTransactionExtension<T>
where
    <T as Config>::RuntimeCall: Dispatchable<Info = DispatchInfo, PostInfo = PostDispatchInfo>,
    <T as Config>::RuntimeOrigin: AsSystemOriginSigner<T::AccountId> + Clone,
    <T as Config>::RuntimeCall: IsSubType<SudoCall<T>>,
    <T as Config>::RuntimeCall: sp_std::borrow::Borrow<crate::RuntimeCall>,
{
    const IDENTIFIER: &'static str = "SudoTransactionExtension";

    type Implicit = ();
    type Val = ();
    type Pre = ();

    impl_tx_ext_default!(<T as Config>::RuntimeCall; weight prepare);

    fn validate(
        &self,
        origin: <T as Config>::RuntimeOrigin,
        call: &<T as Config>::RuntimeCall,
        _info: &DispatchInfoOf<<T as Config>::RuntimeCall>,
        _len: usize,
        _self_implicit: Self::Implicit,
        _inherited_implication: &impl Implication,
        source: TransactionSource,
    ) -> ValidateResult<Self::Val, <T as Config>::RuntimeCall> {
        // Ensure the transaction is signed, else we just skip the extension.
        let Some(who) = origin.as_system_origin_signer() else {
            return Ok((Default::default(), (), origin));
        };

        // rc13 (FW-B1, CK-1): a call nobody may make (`npos::always_closed`), directly or in
        // any wrapper (batches, derivatives, proxies, multisigs, the scheduler, sudo), is
        // refused here, in the pool, not at dispatch. Filtered at dispatch only, a fee-free
        // closed call (the weight batches) would still land in a block for nothing.
        let runtime_call: &crate::RuntimeCall = sp_std::borrow::Borrow::borrow(call);
        if crate::npos::contains_closed(runtime_call) {
            return Err(InvalidTransaction::Call.into());
        }
        // rc13 (M1, SH-1): sealed transactions are not part of Silt. The pool refuses a carrier,
        // bare or in any wrapper, and nothing is charged. In a block it is not refused (the
        // carrier tests apply one): it is inert, as nothing unshields it.
        if !matches!(source, TransactionSource::InBlock) && crate::npos::contains_sealed(runtime_call) {
            return Err(InvalidTransaction::Custom(crate::npos::SHIELD_OFF_CODE).into());
        }

        // Check validity of the signer for sudo call
        if let Some(sudo_call) = IsSubType::<pallet_sudo::Call<T>>::is_sub_type(call) {
            // Silt v2: sudo ends at v2 block 2,592,000 (day 90), and never reaches the
            // staking calls that stay closed (silt/NPOS.md 5.5).
            let inner: Option<&crate::RuntimeCall> = match sudo_call {
                pallet_sudo::Call::sudo { call } => Some(&**call),
                pallet_sudo::Call::sudo_unchecked_weight { call, .. } => Some(&**call),
                pallet_sudo::Call::sudo_as { call, .. } => Some(&**call),
                _ => None,
            };
            if !crate::npos::sudo_allowed(inner) {
                return Err(InvalidTransaction::Call.into());
            }
            let sudo_key = pallet_sudo::pallet::Key::<T>::get();

            // No sudo key configured → reject
            let Some(expected_who) = sudo_key else {
                return Err(InvalidTransaction::BadSigner.into());
            };

            // Signer does not match the sudo key → reject
            if *who != expected_who {
                return Err(InvalidTransaction::BadSigner.into());
            }
        }

        Ok((Default::default(), (), origin))
    }
}
