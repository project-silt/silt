//! Measure the election and payout paths with stake earned on the measured chain.
use super::*;
use silt_runtime::{pallet, Runtime, BASE_FEE};
use std::{collections::BTreeMap, time::Instant};

type Engine = WasmExecutor<sp_io::SubstrateHostFunctions>;

struct Timer<'a> {
    author: State,
    checker: State,
    authority: Signer,
    engine: &'a Engine,
    code: &'a RuntimeCode<'a>,
    genesis: H256,
    parent: H256,
    height: u32,
    samples: BTreeMap<&'static str, Vec<(u128, u128)>>,
}

impl Timer<'_> {
    fn block(&mut self, txs: Vec<SignedTx>, group: Option<&'static str>) -> Result<()> {
        let expected = txs.len();
        self.height += 1;
        let start = Instant::now();
        let block = self
            .author
            .execute_with(|| build(self.parent, self.height, self.authority.account(), txs))?;
        let native_ns = start.elapsed().as_nanos();
        let wire = block.encode();
        let start = Instant::now();
        guest(
            &mut self.checker,
            self.engine,
            self.code,
            "Core_execute_block",
            &wire,
        )?;
        let wasm_ns = start.elapsed().as_nanos();
        if let Some(group) = group {
            self.samples
                .entry(group)
                .or_default()
                .push((native_ns, wasm_ns));
        }
        if root(&mut self.author) != root(&mut self.checker) {
            return Err("staking load state root mismatch".into());
        }
        self.checker.execute_with(|| -> Result<()> {
            let receipts = silt_runtime::economy::receipts();
            let failures = receipts.iter().filter(|r| r.error.is_some()).count();
            if receipts.len() != expected
                || failures != usize::from(group == Some("paid_failed_bond"))
            {
                return Err(format!(
                    "unexpected transaction outcome at height {}: {receipts:?}",
                    self.height
                )
                .into());
            }
            Ok(())
        })?;
        self.author.commit_all()?;
        self.checker.commit_all()?;
        self.parent = block.header.hash();
        Ok(())
    }
}

fn summary(samples: &[u128]) -> serde_json::Value {
    let mut ordered = samples.to_vec();
    ordered.sort_unstable();
    serde_json::json!({"n":ordered.len(),"medianNs":ordered[(ordered.len()-1)/2] as u64,
        "p95Ns":ordered[(ordered.len()*95).div_ceil(100)-1] as u64,"maxNs":ordered.last().unwrap().to_owned() as u64})
}

