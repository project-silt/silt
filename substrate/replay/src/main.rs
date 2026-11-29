//! Execute a node's recorded SCALE block bodies against two independent SDK tries.
use codec::{Decode, DecodeAll, Encode};
use rusqlite::{Connection, OpenFlags};
use sc_executor::WasmExecutor;
use sha2::{Digest as _, Sha256};
use silt_runtime::{Genesis, Header, Payload};
use sp_core::{
    storage::StateVersion,
    traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
    Blake2Hasher, H256,
};
use sp_runtime::{
    generic::Digest,
    traits::{BlakeTwo256, Hash, Header as HeaderT},
};
use sp_state_machine::{Ext, InMemoryBackend, OverlayedChanges};
use std::{env, error::Error, fs, path::Path};

type Trie = InMemoryBackend<Blake2Hasher>;
type Result<T> = std::result::Result<T, Box<dyn Error>>;
const VERSION: StateVersion = StateVersion::V1;

fn execute(
    trie: &Trie,
    f: impl FnOnce(&mut Ext<Blake2Hasher, Trie>) -> Result<Header>,
) -> Result<(Header, Trie)> {
    let mut overlay = OverlayedChanges::default();
    let mut ext = Ext::new(&mut overlay, trie, None, VERSION);
    let header = f(&mut ext)?;
    let changes = overlay.drain_storage_changes(trie, VERSION)?;
    if header.state_root() != &changes.transaction_storage_root {
        return Err("executor returned an inconsistent state root".into());
    }
    Ok((
        header,
        trie.update_backend(changes.transaction_storage_root, changes.transaction),
    ))
}

fn read<T>(trie: &Trie, f: impl FnOnce() -> T) -> T {
    let mut overlay = OverlayedChanges::default();
    let mut ext = Ext::new(&mut overlay, trie, None, VERSION);
    sp_externalities::set_and_run_with_externalities(&mut ext, f)
}

fn run(spec: &Path, journal: &Path, wasm: &Path, successor: Option<&Path>) -> Result<()> {
    let spec: Genesis = serde_json::from_slice(&fs::read(spec)?)?;
    let mut native = Trie::from((silt_runtime::genesis_storage(&spec)?, VERSION));
    let mut guest = native.clone();
    let genesis = Header::new(
        0,
        BlakeTwo256::ordered_trie_root(Vec::new(), VERSION),
        *native.root(),
        H256::zero(),
        Digest::default(),
    )
    .hash();
    let engine = WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
    let wasm_bytes = fs::read(wasm)?;
    let hash = Sha256::digest(&wasm_bytes);
    let fetcher = WrappedRuntimeCode(wasm_bytes.as_slice().into());
    let code = RuntimeCode {
        code_fetcher: &fetcher,
        hash: hash.to_vec(),
        heap_pages: None,
    };
    let next_bytes = successor.map(fs::read).transpose()?;
    let replacement = next_bytes
        .as_ref()
        .map(|v| WrappedRuntimeCode(v.as_slice().into()));
    let successor_hash = next_bytes.as_ref().map(Sha256::digest);
    if (spec.session_upgrade_at > 0) != replacement.is_some()
        || successor_hash.as_ref() == Some(&hash)
    {
        return Err("scheduled upgrades require two distinct Wasm releases".into());
    }
    let next = successor_hash
        .as_ref()
        .zip(replacement.as_ref())
        .map(|(digest, bytes)| RuntimeCode {
            code_fetcher: bytes,
            hash: digest.to_vec(),
            heap_pages: None,
        });
    let mut upgraded = None;
    let mut db = Connection::open_with_flags(journal, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let snapshot = db.transaction()?;
    let (recorded_genesis, target, recorded_tip): (Vec<u8>, u32, Vec<u8>) = snapshot.query_row(
        "SELECT genesis,height,tip FROM chain_state WHERE id=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    if recorded_genesis != genesis.as_bytes() || target == 0 {
        return Err("genesis mismatch or empty journal".into());
    }
    let mut select = snapshot.prepare("SELECT height,envelope FROM blocks ORDER BY height")?;
    let mut rows = select.query([])?;
    let mut parent = genesis;
    let mut checked = 0;
    let mut transactions = 0;
    let mut root_history = Sha256::new();
    while let Some(row) = rows.next()? {
        let height: u32 = row.get(0)?;
        let wire: Vec<u8> = row.get(1)?;
        let mut input = wire.as_slice();
        let recorded = Header::decode(&mut input)?;
        let body = Payload::decode(&mut input)?;
        if height != checked + 1
            || recorded.number() != &height
            || recorded.parent_hash() != &parent
        {
            return Err("nonconsecutive header".into());
        }
        let (nh, nt) = execute(&native, |ext| {
            Ok(sp_externalities::set_and_run_with_externalities(
                ext,
                || {
                    silt_runtime::apply_block(
                        genesis.as_fixed_bytes(),
                        parent.as_fixed_bytes(),
                        height,
                        &body,
                    )
                },
            )?)
        })?;
        let calldata = (genesis, parent, height, &body).encode();
        if read(&guest, || silt_runtime::session_upgrade_due(height)) {
            upgraded = Some(height);
        }
        let active = if upgraded.is_some() {
            next.as_ref().ok_or("missing successor")?
        } else {
            &code
        };
        let (wh, wt) = execute(&guest, |ext| {
            let (output, used_native) = engine.call(
                ext,
                active,
                "silt_apply_block",
                &calldata,
                CallContext::Onchain { import: true },
            );
            if used_native {
                return Err("expected Wasm execution".into());
            }
            let output = output.map_err(|e| format!("Wasm block {height}: {e}"))?;
            Ok(std::result::Result::<Header, String>::decode_all(
                &mut output.as_slice(),
            )??)
        })?;
        if nh != wh
            || nh.state_root() != recorded.state_root()
            || nh.extrinsics_root() != recorded.extrinsics_root()
            || nh.parent_hash() != recorded.parent_hash()
            || nh.number() != recorded.number()
        {
            return Err(format!("execution mismatch at {height}").into());
        }
        native = nt;
        guest = wt;
        checked = height;
        parent = recorded.hash();
        root_history.update(recorded.state_root().as_bytes());
        transactions += match body {
            Payload::Pow { txs, .. } | Payload::PosTransactions { txs } => txs.len(),
            Payload::Pos => 0,
        };
    }
    if checked != target || recorded_tip != parent.as_bytes() {
        return Err("journal tip mismatch".into());
    }
    println!(
        "{}",
        serde_json::json!({"compared_blocks":checked,"compared_transactions":transactions,"genesis":hex::encode(genesis),
        "upgrade_height":upgraded,"successor_wasm_sha256":successor_hash.map(hex::encode),
        "tip":hex::encode(parent),"state_root":hex::encode(native.root()),"state_roots_sha256":hex::encode(root_history.finalize()),"wasm_sha256":hex::encode(hash)})
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if !(3..=4).contains(&args.len()) {
        return Err(
            "usage: silt-replay SPEC_JSON NODE_SQLITE_JOURNAL RUNTIME_WASM [SUCCESSOR_WASM]".into(),
        );
    }
    run(
        Path::new(&args[0]),
        Path::new(&args[1]),
        Path::new(&args[2]),
        args.get(3).map(Path::new),
    )
}
