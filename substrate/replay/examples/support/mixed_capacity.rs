//! Independently execute the mixed-load regression's signed blocks in the release guest.
//! Input contains public state and signed messages from deterministic test accounts.
use super::*;
use silt_runtime::{delegation, economy, epochs, pallet, reward_buy, subnets, Runtime};
use std::{collections::BTreeMap, path::Path, time::Instant};

type MixedFixture = (H256, Vec<(Vec<u8>, Vec<u8>)>, Vec<Block>);

pub(crate) fn run(
    engine: &WasmExecutor<sp_io::SubstrateHostFunctions>,
    code: &RuntimeCode,
    wasm: &[u8],
    path: &Path,
    previous_wasm: Option<&Path>,
) -> Result<()> {
    let (parent_root, entries, blocks) = MixedFixture::decode_all(&mut &fs::read(path)?[..])?;
    let top: BTreeMap<_, _> = entries.into_iter().collect();
    if top
        .get(sp_core::storage::well_known_keys::CODE)
        .map(Vec::as_slice)
        != Some(wasm)
    {
        return Err("fixture was produced with a different runtime guest".into());
    }
    let storage = sp_core::storage::Storage {
        top,
        children_default: Default::default(),
    };
    let previous = previous_wasm
        .map(|path| {
            let old = fs::read(path)?;
            let line = blocks.first().ok_or("missing first mixed block")?;
            previous_cutoff(engine, &old, storage.clone(), line)
        })
        .transpose()?;
    let mut state = State::new_with_code_and_state(wasm, storage, FORMAT);
    if root(&mut state) != parent_root {
        return Err("fixture does not restore its asserted parent root".into());
    }
    let asset: subnets::AssetId = b"CROWDED".to_vec().try_into().unwrap();
    let holder = Signer::from_seed(&[77; 32]).account();
    let validator = Signer::from_seed(&[1; 32]).account();
    let baseline = state.execute_with(|| {
        let ledger = pallet::Elected::<Runtime>::get();
        (
            {
                let epoch = epochs::state(&asset).unwrap();
                assert!(epoch
                    .members
                    .iter()
                    .flatten()
                    .all(|m| m.weights.len() == 513));
                epoch.through
            },
            ledger.len(),
            ledger.values().map(|row| row.len()).sum::<usize>(),
            delegation::position(&asset, &holder, &validator).stake,
        )
    });
    if baseline != (22, 16, 16_144, 5_859_375) || blocks.len() != 26 {
        return Err("expected 512-UID and dense chain-staking fixture".into());
    }
    let beneficiaries = state.execute_with(|| {
        let exposure = pallet::Elected::<Runtime>::get();
        let owners: std::collections::BTreeSet<_> = exposure
            .values()
            .flat_map(|row| row.keys().copied())
            .collect();
        assert_eq!(owners.len(), 1_024);
        assert!(owners
            .iter()
            .all(|who| reward_buy::plan(who).is_some_and(|p| p.pending == 0)));
        owners
    });
    let mut first_cutoff_ms = Vec::new();
    let mut payments = Vec::new();
    let mut imports = Vec::new();
    let mut last_root = parent_root;
    let mut previous_hash = None;
    let mut through = baseline.0;
    let mut liquid = 0;
    let mut signed_calls = 0;
    let mut paid_heights = Vec::new();
    for block in &blocks {
        let height = *block.header.number();
        if previous_hash.is_some_and(|last| block.header.parent_hash() != &last) {
            return Err("discontinuous signed block sequence".into());
        }
        let wire = block.encode();
        let mut overlay = sp_state_machine::OverlayedChanges::default();
        let (_, proof) = sp_state_machine::prove_execution(
            &mut state.backend,
            &mut overlay,
            engine,
            "Core_execute_block",
            &wire,
            code,
            FORMAT,
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        let proof_bytes = proof.encoded_size();
        let compact = proof.encoded_compact_size::<sp_core::Blake2Hasher>(last_root);
        if height == 34 {
            // Re-import exactly the same most crowded cutoff from the same trie.
            for _ in 0..5 {
                state.execute_with(sp_io::storage::start_transaction);
                let start = Instant::now();
                guest(&mut state, engine, code, "Core_execute_block", &wire)?;
                first_cutoff_ms.push(start.elapsed().as_millis());
                if &root(&mut state) != block.header.state_root() {
                    return Err("repeated cutoff import changed its state root".into());
                }
                state.execute_with(sp_io::storage::rollback_transaction);
            }
        }
        let start = Instant::now();
        guest(&mut state, engine, code, "Core_execute_block", &wire)?;
        let import_ms = start.elapsed().as_millis();
        last_root = root(&mut state);
        if &last_root != block.header.state_root() {
            return Err(format!("native and compiled state roots diverged at {height}").into());
        }
        previous_hash = Some(block.header.hash());
        state.execute_with(|| -> Result<()> {
            let epoch = epochs::state(&asset).ok_or("missing subnet epoch")?;
            let receipts = economy::receipts();
            if epoch.members.len() != 512 || silt_runtime::committee().len() != 16
                || sdk::transactions::RewardAccounts::<Runtime>::get() != 1_024
                || receipts.len() != 1 + usize::from(height == 34)
                || receipts.iter().any(|r| r.error.is_some())
                || pallet::Free::<Runtime>::get([98u8; 32]) != u64::from(height - 33) {
                return Err(format!("invalid staking load or user transactions at {height}").into());
            }
            if height == 34 && !beneficiaries.iter().all(|who| reward_buy::plan(who).is_some_and(|p| p.pending > 0)) {
                return Err("first chain reward did not fund every configured plan".into());
            }
            signed_calls += receipts.len();
            liquid = subnets::balance(&asset, &holder);
            if delegation::position(&asset, &holder, &validator).stake != 0 || liquid < baseline.3 {
                return Err(format!("unpaid withdrawal at {height}").into());
            }
            if through != epoch.through {
                let round = epoch.last.ok_or("missing round receipt")?;
                if epoch.through != through + 12 || round.issued != 3_000_000_000
                    || round.payouts.len() != 512 || round.issued != round.scheduled
                    || round.payouts.iter().map(|r| r.1 + r.2).sum::<u64>() != round.issued {
                    return Err("round or alpha reconciliation failed".into());
                }
                subnets::audit(&asset, 0)?;
                delegation::audit(&asset)?;
                through = epoch.through;
                paid_heights.push(through);
                payments.push(serde_json::json!({
                    "paidAt":height,"closedAt":through,"issuedGrains":round.issued,
                    "minerGrains":round.payouts.iter().map(|r| r.1).sum::<u64>(),
                    "validatorGrains":round.payouts.iter().map(|r| r.2).sum::<u64>(),
                    "holderLiquidGrains":liquid,
                }));
            }
            let allocated = pallet::Elected::<Runtime>::get().values().map(|r| r.len()).sum::<usize>();
            let declared = silt_runtime::System::block_weight().total();
            imports.push(serde_json::json!({"height":height,"wireBytes":wire.len(),"executionProofBytes":proof_bytes,
                "compactProofBytes":compact,"importMs":import_ms,"electedAllocations":allocated,
                "declaredProofBytes":declared.proof_size(),"declaredRefTimePs":declared.ref_time(),
                "stateRoot":format!("{last_root:#x}")}));
            Ok(())
        })?;
        state.commit_all()?;
    }
    if paid_heights != [34, 46, 58] || liquid != 8_789_062 || signed_calls != 27 {
        return Err("incomplete payout sequence or incorrect final dividend".into());
    }
    println!(
        "{}",
        serde_json::json!({"scope":"A synthetic funded population in a native-authored snapshot. Production Wasm independently imported 26 signed blocks. One machine, in-memory trie, no peer propagation.",
        "productionWasmSha256":hex::encode(Sha256::digest(wasm)), "parentRoot":format!("{parent_root:#x}"),
        "subnetMode":"Null", "subnetUids":512, "tempo":12, "chainSigners":16,
        "historicalTargetsPerUid":513, "newlyFundedBuyPlansAtFirstCutoff":1024, "chainRewardRecipients":1024, "initialElectedAllocations":baseline.2, "successfulSignedCalls":signed_calls,
        "withdrawalBlock":34, "principalGrains":baseline.3, "holderDividendGrains":liquid-baseline.3,
        "previousRuntimeFirstCutoff":previous,"firstCutoffRepeatedImportMs":first_cutoff_ms,"payments":payments,"imports":imports})
    );
    Ok(())
}

/// Author the first cutoff on a copy with the previous runtime. Its resulting
/// header can differ, so subsequent votes signed for the new chain do not apply.
fn previous_cutoff(
    engine: &WasmExecutor<sp_io::SubstrateHostFunctions>,
    wasm: &[u8],
    storage: sp_core::storage::Storage,
    block: &Block,
) -> Result<serde_json::Value> {
    let fetch = WrappedRuntimeCode(wasm.into());
    let digest = Sha256::digest(wasm);
    let code = RuntimeCode {
        code_fetcher: &fetch,
        hash: digest.to_vec(),
        heap_pages: None,
    };
    let mut state = State::new_with_code_and_state(wasm, storage, FORMAT);
    let draft = Header::new(
        34,
        H256::zero(),
        H256::zero(),
        *block.header.parent_hash(),
        block.header.digest().clone(),
    );
    guest(
        &mut state,
        engine,
        &code,
        "Core_initialize_block",
        &draft.encode(),
    )?;
    for xt in &block.extrinsics {
        let encoded = guest(
            &mut state,
            engine,
            &code,
            "BlockBuilder_apply_extrinsic",
            &xt.encode(),
        )?;
        let result = sp_runtime::ApplyExtrinsicResult::decode_all(&mut &encoded[..])?;
        if result != Ok(Ok(())) {
            return Err(format!(
                "previous runtime could not include the same signed call: {result:?}"
            )
            .into());
        }
    }
    let finalized = guest(
        &mut state,
        engine,
        &code,
        "BlockBuilder_finalize_block",
        &[],
    )?;
    let header = Header::decode_all(&mut &finalized[..])?;
    let (through, liquid, remaining) = state.execute_with(|| -> Result<_> {
        let asset: subnets::AssetId = b"CROWDED".to_vec().try_into().unwrap();
        let who = Signer::from_seed(&[77; 32]).account();
        let vali = Signer::from_seed(&[1; 32]).account();
        if economy::receipts().len() != 2 || economy::receipts().iter().any(|r| r.error.is_some()) {
            return Err("the previous runtime failed an ordinary user call".into());
        }
        subnets::audit(&asset, 0)?;
        Ok((
            epochs::state(&asset).unwrap().through,
            subnets::balance(&asset, &who),
            delegation::position(&asset, &who, &vali).stake,
        ))
    })?;
    if (through, liquid, remaining) != (22, 5_859_375, 0)
        || &root(&mut state) != header.state_root()
    {
        return Err("previous runtime did not reproduce its expected accounting".into());
    }
    Ok(
        serde_json::json!({"scope":"Same synthetic parent business state, same signed first-block inputs, previous runtime code",
        "wasmSha256":hex::encode(digest),"height":34,"paidThrough":through,"holderLiquidGrains":liquid,
        "holderStakedGrains":remaining,"stateRoot":format!("{:#x}",header.state_root())}),
    )
}
