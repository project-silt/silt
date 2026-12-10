//! Permanent, versioned authorization records for mnemonic-derived rotating keys.
//!
//! A runtime must reject legacy signatures and other signature-only authority
//! routes for registered accounts. Registration must precede receiving funds or
//! assigning privileged roles; an arbitrary unregistered AccountId32 hash can
//! also be a valid classical public-key encoding.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub use pallet::*;
pub use subtensor_hashed::{Descriptor, Proof, RegistrationDescriptor, Scheme};
#[cfg(feature = "runtime-benchmarks")]
mod benchmarking;
#[cfg(test)]
mod falcon_tests;
mod mldsa;
#[cfg(test)]
mod mldsa_tests;
#[cfg(test)]
mod tests;
pub mod weights;
pub use mldsa::*;

use codec::{Decode, DecodeWithMemTracking, Encode, MaxEncodedLen};
use frame_support::{
    dispatch::DispatchResult,
    traits::{Currency, ReservableCurrency},
};
use scale_info::TypeInfo;
use sp_runtime::AccountId32;
use weights::WeightInfo;

pub type BalanceOf<T> = <<T as Config>::Currency as Currency<AccountId32>>::Balance;

/// Runtime-specific guard for incompatible roles or preexisting authorization.
/// It must not trust the sponsor to control the newly derived account. For
/// example, reject preexisting authority assignments that would
/// provide a second way to authorize this account. Called transactionally.
pub trait OnRegister {
    fn on_register(
        account: &AccountId32,
        sponsor: &AccountId32,
        descriptor: &Descriptor,
    ) -> DispatchResult;

    /// Validate registration context and preexisting authorities.
    /// A runtime must implement this before enabling ML-DSA.
    fn on_register_mldsa(
        _: &AccountId32,
        _: &AccountId32,
        _: &subtensor_hashed::mldsa::Descriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "MlDsaRegistrationUnsupported",
        ))
    }

    /// Validate the actual derived dispatch/creation context and every existing
    /// control path. Sponsors cannot erase existing privileges to upgrade them.
    fn on_register_derived(
        _: &AccountId32,
        _: &AccountId32,
        _: &DerivedDescriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "DerivedRegistrationUnsupported",
        ))
    }

    /// Verify explicit deposit consent by the authenticated outer signer. The
    /// derived owner must independently authorize registration through its own
    /// dispatch origin; sponsorship never establishes account authority.
    fn on_sponsored_deposit(
        _: &AccountId32,
        _: &AccountId32,
        _: &DerivedDescriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "DerivedSponsorshipUnsupported",
        ))
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark(_: &AccountId32, _: &AccountId32, _: &Descriptor) -> DispatchResult {
        Ok(())
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark_mldsa(
        _: &AccountId32,
        _: &AccountId32,
        _: &subtensor_hashed::mldsa::Descriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "MlDsaBenchmarkUnsupported",
        ))
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark_derived(
        _: &AccountId32,
        _: &AccountId32,
        _: &DerivedDescriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "DerivedBenchmarkUnsupported",
        ))
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark_sponsored(
        _: &AccountId32,
        _: &AccountId32,
        _: &DerivedDescriptor,
    ) -> DispatchResult {
        Err(sp_runtime::DispatchError::Other(
            "DerivedSponsorshipBenchmarkUnsupported",
        ))
    }
}

impl OnRegister for () {
    fn on_register(_: &AccountId32, _: &AccountId32, _: &Descriptor) -> DispatchResult {
        Ok(())
    }
}

#[derive(
    Clone, Debug, PartialEq, Eq, Encode, Decode, DecodeWithMemTracking, TypeInfo, MaxEncodedLen,
)]
pub struct AccountRecord {
    pub descriptor: Descriptor,
    pub generation: u64,
    pub commitment: [u8; 32],
}

/// An in-memory authorization returned only after signature validation. The
/// extension carries it to preparation, which rechecks its state prerequisites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedProof {
    account: AccountId32,
    generation: u64,
    commitment: [u8; 32],
    next_commitment: [u8; 32],
}

#[frame_support::pallet]
#[allow(clippy::expect_used)] // FRAME-generated storage and metadata code.
pub mod pallet {
    use super::*;
    use frame_support::{pallet_prelude::*, transactional};
    use frame_system::pallet_prelude::*;

