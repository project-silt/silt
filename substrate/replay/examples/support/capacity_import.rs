//! Import an actual NPoS block against synthetic funded subnets at capacity.
use super::*;
use codec::Encode;
use std::time::Instant;

type Fixture = (u8, Vec<(Vec<u8>, Vec<u8>)>, Vec<u8>);

fn baseline(
    engine: &Engine,
    code: &RuntimeCode,
    bytes: &[u8],
    dir: &Path,
    height: u32,
) -> Result<(Chain, Block)> {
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
    let mut state = State::new_with_code_and_state(bytes, Default::default(), FORMAT);
    let result = guest(
        &mut state,
        engine,
        code,
        "GenesisBuilder_build_state",
        &serde_json::to_vec(&spec)?.encode(),
    )?;
    std::result::Result::<(), String>::decode_all(&mut &result[..])??;
    let genesis = Header::new(
        0,
        BlakeTwo256::ordered_trie_root(vec![], FORMAT),
        root(&mut state),
        H256::zero(),
        Digest::default(),
    )
    .hash();
    let mut baseline = Chain {
        state,
        headers: vec![genesis],
    };
    let original = dir.join("original");
    fs::create_dir(&original)?;
    let last = baseline
        .blocks_with(engine, code, &original, height, None)?
        .ok_or("missing checkpoint")?;
    Ok((baseline, last))
}

