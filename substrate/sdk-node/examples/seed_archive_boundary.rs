//! Advance the height of an isolated archive copy for the release rehearsal.
use codec::{Encode, DecodeAll};
use sc_client_api::{
    backend::{BlockImportOperation, LockImportRun, NewBlockState},
    StorageProvider,
};
use sc_service::{ChainSpec, GenericChainSpec, GenesisBlockBuilder, PruningMode};
use silt_runtime::{
    pallet::{Free, PowIssued},
    sdk::transactions,
    Header, NativeHoldings, Runtime,
};
use silt_sdk_node::service::Client;

use sp_blockchain::HeaderBackend;
use sp_core::{storage::Storage, H256};
use sp_runtime::{
    generic::Digest,
    traits::{Hash as _, Header as _},
    StateVersion,
};
use std::{path::PathBuf, sync::Arc};


fn system_key(name: &[u8]) -> Vec<u8> {
    [
        sp_io::hashing::twox_128(b"System"),
        sp_io::hashing::twox_128(name),
    ]
    .concat()
}


fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Standalone developer tool. It only accepts the disposable mount under
    // /rehearsal and requires the expected source tip before touching the copy.
    let root = PathBuf::from("/rehearsal");
    if !root.join("DISPOSABLE").is_file() { return Err("expected isolated rehearsal mount".into()); }
    let args: Vec<String> = std::env::args().collect();
    if args.len()!=5 { return Err("usage: expected-tip target-height test-account test-account".into()); }
    let expected: H256=args[1].parse()?;
    let height:u32=args[2].parse()?;
    if !matches!(height,299999|399959) {return Err("invalid rehearsal checkpoint".into())}
    let accounts:Vec<H256>=args[3..].iter().map(|v|v.parse()).collect::<Result<_,_>>()?;
    if accounts[0]==accounts[1] {return Err("distinct rehearsal accounts required".into())}
    let spec: GenericChainSpec=GenericChainSpec::from_json_file(root.join("spec.json"))?;
    let db=root.join("node/chains/silt-mainnet/paritydb/full");
    let open=|db:PathBuf, new_fixture:bool| -> Result<Client,Box<dyn std::error::Error>> {
    let executor = sc_executor::WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
    std::fs::create_dir_all(db.parent().ok_or("missing parent directory")?)?;
    let backend = sc_service::new_db_backend(sc_client_db::DatabaseSettings {
        trie_cache_maximum_size: None,
        state_pruning: if new_fixture {Some(PruningMode::ArchiveAll)}else{None},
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
    Ok(client)
    };
    let client=Arc::new(open(db.clone(),true)?);
    let genesis=client.info().genesis_hash;
    let archive=if height==299999 {Some(open(root.join("source/chains/silt-mainnet/paritydb/full"),false)?)}else{None};
    let source=archive.as_ref().unwrap_or(client.as_ref());

    let head=source.info().best_hash;
    let fixture_parent=client.info().best_hash;
    if head!=expected || client.info().best_number>=height ||
        format!("{:x}",genesis)!="3ba972a4c718bbd1ee2fbd3470232011ded4b5b9fbc484777b23b0c534ac3b0b" {
        return Err("unexpected source checkpoint".into())
    }
    let mut storage=Storage::default();
    for (k,v) in source.storage_pairs(head,None,None)? {
        if k.0.starts_with(b":child_storage:") {return Err("child storage needs an explicit snapshot".into())}
        storage.top.insert(k.0, v.0);
    }
    let power=PowIssued::<Runtime>::hashed_key().to_vec();
    let old=u64::decode_all(&mut &storage.top[&power][..])?;
    let total=silt_runtime::issued_through(height);
    let delta=total.checked_sub(old).ok_or("negative issuance gap")?;
    let totals_key=transactions::NativeTotals::<Runtime>::hashed_key().to_vec();
    let mut totals=NativeHoldings::decode_all(&mut &storage.top[&totals_key][..])?;
    totals.free=totals.free.checked_add(delta).ok_or("free overflow")?;
    storage.top.insert(totals_key,totals.encode());
    for (index,acct) in accounts.iter().enumerate() {
        let k=Free::<Runtime>::hashed_key_for(acct.0);
        let old=storage.top.get(&k).map(|v|u64::decode_all(&mut &v[..])).transpose()?.unwrap_or(0);
        storage.top.insert(k,(old+delta/2+if index==0 {delta%2}else{0}).encode());
    }
    storage.top.insert(power,total.encode());
    storage.top.insert(system_key(b"Number"),height.encode());
    storage.top.insert(transactions::Difficulty::<Runtime>::hashed_key().to_vec(),(if height==299999 {1u32} else {12000000u32}).encode());
    let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as u64;
    for h in height-20..=height {
        storage.top.insert(transactions::MiningTimestamps::<Runtime>::hashed_key_for(h),(now-60_000-(height-h) as u64*3000).encode());
    }
    if archive.is_none() {
        sc_client_api::backend::Finalizer::finalize_block(client.as_ref(),head,None,false)?;
    }
    let mut seed = None;
    client.lock_import_and_run(|op| -> sp_blockchain::Result<()> {
        let root = op.op.reset_storage(storage, StateVersion::V1)?;
        let extrinsics_root =
            sp_runtime::traits::BlakeTwo256::ordered_trie_root(vec![], StateVersion::V1);
        let h = Header::new(height, extrinsics_root, root, fixture_parent, Digest::default());
        let hash = h.hash();
        let work_key = (b"silt-sdk/work/v1", hash).encode();
        op.op.insert_aux([(work_key, Some(1u128.encode()))])?;
        op.op
            .set_block_data(h, Some(vec![]), None, NewBlockState::Final, true)?;
        seed = Some(hash);
        Ok(())
    })?;
    println!("{}",serde_json::json!({"synthetic":true,"height":height,"source":head,"checkpoint":seed}));
    Ok(())
}