    #[pallet::config]
    pub trait Config:
        frame_system::Config<AccountId = AccountId32, RuntimeEvent: From<Event<Self>>>
    {
        type Currency: ReservableCurrency<AccountId32>;
        #[pallet::constant]
        type RegistrationDeposit: Get<BalanceOf<Self>>;
        #[pallet::constant]
        type MlDsaRegistrationDeposit: Get<BalanceOf<Self>>;
        #[pallet::constant]
        type DerivedRegistrationDeposit: Get<BalanceOf<Self>>;
        /// Master registration and authorization switch for all hashed and ML-DSA accounts.
        /// Permanent identity and authority protections survive disabling it.
        type Enabled: Get<bool>;
        type OnRegister: OnRegister;
        type WeightInfo: WeightInfo;
    }

    #[pallet::pallet]
    pub struct Pallet<T>(_);

    /// Initial shared registration reserve, supplied by the stable metadata default.
    #[pallet::type_value]
    pub fn DefaultHashedAccountRegistrationDeposit<T: Config>() -> BalanceOf<T> {
        T::RegistrationDeposit::get()
    }

    /// Permanent reserve for each new classical, PQ, or protected derived account.
    /// Changes apply only to future registrations; existing reserves are unchanged.
    #[pallet::storage]
    pub type HashedAccountRegistrationDeposit<T: Config> =
        StorageValue<_, BalanceOf<T>, ValueQuery, DefaultHashedAccountRegistrationDeposit<T>>;

    /// Permanent even when the balance becomes zero; never reset on re-registration.
    #[pallet::storage]
    #[pallet::getter(fn accounts)]
    pub type Accounts<T: Config> = StorageMap<_, Blake2_128Concat, AccountId32, AccountRecord>;

    // Silt: EvmAliases removed with EVM support.

    /// Separate storage preserves every v1 record's encoded representation.
    #[pallet::storage]
    #[pallet::getter(fn mldsa_accounts)]
    pub type MlDsaAccounts<T: Config> =
        StorageMap<_, Blake2_128Concat, AccountId32, MlDsaAccountRecord>;

    /// Immutable protection, including after a pure proxy is killed.
    #[pallet::storage]
    #[pallet::getter(fn derived_authorities)]
    pub type DerivedAuthorities<T: Config> =
        StorageMap<_, Blake2_128Concat, AccountId32, DerivedAuthorityRecord>;

    /// Silt v2 genesis: every account carried over from Silt v1 (silt/V2-MIGRATION.md
    /// section 6). Each gets a permanent legacy ML-DSA record, so it is protected from
    /// ordinary signatures and can be authorized only by its v1 ML-DSA-65 key
    /// (`subtensor_hashed::mldsa::LEGACY_ALGORITHM`).
    #[pallet::genesis_config]
    #[derive(frame_support::DefaultNoBound)]
    pub struct GenesisConfig<T: Config> {
        pub legacy_accounts: alloc::vec::Vec<AccountId32>,
        #[serde(skip)]
        pub _config: core::marker::PhantomData<T>,
    }

    #[pallet::genesis_build]
    impl<T: Config> BuildGenesisConfig for GenesisConfig<T> {
        fn build(&self) {
            for account in &self.legacy_accounts {
                Pallet::<T>::mark_legacy_account(account);
            }
        }
    }

    #[pallet::event]
    #[pallet::generate_deposit(pub(super) fn deposit_event)]
    pub enum Event<T: Config> {
        // Leave removed rotation-event indices 1 and 3 unused.
        #[codec(index = 0)]
        Registered {
            account: AccountId32,
            sponsor: AccountId32,
            deposit: BalanceOf<T>,
        },
        #[codec(index = 2)]
        RegisteredMlDsa {
            account: AccountId32,
            sponsor: AccountId32,
            deposit: BalanceOf<T>,
        },
        #[codec(index = 4)]
        DerivedProtected {
            account: AccountId32,
            sponsor: AccountId32,
            deposit: BalanceOf<T>,
        },
    }