fn measure(
    bytes: &[u8],
    code: &RuntimeCode,
    engine: &Engine,
    candidates: usize,
    nominators: usize,
    seats: u16,
) -> Result<serde_json::Value> {
    let population = candidates + nominators;
    // Every actor pays its own fee for bonding/nominating and for measured transfers.
    let senders = population.min(64);
    let funding = (7 + 512usize.div_ceil(senders)) as u64 * BASE_FEE;
    let cost = (funding + BASE_FEE) * population as u64;
    let initial = 4 + cost.div_ceil(silt_runtime::INITIAL_SUBSIDY) as u32;
    let bootstrap = initial
        + (population.div_ceil(64) + candidates.div_ceil(64) + nominators.div_ceil(64)) as u32
        + 2;
    let spec = Genesis {
        pow_blocks: bootstrap + 8,
        snapshot_height: bootstrap + 4,
        bootstrap_height: bootstrap,
        anchored_launch: true,
        economy: true,
        sessions: true,
        mining_start_ms: 1_000,
        difficulty: 1,
        seats,
        min_signers: u32::from(seats),
        min_signing_stake: 2_000_000,
        min_self_bond: 1000,
        maturity: 1,
        ..Default::default()
    };
    let mut author =
        State::new_with_code_and_state(bytes, sdk::genesis_storage(&spec, bytes.to_vec())?, FORMAT);
    let mut checker = State::new_with_code_and_state(bytes, Default::default(), FORMAT);
    let data = guest(
        &mut checker,
        engine,
        code,
        "GenesisBuilder_build_state",
        &serde_json::to_vec(&spec)?.encode(),
    )?;
    std::result::Result::<(), String>::decode_all(&mut &data[..])??;
    if root(&mut author) != root(&mut checker) {
        return Err("SDK stake profile genesis mismatch".into());
    }
    let genesis = Header::new(
        0,
        BlakeTwo256::ordered_trie_root(Vec::new(), FORMAT),
        root(&mut author),
        H256::zero(),
        Digest::default(),
    )
    .hash();
    let mut chain = Timer {
        author,
        checker,
        genesis,
        parent: genesis,
        height: 0,
        engine,
        code,
        authority: Signer::from_seed(&[0xff; 32]),
        samples: BTreeMap::new(),
    };
    let keys: Vec<_> = (0..population)
        .map(|id| {
            let mut seed = [0; 32];
            seed[..8].copy_from_slice(&(id as u64).to_le_bytes());
            Signer::from_seed(&seed)
        })
        .collect();
    let accounts: Vec<_> = keys.iter().map(Signer::account).collect();
    while chain.height < initial {
        chain.block(vec![], None)?
    }
    for (batch, recipients) in accounts.chunks(64).enumerate() {
        let txs = recipients
            .iter()
            .enumerate()
            .map(|(i, &to)| {
                signed(
                    &chain.authority,
                    chain.genesis,
                    (batch * 64 + i) as u64,
                    Action::Transfer {
                        to,
                        amount: funding,
                    },
                )
            })
            .collect();
        chain.block(txs, None)?;
    }
    for group in keys[..candidates].chunks(64) {
        chain.block(
            group
                .iter()
                .map(|key| signed(key, genesis, 0, Action::Bond { amount: 1000 }))
                .collect(),
            None,
        )?;
    }
    let targets = candidates.min(16);
    for (batch, actors) in keys[candidates..].chunks(64).enumerate() {
        let txs = actors
            .iter()
            .enumerate()
            .map(|(i, key)| {
                // Every nominator backs the largest candidate and a rotating set of distinct others.
                let mut approvals = vec![accounts[0]];
                approvals.extend(
                    (0..targets - 1).map(|j| accounts[1 + (batch * 64 + i + j) % (candidates - 1)]),
                );
                signed(
                    key,
                    genesis,
                    0,
                    Action::Nominate {
                        amount: 1_000,
                        targets: approvals,
                    },
                )
            })
            .collect();
        chain.block(txs, None)?;
    }
    while chain.height + 1 < bootstrap {
        chain.block(vec![], None)?
    }
    chain.block(vec![], Some("unfunded_election_height"))?;
    chain.block(
        vec![signed(
            &keys[0],
            genesis,
            1,
            Action::Bond { amount: u64::MAX },
        )],
        Some("paid_failed_bond"),
    )?;
    chain.block(
        vec![signed(
            &keys[0],
            genesis,
            2,
            Action::Bond { amount: 3_000_000 },
        )],
        Some("first_funded_election"),
    )?;
    let first = chain
        .author
        .execute_with(pallet::FirstElection::<Runtime>::get)
        .ok_or("missing funded election")?;
    if first != chain.height {
        return Err("unexpected first election height".into());
    }
    for offset in 1..=8 {
        chain.block(vec![], (offset == 4).then_some("successor_election"))?;
    }
    chain.block(vec![], Some("first_staking_block"))?;
    let mut nonces: Vec<_> = keys[..senders]
        .iter()
        .map(|key| {
            chain
                .author
                .execute_with(|| pallet::NextNonce::<Runtime>::get(key.account()))
        })
        .collect();
    for offset in 1..=32 {
        let (txs, group) = if offset % 16 == 15 {
            (vec![], "session_turnover")
        } else if (16..24).contains(&offset) {
            let txs = (0..64)
                .map(|i| {
                    let from = i % senders;
                    let tx = signed(
                        &keys[from],
                        genesis,
                        nonces[from],
                        Action::Transfer {
                            to: accounts[(from + 1) % population],
                            amount: 1,
                        },
                    );
                    nonces[from] += 1;
                    tx
                })
                .collect();
            (txs, "64_signed_transfers")
        } else {
            (vec![], "ordinary_staking_payout")
        };
        chain.block(txs, Some(group))?;
    }
    let exposures = chain.checker.execute_with(pallet::Elected::<Runtime>::get);
    let mut unique = std::collections::BTreeSet::new();
    for backing in exposures.values() {
        unique.extend(backing.keys().copied());
    }
    let counted = chain.checker.execute_with(|| {
        (
            silt_runtime::NativeHoldings::from_records().unwrap(),
            sdk::transactions::NativeTotals::<Runtime>::get(),
        )
    });
    if counted.0 != counted.1 {
        return Err("funded stake fixture failed native custody audit".into());
    }
    let groups: serde_json::Map<String, serde_json::Value> = chain
        .samples
        .into_iter()
        .map(|(label, samples)| {
            let (native, wasm): (Vec<_>, Vec<_>) = samples.into_iter().unzip();
            (
                label.into(),
                serde_json::json!({"nativeAuthor":summary(&native),"wasmImport":summary(&wasm)}),
            )
        })
        .collect();
    Ok(
        serde_json::json!({"candidates":candidates,"nominators":nominators,"targetsPerNominator":targets,
        "seats":seats,"fundedElectionHeight":first,"positiveRewardAccounts":unique.len(),"finalHeight":chain.height,"groups":groups}),
    )
}

pub(super) fn run(bytes: &[u8], code: &RuntimeCode, engine: &Engine) -> Result<()> {
    for (candidates, nominators, seats) in [
        (4, 16, 4),
        (16, 64, 4),
        (64, 256, 4),
        (128, 512, 4),
        (64, 256, 16),
    ] {
        println!(
            "{}",
            measure(bytes, code, engine, candidates, nominators, seats)?
        )
    }
    Ok(())
}

