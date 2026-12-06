//! One private coordinated fork from a mined v33 checkpoint. The operator's
//! local chain specification selects the substitute. No transaction supplies
//! the replacement code, roster, or checkpoint.
use super::*;
#[cfg(all(
    feature = "private-pow-bridge-v33",
    not(feature = "private-scp-v39"),
    target_arch = "wasm32"
))]
use codec::DecodeAll;

pub const MIGRATION: &[u8] = b"silt/private-scp/pow-transition/v1";

#[derive(Encode, Decode, PartialEq, Eq, Debug)]
pub struct Transition {
    pub genesis: [u8; 32],
    pub parent_height: u32,
    pub parent_hash: [u8; 32],
    pub predecessor_code: [u8; 32],
    pub roster: [u8; 32],
}

#[cfg(all(
    feature = "private-pow-bridge-v33",
    not(feature = "private-scp-v39"),
    target_arch = "wasm32"
))]
pub(super) fn enact() -> Result<(), &'static str> {
    // Both files are build inputs for an explicitly opted-in private Wasm.
    let record = include_bytes!(env!("SILT_PRIVATE_TRANSITION"));
    let code = include_bytes!(env!("SILT_PRIVATE_SUCCESSOR"));
    let plan = Transition::decode_all(&mut &record[..]).map_err(|_| "invalid private fork plan")?;
    if VERSION.spec_version != 33
        || System::block_hash(0).0 != plan.genesis
        || plan.parent_height.checked_add(1) != Some(System::block_number())
        || System::parent_hash().0 != plan.parent_hash
        || plan.roster == [0; 32]
        || Params::<Runtime>::get().pow_blocks != 400_000
        || FirstElection::<Runtime>::exists()
        || TerminalPow::<Runtime>::exists()
        || sp_io::storage::exists(MIGRATION)
    {
        return Err("private fork does not extend its approved pre-election PoW checkpoint");
    }
    let previous = sp_io::storage::get(sp_core::storage::well_known_keys::CODE)
        .ok_or("missing predecessor code")?;
    if sp_io::hashing::sha2_256(&previous) != plan.predecessor_code {
        return Err("predecessor code differs from fork plan");
    }
    let next = sp_io::misc::runtime_version(code)
        .and_then(|bytes| sp_version::RuntimeVersion::decode_all(&mut &bytes[..]).ok())
        .ok_or("invalid private successor Wasm")?;
    if next.spec_name.as_ref() != "silt-scp-lab"
        || next.spec_version != if cfg!(feature = "private-pow-bridge-v42") { 42 } else if cfg!(feature = "private-pow-bridge-v41") { 41 } else { 40 }
        || next.system_version != VERSION.system_version
        || next.transaction_version != VERSION.transaction_version
    {
        return Err("wrong private successor");
    }
    sp_io::storage::set(MIGRATION, record);
    System::update_code_in_storage(code);
    Ok(())
}
