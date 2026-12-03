use codec::{DecodeAll, Encode};
use sc_executor::WasmExecutor;
use sha2::{Digest, Sha256};
use sp_core::{
    storage::{StateVersion, Storage},
    traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
};
use std::{env, error::Error, fs, path::Path, time::Instant};
fn main() -> Result<(), Box<dyn Error>> {
    let dir = env::args().nth(1).unwrap();
    let repetitions: usize = env::var("SILT_COST_SAMPLES")
        .unwrap_or_else(|_| "24".into())
        .parse()?;
    if repetitions == 0 || repetitions > 1000 {
        return Err("choose 1 through 1000 measurement samples".into());
    }
    let bytes = fs::read(env::args().nth(2).unwrap())?;
    let fetch = WrappedRuntimeCode(bytes.as_slice().into());
    let code = RuntimeCode {
        code_fetcher: &fetch,
        hash: Sha256::digest(&bytes).to_vec(),
        heap_pages: None,
    };
    let engine = WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
    let mut files = fs::read_dir(Path::new(&dir))?
        .filter_map(|s| s.ok().map(|i| i.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("fixture"))
        .collect::<Vec<_>>();
    files.sort();
    for p in files {
        type Sample = (u8, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>);
        let (tag, kvs, expected) = Sample::decode_all(&mut &fs::read(&p)?[..])?;
        let storage = Storage {
            top: kvs.into_iter().collect(),
            children_default: Default::default(),
        };
        let mut ext = sp_io::TestExternalities::new_with_state_version(storage, StateVersion::V1);
        ext.commit_all()?;
        let mut overlay = sp_state_machine::OverlayedChanges::default();
        let (raw, proof) = sp_state_machine::prove_execution(
            &mut ext.backend,
            &mut overlay,
            &engine,
            "silt_cost_fixture",
            &tag.encode(),
            &code,
            StateVersion::V1,
            None,
        )
        .map_err(|error| format!("{error:?}"))?;
        std::result::Result::<(), String>::decode_all(&mut &raw[..])??;
        let proof_bytes = proof.encoded_size();
        let root = *ext.backend.root();
        let compact = proof
            .encoded_compact_size::<sp_core::Blake2Hasher>(root)
            .ok_or("compact proof measurement failed")?;
        println!(
            "PROOF {} encoded_bytes={} compact_bytes={}",
            p.file_stem().unwrap().to_string_lossy(),
            proof_bytes,
            compact
        );
        let mut times = vec![];
        for i in 0..=repetitions {
            ext.execute_with(|| sp_io::storage::start_transaction());
            let start = Instant::now();
            let (result, native) = engine.call(
                &mut ext.ext(),
                &code,
                "silt_cost_fixture",
                &tag.encode(),
                CallContext::Onchain { import: true },
            );
            let elapsed = start.elapsed().as_nanos();
            if native {
                return Err("expected compiled Wasm execution".into());
            }
            let out = std::result::Result::<(), String>::decode_all(&mut &result?[..])?;
            out?;
            if i == 0 {
                assert_eq!(
                    ext.execute_with(|| sp_io::storage::root(StateVersion::V1)),
                    expected,
                    "native/Wasm final root mismatch"
                );
            }
            ext.execute_with(|| sp_io::storage::rollback_transaction());
            if i > 0 {
                times.push(elapsed);
            }
        }
        times.sort_unstable();
        println!(
            "WASM {} samples={} median_ns={} p95_ns={} max_ns={} state_root={}",
            p.file_stem().unwrap().to_string_lossy(),
            repetitions,
            times[repetitions / 2],
            times[(repetitions * 95).div_ceil(100) - 1],
            times[repetitions - 1],
            hex::encode(expected)
        );
    }
    Ok(())
}