// Replay the exact production entry point which the runtime used to author
// each case. Compute state roots and a separate storage proof outside the timer.
#[cfg(unix)]
fn cpu_time_ns(whole_process: bool) -> Option<u128> {
    let mut clock = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // clock points to a writable native timespec for this synchronous query.
    let clock_id = if whole_process {
        libc::CLOCK_PROCESS_CPUTIME_ID
    } else {
        libc::CLOCK_THREAD_CPUTIME_ID
    };
    let status = unsafe { libc::clock_gettime(clock_id, &mut clock) };
    (status == 0).then(|| (clock.tv_sec as u128) * 1_000_000_000 + clock.tv_nsec as u128)
}
#[cfg(not(unix))]
fn cpu_time_ns(_: bool) -> Option<u128> {
    None
}

pub(super) fn capacity(code: &RuntimeCode, engine: &Engine, dir: &std::path::Path) -> Result<()> {
    type Fixture = (Vec<(Vec<u8>, Vec<u8>)>, String, Vec<u8>, Vec<u8>, Vec<u8>);
    let mut cases = BTreeMap::new();
    for label in [
        "founding_64",
        "turnover_64",
        "founding_512",
        "turnover_512",
        "founding_1024",
        "turnover_1024",
        "certificate_64",
        "reward_1024",
        "payee_reward_1024",
        // Repeat the same first election after the remaining seven cases to
        // distinguish host startup work from the steady-state guest call.
        "founding_64_warm",
    ] {
        if label == "payee_reward_1024" && !dir.join("payee_reward_1024.scale").is_file() {
            continue;
        }
        let fixture_label = label.strip_suffix("_warm").unwrap_or(label);
        let data = fs::read(dir.join(format!("{fixture_label}.scale")))?;
        let (records, method, input, expected, expected_root) =
            Fixture::decode_all(&mut &data[..])?;
        let storage = sp_core::storage::Storage {
            top: records.into_iter().collect(),
            children_default: Default::default(),
        };
        let guest_code = storage
            .top
            .get(sp_core::storage::well_known_keys::CODE)
            .ok_or("missing runtime code in staking fixture")?
            .clone();
        if Sha256::digest(&guest_code)[..] != code.hash {
            return Err("staking fixture refers to a different Wasm binary".into());
        }
        let mut ext = State::new_with_code_and_state(&guest_code, storage, FORMAT);
        ext.commit_all()?;
        let mut overlay = sp_state_machine::OverlayedChanges::default();
        let (value, proof) = sp_state_machine::prove_execution(
            &mut ext.backend,
            &mut overlay,
            engine,
            &method,
            &input,
            code,
            FORMAT,
            None,
        )
        .map_err(|e| format!("{e:?}"))?;
        if value != expected {
            return Err(format!("{label} proof output mismatch").into());
        }
        let mut samples = Vec::new();
        let mut cpu_samples = Vec::new();
        let mut thread_samples = Vec::new();
        for round in 0..=8 {
            ext.execute_with(sp_io::storage::start_transaction);
            let start_cpu = cpu_time_ns(true);
            let start_thread = cpu_time_ns(false);
            let start = Instant::now();
            let result = guest(&mut ext, engine, code, &method, &input)?;
            let elapsed = start.elapsed().as_nanos();
            let thread = cpu_time_ns(false)
                .zip(start_thread)
                .map(|(end, start)| end - start);
            let cpu = cpu_time_ns(true)
                .zip(start_cpu)
                .map(|(end, start)| end - start);
            if result != expected || root(&mut ext).as_bytes() != expected_root {
                return Err(format!("{label} native/Wasm state mismatch").into());
            }
            ext.execute_with(sp_io::storage::rollback_transaction);
            if round > 0 {
                samples.push(elapsed);
                cpu_samples.extend(cpu);
                thread_samples.extend(thread);
            }
        }
        cases.insert(
            label,
            serde_json::json!({"productionMethod":method,"time":summary(&samples),
            "processCpu":(!cpu_samples.is_empty()).then(|| summary(&cpu_samples)),
            "callingThreadCpu":(!thread_samples.is_empty()).then(|| summary(&thread_samples)),
            "wallNsBySample": samples.iter().map(|&n| n as u64).collect::<Vec<_>>(),
            "processCpuNsBySample": cpu_samples.iter().map(|&n| n as u64).collect::<Vec<_>>(),
            "callingThreadCpuNsBySample": thread_samples.iter().map(|&n| n as u64).collect::<Vec<_>>(),
            "proofBytes":proof.encoded_size(),"stateRoot":hex::encode(expected_root)}),
        );
    }
    println!(
        "{}",
        serde_json::json!({"scope":"Local single-host compiled Wasm runtime calls on funded synthetic stake; full core block import, disk, peer communications and vote creation are outside these timers.",
        "wasmSha256":hex::encode(&code.hash),"configuredSeats":64,"totalFundedPositions":1024,
        "candidateCounts":[64,512,1024],"nominationsByShape":[960,512,0],
        "targetsPerNomination":16,"verifiedSignatures":64,"results":cases})
    );
    Ok(())
}
