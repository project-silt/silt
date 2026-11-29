//! Exercise the runtime with real mined funds and signed transfers on an in-memory trie.
//! Timings exclude signing and block consensus. Emit one JSON record per population.
use codec::Encode;
use silt_consensus::Signer;
use silt_runtime::{
    economy, issued_through, pallet, Action, Genesis, Header, Payload, Runtime, SignedTx, BASE_FEE,
};
use sp_runtime::traits::{BlakeTwo256, Hash, Header as HeaderT};
use std::time::Instant;

const TRANSFERS: usize = 64;
const SAMPLES: usize = 32;

#[cfg(feature = "sdk")]
fn sdk_dispatch<I: Encode, O: codec::DecodeAll>(method: &str, args: &I) -> O {
    let output = silt_runtime::sdk::api::dispatch(method, &args.encode()).unwrap();
    O::decode_all(&mut &output[..]).unwrap()
}

#[cfg(feature = "sdk")]
fn build_sdk(parent: [u8; 32], height: u32, body: Payload) -> Header {
    use silt_runtime::sdk::{
        stage_extrinsic, transaction_extrinsic, ConsensusState, Stage, ENGINE,
    };
    use sp_runtime::generic::{Digest, DigestItem};
    let (stage, transactions) = match body {
        Payload::Pow { miner, txs } => (Stage::Pow(miner), txs),
        Payload::Pos => (Stage::Pos, Vec::new()),
        Payload::PosTransactions { txs } => (Stage::Pos, txs),
    };
    let logs = if matches!(stage, Stage::Pow(_)) {
        let state: ConsensusState = sdk_dispatch("SiltApi_consensus_state", &());
        vec![DigestItem::PreRuntime(
            ENGINE,
            (state.last_timestamp + 3_000, state.next_difficulty).encode(),
        )]
    } else {
        vec![]
    };
    let draft = Header::new(
        height,
        Default::default(),
        Default::default(),
        parent.into(),
        Digest { logs },
    );
    let _: sp_runtime::ExtrinsicInclusionMode = sdk_dispatch("Core_initialize_block", &draft);
    for extrinsic in core::iter::once(stage_extrinsic(stage))
        .chain(transactions.into_iter().map(transaction_extrinsic))
    {
        let result: sp_runtime::ApplyExtrinsicResult =
            sdk_dispatch("BlockBuilder_apply_extrinsic", &extrinsic);
        result.unwrap().unwrap();
    }
    sdk_dispatch("BlockBuilder_finalize_block", &())
}

struct Chain {
    ext: sp_io::TestExternalities,
    genesis: [u8; 32],
    parent: [u8; 32],
    height: u32,
}

impl Chain {
    fn new() -> Self {
        let config = Genesis {
            pow_blocks: 8,
            snapshot_height: 6,
            bootstrap_height: 3,
            anchored_launch: true,
            economy: true,
            sessions: true,
            difficulty: 1,
            seats: 1,
            min_signers: 1,
            min_signing_stake: 5,
            min_self_bond: 5,
            maturity: 1,
            ..Default::default()
        };
        #[cfg(not(feature = "sdk"))]
        let storage = silt_runtime::genesis_storage(&config).unwrap();
        #[cfg(feature = "sdk")]
        let storage = {
            let wasm = std::fs::read(
                std::env::var("SILT_RUNTIME_WASM")
                    .expect("supply the Wasm used by the SDK genesis"),
            )
            .unwrap();
            silt_runtime::sdk::genesis_storage(
                &Genesis {
                    mining_start_ms: 1_000,
                    ..config
                },
                wasm,
            )
            .unwrap()
        };
        let code = storage
            .top
            .get(sp_core::storage::well_known_keys::CODE)
            .cloned()
            .unwrap_or_default();
        let mut ext = sp_io::TestExternalities::new_with_code(&code, storage);
        let genesis = ext.execute_with(|| {
            let version = sp_core::storage::StateVersion::V1;
            let root: [u8; 32] = sp_io::storage::root(version).try_into().unwrap();
            Header::new(
                0,
                BlakeTwo256::ordered_trie_root(Vec::new(), version),
                root.into(),
                Default::default(),
                Default::default(),
            )
            .hash()
            .0
        });
        Self {
            ext,
            genesis,
            parent: genesis,
            height: 0,
        }
    }

    fn sign(&self, key: &Signer, nonce: u64, action: Action) -> SignedTx {
        let auth = key.sign_action(&self.genesis, &(nonce, &action).encode());
        SignedTx {
            nonce,
            action,
            auth,
        }
    }

