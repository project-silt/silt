//! Build with the SDK runtime APIs, then replay each encoded block using the
//! production Wasm executor and a separate state trie.
use codec::{DecodeAll, Encode};
use sc_executor::WasmExecutor;
use sha2::{Digest as _, Sha256};
use silt_consensus::Signer;
use silt_runtime::{
    sdk::{self, Block, Stage},
    Account, Action, EconomicCall, FeePayment, Genesis, Header, SignedTx,
};
use sp_core::{
    storage::StateVersion,
    traits::{CallContext, CodeExecutor, RuntimeCode, WrappedRuntimeCode},
    H256,
};
use sp_runtime::{
    generic::{Digest, DigestItem},
    traits::{BlakeTwo256, Hash, Header as _},
};
use std::{env, error::Error, fs};

#[path = "support/stake_load.rs"]
mod stake_load;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type State = sp_io::TestExternalities;
const FORMAT: StateVersion = StateVersion::V1;

fn native<I: Encode, O: DecodeAll>(method: &str, input: &I) -> Result<O> {
    let bytes = sdk::api::dispatch(method, &input.encode()).ok_or("unknown native API")?;
    Ok(O::decode_all(&mut &bytes[..])?)
}

fn guest(
    ext: &mut State,
    engine: &WasmExecutor<sp_io::SubstrateHostFunctions>,
    code: &RuntimeCode,
    method: &str,
    data: &[u8],
) -> Result<Vec<u8>> {
    let (result, used_native) = engine.call(
        &mut ext.ext(),
        code,
        method,
        data,
        CallContext::Onchain { import: true },
    );
    if used_native {
        return Err("expected compiled Wasm execution".into());
    }
    Ok(result?)
}

fn root(ext: &mut State) -> H256 {
    ext.execute_with(|| H256::from_slice(&sp_io::storage::root(FORMAT)))
}

fn signed(signer: &Signer, genesis: H256, nonce: u64, action: Action) -> SignedTx {
    let auth = signer.sign_action(&genesis.0, &(nonce, &action).encode());
    SignedTx {
        nonce,
        action,
        auth,
    }
}

fn build(parent: H256, height: u32, miner: Account, transactions: Vec<SignedTx>) -> Result<Block> {
    let state: sdk::ConsensusState = native("SiltApi_consensus_state", &())?;
    let (stage, logs) =
        if !state.pos_active && state.terminal_height.is_none_or(|end| height <= end) {
            let stamp = (state.last_timestamp + 3000, state.next_difficulty);
            (
                Stage::Pow(miner),
                vec![DigestItem::PreRuntime(sdk::ENGINE, stamp.encode())],
            )
        } else {
            (Stage::Pos, vec![])
        };
    let draft = Header::new(height, H256::zero(), H256::zero(), parent, Digest { logs });
    let _: sp_runtime::ExtrinsicInclusionMode = native("Core_initialize_block", &draft)?;
    let extrinsics: Vec<_> = std::iter::once(sdk::stage_extrinsic(stage))
        .chain(transactions.into_iter().map(sdk::transaction_extrinsic))
        .collect();
    for xt in &extrinsics {
        let outcome: sp_runtime::ApplyExtrinsicResult = native("BlockBuilder_apply_extrinsic", xt)?;
        if outcome != Ok(Ok(())) {
            return Err(format!("invalid block candidate: {outcome:?}").into());
        }
    }
    Ok(Block {
        header: native("BlockBuilder_finalize_block", &())?,
        extrinsics,
    })
}

