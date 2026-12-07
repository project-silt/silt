//! Local costs of native economic calls on a committed in-memory FRAME trie.
//! The large fixture uses a synthetic historical tip. It is not a replay receipt.
use frame_support::BoundedVec;
use silt_runtime::{
    economy,
    market::{self, MarketCall, Side},
    pallet,
    subnets::{
        self, Admission, AssetId, Assignment, Instruction, Output, Policy, Rules, Split, SubnetCall,
    },
    Account, Genesis, Payload, Runtime, System,
};
use std::{hint::black_box, time::Instant};

const OWNER: Account = [0xbe; 32];
const WORKER: Account = [0xca; 32];
const DOMAIN: [u8; 32] = [0x50; 32];
const START_HEIGHT: u32 = 100_000_000;

fn sample(name: &str, size: u32, count: u32, mut op: impl FnMut(u32)) {
    let mut times = Vec::new();
    for round in 0..count {
        let start = Instant::now();
        op(round);
        times.push(start.elapsed().as_nanos());
    }
    report(name, size, times);
}
fn report(name: &str, size: u32, mut times: Vec<u128>) {
    times.sort_unstable();
    let n = times.len();
    println!("{{\"operation\":\"{name}\",\"idle_subnets\":{size},\"samples\":{n},\"median_ns\":{},\"p95_ns\":{},\"max_ns\":{}}}",
             times[n/2],times[(95*n).div_ceil(100)-1], times[n-1]);
}
fn call(who: &Account, height: u32, action: &SubnetCall) {
    subnets::dispatch(who, &DOMAIN, height, action).unwrap();
}
fn template() -> Rules {
    Rules {
        policy: Policy::Dot,
        split: Split {
            miner: 10_000,
            reviewers: 0,
            owner: 0,
        },
        admission: Admission::Open,
    }
}
fn register(id: AssetId, rules: Rules, height: u32) {
    call(
        &OWNER,
        height,
        &SubnetCall::Register {
            id,
            rules,
            fixed: true,
            lot_size: 1,
            max_burn: subnets::GRAIN_UNIT,
            bootstrap_miner: None,
        },
    );
}
fn full_program(leaves: usize, code: &mut Vec<Instruction>) {
    if leaves == 1 {
        code.push(Instruction::Input(0));
    } else {
        full_program(leaves / 2, code);
        full_program(leaves / 2, code);
        code.push(Instruction::Add);
    }
}

