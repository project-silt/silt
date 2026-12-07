//! Compare two compiled runtimes across the same populated chain state.
use super::*;
use silt_consensus::{
    checkpoint::{Committee, Instance, NewView, Prepared},
    Proposal,
};
use silt_runtime::{
    epochs::{Config, EpochCall, Mode, BURN_UID},
    holder::{self, Query},
    market::{MarketCall, Side},
    subnets::{Admission, AssetId, Policy, Rules, Split, SubnetCall, GRAIN_UNIT},
    BASE_FEE,
};
use std::path::Path;
#[path = "capacity_import.rs"]
mod capacity_import;
pub(super) use capacity_import::{profile_capacity,profile_grading,profile_scheduler};

type Engine = WasmExecutor<sp_io::SubstrateHostFunctions>;

struct Chain {
    state: State,
    headers: Vec<H256>,
}

impl Chain {
    fn blocks(&mut self, engine: &Engine, code: &RuntimeCode, dir: &Path, end: u32) -> Result<()> {
        self.blocks_with(engine, code, dir, end, None).map(|_| ())
    }

    fn blocks_with(
        &mut self,
        engine: &Engine,
        code: &RuntimeCode,
        dir: &Path,
        end: u32,
        action_at_end: Option<Action>,
    ) -> Result<Option<Block>> {
        let mut last = None;
        let vali = Signer::from_seed(&[77; 32]);
        let worker = Signer::from_seed(&[78; 32]);
        let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
        let genesis = self.headers[0];
        for height in self.headers.len() as u32..=end {
            let parent = *self.headers.last().unwrap();
            let stage = if height <= 9 {
                Stage::Pow(vali.account())
            } else {
                Stage::Pos
            };
            let consensus: sdk::ConsensusState = DecodeAll::decode_all(
                &mut &guest(
                    &mut self.state,
                    engine,
                    code,
                    "SiltApi_consensus_state",
                    &[],
                )?[..],
            )?;
            let logs = if height <= 9 {
                vec![DigestItem::PreRuntime(
                    sdk::ENGINE,
                    (consensus.last_timestamp + 3000, consensus.next_difficulty).encode(),
                )]
            } else {
                vec![]
            };
            let draft = Header::new(height, H256::zero(), H256::zero(), parent, Digest { logs });
            guest(
                &mut self.state,
                engine,
                code,
                "Core_initialize_block",
                &draft.encode(),
            )?;
            let mut extrinsics = vec![if stage == Stage::Pos {
                let previous = self.headers[height as usize - 2];
                let anchor = if height == 10 {
                    self.headers[6]
                } else {
                    previous
                };
                let committee = Committee {
                    equal_votes: false,
                    members: &consensus.committee,
                    min_signers: 1,
                    min_stake: 100,
                };
                let instance = Instance {
                    genesis: genesis.0,
                    height: u64::from(height - 1),
                    anchor: anchor.0,
                };
                let value = Proposal {
                    genesis: genesis.0,
                    parent: previous.0,
                    height: instance.height,
                    hash: parent.0,
                };
                let prepare = vali.prepare(
                    dir,
                    &instance,
                    0,
                    &value,
                    &NewView { promises: vec![] },
                    &committee,
                )?;
                let commit = vali.commit_checkpoint(
                    dir,
                    &instance,
                    &Prepared {
                        view: 0,
                        value,
                        votes: vec![prepare],
                    },
                    &committee,
                )?;
                sdk::signed_stage_extrinsic(0, vec![commit])?
            } else {
                sdk::stage_extrinsic(stage)
            }];
            let paid = |call| Action::Paid {
                fee: FeePayment::Native,
                call,
            };
            let enroll = || {
                paid(EconomicCall::Epoch(EpochCall::Enroll {
                    asset: asset.clone(),
                }))
            };
            let vote = |target| {
                paid(EconomicCall::Epoch(EpochCall::SetWeights {
                    asset: asset.clone(),
                    weights: vec![(target, 10)].try_into().unwrap(),
                }))
            };
            let action = match height {
                2 => Some((&vali, Action::Bond { amount: 100 })),
                3 => Some((
                    &vali,
                    Action::Transfer {
                        to: worker.account(),
                        amount: 20 * BASE_FEE,
                    },
                )),
                4 => Some((
                    &worker,
                    Action::Nominate {
                        amount: 100,
                        targets: vec![vali.account()],
                    },
                )),
                11 => Some((
                    &vali,
                    paid(EconomicCall::Subnet(SubnetCall::Register {
                        id: asset.clone(),
                        lot_size: 1,
                        fixed: true,
                        bootstrap_miner: None,
                        max_burn: GRAIN_UNIT,
                        rules: Rules {
                            admission: Admission::Open,
                            split: Split {
                                miner: 4100,
                                reviewers: 4100,
                                owner: 1800,
                            },
                            policy: Policy::Epoch {
                                config: Config {
                                    mode: Mode::Yuma,
                                    tempo: 4,
                                    permits: 2,
                                    activity_cutoff: 12,
                                    bonds_moving_average: 0,
                                    bonds_penalty: u16::MAX,
                                    kappa: 32767,
                                },
                            },
                        },
                    })),
                )),
                12 => Some((&vali, enroll())),
                13 => Some((&worker, enroll())),
                14 => Some((
                    &vali,
                    paid(EconomicCall::Market(MarketCall::Place {
                        asset: asset.clone(),
                        side: Side::Buy,
                        quantity: 10,
                        price: 300,
                    })),
                )),
                20 | 30 | 38 | 46 => Some((&vali, vote(1))),
                24 => Some((&vali, vote(BURN_UID))),
                36 => Some((
                    &worker,
                    paid(EconomicCall::Delegation(
                        silt_runtime::delegation::DelegationCall::Withdraw {
                            asset: asset.clone(),
                            validator: worker.account(),
                            amount: Some(10),
                        },
                    )),
                )),
                37 => Some((
                    &worker,
                    paid(EconomicCall::Market(MarketCall::Immediate {
                        asset: asset.clone(),
                        side: Side::Sell,
                        quantity: 5,
                        price: 300,
                        min_fill: 5,
                    })),
                )),
                _ if height == end => action_at_end.clone().map(|action| (&vali, action)),
                _ => None,
            };
            if let Some((who, action)) = action {
                let nonce = u64::decode_all(
                    &mut &guest(
                        &mut self.state,
                        engine,
                        code,
                        "SiltApi_account_nonce",
                        &who.account().encode(),
                    )?[..],
                )?;
                extrinsics.push(sdk::transaction_extrinsic(signed(
                    who, genesis, nonce, action,
                )));
            }
            for xt in &extrinsics {
                let encoded = guest(
                    &mut self.state,
                    engine,
                    code,
                    "BlockBuilder_apply_extrinsic",
                    &xt.encode(),
                )?;
                if sp_runtime::ApplyExtrinsicResult::decode_all(&mut &encoded[..])? != Ok(Ok(())) {
                    return Err(format!("Wasm rejected extrinsic at {height}").into());
                }
            }
            let header = Header::decode_all(
                &mut &guest(
                    &mut self.state,
                    engine,
                    code,
                    "BlockBuilder_finalize_block",
                    &[],
                )?[..],
            )?;
            self.state.commit_all()?;
            if *header.state_root() != root(&mut self.state) {
                return Err(format!("bad authored state root at {height}").into());
            }
            for receipt in self.state.execute_with(silt_runtime::economy::receipts) {
                if let Some(error) = receipt.error {
                    return Err(format!("paid dispatch at {height}: {}", String::from_utf8_lossy(&error)).into());
                }
            }
            self.headers.push(header.hash());
            if height == end {
                last = Some(Block { header, extrinsics });
            }
        }
        Ok(last)
    }