fn run() -> Result<()> {
    let path = env::args_os()
        .nth(1)
        .ok_or("usage: sdk_runtime RUNTIME.wasm")?;
    let bytes = fs::read(path)?;
    let fetch = WrappedRuntimeCode(bytes.as_slice().into());
    let digest = Sha256::digest(&bytes);
    let code = RuntimeCode {
        code_fetcher: &fetch,
        hash: digest.to_vec(),
        heap_pages: None,
    };
    let engine = WasmExecutor::<sp_io::SubstrateHostFunctions>::builder().build();
    if env::args().nth(2).as_deref() == Some("--stake-load") {
        return stake_load::run(&bytes, &code, &engine);
    }
    let spec = Genesis {
        pow_blocks: 9,
        snapshot_height: 6,
        bootstrap_height: 3,
        anchored_launch: true,
        economy: true,
        sessions: true,
        mining_start_ms: 1000,
        difficulty: 1,
        seats: 1,
        min_signers: 1,
        min_signing_stake: 100,
        min_self_bond: 100,
        maturity: 1,
        ..Default::default()
    };
    let storage = sdk::genesis_storage(&spec, bytes.clone())?;
    let mut author = State::new_with_code_and_state(&bytes, storage, FORMAT);
    let mut verifying = State::new_with_code_and_state(&bytes, Default::default(), FORMAT);
    let genesis_json = serde_json::to_vec(&spec)?;
    let encoded = guest(
        &mut verifying,
        &engine,
        &code,
        "GenesisBuilder_build_state",
        &genesis_json.encode(),
    )?;
    std::result::Result::<(), String>::decode_all(&mut &encoded[..])??;
    let genesis_root = root(&mut author);
    if genesis_root != root(&mut verifying) {
        return Err("genesis storage disagrees".into());
    }
    let genesis = Header::new(
        0,
        BlakeTwo256::ordered_trie_root(Vec::new(), FORMAT),
        genesis_root,
        H256::zero(),
        Digest::default(),
    )
    .hash();
    if guest(&mut verifying, &engine, &code, "Core_version", &[])? != sdk::VERSION.encode() {
        return Err("SDK runtime versions disagree".into());
    }
    let signer = Signer::from_seed(&[11; 32]);
    let mut parent = genesis;
    let mut roots = Sha256::new();
    for height in 1..=12 {
        let tx = match height {
            2 => Some(signed(&signer, genesis, 0, Action::Bond { amount: 100 })),
            11 => Some(signed(
                &signer,
                genesis,
                1,
                Action::Paid {
                    fee: FeePayment::Native,
                    call: EconomicCall::Transfer {
                        to: [2; 32],
                        amount: 13,
                    },
                },
            )),
            12 => Some(signed(
                &signer,
                genesis,
                2,
                Action::Paid {
                    fee: FeePayment::Native,
                    call: EconomicCall::Transfer {
                        to: [2; 32],
                        amount: u64::MAX,
                    },
                },
            )),
            _ => None,
        };
        let block = author
            .execute_with(|| build(parent, height, signer.account(), tx.into_iter().collect()))?;
        let result = guest(
            &mut verifying,
            &engine,
            &code,
            "Core_execute_block",
            &block.encode(),
        )?;
        <()>::decode_all(&mut &result[..])?;
        let head = root(&mut verifying);
        if head != root(&mut author) || &head != block.header.state_root() {
            return Err(format!("state root mismatch at height {height}").into());
        }
        let query = silt_runtime::holder::Query::Supply.encode();
        let native_supply =
            author.execute_with(|| sdk::api::dispatch("SiltApi_holder_query", &query).unwrap());
        if native_supply
            != guest(
                &mut verifying,
                &engine,
                &code,
                "SiltApi_holder_query",
                &query,
            )?
        {
            return Err(format!("supply mismatch at height {height}").into());
        }
        if height >= 11 {
            let receipts = verifying.execute_with(silt_runtime::economy::receipts);
            if receipts.len() != 1 || receipts[0].error.is_some() != (height == 12) {
                return Err("paid receipt disagrees with the actual call".into());
            }
        }
        author.commit_all()?;
        verifying.commit_all()?;
        parent = block.header.hash();
        roots.update(head);
    }
    let (pow, pos) = verifying.execute_with(|| {
        (
            silt_runtime::pallet::PowIssued::<silt_runtime::Runtime>::get(),
            silt_runtime::pallet::PosIssued::<silt_runtime::Runtime>::get(),
        )
    });
    if pow != 2_250_000_000 || pos != 750_000_000 {
        return Err("handoff issued the wrong subsidy".into());
    }
    println!(
        "{}",
        serde_json::json!({"wasmSha256":hex::encode(digest),"genesis":format!("{genesis:#x}"),"height":12,"finalHash":format!("{parent:#x}"),"stateRootsSha256":hex::encode(roots.finalize()),"powGrains":pow,"posGrains":pos,"firstPos":10,"signedTransactions":3,"chargedFailedCalls":1})
    );
    Ok(())
}

fn main() -> Result<()> {
    run()
}