    #[pallet::extra_constants]
    impl<T: Config> Pallet<T> {
        /// Silt: `false`. Only post-quantum accounts can sign transactions: the runtime's
        /// extrinsic check refuses plain sr25519, ed25519 and ecdsa signers and the
        /// classical hashed profiles with `InvalidTransaction::Custom(28)`. Clients read
        /// this to refuse classical signers before submitting (silt/NPOS.md 6.6).
        #[pallet::constant_name(ClassicalSignersAllowed)]
        pub fn classical_signers_allowed() -> bool {
            false
        }

        /// Supported ML-DSA profiles: registered rotating and registration-free fixed.
        #[pallet::constant_name(MldsaAccountProfiles)]
        pub fn mldsa_account_profiles() -> [u8; 2] {
            [
                subtensor_hashed::mldsa::ALGORITHM,
                subtensor_hashed::mldsa::FIXED_ALGORITHM,
            ]
        }

        /// Rotating and registration-free Falcon profiles, grouped by degree.
        #[pallet::constant_name(FalconAccountProfiles)]
        pub fn falcon_account_profiles() -> [u8; 4] {
            [
                subtensor_hashed::falcon::ALGORITHM_512,
                subtensor_hashed::falcon::FIXED_ALGORITHM_512,
                subtensor_hashed::falcon::ALGORITHM_1024,
                subtensor_hashed::falcon::FIXED_ALGORITHM_1024,
            ]
        }
    }

    #[pallet::error]
    pub enum Error<T> {
        /// Hashed account registration or authorization is disabled in this runtime.
        Disabled,
        /// The descriptor version, scheme, or initial commitment is unsupported.
        UnsupportedDescriptor,
        /// The derived account is already registered with a different descriptor.
        DescriptorMismatch,
        /// Register the hashed account before submitting its authorization proof.
        NotRegistered,
        /// The proof does not use the account's currently active key generation.
        WrongGeneration,
        /// The revealed public key does not match the active key commitment.
        WrongCommitment,
        /// The next commitment must obey the immutable account rotation policy.
        InvalidNextCommitment,
        /// The key generation counter cannot advance any further.
        GenerationExhausted,
        /// The signature does not authorize this account and complete transaction.
        InvalidSignature,
        /// A different permanent authentication kind already owns this identity.
        AuthenticationKindConflict,
        /// A derived descriptor is invalid or its dependencies are not protected.
        InvalidDerivedAuthority,
        /// The derived authority graph exceeds a deterministic runtime bound.
        DerivedAuthorityTooComplex,
        /// The current registration reserve exceeds the sponsor's approved maximum.
        RegistrationDepositTooHigh,
    }

