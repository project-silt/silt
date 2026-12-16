//! L2-3 (W7): a `set_commitment` with `ResetBondsFlag` resets no bonds, not when it is
//! applied, not in the next block's hooks, and not through the next epoch. The epoch itself
//! updates bonds from weights, so after it the bonds are compared with the same chain
//! without the commitment: they must be byte-identical.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::arithmetic_side_effects)]

use codec::Encode;
use frame_support::traits::Hooks;
use frame_support::weights::Weight;
use node_subtensor_runtime::{
    BuildStorage, Executive, Header, Runtime, RuntimeCall, RuntimeGenesisConfig, SubtensorModule,
    System, TxExtension, check_mortality, check_nonce, check_nonzero_sender, sudo_wrapper,
    transaction_payment_wrapper,
};
use sp_runtime::generic::Era;
use sp_runtime::traits::Header as _;
use subtensor_runtime_common::{AlphaBalance, NetUid, NetUidStorageIndex, TaoBalance};

#[path = "support/pq_signer.rs"]
mod pq_signer;
use pq_signer::PqKey;

const HOTKEYS: u16 = 8;

fn netuid() -> NetUid {
    NetUid::from(1)
}

fn hotkey(i: u16) -> PqKey {
    PqKey::new(100 + i as u8)
}

fn extra(nonce: u32) -> TxExtension {
    (
        (
            check_nonzero_sender::CheckNonZeroSender::new(),
            frame_system::CheckSpecVersion::new(),
            frame_system::CheckTxVersion::new(),
            frame_system::CheckGenesis::new(),
            check_mortality::CheckMortality::from(Era::Immortal),
            check_nonce::CheckNonce::from(nonce),
            frame_system::CheckWeight::new(),
        ),
        (
            transaction_payment_wrapper::ChargeTransactionPaymentWrapper::new(TaoBalance::new(0)),
            sudo_wrapper::SudoTransactionExtension::new(),
            pallet_shield::CheckShieldedTxValidity::new(),
            pallet_subtensor::SubtensorTransactionExtension::new(),
            pallet_drand::drand_priority::DrandPriority::new(),
        ),
        frame_metadata_hash_extension::CheckMetadataHash::new(false),
    )
}

fn bonds(index: NetUidStorageIndex) -> Vec<u8> {
    let mut rows: Vec<_> = pallet_subtensor::Bonds::<Runtime>::iter_prefix(index).collect();
    rows.sort();
    rows.encode()
}

/// Bonds after (applying the commitment, the next block's hooks, the next epoch).
fn run(commit: bool) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut ext: sp_io::TestExternalities =
        RuntimeGenesisConfig::default().build_storage().unwrap().into();
    let mut out = Default::default();
    ext.execute_with(|| {
        frame_system::LastRuntimeUpgrade::<Runtime>::put(frame_system::LastRuntimeUpgradeInfo::from(
            node_subtensor_runtime::VERSION,
        ));
        System::set_block_number(1);
        SubtensorModule::init_new_network(netuid(), 360);
        SubtensorModule::set_bonds_reset(netuid(), true);
        for i in 0..HOTKEYS {
            SubtensorModule::append_neuron(netuid(), &hotkey(i).account(), 0);
        }
        let index = SubtensorModule::get_mechanism_storage_index(netuid(), 0u8.into());
        for i in 0..HOTKEYS {
            pallet_subtensor::Bonds::<Runtime>::insert(index, i, vec![(0u16, 7u16), (i, 9u16)]);
        }
        let before = bonds(index);

        if commit {
            let call = RuntimeCall::Commitments(pallet_commitments::Call::set_commitment {
                netuid: netuid(),
                info: Box::new(pallet_commitments::CommitmentInfo {
                    fields: vec![pallet_commitments::Data::ResetBondsFlag].try_into().unwrap(),
                }),
            });
            let k = hotkey(0);
            let xt = k.sign(call, extra(System::account_nonce(k.account())));
            assert!(matches!(Executive::apply_extrinsic(xt), Ok(Ok(()))));
        }
        let applied = bonds(index);

        // The next block's hooks (every pallet's on_initialize, then the commitments'
        // on_idle and on_finalize).
        let header = Header::new(2, Default::default(), Default::default(), System::parent_hash(), Default::default());
        Executive::initialize_block(&header);
        <pallet_commitments::Pallet<Runtime> as Hooks<u32>>::on_idle(2, Weight::MAX);
        <pallet_commitments::Pallet<Runtime> as Hooks<u32>>::on_finalize(2);
        let hooked = bonds(index);

        // The next epoch.
        let _ = SubtensorModule::epoch(netuid(), AlphaBalance::from(1_000_000_000u64));
        let epoch = bonds(index);
        out = (before, applied, hooked, epoch);
    });
    out
}

#[test]
fn l23_a_reset_bonds_commitment_leaves_bonds_byte_identical_through_hook_and_epoch() {
    let (before, applied, hooked, epoch) = run(true);
    assert_eq!(applied, before, "after the commitment");
    assert_eq!(hooked, before, "after the next block's hooks");
    let (c_before, _, c_hooked, c_epoch) = run(false);
    assert_eq!(c_before, before);
    assert_eq!(c_hooked, hooked);
    assert_eq!(epoch, c_epoch, "after the next epoch, against the same chain without the commitment");
}