    fn views(
        &mut self,
        engine: &Engine,
        code: &RuntimeCode,
        source_version: u32,
    ) -> Result<Vec<Vec<u8>>> {
        let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
        let vali = Signer::from_seed(&[77; 32]).account();
        let worker = Signer::from_seed(&[78; 32]).account();
        let mut qs = vec![
            Query::Supply,
            Query::Subnet {
                asset: asset.clone(),
            },
            Query::Subnets {
                after: None,
                limit: 32,
            },
            Query::Book {
                asset: asset.clone(),
            },
            Query::SubnetBurn {
                asset: asset.clone(),
            },
            Query::SubnetEpoch {
                asset: asset.clone(),
            },
            Query::StakingCustody {
                asset: asset.clone(),
            },
            Query::SubnetValidators {
                asset: asset.clone(),
                after: None,
                limit: 32,
            },
            Query::RewardBuyInterval,
            Query::Maturity {
                height: self.headers.len() as u32 - 1,
            },
        ];
        for who in [vali, worker] {
            qs.extend([
                Query::Account { account: who },
                Query::Holding {
                    asset: asset.clone(),
                    account: who,
                },
                Query::RewardBuyPlan { account: who },
                Query::RewardDestination {
                    asset: asset.clone(),
                    account: who,
                },
            ]);
            for validator in [vali, worker] {
                qs.push(Query::SubnetPosition {
                    asset: asset.clone(),
                    holder: who,
                    validator,
                });
            }
        }
        if source_version >= 16 {
            qs.extend([
                Query::Netuid {
                    asset: asset.clone(),
                },
                Query::SubnetSymbol { netuid: 1 },
                Query::Neurons {
                    asset: asset.clone(),
                },
                Query::NeuronMetrics {
                    asset: asset.clone(),
                },
                Query::WeightsVersion {
                    asset: asset.clone(),
                },
                Query::WeightCommitments {
                    asset: asset.clone(),
                    validator: vali,
                },
            ]);
        }
        if source_version >= 17 {
            qs.extend([Query::UidLimits {asset:None},Query::UidLimits {asset:Some(asset.clone())},
                Query::MinerEpochIncome{asset:asset.clone(), account:vali}]);
        }
        let mut out = qs
            .into_iter()
            .map(|q| {
                guest(
                    &mut self.state,
                    engine,
                    code,
                    "SiltApi_holder_query",
                    &q.encode(),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        out.push(guest(
            &mut self.state,
            engine,
            code,
            "SiltApi_consensus_state",
            &[],
        )?);
        for who in [vali, worker] {
            out.push(guest(
                &mut self.state,
                engine,
                code,
                "SiltApi_staking_reward",
                &who.encode(),
            )?);
            out.push(guest(
                &mut self.state,
                engine,
                code,
                "SiltApi_account_nonce",
                &who.encode(),
            )?);
        }
        out.push(
            self.state
                .execute_with(silt_runtime::economy::receipts)
                .encode(),
        );
        Ok(out)
    }
}

pub(super) fn run(
    engine: &Engine,
    old: &RuntimeCode,
    old_bytes: &[u8],
    new_bytes: &[u8],
    target: u32,
) -> Result<()> {
    let scratch =
        std::env::temp_dir().join(format!("silt-v{target}-upgrade-{}", std::process::id()));
    fs::create_dir(&scratch)?;
    let result = compare(engine, old, old_bytes, new_bytes, &scratch, target);
    fs::remove_dir_all(&scratch)?;
    result
}

fn compare(
    engine: &Engine,
    old: &RuntimeCode,
    old_bytes: &[u8],
    new_bytes: &[u8],
    scratch: &Path,
    target: u32,
) -> Result<()> {
    let fetch = WrappedRuntimeCode(new_bytes.into());
    let new = RuntimeCode {
        code_fetcher: &fetch,
        hash: Sha256::digest(new_bytes).to_vec(),
        heap_pages: None,
    };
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
    let mut state = State::new_with_code_and_state(old_bytes, Default::default(), FORMAT);
    for (module, expected) in [(old, target - 1), (&new, target)] {
        let mut version = sdk::VERSION;
        version.spec_version = expected;
        let api = version
            .apis
            .to_mut()
            .iter_mut()
            .find(|(id, _)| *id == sdk::runtime_decl_for_silt_api::ID)
            .ok_or("Silt holder API missing")?;
        match expected {
            15 => api.1 = 2,
            16 => api.1 = 3,
            17 => api.1 = 3,
            18..=22 => (),
            _ => return Err("unsupported upgrade fixture version".into()),
        }
        if guest(&mut state, engine, module, "Core_version", &[])? != version.encode() {
            return Err(format!("expected SDK v{expected} runtime").into());
        }
    }
    let result = guest(
        &mut state,
        engine,
        old,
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
    let original = scratch.join("original");
    let upgraded = scratch.join("upgraded");
    fs::create_dir(&original)?;
    fs::create_dir(&upgraded)?;
    baseline.blocks(engine, old, &original, 29)?;
    let snapshot_root = root(&mut baseline.state);
    let parent = baseline.headers[29];
    let asset: AssetId = b"VECTOR".to_vec().try_into().unwrap();
    let supply = guest(
        &mut baseline.state,
        engine,
        old,
        "SiltApi_holder_query",
        &Query::SubnetBurn {
            asset: asset.clone(),
        }
        .encode(),
    )?;
    let holder::Answer::SubnetBurn {
        issued,
        burned: burn,
        ..
    } = holder::Answer::decode_all(&mut &supply[..])?
    else {
        return Err("invalid old supply view".into());
    };
    let (escrow, stake) = baseline.state.execute_with(|| {
        (
            silt_runtime::market::native_escrow(),
            silt_runtime::delegation::token_escrow(&asset),
        )
    });
    if [burn, issued, escrow, stake].contains(&0) {
        return Err("source fixture must have a burn, funded order and staking positions".into());
    }
    let (raw, trie_root) = baseline.state.into_raw_snapshot();
    baseline.state = State::from_raw_snapshot(raw.clone(), trie_root, FORMAT);
    let mut candidate = Chain {
        headers: baseline.headers.clone(),
        state: State::from_raw_snapshot(raw, trie_root, FORMAT),
    };
    let views = baseline.views(engine, old, target - 1)?;
    if candidate.views(engine, &new, target - 1)? != views {
        return Err("target cannot read populated source state before activation".into());
    }
    let metrics = |state: &mut State| -> Result<_> {
        let response = guest(
            state,
            engine,
            &new,
            "SiltApi_holder_query",
            &Query::NeuronMetrics {
                asset: asset.clone(),
            }
            .encode(),
        )?;
        match holder::Answer::decode_all(&mut &response[..])? {
            holder::Answer::NeuronMetrics(Some(rows)) if !rows.is_empty() => Ok(rows),
            _ => Err("missing participant display rows".into()),
        }
    };
    let historical_missing = metrics(&mut candidate.state)?
        .iter()
        .all(|(_, row)| row.is_none());
    if historical_missing != (target == 16) {
        return Err("historical participant metrics disagree with the source version".into());
    }
    candidate
        .state
        .execute_with(|| sp_io::storage::set(sp_core::storage::well_known_keys::CODE, new_bytes));
    candidate.state.commit_all()?;
    let mut digest = Sha256::new();
    for h in 30..=47 {
        baseline.blocks(engine, old, &original, h)?;
        candidate.blocks(engine, &new, &upgraded, h)?;
        let expected = baseline.views(engine, old, target - 1)?;
        let actual = candidate.views(engine, &new, target - 1)?;
        if expected != actual {
            let which = expected.iter().zip(&actual).position(|(x, y)| x != y);
            return Err(
                format!("different legacy storage or payout at block {h}, view {which:?}").into(),
            );
        }
        digest.update(actual.encode());
    }
    let id = guest(
        &mut candidate.state,
        engine,
        &new,
        "SiltApi_holder_query",
        &Query::Netuid {
            asset: asset.clone(),
        }
        .encode(),
    )?;
    let netuid = match holder::Answer::decode_all(&mut &id[..])? {
        holder::Answer::Netuid(Some(id)) => id,
        _ => return Err("legacy subnet failed to acquire a netuid".into()),
    };
    let new_metrics = metrics(&mut candidate.state)?;
    if new_metrics.iter().any(|(_, row)| row.is_none())
        || !new_metrics
            .iter()
            .any(|(_, row)| row.as_ref().is_some_and(|m| m.emission > 0))
    {
        return Err("new settlement did not record participant emission".into());
    }
    let remaining_bid = candidate
        .state
        .execute_with(silt_runtime::market::native_escrow);
    if escrow - remaining_bid != 1_500 {
        return Err(
            "the worker failed to withdraw alpha and trade into the pre-upgrade bid".into(),
        );
    }
    println!(
        "{}",
        serde_json::json!({"scope":"Offline compiled Wasm code replacement on cloned populated state",
        "oldWasmSha256":hex::encode(&old.hash),"newWasmSha256":hex::encode(&new.hash),"genesis":format!("{genesis:#x}"),
        "snapshotHeight":29,"snapshotHash":format!("{parent:#x}"),"snapshotStateRoot":format!("{snapshot_root:#x}"),
        "snapshotAlphaIssued":issued,"snapshotAlphaBurned":burn,"snapshotAlphaStaked":stake,"snapshotSiltInBids":escrow,
        "historicalMetricsUnavailable":historical_missing,"finalNeuronMetrics":new_metrics,
        "finalHeight":47,"redeemedLegacyPositionGrains":10,"soldAlphaGrains":5,"siltPaidByLegacyBid":1500,
        "remainingSiltInBids":remaining_bid,"comparedViewsPerHeight":views.len(),"comparedViewsSha256":hex::encode(digest.finalize()),
        (format!("v{}Head", target-1)):format!("{:#x}",baseline.headers[47]),(format!("v{target}Head")):format!("{:#x}",candidate.headers[47]),"legacyNetuid":netuid})
    );
    Ok(())
}