    #[pallet::call]
    impl<T: Config> Pallet<T> {
        /// Bind an account to its hidden initial key for the selected scheme.
        /// Anyone may sponsor the permanent deposit without gaining authority.
        /// Idempotent registration never changes an existing authorization.
        #[pallet::call_index(0)]
        #[pallet::weight((match descriptor {
            RegistrationDescriptor::Classical(_) => T::WeightInfo::register(),
            RegistrationDescriptor::MlDsa65(_) => T::WeightInfo::register_mldsa65(),
            RegistrationDescriptor::Falcon(_) => T::WeightInfo::register_falcon(),
        }).saturating_add(T::DbWeight::get().reads(1)))]
        #[transactional]
        pub fn register(
            origin: OriginFor<T>,
            descriptor: RegistrationDescriptor,
        ) -> DispatchResult {
            let sponsor = ensure_signed(origin)?;
            match descriptor {
                RegistrationDescriptor::Classical(descriptor) => {
                    Self::do_register_classical(&sponsor, descriptor)
                }
                RegistrationDescriptor::MlDsa65(descriptor) => {
                    ensure!(
                        subtensor_hashed::mldsa::is_account_profile(descriptor.algorithm),
                        Error::<T>::UnsupportedDescriptor
                    );
                    Self::do_register_mldsa(&sponsor, descriptor)
                }
                RegistrationDescriptor::Falcon(descriptor) => {
                    ensure!(
                        subtensor_hashed::falcon::is_account_profile(descriptor.algorithm),
                        Error::<T>::UnsupportedDescriptor
                    );
                    Self::do_register_mldsa(&sponsor, descriptor)
                }
            }
        }

        /// Check a recipient's registration without reserving funds or creating
        /// an account. An atomic payment must fail if a reorg removed its setup.
        #[pallet::call_index(1)]
        #[pallet::weight(match descriptor {
            RegistrationDescriptor::Classical(_) => T::WeightInfo::check_registered(),
            RegistrationDescriptor::MlDsa65(_) => T::WeightInfo::check_registered_mldsa65(),
            RegistrationDescriptor::Falcon(_) => T::WeightInfo::check_registered_falcon(),
        })]
        pub fn check_registered(
            origin: OriginFor<T>,
            descriptor: RegistrationDescriptor,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            match descriptor {
                RegistrationDescriptor::Classical(descriptor) => {
                    Self::do_check_registered_classical(descriptor)
                }
                RegistrationDescriptor::MlDsa65(descriptor) => {
                    ensure!(
                        subtensor_hashed::mldsa::is_account_profile(descriptor.algorithm),
                        Error::<T>::UnsupportedDescriptor
                    );
                    Self::do_check_registered_mldsa65(descriptor)
                }
                RegistrationDescriptor::Falcon(descriptor) => {
                    ensure!(
                        subtensor_hashed::falcon::is_account_profile(descriptor.algorithm),
                        Error::<T>::UnsupportedDescriptor
                    );
                    Self::do_check_registered_mldsa65(descriptor)
                }
            }
        }

        #[pallet::call_index(2)]
        #[pallet::weight(T::WeightInfo::register_derived().saturating_add(T::DbWeight::get().reads(1)))]
        #[transactional]
        pub fn register_derived(
            origin: OriginFor<T>,
            descriptor: DerivedDescriptor,
        ) -> DispatchResult {
            let sponsor = ensure_signed(origin)?;
            Self::register_derived_with_sponsor(&sponsor, descriptor)
        }

        /// Register through the derived account's own authority while an
        /// explicitly consenting outer signer pays the permanent deposit.
        #[pallet::call_index(3)]
        #[pallet::weight(T::WeightInfo::register_derived_sponsored().saturating_add(T::DbWeight::get().reads(1)))]
        #[transactional]
        pub fn register_derived_sponsored(
            origin: OriginFor<T>,
            descriptor: DerivedDescriptor,
            deposit_payer: AccountId32,
        ) -> DispatchResult {
            let owner = ensure_signed(origin)?;
            ensure!(
                owner == descriptor.account_id(),
                Error::<T>::InvalidDerivedAuthority
            );
            Self::register_derived_with_authorization(&owner, &deposit_payer, descriptor)
        }

        #[pallet::call_index(4)]
        #[pallet::weight(T::WeightInfo::check_derived())]
        pub fn check_derived(
            origin: OriginFor<T>,
            descriptor: DerivedDescriptor,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let account = descriptor.account_id();
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            let record = DerivedAuthorities::<T>::get(account).ok_or(Error::<T>::NotRegistered)?;
            ensure!(
                record.descriptor == descriptor,
                Error::<T>::DescriptorMismatch
            );
            Ok(())
        }

        /// Reject an atomic registration batch if its approved reserve is stale.
        /// This read-only guard remains available while registration is disabled.
        #[pallet::call_index(5)]
        #[pallet::weight(T::WeightInfo::check_registration_deposit().saturating_add(T::DbWeight::get().reads(1)))]
        pub fn check_registration_deposit(
            origin: OriginFor<T>,
            max_deposit: BalanceOf<T>,
        ) -> DispatchResult {
            ensure_signed(origin)?;
            let deposit = HashedAccountRegistrationDeposit::<T>::get();
            ensure!(
                deposit <= max_deposit,
                Error::<T>::RegistrationDepositTooHigh
            );
            Ok(())
        }
    }

    impl<T: Config> Pallet<T> {
        fn do_register_classical(sponsor: &AccountId32, descriptor: Descriptor) -> DispatchResult {
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            ensure!(descriptor.is_supported(), Error::<T>::UnsupportedDescriptor);
            let account = AccountId32::new(subtensor_hashed::account_id(&descriptor));
            if let Some(record) = Accounts::<T>::get(&account) {
                ensure!(
                    record.descriptor == descriptor,
                    Error::<T>::DescriptorMismatch
                );
                return Ok(());
            }
            ensure!(
                !MlDsaAccounts::<T>::contains_key(&account)
                    && !DerivedAuthorities::<T>::contains_key(&account),
                Error::<T>::AuthenticationKindConflict
            );
            T::OnRegister::on_register(&account, sponsor, &descriptor)?;
            let deposit = HashedAccountRegistrationDeposit::<T>::get();
            T::Currency::reserve(sponsor, deposit)?;
            frame_system::Pallet::<T>::inc_providers(&account);
            // Keep the account nonce nonzero; key generation remains independent
            // of that nonce.
            if frame_system::Pallet::<T>::account_nonce(&account) == Default::default() {
                frame_system::Pallet::<T>::inc_account_nonce(&account);
            }
            Accounts::<T>::insert(
                &account,
                AccountRecord {
                    descriptor,
                    generation: 0,
                    commitment: descriptor.initial_commitment,
                },
            );
            Self::deposit_event(Event::Registered {
                account,
                sponsor: sponsor.clone(),
                deposit,
            });
            Ok(())
        }

        fn do_check_registered_classical(descriptor: Descriptor) -> DispatchResult {
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            ensure!(descriptor.is_supported(), Error::<T>::UnsupportedDescriptor);
            let account = AccountId32::new(subtensor_hashed::account_id(&descriptor));
            let record = Accounts::<T>::get(account).ok_or(Error::<T>::NotRegistered)?;
            ensure!(
                record.descriptor == descriptor,
                Error::<T>::DescriptorMismatch
            );
            Ok(())
        }

        fn do_check_registered_mldsa65(
            descriptor: subtensor_hashed::mldsa::Descriptor,
        ) -> DispatchResult {
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            ensure!(descriptor.is_supported(), Error::<T>::UnsupportedDescriptor);
            let account = AccountId32::new(subtensor_hashed::mldsa::account_id(&descriptor));
            let record = MlDsaAccounts::<T>::get(account).ok_or(Error::<T>::NotRegistered)?;
            ensure!(
                record.descriptor == descriptor,
                Error::<T>::DescriptorMismatch
            );
            Ok(())
        }

        pub fn is_registered(account: &AccountId32) -> bool {
            Accounts::<T>::contains_key(account)
        }

        /// Read-only transaction validation. This never advances the key.
        /// Check the already authenticated v4 signer against the hidden commitment.
        pub fn check_authorization(
            account: &AccountId32,
            scheme: Scheme,
            public_key: &[u8; 32],
            generation: u64,
            next_commitment: [u8; 32],
        ) -> Result<ValidatedProof, DispatchError> {
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            let record = Accounts::<T>::get(account).ok_or(Error::<T>::NotRegistered)?;
            ensure!(
                record.descriptor.is_supported() && record.descriptor.scheme == scheme,
                Error::<T>::UnsupportedDescriptor
            );
            ensure!(
                record.generation != u64::MAX,
                Error::<T>::GenerationExhausted
            );
            ensure!(record.generation == generation, Error::<T>::WrongGeneration);
            ensure!(
                record.commitment == subtensor_hashed::key_commitment(scheme, public_key),
                Error::<T>::WrongCommitment
            );
            ensure!(
                next_commitment != [0; 32] && next_commitment != record.commitment,
                Error::<T>::InvalidNextCommitment
            );
            Ok(ValidatedProof {
                account: account.clone(),
                generation,
                commitment: record.commitment,
                next_commitment,
            })
        }

        /// Called by the authorization extension in `prepare`, after all
        /// validation succeeds and before dispatch. The advance must remain
        /// consumed if the inner call fails. Never call from the inner call's
        /// transactional scope, and never roll it back in post-dispatch.
        pub fn advance(validated: &ValidatedProof) -> DispatchResult {
            ensure!(T::Enabled::get(), Error::<T>::Disabled);
            let generation = validated
                .generation
                .checked_add(1)
                .ok_or(Error::<T>::GenerationExhausted)?;
            Accounts::<T>::try_mutate(&validated.account, |maybe_record| -> DispatchResult {
                let record = maybe_record.as_mut().ok_or(Error::<T>::NotRegistered)?;
                ensure!(
                    record.generation == validated.generation,
                    Error::<T>::WrongGeneration
                );
                ensure!(
                    record.commitment == validated.commitment,
                    Error::<T>::WrongCommitment
                );
                record.generation = generation;
                record.commitment = validated.next_commitment;
                Ok(())
            })?;
            Ok(())
        }
    }
}
