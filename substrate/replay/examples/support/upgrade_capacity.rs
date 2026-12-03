//! Measure a complete genesis-authorized upgrade block on a populated parent.
use super::*;
use silt_runtime::{sdk::upgrade, System};
use sp_core::traits::ReadRuntimeVersionExt;
use std::{path::Path, time::Instant};

type Fixture = (H256, Vec<(Vec<u8>, Vec<u8>)>, Header, sdk::Extrinsic);

pub(super) fn run(
    engine: &WasmExecutor<sp_io::SubstrateHostFunctions>,
    code: &RuntimeCode,
    wasm: &[u8],
    next: &[u8],
    fixture: &Path,
) -> Result<()> {
    let (parent, entries, draft, stage) = Fixture::decode_all(&mut &fs::read(fixture)?[..])?;
    let storage = sp_core::storage::Storage {
        top: entries.into_iter().collect(),
        children_default: Default::default(),
    };
    if storage
        .top
        .get(sp_core::storage::well_known_keys::CODE)
        .map(Vec::as_slice)
        != Some(wasm)
    {
        return Err("wrong predecessor".into());
    }
    let make_state = || {
        let mut state = State::new_with_code_and_state(wasm, storage.clone(), FORMAT);
        state.register_extension(ReadRuntimeVersionExt::new(engine.clone()));
        state
    };
    let mut author = make_state();
    if root(&mut author) != parent {
        return Err("parent state root mismatch".into());
    }
    author.execute_with(|| {
        assert_eq!(
            sdk::transactions::RewardAccounts::<silt_runtime::Runtime>::get(),
            1024
        );
        assert_eq!(
            sdk::transactions::ScheduledUpgrade::<silt_runtime::Runtime>::get()
                .unwrap()
                .code_hash,
            H256::from(sp_io::hashing::blake2_256(next))
        );
        for asset in [b"SRC", b"DST", b"FEE"] {
            let book = silt_runtime::market::book(&asset.to_vec().try_into().unwrap()).unwrap();
            assert_eq!((book.bids.len(), book.asks.len()), (1024, 1024));
        }
    });
    let (_, signer_count) = match &stage.function {
        silt_runtime::RuntimeCall::SiltTransactions(sdk::transactions::Call::begin_pos {
            view,
            commits,
        }) => (*view, commits.len()),
        _ => return Err("missing NPoS stage".into()),
    };
    assert_eq!(signer_count, 64);
    guest(
        &mut author,
        engine,
        code,
        "Core_initialize_block",
        &draft.encode(),
    )?;
    let xts = vec![stage, upgrade::extrinsic(next.to_vec())?];
    for xt in &xts {
        let result = guest(
            &mut author,
            engine,
            code,
            "BlockBuilder_apply_extrinsic",
            &xt.encode(),
        )?;
        let result = sp_runtime::ApplyExtrinsicResult::decode_all(&mut &result[..])?;
        if !matches!(result, Ok(Ok(()))) {
            return Err(format!("upgrade block admission: {result:?}").into());
        }
    }
    let out = guest(
        &mut author,
        engine,
        code,
        "BlockBuilder_finalize_block",
        &[],
    )?;
    let header = Header::decode_all(&mut &out[..])?;
    if header.digest().logs != [DigestItem::RuntimeEnvironmentUpdated] {
        return Err("missing runtime update digest".into());
    }
    let weight = author.execute_with(|| System::block_weight().total());
    let block = Block {
        header,
        extrinsics: xts,
    };
    let wire = block.encode();
    let expected = *block.header.state_root();
    let mut check = make_state();
    check.commit_all()?;
    let mut extensions = sp_externalities::Extensions::new();
    extensions.register(ReadRuntimeVersionExt::new(engine.clone()));
    let (_, proof) = sp_state_machine::prove_execution_on_trie_backend(
        &check.backend,
        &mut Default::default(),
        engine,
        "Core_execute_block",
        &wire,
        code,
        &mut extensions,
        FORMAT,
        None,
    )
    .map_err(|e| format!("{e:?}"))?;
    let mut times = Vec::new();
    for i in 0..9 {
        check.execute_with(sp_io::storage::start_transaction);
        let start = Instant::now();
        guest(&mut check, engine, code, "Core_execute_block", &wire)?;
        let ns = start.elapsed().as_nanos();
        if root(&mut check) != expected {
            return Err("independent import state root mismatch".into());
        }
        if i == 0 {
            check.execute_with(|| {
                assert_eq!(
                    sp_io::storage::get(sp_core::storage::well_known_keys::CODE).as_deref(),
                    Some(next)
                );
                assert_eq!(
                    sdk::transactions::AppliedUpgrade::<silt_runtime::Runtime>::get()
                        .unwrap()
                        .height,
                    *block.header.number()
                );
                assert!(!sdk::transactions::ScheduledUpgrade::<silt_runtime::Runtime>::exists());
                silt_runtime::market::audit_native_escrow().unwrap();
            });
        } else {
            times.push(ns as u64);
        }
        check.execute_with(sp_io::storage::rollback_transaction);
    }
    times.sort_unstable();
    let in_budget = u64::try_from(proof.encoded_size())? <= weight.proof_size()
        && times[7] * 1000 <= weight.ref_time();
    println!(
        "{}",
        serde_json::json!({"scope":"Release Wasm, in-memory trie, one warmup and eight independent timed imports. Synthetic funded snapshot; excludes peer traffic, durable database writes and finality.",
        "runtimeBeforeSha256":hex::encode(Sha256::digest(wasm)), "runtimeAfterSha256":hex::encode(Sha256::digest(next)), "predecessorParentRoot":format!("{parent:#x}"),
        "finalStateRoot":format!("{expected:#x}"),"signedParentVotes":signer_count,"rewardRecipients":1024,"standingOrders":6144,"encodedBlockBytes":wire.len(),
        "encodedProofBytes":proof.encoded_size(),"declaredProofBytes":weight.proof_size(),"declaredTimePs":weight.ref_time(),"sortedImportNs":times,"withinReservations":in_budget})
    );
    if !in_budget {
        return Err("upgrade block exceeded its execution or proof reservation".into());
    }
    Ok(())
}
