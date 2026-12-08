//! Create an accelerated, explicitly synthetic prefix for the private boundary test.
//! The real service mines block 400,000 and executes every subsequent candidate.
use codec::Encode;
use sc_client_api::{
    backend::{BlockImportOperation, LockImportRun, NewBlockState},
    AuxStore,
};
use sc_service::{ChainSpec, GenericChainSpec, GenesisBlockBuilder, PruningMode};
use silt_runtime::{
    pallet::{Free, PowIssued},
    sdk::transactions,
    Header, NativeHoldings, Runtime,
};
use silt_sdk_node::service::Client;
use sp_api::{Core, ProvideRuntimeApi};
use sp_blockchain::HeaderBackend;
use sp_core::{storage::Storage, H256};
use sp_runtime::{
    generic::Digest,
    traits::{Hash as _, Header as _},
    StateVersion,
};
use std::{path::PathBuf, sync::Arc};
const HEIGHT: u32 = silt_consensus::scp::TERMINAL_HEIGHT - 1;

fn system_key(name: &[u8]) -> Vec<u8> {
    [
        sp_io::hashing::twox_128(b"System"),
        sp_io::hashing::twox_128(name),
    ]
    .concat()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut a = std::env::args_os().skip(1);
    let first = a
        .next()
        .ok_or("expected private raw spec or sign command")?;
    if first == "sign" {
        use silt_consensus::Signer;
        use silt_runtime::{sdk, Action, EconomicCall, FeePayment, SignedTx};
        let mode = a.next().ok_or("expected signing operation")?;
        let key = PathBuf::from(a.next().ok_or("expected private fixture seed file")?);
        let seed: [u8; 32] = std::fs::read(key)?
            .try_into()
            .map_err(|_| "expected private fixture seed")?;
        let signer = Signer::from_seed(&seed);
        let account = H256::from(signer.account());
        let address = {
            use sp_core::crypto::Ss58Codec;
            sp_core::crypto::AccountId32::new(account.0)
                .to_ss58check_with_version(sp_core::crypto::Ss58AddressFormat::custom(42))
        };
        if mode == "identity" {
            println!(
                "{}",
                serde_json::json!({"account":account,"address":address,"freeStorage":sp_core::Bytes(Free::<Runtime>::hashed_key_for(account.0))})
            );
            return Ok(());
        }
        let genesis: H256 = a
            .next()
            .ok_or("expected genesis")?
            .to_str()
            .ok_or("invalid hex")?
            .parse()?;
        let xt = if mode == "bond" {
            let nonce = 0u64;
            let action = Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::BondScpParticipation,
            };
            let auth = signer.sign_action(&genesis.0, &(nonce, &action).encode());
            sdk::transaction_extrinsic(SignedTx {
                nonce,
                action,
                auth,
            })
        } else if mode == "transfer" {
            let nonce: u64 = a
                .next()
                .ok_or("expected nonce")?
                .to_str()
                .ok_or("invalid nonce")?
                .parse()?;
            let to: H256 = a
                .next()
                .ok_or("expected recipient")?
                .to_str()
                .ok_or("invalid recipient")?
                .parse()?;
            let amount: u64 = a
                .next()
                .ok_or("expected transfer amount")?
                .to_str()
                .ok_or("invalid amount")?
                .parse()?;
            let action = Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::Transfer { to: to.0, amount },
            };
            let auth = signer.sign_action(&genesis.0, &(nonce, &action).encode());
            sdk::transaction_extrinsic(SignedTx {
                nonce,
                action,
                auth,
            })
        } else if mode == "attendance" {
            let height: u32 = a
                .next()
                .ok_or("expected parent height")?
                .to_str()
                .ok_or("invalid height")?
                .parse()?;
            let parent: H256 = a
                .next()
                .ok_or("expected parent hash")?
                .to_str()
                .ok_or("invalid hash")?
                .parse()?;
            let mut votes = sdk::CommitVotes::default();
            if height > silt_consensus::scp::TERMINAL_HEIGHT {
                votes
                    .try_push(
                        signer
                            .sign_scp_attendance(&genesis.0, height, &parent.0)
                            .try_into()?,
                    )
                    .map_err(|_| "too many votes")?;
            }
            sdk::scp::extrinsic(votes)
        } else {
            return Err("unknown signing mode".into());
        };
        println!(
            "{}",
            serde_json::json!({"extrinsic":sp_core::Bytes(xt.encode())})
        );
        return Ok(());
    }
    let spec_path = PathBuf::from(first);
    let db = PathBuf::from(a.next().ok_or("expected new database directory")?);
    let funder: H256 = a
        .next()
        .ok_or("expected 32-byte funder hex")?
        .to_str()
        .ok_or("invalid funder")?
        .parse()?;
    let page_accounts = a.next();
    if a.next().is_some() || db.exists() || (page_accounts.is_some() && !cfg!(any(feature="private-scp-v42",feature="private-scp-v43"))) {
        return Err("expected a fresh fixture database directory".into());
    }
    let spec: GenericChainSpec = GenericChainSpec::from_json_file(spec_path)?;
    if spec.id() != "silt-sdk-testnet" || spec.chain_type() != sc_service::ChainType::Local {
        return Err("requires a local private chain".into());
    }
    let executor = sc_executor::WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
    std::fs::create_dir_all(db.parent().ok_or("missing parent directory")?)?;
    let backend = sc_service::new_db_backend(sc_client_db::DatabaseSettings {
        trie_cache_maximum_size: None,
        state_pruning: Some(PruningMode::ArchiveAll),
        source: sc_service::DatabaseSource::ParityDb { path: db },
        blocks_pruning: sc_service::BlocksPruning::KeepAll,
        pruning_filters: vec![],
        metrics_registry: None,
    })?;
    let builder = GenesisBlockBuilder::new(
        spec.as_storage_builder(),
        true,
        backend.clone(),
        executor.clone(),
    )?;
    let client: Client = sc_service::client::new_with_backend(
        backend.clone(),
        executor,
        builder,
        Box::new(sp_core::testing::TaskExecutor::new()),
        None,
        None,
        Default::default(),
    )?;
    let client = Arc::new(client);
    let genesis = client.info().genesis_hash;
    let version = client.runtime_api().version(genesis)?;
    if version.spec_name.as_ref() != "silt-scp-lab" || !(matches!(version.spec_version, 39..=41) || (cfg!(feature = "private-scp-v42") && version.spec_version == 42) || (cfg!(feature="private-scp-v43") && version.spec_version==43) || (cfg!(feature="private-scp-v44") && version.spec_version==44) || (cfg!(feature="private-scp-v45") && version.spec_version==45)) {
        return Err("expected private v39 runtime".into());
    }
    let mut storage: Storage = spec.as_storage_builder().build_storage()?;
    let total = silt_runtime::issued_through(HEIGHT);
    let holdings = NativeHoldings {
        free: total,
        ..Default::default()
    };
    storage
        .top
        .insert(PowIssued::<Runtime>::hashed_key().into(), total.encode());
    let mut remainder = total;
    if let Some(file) = page_accounts {
        if !matches!(version.spec_version,42..=45) { return Err("attendance funding requires a private attendance fixture".into()); }
        let accounts: Vec<H256> = serde_json::from_slice(&std::fs::read(file)?)?;
        if accounts.len() != (if version.spec_version>=43 {100} else {65}) { return Err("unexpected number of test accounts".into()); }
        for account in accounts {
            let funds = silt_runtime::sdk::scp::BOND + 1_000_000;
            remainder = remainder.checked_sub(funds).ok_or("insufficient fixture funds")?;
            if account == funder || storage.top.insert(Free::<Runtime>::hashed_key_for(account.0), funds.encode()).is_some() {
                return Err("duplicate fixture account".into());
            }
        }
    }
    storage.top.insert(Free::<Runtime>::hashed_key_for(funder.0), remainder.encode());
    storage.top.insert(
        transactions::NativeTotals::<Runtime>::hashed_key().into(),
        holdings.encode(),
    );
    storage.top.insert(system_key(b"Number"), HEIGHT.encode());
    let zero = 0u32.encode();
    let mut genesis_key = system_key(b"BlockHash");
    genesis_key.extend(sp_io::hashing::twox_64(&zero));
    genesis_key.extend(zero);
    storage.top.insert(genesis_key, genesis.encode());
    for h in HEIGHT - 20..=HEIGHT {
        storage.top.insert(
            transactions::MiningTimestamps::<Runtime>::hashed_key_for(h),
            (u64::from(h) * 3000).encode(),
        );
    }
    let mut seed = None;
    client.lock_import_and_run(|op| -> sp_blockchain::Result<()> {
        let root = op.op.reset_storage(storage, StateVersion::V1)?;
        let extrinsics_root =
            sp_runtime::traits::BlakeTwo256::ordered_trie_root(vec![], StateVersion::V1);
        let h = Header::new(HEIGHT, extrinsics_root, root, genesis, Digest::default());
        let hash = h.hash();
        let work_key = (b"silt-sdk/work/v1", hash).encode();
        op.op.insert_aux([(work_key, Some(1u128.encode()))])?;
        op.op
            .set_block_data(h, Some(vec![]), None, NewBlockState::Final, true)?;
        seed = Some(hash);
        Ok(())
    })?;
    let checkpoint = seed.ok_or("missing checkpoint")?;
    if client.info().finalized_hash != checkpoint
        || client
            .get_aux(&(b"silt-sdk/work/v1", checkpoint).encode())?
            .is_none()
    {
        return Err("fixture did not persist".into());
    }
    println!(
        "{}",
        serde_json::json!({"genesis":genesis,"height":HEIGHT,"checkpoint":checkpoint,"liquidOwner":funder,"liquidGrains":total,"syntheticPrefix":true})
    );
    Ok(())
}