    // Split execution and trie-commit time. Verify each receipt outside both timers.
    fn block(&mut self, body: Payload) -> (u128, u128) {
        let expected = match &body {
            Payload::Pow { txs, .. } | Payload::PosTransactions { txs } => txs.len(),
            Payload::Pos => 0,
        };
        self.height += 1;
        let start = Instant::now();
        #[cfg(not(feature = "sdk"))]
        let header = self.ext.execute_with(|| {
            silt_runtime::apply_block(&self.genesis, &self.parent, self.height, &body).unwrap()
        });
        #[cfg(feature = "sdk")]
        let header = self
            .ext
            .execute_with(|| build_sdk(self.parent, self.height, body));
        self.parent = header.hash().0;
        let elapsed = start.elapsed().as_nanos();
        let commit = Instant::now();
        self.ext.commit_all().unwrap();
        let commit_elapsed = commit.elapsed().as_nanos();
        self.ext.execute_with(|| {
            let receipts = economy::receipts();
            assert_eq!(receipts.len(), expected);
            assert!(receipts
                .iter()
                .all(|r| r.error.is_none() && r.fee == BASE_FEE));
        });
        (elapsed, commit_elapsed)
    }
}

fn stats(mut samples: Vec<u128>) -> String {
    samples.sort_unstable();
    let n = samples.len();
    format!(
        r#"{{"n":{n},"median_ns":{},"p95_ns":{},"max_ns":{}}}"#,
        samples[(n - 1) / 2],
        samples[(95 * n).div_ceil(100) - 1],
        samples[n - 1]
    )
}

fn run(population: usize) {
    let mut chain = Chain::new();
    let owner = Signer::from_seed(&[0xff; 32]);
    let bond = 100_000_000;
    for height in 1..=8 {
        let txs = if height == 2 {
            vec![chain.sign(&owner, 0, Action::Bond { amount: bond })]
        } else {
            Vec::new()
        };
        chain.block(Payload::Pow {
            miner: owner.account(),
            txs,
        });
    }
    chain.block(Payload::Pos);

    let signers: Vec<_> = (0..population)
        .map(|i| {
            let mut seed = [0u8; 32];
            seed[..8].copy_from_slice(&(i as u64).to_le_bytes());
            Signer::from_seed(&seed)
        })
        .collect();
    let total = SAMPLES * TRANSFERS;
    assert_eq!(total % population, 0);
    let turns = (total / population) as u64;
    let funding = (turns + 1) * BASE_FEE;
    let cost = population as u64 * (funding + BASE_FEE);
    while chain
        .ext
        .execute_with(|| pallet::Free::<Runtime>::get(owner.account()))
        < cost
    {
        chain.block(Payload::PosTransactions { txs: vec![] });
    }
    for (batch, recipients) in signers.chunks(TRANSFERS).enumerate() {
        let txs = recipients
            .iter()
            .enumerate()
            .map(|(i, key)| {
                chain.sign(
                    &owner,
                    1 + (batch * TRANSFERS + i) as u64,
                    Action::Transfer {
                        to: key.account(),
                        amount: funding,
                    },
                )
            })
            .collect();
        chain.block(Payload::PosTransactions { txs });
    }
    let mut empty = Vec::new();
    for _ in 0..SAMPLES {
        empty.push(chain.block(Payload::PosTransactions { txs: vec![] }).0);
    }
    let mut exec = Vec::new();
    let mut commit = Vec::new();
    for batch in 0..SAMPLES {
        let txs = (batch * TRANSFERS..(batch + 1) * TRANSFERS)
            .map(|i| {
                chain.sign(
                    &signers[i % population],
                    (i / population) as u64,
                    Action::Transfer {
                        to: signers[(i + 1) % population].account(),
                        amount: 7,
                    },
                )
            })
            .collect();
        let (a, b) = chain.block(Payload::PosTransactions { txs });
        exec.push(a);
        commit.push(b);
    }
    let issued = issued_through(chain.height);
    chain.ext.execute_with(|| {
        for signer in &signers {
            assert_eq!(pallet::NextNonce::<Runtime>::get(signer.account()), turns);
            assert_eq!(
                pallet::Free::<Runtime>::get(signer.account()),
                funding - turns * BASE_FEE
            );
        }
        #[cfg(feature = "sdk")]
        assert_eq!(
            silt_runtime::NativeHoldings::from_records().unwrap(),
            silt_runtime::sdk::transactions::NativeTotals::<Runtime>::get()
        );
        let free: u64 = pallet::Free::<Runtime>::iter_values().sum();
        assert_eq!(free + bond, issued);
        assert_eq!(pallet::Bonds::<Runtime>::get(owner.account()), bond);
    });
    println!(
        concat!(
            r#"{{"active_signing_accounts":{},"transfers_per_block":{},"included_transfers":{},"#,
            r#""height":{},"gross_issued_grains":{},"empty_block":{},"signed_block":{},"trie_commit":{}}}"#
        ),
        population,
        TRANSFERS,
        total,
        chain.height,
        issued,
        stats(empty),
        stats(exec),
        stats(commit)
    );
}

fn main() {
    for population in [64, 512, 2048] {
        run(population);
    }
}
