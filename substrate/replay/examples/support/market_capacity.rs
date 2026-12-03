//! Import full NPoS blocks on independent branches of a populated market snapshot.
use super::*;
use silt_runtime::{economy, market, subnets, Runtime, System};
use std::{path::Path, time::Instant};

type Fixture = (H256, Vec<(Vec<u8>, Vec<u8>)>, Vec<(String, Block)>);

pub(super) fn run(
    engine: &WasmExecutor<sp_io::SubstrateHostFunctions>,
    code: &RuntimeCode,
    wasm: &[u8],
    fixture: &Path,
) -> Result<()> {
    let (parent, entries, blocks) = Fixture::decode_all(&mut &fs::read(fixture)?[..])?;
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
        return Err("snapshot and runtime mismatch".into());
    }
    let samples: usize = env::var("SILT_MARKET_SAMPLES")
        .unwrap_or_else(|_| "12".into())
        .parse()?;
    if !(1..=100).contains(&samples) {
        return Err("choose one to 100 samples".into());
    }
    let assets: Vec<subnets::AssetId> = [b"SRC", b"DST", b"FEE"]
        .iter()
        .map(|id| id.to_vec().try_into().unwrap())
        .collect();
    let mut cases = Vec::new();
    let mut exceeded = Vec::new();
    for (name, block) in blocks {
        let mut state = State::new_with_code_and_state(wasm, storage.clone(), FORMAT);
        state.commit_all()?;
        if root(&mut state) != parent {
            return Err("parent root mismatch".into());
        }
        state.execute_with(|| {
            for asset in &assets {
                let book = market::book(asset).unwrap();
                assert_eq!((book.bids.len(), book.asks.len()), (1_024, 1_024));
            }
            assert_eq!(sdk::transactions::RewardAccounts::<Runtime>::get(), 1_024);
        });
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
        let mut times = Vec::new();
        let mut declared = (0, 0);
        for i in 0..=samples {
            state.execute_with(sp_io::storage::start_transaction);
            let start = Instant::now();
            guest(&mut state, engine, code, "Core_execute_block", &wire)?;
            let nanos = u64::try_from(start.elapsed().as_nanos())?;
            if root(&mut state) != *block.header.state_root() {
                return Err("native/Wasm result mismatch".into());
            }
            if i == 0 {
                state.execute_with(|| {
                    let receipts = economy::receipts();
                    assert_eq!(receipts.len(), if name == "six_sweeps" { 6 } else { 1 });
                    assert!(receipts.iter().all(|r| r.error.is_none()));
                    market::audit_native_escrow().unwrap();
                    for asset in &assets {
                        subnets::audit(asset, market::token_escrow(asset)).unwrap();
                    }
                    if name == "six_sweeps" {
                        for asset in &assets {
                            let book = market::book(asset).unwrap();
                            assert_eq!((book.bids.len(), book.asks.len()), (768, 768));
                        }
                    }
                    if name == "path_and_book_fee" {
                        assert_eq!(subnets::balance(&assets[1], &[99; 32]), 256);
                        assert_eq!(market::book(&assets[0]).unwrap().bids.len(), 768);
                        assert_eq!(market::book(&assets[1]).unwrap().asks.len(), 768);
                        assert_eq!(market::book(&assets[2]).unwrap().bids.len(), 768);
                    }
                    let w = System::block_weight().total();
                    declared = (w.ref_time(), w.proof_size());
                });
            } else {
                times.push(nanos);
            }
            state.execute_with(sp_io::storage::rollback_transaction);
        }
        times.sort_unstable();
        let proof_bytes = proof.encoded_size();
        if proof_bytes as u64 > declared.1
            || u128::from(times[samples - 1]) * 1000 > u128::from(declared.0)
        {
            eprintln!(
                "{name} measured {} ns and {proof_bytes} encoded proof bytes; reserved {} ps and {} bytes",
                times[samples - 1], declared.0, declared.1
            );
            exceeded.push(name.clone());
        }
        cases.push(serde_json::json!({"name":name, "wireBytes": wire.len(), "encodedProofBytes":proof_bytes,
            "compactProofBytes": proof.encoded_compact_size::<sp_core::Blake2Hasher>(parent),
            "declaredTimePs": declared.0, "declaredProofBytes": declared.1,
            "medianNs": times[samples / 2], "p95Ns": times[(samples * 95).div_ceil(100) - 1], "maxNs": times[samples - 1],
            "stateRoot":format!("{:#x}", block.header.state_root())}));
    }
    println!(
        "{}",
        serde_json::json!({"scope":"Complete signed sibling blocks imported in release Wasm on one host, in-memory trie. Excludes disk commit, peer propagation and distributed finality.",
        "restingOrdersPerSidePerPair":1024, "pairs":3, "chainSigners":16, "stakingRewardRecipients":1024,
        "skippedSelfOrdersPerTradeLeg":768, "makersFilledPerLegOfPathAndFee":256, "samplesPerCase":samples,
        "runtimeWasmSha256":hex::encode(Sha256::digest(wasm)), "parentRoot":format!("{parent:#x}"),"cases":cases,"exceededReservations":exceeded})
    );
    if !exceeded.is_empty() {
        return Err(format!(
            "full blocks exceeded their declared reservation: {}",
            exceeded.join(", ")
        )
        .into());
    }
    Ok(())
}