fn run(
    engine: &Engine,
    code: &RuntimeCode,
    bytes: &[u8],
    fixtures: &[String],
    dir: &Path,
) -> Result<()> {
    let (baseline, last) = baseline(engine, code, bytes, dir, 25)?;
    let (snapshot, original_root) = baseline.state.into_raw_snapshot();
    let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
    for (index, path) in fixtures.iter().enumerate() {
        let (tag, records, _) = Fixture::decode_all(&mut &fs::read(path)?[..])?;
        if tag != 0 {
            return Err("expected a settlement fixture".into());
        }
        let branch = dir.join(index.to_string());
        fs::create_dir(&branch)?;
        let mut state = State::from_raw_snapshot(snapshot.clone(), original_root, FORMAT);
        let stores = [
            b"SiltEpochs".as_slice(),
            b"SiltSubnets",
            b"SiltDelegation",
            b"SiltKeys",
            b"SiltDiscovery",
        ];
        state.execute_with(|| {
            for name in stores {
                let prefix = sp_io::hashing::twox_128(name);
                let keys: Vec<_> =
                    std::iter::successors(sp_io::storage::next_key(&prefix), |last| {
                        sp_io::storage::next_key(last)
                    })
                    .take_while(|k| k.starts_with(&prefix))
                    .collect();
                for key in keys {
                    sp_io::storage::clear(&key);
                }
                for (key, value) in &records {
                    if key.starts_with(&prefix) {
                        sp_io::storage::set(key, value);
                    }
                }
            }
        });
        state.commit_all()?;
        let mut previous = last.header.clone();
        previous.set_state_root(root(&mut state));
        let mut headers = baseline.headers.clone();
        headers[25] = previous.hash();
        let (pre, pre_root) = state.into_raw_snapshot();
        let mut chain = Chain {
            state: State::from_raw_snapshot(pre.clone(), pre_root, FORMAT),
            headers,
        };
        let before = chain
            .state
            .execute_with(|| silt_runtime::epochs::state(&asset).unwrap());
        if before.through != 22 {
            return Err("fixture is not due at block 26".into());
        }
        let block = chain
            .blocks_with(
                engine,
                code,
                &branch,
                26,
                Some(Action::Transfer {
                    to: Signer::from_seed(&[78; 32]).account(),
                    amount: 1,
                }),
            )?
            .ok_or("no block produced")?;
        let receipts = chain
            .state
            .execute_with(|| silt_runtime::epochs::state(&asset).unwrap().last.unwrap());
        if receipts.through != 26 || receipts.payouts.len() != before.members.len() {
            return Err("subnet did not pay all UIDs".into());
        }
        chain
            .state
            .execute_with(|| silt_runtime::subnets::audit(&asset, 0))?;
        let wire = block.encode();
        let mut verifier = State::from_raw_snapshot(pre, pre_root, FORMAT);
        let mut overlay = sp_state_machine::OverlayedChanges::default();
        let (_, proof) = sp_state_machine::prove_execution(
            &mut verifier.backend,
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
        for i in 0..=12 {
            verifier.execute_with(sp_io::storage::start_transaction);
            let start = Instant::now();
            guest(&mut verifier, engine, code, "Core_execute_block", &wire)?;
            let took = start.elapsed().as_nanos() as u64;
            if &root(&mut verifier) != block.header.state_root() {
                return Err("import root mismatch".into());
            }
            verifier.execute_with(sp_io::storage::rollback_transaction);
            if i > 0 {
                times.push(took);
            }
        }
        times.sort_unstable();
        let label = Path::new(path).file_stem().unwrap().to_string_lossy();
        println!(
            "{}",
            serde_json::json!({
               "case":label, "block":26, "uids":before.members.len(), "committeeSize":1,
               "extrinsics":block.extrinsics.len(),"wireBytes":wire.len(),"samples":times.len(),
               "medianNs":times[6],"maxNs":times[11],"proofBytes":proof.encoded_size(),
               "compactProofBytes":proof.encoded_compact_size::<sp_core::Blake2Hasher>(pre_root),
               "paidGrains":receipts.issued,"finalStateRoot":format!("{:#x}",block.header.state_root()),
               "productionWasmSha256":hex::encode(Sha256::digest(bytes))
            })
        );
    }
    Ok(())
}

pub(crate) fn profile_capacity(
    engine: &Engine,
    code: &RuntimeCode,
    bytes: &[u8],
    fixtures: &[String],
) -> Result<()> {
    if fixtures.is_empty() {
        return Err("pass at least one populated epoch fixture".into());
    }
    let dir = env::temp_dir().join(format!("silt-capacity-block-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = run(engine, code, bytes, fixtures, &dir);
    fs::remove_dir_all(&dir)?;
    result
}

pub(crate) fn profile_scheduler(
    engine: &Engine,
    code: &RuntimeCode,
    bytes: &[u8],
    fixture: &Path,
    check_withdrawal: bool,
) -> Result<()> {
    let dir = env::temp_dir().join(format!("silt-scheduler-block-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = scheduler_blocks(engine, code, bytes, fixture, &dir, check_withdrawal);
    fs::remove_dir_all(&dir)?;
    result
}

pub(crate) fn profile_grading(
    engine: &Engine, code: &RuntimeCode, bytes: &[u8], fixture: &Path,
) -> Result<()> {
    type GradingFixture = (Vec<(Vec<u8>, Vec<u8>)>, [EpochCall; 2]);
    let (records, calls) = GradingFixture::decode_all(&mut &fs::read(fixture)?[..])?;
    let dir = env::temp_dir().join(format!("silt-grade-block-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = (|| -> Result<()> {
        let (mut chain, mut verifier, branch) = subnet_fixture(engine, code, bytes, &dir, 14, records)?;
        let mut results = Vec::new();
        for (height, call) in (15..=16).zip(calls) {
            let asset = call.asset().clone();
            let block = chain.blocks_with(engine, code, &branch, height,
                Some(Action::Paid { fee: FeePayment::Native, call: EconomicCall::Epoch(call.clone()) }))?
                .ok_or("missing grading block")?;
            let wire = block.encode();
            let mut overlay = sp_state_machine::OverlayedChanges::default();
            let (_, proof) = sp_state_machine::prove_execution(
                &mut verifier.backend, &mut overlay, engine, "Core_execute_block", &wire, code, FORMAT, None,
            ).map_err(|e| format!("{e:?}"))?;
            let proof_bytes = proof.encoded_size();
            let mut imports = Vec::new();
            for _ in 0..7 {
                verifier.execute_with(sp_io::storage::start_transaction);
                let start = Instant::now();
                guest(&mut verifier, engine, code, "Core_execute_block", &wire)?;
                imports.push(start.elapsed().as_nanos() as u64);
                verifier.execute_with(sp_io::storage::rollback_transaction);
            }
            imports.sort_unstable();
            guest(&mut verifier, engine, code, "Core_execute_block", &wire)?;
            let state_root = root(&mut verifier);
            if &state_root != block.header.state_root() { return Err("grading import root mismatch".into()); }
            let declared = verifier.execute_with(|| -> Result<_> {
                let receipts = silt_runtime::economy::receipts();
                if receipts.len() != 1 || receipts[0].error.is_some() { return Err("signed grading call failed".into()); }
                let applied = match &call {
                    EpochCall::SetMechanismWeights { mechanism, weights, .. } =>
                        silt_runtime::epochs::mechanisms::view(&asset, *mechanism)
                            .and_then(|s| s.members[0].clone())
                            .is_some_and(|row| row.updated == height && &row.weights == weights),
                    EpochCall::SetChildren { operator, children, .. } =>
                        silt_runtime::epochs::children::family(&asset, operator).1.is_some_and(|f| &f.children == children),
                    _ => false,
                };
                if !applied { return Err("submitted values absent from finalized state".into()); }
                silt_runtime::subnets::audit(&asset, 0)?;
                Ok(silt_runtime::System::block_weight().total())
            })?;
            if proof_bytes as u64 > declared.proof_size() { return Err("proof exceeded grading block reservation".into()); }
            results.push(serde_json::json!({"height": height, "operation": if height==15 {"secondary grade"} else {"child graph"},
                "proofBytes":proof_bytes,"wireBytes":wire.len(),"declaredProofBytes":declared.proof_size(),
                "declaredRefTimePs":declared.ref_time(),"importSamplesNs":imports,"stateRoot":format!("{state_root:#x}")}));
            verifier.commit_all()?;
        }
        println!("{}", serde_json::json!({"scope":"Production Wasm authored and independently imported two ordinary signed NPoS blocks after a synthetic populated subnet snapshot, single signer, warm in-memory trie",
            "productionWasmSha256":hex::encode(Sha256::digest(bytes)),"subnetUids":256,"mechanisms":2,"maxLinksPerParent":5,"blocks":results}));
        Ok(())
    })();
    fs::remove_dir_all(&dir)?;
    result
}

fn subnet_fixture(
    engine: &Engine, code: &RuntimeCode, bytes: &[u8], dir: &Path,
    start: u32, records: Vec<(Vec<u8>, Vec<u8>)>,
) -> Result<(Chain, State, std::path::PathBuf)> {
    let (mut chain, last) = baseline(engine, code, bytes, dir, start)?;
    let allowed = [
        b"SiltEpochs".as_slice(),
        b"SiltSubnets",
        b"SiltDelegation",
        b"SiltDiscovery",
        b"SiltKeys",
    ]
    .map(sp_io::hashing::twox_128);
    chain.state.execute_with(|| -> Result<()> {
        for (key, value) in records {
            if !allowed.iter().any(|prefix| key.starts_with(prefix)) {
                return Err("fixture contains storage outside the subnet pallets".into());
            }
            sp_io::storage::set(&key, &value);
        }
        Ok(())
    })?;
    chain.state.commit_all()?;
    let mut header = last.header;
    header.set_state_root(root(&mut chain.state));
    chain.headers[start as usize] = header.hash();
    let (snapshot, parent_root) = chain.state.into_raw_snapshot();
    let verifier = State::from_raw_snapshot(snapshot.clone(), parent_root, FORMAT);
    chain.state = State::from_raw_snapshot(snapshot, parent_root, FORMAT);
    let branch = dir.join("loaded");
    fs::create_dir(&branch)?;
    Ok((chain, verifier, branch))
}

fn scheduler_blocks(
    engine: &Engine,
    code: &RuntimeCode,
    bytes: &[u8],
    fixture: &Path,
    dir: &Path,
    check_withdrawal: bool,
) -> Result<()> {
    let start = 49;
    let records = <Vec<(Vec<u8>, Vec<u8>)>>::decode_all(&mut &fs::read(fixture)?[..])?;
    let (mut chain, mut verifier, branch) = subnet_fixture(engine, code, bytes, dir, start, records)?;
    let assets: Vec<AssetId> = (0..100)
        .map(|i| format!("LOAD{i:03}").into_bytes().try_into().unwrap())
        .collect();
    let mut paid_through = vec![start; assets.len()];
    let mut paid_blocks = Vec::new();
    let mut imports_ms = Vec::new();
    let mut max_lag = 0;
    let owner = Signer::from_seed(&[77; 32]).account();
    let target = &assets[99];
    let cutoff = start + 100;
    let principal = 50 * silt_runtime::INITIAL_SUBSIDY;
    let mut exit_evidence = Vec::new();
    for height in start + 1..=start + 107 {
        let transfer = Action::Transfer {
            to: Signer::from_seed(&[78; 32]).account(),
            amount: 1,
        };
        let action = if check_withdrawal && height == cutoff + 1 {
            Action::Paid {
                fee: FeePayment::Native,
                call: EconomicCall::Delegation(silt_runtime::delegation::DelegationCall::Withdraw {
                    asset: target.clone(), validator: owner, amount: None,
                }),
            }
        } else {
            transfer
        };
        let b = chain
            .blocks_with(engine, code, &branch, height, Some(action))?
            .ok_or("no block")?;
        let began = Instant::now();
        guest(
            &mut verifier,
            engine,
            code,
            "Core_execute_block",
            &b.encode(),
        )?;
        verifier.commit_all()?;
        imports_ms.push(began.elapsed().as_millis());
        if root(&mut verifier) != *b.header.state_root() || b.extrinsics.len() != 2 {
            return Err("independently imported root or signed transfer mismatch".into());
        }
        let mut paid = Vec::new();
        verifier.execute_with(|| -> Result<()> {
            for (i, asset) in assets.iter().enumerate() {
                let st = silt_runtime::epochs::state(asset).ok_or("missing fixture subnet")?;
                if st.through == paid_through[i] {
                    continue;
                }
                let r = st.last.ok_or("missing payout receipt")?;
                if st.through != paid_through[i] + 50
                    || st.through > height
                    || r.issued != 50 * silt_runtime::INITIAL_SUBSIDY
                    || r.through != st.through
                    || r.payouts.iter().map(|(_, m, v)| m + v).sum::<u64>() != r.issued
                    || silt_runtime::subnets::get(asset)
                        .ok_or("missing subnet")?
                        .issued
                        != u64::from(st.through - start) * silt_runtime::INITIAL_SUBSIDY
                {
                    return Err(format!("skipped, early or incorrect payout at {height}").into());
                }
                max_lag = max_lag.max(height - st.through);
                paid_through[i] = st.through;
                paid.push(i);
            }
            if check_withdrawal && height >= cutoff && (height <= cutoff + 1 || paid.contains(&99)) {
                let liquid = silt_runtime::subnets::balance(target, &owner);
                let stake = silt_runtime::delegation::position(target, &owner, &owner).stake;
                let through = paid_through[99];
                let expected = if height == cutoff {
                    (0, principal, cutoff - 50)
                } else if height == cutoff + 1 {
                    let receipts = silt_runtime::economy::receipts();
                    if receipts.len() != 1 || receipts[0].account != owner || receipts[0].error.is_some() {
                        return Err(format!("withdrawal receipt at {height}: {receipts:?}").into());
                    }
                    (principal, 0, cutoff - 50)
                } else {
                    // Half of this round is a dividend on the old stake, half is a new miner reward.
                    (principal + principal / 2, principal / 2, cutoff)
                };
                let observed = (liquid, stake, through);
                if observed != expected {
                    return Err(format!("unexpected withdrawal balance at {height}: {observed:?} vs {expected:?}").into());
                }
                silt_runtime::subnets::audit(target, 0)?;
                silt_runtime::delegation::audit(target)?;
                exit_evidence.push(serde_json::json!({"height":height,"hash":format!("{:#x}",b.header.hash()),
                    "paidThrough":through,"liquidGrains":liquid,"stakedGrains":stake}));
            }
            Ok(())
        })?;
        if !paid.is_empty() {
            paid_blocks.push(serde_json::json!({"height":height, "paid":paid, "hash":format!("{:#x}", b.header.hash())}));
        }
        if check_withdrawal && height == cutoff + 1 {
            let (records, persisted) = verifier.into_raw_snapshot();
            verifier = State::from_raw_snapshot(records, persisted, FORMAT);
            if root(&mut verifier) != *b.header.state_root() {
                return Err("post-withdrawal verifier restart changed the state root".into());
            }
        }
    }
    if paid_through.iter().any(|h| *h != start + 100) {
        return Err("subnet still overdue".into());
    }
    if check_withdrawal && exit_evidence.len() != 3 {
        return Err("missing signed withdrawal or delayed dividend evidence".into());
    }
    verifier.execute_with(|| -> Result<()> {
        for asset in &assets {
            silt_runtime::subnets::audit(asset, 0)?;
            silt_runtime::delegation::audit(asset)?;
        }
        Ok(())
    })?;
    imports_ms.sort_unstable();
    println!(
        "{}",
        serde_json::json!({
            "scope":"Synthetic funded subnet state on one certified NPoS parent with independent production Wasm imports and one signed transaction in every block",
            "participantsPerSubnet":1, "fixtureSubnets":assets.len(), "tempo":50, "committeeSize":1, "blocks":imports_ms.len(),
            "extraExistingYumaSubnet":"VECTOR","checkedWindows":200, "maximumPayoutDelayBlocks":max_lag,
            "paidGrainsPerSubnet":100*silt_runtime::INITIAL_SUBSIDY, "custodyAudits":assets.len(),
            "firstHeight":start+1, "finalHeight":start+107, "medianImportMs":imports_ms[imports_ms.len()/2],
            "maxImportMs":imports_ms.last(), "paidBlocks":paid_blocks,
            "productionWasmSha256":hex::encode(Sha256::digest(bytes)), "finalStateRoot":format!("{:#x}",root(&mut verifier)),
            "withdrawalEvidence":exit_evidence, "observerRestartedAfterWithdrawal":check_withdrawal
        })
    );
    Ok(())
}
