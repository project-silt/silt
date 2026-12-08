use crate as pallet_shield;
use stp_shield::MLKEM768_ENC_KEY_LEN;

use codec::Decode;
use frame_support::pallet_prelude::DispatchError;
use frame_support::traits::ConstU64;
use frame_support::{BoundedVec, construct_runtime, derive_impl};
use sp_runtime::{BuildStorage, generic, testing::TestSignature};
use std::cell::RefCell;
use stp_shield::ShieldEncKey;

pub type Block = frame_system::mocking::MockBlock<Test>;

pub type DecodableExtrinsic = generic::UncheckedExtrinsic<u64, RuntimeCall, TestSignature, ()>;
pub type DecodableBlock =
    generic::Block<generic::Header<u64, sp_runtime::traits::BlakeTwo256>, DecodableExtrinsic>;

construct_runtime!(
    pub enum Test {
        System: frame_system = 0,
        Timestamp: pallet_timestamp = 1,
        MevShield: pallet_shield = 3,
        Utility: pallet_subtensor_utility = 4,
    }
);

const SLOT_DURATION: u64 = 6000;


#[derive_impl(frame_system::config_preludes::TestDefaultConfig)]
impl frame_system::Config for Test {
    type Block = Block;
}

impl pallet_timestamp::Config for Test {
    type Moment = u64;
    type OnTimestampSet = ();
    type MinimumPeriod = ConstU64<{ SLOT_DURATION / 2 }>;
    type WeightInfo = ();
}

impl pallet_subtensor_utility::Config for Test {
    type SafeDerivationWeight = ();
    type DerivedAccountPolicy = ();
    type RuntimeCall = RuntimeCall;
    type PalletsOrigin = OriginCaller;
    type WeightInfo = ();
}

thread_local! {
    static MOCK_CURRENT: RefCell<Option<AuthorId>> = const { RefCell::new(None) };
    static MOCK_NEXT_NEXT: RefCell<Option<Option<AuthorId>>> = const { RefCell::new(None) };
}

pub struct MockFindAuthors;

impl pallet_shield::FindAuthors<Test> for MockFindAuthors {
    fn find_current_author() -> Option<AuthorId> {
        MOCK_CURRENT.with(|c| *c.borrow())
    }

    fn find_next_next_author() -> Option<AuthorId> {
        MOCK_NEXT_NEXT.with(|n| *n.borrow()).flatten()
    }

    #[cfg(feature = "runtime-benchmarks")]
    fn setup_benchmark_authors() -> Option<(AuthorId, AuthorId)> {
        set_authors(Some(author(1)), Some(author(3)));
        Some((author(1), author(3)))
    }
}

/// Mock decryptor that just decodes the bytes without decryption.
pub struct MockDecryptor;

impl pallet_shield::ExtrinsicDecryptor<RuntimeCall> for MockDecryptor {
    fn decrypt(data: &[u8]) -> Result<RuntimeCall, DispatchError> {
        RuntimeCall::decode(&mut &data[..]).map_err(|_| DispatchError::Other("decode failed"))
    }
}

impl pallet_shield::Config for Test {
    type AuthorityId = AuthorId;
    type FindAuthors = MockFindAuthors;
    type RuntimeCall = RuntimeCall;
    type ExtrinsicDecryptor = MockDecryptor;
    type WeightInfo = ();
}

pub fn new_test_ext() -> sp_io::TestExternalities {
    let mut ext: sp_io::TestExternalities = RuntimeGenesisConfig::default()
        .build_storage()
        .expect("valid genesis")
        .into();
    ext.register_extension(sp_keystore::KeystoreExt::new(
        sp_keystore::testing::MemoryKeystore::new(),
    ));
    ext
}

pub fn valid_pk() -> ShieldEncKey {
    BoundedVec::truncate_from(vec![0x42; MLKEM768_ENC_KEY_LEN])
}

pub fn valid_pk_b() -> ShieldEncKey {
    BoundedVec::truncate_from(vec![0x99; MLKEM768_ENC_KEY_LEN])
}

/// Authors are Silt seat ids (`u32`) in the runtime; the mock uses the same type.
pub type AuthorId = u32;

/// A deterministic author id from a simple index for tests.
pub fn author(n: u8) -> AuthorId {
    AuthorId::from(n)
}

pub fn set_authors(current: Option<AuthorId>, next_next: Option<AuthorId>) {
    MOCK_CURRENT.with(|c| *c.borrow_mut() = current);
    MOCK_NEXT_NEXT.with(|n| *n.borrow_mut() = Some(next_next));
}

pub fn nest_call(call: RuntimeCall, depth: usize) -> RuntimeCall {
    (0..depth).fold(call, |inner, _| {
        RuntimeCall::Utility(pallet_subtensor_utility::Call::batch { calls: vec![inner] })
    })
}

pub fn build_wire_ciphertext(
    key_hash: &[u8; 16],
    kem_ct: &[u8],
    nonce: &[u8; 24],
    aead_ct: &[u8],
) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(key_hash);
    buf.extend_from_slice(&(kem_ct.len() as u16).to_le_bytes());
    buf.extend_from_slice(kem_ct);
    buf.extend_from_slice(nonce);
    buf.extend_from_slice(aead_ct);
    buf
}
