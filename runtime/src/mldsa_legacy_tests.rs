//! Silt v1 ("legacy") ML-DSA-65 accounts carried over by the v2 genesis
//! (silt/V2-MIGRATION.md section 6).
use super::*;
use frame_support::{assert_ok, traits::BuildGenesisConfig};
use pallet_hashed_accounts::{AuthenticationKind, MlDsaAccounts};
use sp_runtime::traits::TransactionExtension;
use subtensor_hashed::mldsa;

struct V1Wallet {
    seed: [u8; 32],
    account: AccountId,
}

impl V1Wallet {
    fn new(identity: u8) -> Self {
        let seed = [identity; 32];
        let public_key = mldsa::public_key_from_seed(&seed).unwrap();
        Self {
            seed,
            account: AccountId::new(mldsa::legacy_account_id(&public_key)),
        }
    }

    fn header(&self, algorithm: u8) -> mldsa::Header {
        let public_key = mldsa::public_key_from_seed(&self.seed).unwrap();
        mldsa::Header {
            account: *self.account.as_ref(),
            version: mldsa::VERSION,
            algorithm,
            generation: 0,
            public_key,
            next_commitment: mldsa::commitment(&public_key),
        }
    }

    fn envelope(
        &self,
        call: RuntimeCall,
        address: mldsa::SignerAddress,
        nonce: u32,
    ) -> UncheckedExtrinsic {
        UncheckedExtrinsic::new_signed(
            call,
            Address::Raw(address.encode()),
            Signature::Ed25519(sp_core::ed25519::Signature::from_raw(
                mldsa::CARRIER_SIGNATURE,
            )),
            extra(nonce),
        )
    }

    fn sign(&self, call: RuntimeCall) -> UncheckedExtrinsic {
        let nonce = System::account_nonce(&self.account);
        let extra = extra(nonce);
        let payload = (&call, &extra, extra.implicit().unwrap()).encode();
        let address = self
            .header(mldsa::LEGACY_ALGORITHM)
            .sign(&self.seed, &payload, &[0; 32])
            .unwrap();
        self.envelope(call, address, nonce)
    }
}

fn setup(accounts: Vec<AccountId>) {
    System::set_block_number(1);
    pallet_admin_utils::HashedAccountsEnabled::<Runtime>::put(true);
    hashed_auth::TestVerificationWeight::set(Weight::from_parts(10_000_000, 0));
    pallet_hashed_accounts::GenesisConfig::<Runtime> {
        legacy_accounts: accounts,
        _config: Default::default(),
    }
    .build();
}

fn fund(account: &AccountId) {
    let _ = Balances::make_free_balance_be(account, TaoBalance::new(1_000_000_000_000));
}

fn transfer(destination: &AccountId, amount: u64) -> RuntimeCall {
    RuntimeCall::Balances(BalancesCall::transfer_keep_alive {
        dest: destination.clone().into(),
        value: TaoBalance::new(amount),
    })
}

#[test]
fn migrated_v1_account_spends_with_its_v1_key() {
    ext().execute_with(|| {
        let wallet = V1Wallet::new(90);
        setup(vec![wallet.account.clone()]);
        fund(&wallet.account);
        assert_eq!(
            HashedAccounts::authentication_kind(&wallet.account),
            AuthenticationKind::MlDsa
        );
        // Genesis retains the account and starts its nonce at 1.
        assert_eq!(System::account_nonce(&wallet.account), 1);
        let destination = AccountId::new([91; 32]);
        let tx = wallet.sign(transfer(&destination, 1_000_000_000));
        let encoded = tx.encode();
        assert_eq!(UncheckedExtrinsic::decode(&mut &encoded[..]).unwrap(), tx);
        assert!(tx.clone().check(&ChainContext::default()).is_ok());
        assert_ok!(Executive::apply_extrinsic(tx.clone()).unwrap());
        assert_eq!(
            Balances::free_balance(&destination),
            TaoBalance::new(1_000_000_000)
        );
        assert_eq!(System::account_nonce(&wallet.account), 2);
        // No replay; the next transaction uses the next nonce.
        assert!(Executive::apply_extrinsic(tx).is_err());
        assert_ok!(Executive::apply_extrinsic(wallet.sign(call())).unwrap());
        assert_eq!(System::account_nonce(&wallet.account), 3);
        // The record is unchanged: legacy authority never rotates.
        assert_eq!(
            MlDsaAccounts::<Runtime>::get(&wallet.account),
            Some(HashedAccounts::legacy_record(&wallet.account))
        );
    });
}