fn run(size: u32) {
    let config = Genesis {
        pow_blocks: 300_000_000,
        snapshot_height: 280_000_000,
        bootstrap_height: 260_000_000,
        difficulty: 1,
        seats: 2,
        min_signers: 2,
        min_self_bond: 1,
        min_signing_stake: 2,
        maturity: 1,
        anchored_launch: true,
        economy: true,
        ..Default::default()
    };
    let mut env = sp_io::TestExternalities::new(silt_runtime::genesis_storage(&config).unwrap());
    let id: AssetId = b"LOAD".to_vec().try_into().unwrap();
    env.execute_with(|| {
        let issued = silt_runtime::issued_through(START_HEIGHT);
        pallet::Free::<Runtime>::insert(OWNER, issued);
        pallet::PowIssued::<Runtime>::put(issued);
        System::set_block_number(START_HEIGHT);
        let mut code = Vec::new();
        full_program(64, &mut code);
        let policy = Policy::Program {
            arity: 1,
            code: code.try_into().unwrap(),
        };
        register(
            id.clone(),
            Rules {
                policy,
                ..template()
            },
            1,
        );
        for n in 1..=size {
            let ticker = format!("S{n}").into_bytes().try_into().unwrap();
            register(ticker, template(), 1 + 19_200 * n);
        }
    });
    env.commit_all().unwrap();
    env.execute_with(||{
        let mut key=Vec::<u8>::new();
        let mut records=0;
        let mut bytes=0;
        while let Some(next)=sp_io::storage::next_key(&key){
            bytes+=next.len()+sp_io::storage::get(&next).unwrap().len();
            key=next;records+=1;
        }
        println!("{{\"operation\":\"live_storage\",\"idle_subnets\":{size},\"keys\":{records},\"key_value_bytes\":{bytes}}}");
    });
    // Include SCALE roots and the same monetary audit as block import. Each
    // sample commits before timing the next one. The commit itself is excluded.
    let mut empty = Vec::new();
    for i in 1..=24 {
        let start = Instant::now();
        env.execute_with(|| {
            silt_runtime::apply_block(
                &DOMAIN,
                &[88; 32],
                START_HEIGHT + i,
                &Payload::Pow {
                    miner: OWNER,
                    txs: vec![],
                },
            )
            .unwrap();
        });
        empty.push(start.elapsed().as_nanos());
        env.commit_all().unwrap();
    }
    report("empty_runtime_block", size, empty);
    let mut checks = Vec::new();
    for round in 0..48 {
        let height = START_HEIGHT + 100 + round;
        env.execute_with(|| {
            call(
                &OWNER,
                height,
                &SubnetCall::Open {
                    id: id.clone(),
                    version: 1,
                    worker: WORKER,
                    deadline: height + 1,
                    assignment: Assignment::Program {
                        inputs: BoundedVec::try_from(vec![2]).unwrap(),
                    },
                    bounty: 0,
                    fee_per_vote: 0,
                },
            );
        });
        env.commit_all().unwrap();
        let start = Instant::now();
        env.execute_with(|| {
            call(
                &WORKER,
                height,
                &SubnetCall::Submit {
                    id: id.clone(),
                    task: u64::from(round) + 1,
                    output: Output::Integer(128),
                },
            )
        });
        checks.push(start.elapsed().as_nanos());
        env.commit_all().unwrap();
    }
    report("verify_127_instructions_and_settle", size, checks);
    env.execute_with(|| {
        sample("single_subnet_read", size, 250, |_| {
            black_box(subnets::get(&id).unwrap());
        });
        sample("registry_page_16", size, 100, |_| {
            black_box(subnets::page(None, 16).unwrap());
        });
        sample("all_subnets_snapshot", size, 5, |_| {
            black_box(economy::snapshot().unwrap());
        });
    });
    for makers in [1u32, 32, 256] {
        let mut matches = Vec::new();
        for _round in 0..8 {
            env.execute_with(|| {
                for i in 0..makers {
                    let mut who = [0x41; 32];
                    who[..4].copy_from_slice(&i.to_le_bytes());
                    // Move existing native supply from owner to maker without charging signature fees.
                    pallet::Free::<Runtime>::mutate(OWNER, |v| *v -= 1);
                    pallet::Free::<Runtime>::mutate(who, |v| *v += 1);
                    market::dispatch(
                        &who,
                        START_HEIGHT,
                        &MarketCall::Place {
                            asset: id.clone(),
                            side: Side::Buy,
                            quantity: 1,
                            price: 1,
                        },
                    )
                    .unwrap();
                }
            });
            env.commit_all().unwrap();
            let start = Instant::now();
            env.execute_with(|| {
                market::dispatch(
                    &WORKER,
                    START_HEIGHT,
                    &MarketCall::Place {
                        asset: id.clone(),
                        side: Side::Sell,
                        quantity: u64::from(makers),
                        price: 1,
                    },
                )
                .unwrap()
            });
            matches.push(start.elapsed().as_nanos());
            env.commit_all().unwrap();
            env.execute_with(|| {
                market::audit_book(&id).unwrap();
                subnets::audit(&id, market::token_escrow(&id)).unwrap();
            });
        }
        report(&format!("match_{makers}_distinct_makers"), size, matches);
    }
}

fn main() {
    let signer = silt_consensus::Signer::from_seed(&[23; 32]);
    let payload = [19u8; 320];
    let sig = signer.sign_action(&DOMAIN, &payload);
    sample("verify_ml_dsa65", 0, 256, |_| {
        assert_eq!(
            black_box(silt_consensus::verify_action(&DOMAIN, &payload, &sig)).unwrap(),
            signer.account()
        );
    });
    for size in [0, 128, 2048] {
        run(size);
    }
}