#[test]
fn v1_key_of_an_account_not_carried_over_is_refused() {
    ext().execute_with(|| {
        let wallet = V1Wallet::new(92);
        setup(vec![]);
        fund(&wallet.account);
        let tx = wallet.sign(transfer(&AccountId::new([93; 32]), 1));
        assert!(tx.clone().check(&ChainContext::default()).is_err());
        assert!(Executive::apply_extrinsic(tx).is_err());
    });
}

#[test]
fn legacy_signature_does_not_carry_across_profiles_or_contexts() {
    ext().execute_with(|| {
        let wallet = V1Wallet::new(94);
        setup(vec![wallet.account.clone()]);
        fund(&wallet.account);
        let call = transfer(&AccountId::new([95; 32]), 1_000_000_000);
        let nonce = System::account_nonce(&wallet.account);
        let extra = extra(nonce);
        let payload = (&call, &extra, extra.implicit().unwrap()).encode();
        let good = wallet
            .header(mldsa::LEGACY_ALGORITHM)
            .sign(&wallet.seed, &payload, &[0; 32])
            .unwrap();
        // The same signature relabelled as the native fixed profile.
        let mut relabelled = good.clone();
        relabelled.algorithm = mldsa::FIXED_ALGORITHM;
        assert!(
            wallet
                .envelope(call.clone(), relabelled, nonce)
                .check(&ChainContext::default())
                .is_err()
        );
        // The same transcript signed under the native transaction context.
        let mut transcript = mldsa::TRANSACTION_DOMAIN.to_vec();
        wallet
            .header(mldsa::LEGACY_ALGORITHM)
            .encode_to(&mut transcript);
        transcript.extend_from_slice(&payload);
        let mut wrong_context = good.clone();
        wrong_context.signature = mldsa::sign_message(
            &wallet.seed,
            &transcript,
            mldsa::TRANSACTION_CONTEXT,
            &[0; 32],
        )
        .unwrap();
        assert!(
            wallet
                .envelope(call.clone(), wrong_context, nonce)
                .check(&ChainContext::default())
                .is_err()
        );
        // Another key claiming the account.
        let other = V1Wallet::new(96);
        let mut wrong_key = other
            .header(mldsa::LEGACY_ALGORITHM)
            .sign(&other.seed, &payload, &[0; 32])
            .unwrap();
        wrong_key.account = *wallet.account.as_ref();
        assert!(
            wallet
                .envelope(call.clone(), wrong_key, nonce)
                .check(&ChainContext::default())
                .is_err()
        );
        // The genuine one still works.
        assert_ok!(Executive::apply_extrinsic(wallet.envelope(call, good, nonce)).unwrap());
    });
}

#[test]
fn ordinary_signatures_cannot_act_for_a_migrated_account() {
    ext().execute_with(|| {
        // Mark an sr25519 public key as a migrated account (a v1 ID that happens to be a
        // valid curve point): its ordinary signature must be refused from then on.
        let key = pair(97);
        let who = AccountId::from(key.public());
        fund(&who);
        setup(vec![who.clone()]);
        let tx = legacy(&key, call());
        assert!(Executive::apply_extrinsic(tx).is_err());
    });
}

#[test]
fn migrated_v1_account_bonds_and_validates_with_its_v1_key() {
    // Silt v2 (NPOS.md 5.6): a migrated v1 account, signing through the legacy signer, can
    // bond the 1,000 SILT minimum and declare itself a validator.
    ext().execute_with(|| {
        let wallet = V1Wallet::new(98);
        setup(vec![wallet.account.clone()]);
        let _ = Balances::make_free_balance_be(&wallet.account, TaoBalance::new(2_000_000_000_000));
        let bond = RuntimeCall::Staking(pallet_staking::Call::bond {
            value: 1_000_000_000_000u64.into(),
            payee: pallet_staking::RewardDestination::Stash,
        });
        assert_ok!(Executive::apply_extrinsic(wallet.sign(bond)).unwrap());
        let validate = RuntimeCall::Staking(pallet_staking::Call::validate {
            prefs: pallet_staking::ValidatorPrefs::default(),
        });
        assert_ok!(Executive::apply_extrinsic(wallet.sign(validate)).unwrap());
        assert!(pallet_staking::Validators::<Runtime>::contains_key(&wallet.account));
    });
}
