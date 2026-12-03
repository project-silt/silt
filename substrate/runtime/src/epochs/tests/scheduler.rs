use super::*;
use crate::epochs::tests::{create, enroll, run};

#[test]
fn every_admitted_roster_and_cleanup_can_fit_one_automatic_service_slot() {
    // A primary roster may retain the previous full-size receipt and external
    // grade rows. Bound even historical row widths by the SCALE type limits.
    let probes = probe_weight((2 * MAX_WINDOWS + MIGRATION_BATCH) as u64, MIGRATION_BATCH as u64);
    for (null, limit) in [(true, MAX_NULL_UIDS), (false, MAX_YUMA_UIDS)] {
        for mechanisms in 1..=mechanisms::Shares::bound() {
            let n = u64::from(limit) / mechanisms as u64;
            let row_bytes = 128 + 4 * u64::from(MAX_NULL_UIDS + 1) + 2 * u64::from(MAX_NULL_UIDS) + 64;
            let load = Load { slots: n as u16, bytes: (64 * 1024 + n * row_bytes) as u32, null };
            let count = mechanisms as u64;
            // Replacing a reveal policy and shrinking a mechanism roster are
            // mutually exclusive at the same boundary. Children and exits can coexist with either.
            for (removed, reset) in [(count - 1, false), (0, true)] {
                let cost = settlement_cost(load, count, removed, 5 * n, true, reset, true);
                // All fully converted v25 states keep just this one shared status-key charge.
                #[cfg(feature = "stake-layout-v25")]
                let cost = cost.saturating_add(Weight::from_parts(250_000_000, 4096));
                assert!(cost.saturating_add(probes).all_lte(MAX_BUDGET),
                        "automatic service budget too small for {n} UIDs, {count} mechanisms");
            }
        }
    }
}

fn aligned_rosters(count: usize, tempo: u32) -> (u32, Vec<AssetId>) {
    // Use real registrations far enough apart to pay the ordinary floor, then
    // start this simulated scheduling interval at one common boundary.
    let start = count as u32 * 20_000 + 10;
    let mut assets = Vec::new();
    for i in 0..count {
        let born = i as u32 * 20_000 + 10;
        let id = create(alloc::format!("NET{i:03}").as_bytes(), Mode::Null, born);
        enroll(&id, 1, born + 1);
        let mut s = super::state(&id).unwrap();
        s.config.tempo = tempo;
        s.config.activity_cutoff = 100;
        s.through = start;
        save(&id, &s);
        reschedule(&id, Some(start + tempo));
        assets.push(id);
    }
    (start, assets)
}

#[test]
fn hundred_subnets_at_tempo_fifty_pay_every_closed_window_to_the_grain() {
    sp_io::TestExternalities::default().execute_with(|| {
        let (start, assets) = aligned_rosters(100, 50);
        let mut max_delay = 0;
        let mut total = 0usize;
        for height in start + 1..=start + 258 {
            let plan = plan(height, MAX_BUDGET);
            assert!(plan.assets.len() <= MAX_WINDOWS);
            assert!(plan.weight.ref_time() <= MAX_BUDGET.ref_time());
            for asset in &plan.assets {
                max_delay = max_delay.max(height - NextClose::get(asset).unwrap());
            }
            total += plan.assets.len();
            execute(height, plan).unwrap();
        }
        assert_eq!(total, 500);
        assert_eq!(max_delay, 6);
        for asset in assets {
            assert_eq!(state(&asset).unwrap().through, start + 250);
            assert_eq!(
                subnets::get(&asset).unwrap().issued,
                250 * crate::INITIAL_SUBSIDY
            );
            assert!(run(&asset, start + 258).is_err());
            subnets::audit(&asset, 0).unwrap();
            delegation::audit(&asset).unwrap();
        }
    });
}

#[test]
fn mixed_cost_and_overload_preserve_the_oldest_window_and_allow_signed_catchup() {
    sp_io::TestExternalities::default().execute_with(|| {
        let (start, assets) = aligned_rosters(40, 2);
        // Treat 34 entries as expensive full Yuma rosters in the planning
        // metadata; the real one-UID settlement still checks all payouts.
        for asset in &assets[..34] {
            EpochLoads::insert(
                asset,
                Load {
                    slots: 256,
                    bytes: 1_000_000,
                    null: false,
                },
            );
        }
        while !DeadlinesIndexed::exists() {
            execute(start, plan(start, MAX_BUDGET)).unwrap();
        }
        let small_budget = Weight::from_parts(107 * MILLISECOND, 2 * 1024 * 1024);
        let a = plan(start + 2, small_budget);
        assert!(a.assets.is_empty());
        execute(start + 2, a).unwrap();
        let b = plan(start + 3, small_budget);
        assert_eq!(b.assets, assets[34..36]);
        execute(start + 3, b).unwrap();
        let p = plan(start + 4, MAX_BUDGET);
        assert_eq!(p.assets[0], assets[0]); // oldest heavy job regains priority
        execute(start + 4, p).unwrap();
        let before = subnets::get(&assets[2]).unwrap().issued;
        // Signed catch-up advances the same canonical deadline. Replanning in
        // the next block cannot pay the manually settled original window again.
        run(&assets[2], start + 4).unwrap();
        assert_eq!(NextClose::get(&assets[2]), Some(start + 4));
        assert_eq!(
            subnets::get(&assets[2]).unwrap().issued - before,
            2 * crate::INITIAL_SUBSIDY
        );
        for h in start + 5..=start + 125 {
            execute(h, plan(h, MAX_BUDGET)).unwrap();
        }
        for asset in assets {
            let through = state(&asset).unwrap().through;
            assert!(through >= start + 40 && through <= start + 125);
            assert_eq!(
                subnets::get(&asset).unwrap().issued,
                u64::from(through - start) * crate::INITIAL_SUBSIDY
            );
        }
    });
}

#[test]
fn v17_deadlines_migrate_in_bounded_batches_with_signed_changes_between_batches() {
    sp_io::TestExternalities::default().execute_with(|| {
        let (start, assets) = aligned_rosters(23, 8);
        for (i, asset) in assets.iter().enumerate() {
            Deadlines::remove(((start + 8).to_be_bytes(), asset));
            Links::insert(asset, (&assets[(i + 22) % 23], &assets[(i + 1) % 23]));
        }
        Head::put(&assets[0]);
        assert!(Deadlines::iter_keys().next().is_none());
        let a = plan(start + 8, MAX_BUDGET);
        assert_eq!(a.legacy.len(), MIGRATION_BATCH);
        assert_eq!(a.assets.len(), MIGRATION_BATCH);
        execute(start + 8, a).unwrap();
        let unpaid = assets
            .iter()
            .find(|a| NextClose::get(a).unwrap() == start + 8)
            .unwrap();
        run(unpaid, start + 8).unwrap();
        deactivate(unpaid, start + 8).unwrap();
        for h in start + 9..=start + 13 {
            execute(h, plan(h, MAX_BUDGET)).unwrap();
        }
        assert!(DeadlinesIndexed::exists());
        assert!(!Head::exists());
        assert_eq!(Links::iter_keys().count(), 0);
        assert_eq!(Deadlines::iter_keys().count(), 22);
        for asset in &assets {
            assert_eq!(
                subnets::get(asset).unwrap().issued,
                8 * crate::INITIAL_SUBSIDY
            );
        }
        assert!(plan(start + 14, MAX_BUDGET).assets.is_empty());
    });
}

/// Emits subnet records only. A replay overlays them onto a certified parent;
/// native account funding, registration fee history and consensus state stay in
/// their respective fixtures. The verifier imports ordinary, unmodified Wasm.
#[test]
fn build_multi_subnet_replay_fixture() {
    let Some(path) = std::env::var_os("SILT_SCHEDULE_FIXTURE") else {
        return;
    };
    sp_io::TestExternalities::default().execute_with(|| {
        // A fresh disposable Docker genesis has no prior VECTOR subnet. Its
        // randomly generated wallet supplies only a public account ID here.
        let live_signer: Option<Account> = std::env::var("SILT_LIVE_SCHEDULE_ACCOUNT").ok().map(|hex| {
            assert!(hex.len() == 64 && hex.is_ascii());
            core::array::from_fn(|i| u8::from_str_radix(&hex[i*2..i*2+2], 16).unwrap())
        });
        let initial = if live_signer.is_some() { 33 } else { 49 };
        let last_registration =
            frame_support::storage::storage_prefix(b"SiltSubnets", b"LastRegistration");
        let last_netuid = frame_support::storage::storage_prefix(b"SiltSubnets", b"LastNetuid");
        if live_signer.is_none() {
            sp_io::storage::set(&last_netuid, &1u64.encode()); // replay already has VECTOR
        }
        for i in 0..100 {
            // Align existing registered populations to the same block. Live
            // registration pricing is exercised separately on a fresh node.
            sp_io::storage::clear(&last_registration);
            let id = create(alloc::format!("LOAD{i:03}").as_bytes(), Mode::Null, initial);
            if i == 99 && (live_signer.is_some() || std::env::var_os("SILT_SCHEDULE_EXIT").is_some()) {
                // The replay signs the exit for this synthetic subnet with its fixture key.
                let who = live_signer.unwrap_or_else(|| silt_consensus::Signer::from_seed(&[77; 32]).account());
                super::dispatch(&who, initial, &EpochCall::Enroll { asset: id.clone() }).unwrap();
                delegation::dispatch(&who, initial, &delegation::DelegationCall::SetCommission {
                    asset: id.clone(), take: 0,
                }).unwrap();
            } else {
                enroll(&id, 1, initial);
            }
            let mut cfg = state(&id).unwrap().config;
            cfg.tempo = if live_signer.is_some() { 12 } else { 50 };
            cfg.activity_cutoff = 100;
            reconfigure(&id, initial, &cfg).unwrap();
        }
        let stores = [
            b"SiltEpochs".as_slice(),
            b"SiltSubnets",
            b"SiltDelegation",
            b"SiltDiscovery",
            b"SiltKeys",
        ];
        let mut records = Vec::new();
        for name in stores {
            let prefix = sp_io::hashing::twox_128(name);
            let mut prev = prefix.to_vec();
            while let Some(key) = sp_io::storage::next_key(&prev) {
                if !key.starts_with(&prefix) {
                    break;
                }
                if key != last_registration {
                    records.push((key.clone(), sp_io::storage::get(&key).unwrap().to_vec()));
                }
                prev = key;
            }
        }
        std::fs::write(path, records.encode()).unwrap();
    });
}

#[cfg(feature = "stake-layout-v25")]
#[test]
fn max_null_window_with_pending_commit_cleanup_resumes_after_member_migration() {
    use crate::delegation::{self, DelegationCall};
    use crate::epochs::tests::account;

    sp_io::TestExternalities::default().execute_with(|| {
        delegation::member_layout::initialize_genesis();
        let id = create(b"MAXMIG", Mode::Null, 10);
        let worker = |n: u16| sp_io::hashing::blake2_256(&n.to_le_bytes());
        for n in 0..MAX_NULL_UIDS {
            dispatch(&worker(n),11,&EpochCall::Enroll {asset:id.clone()}).unwrap();
        }
        let schedule = |period,height| dispatch(&account(99),height,&EpochCall::ScheduleCommitReveal{
            asset:id.clone(), version:subnets::get(&id).unwrap().version,period
        }).unwrap();
        schedule(1, 12);
        run(&id,14).unwrap();
        schedule(0,15);
        // Exactly two actual funded positions still use the old encoding.
        for n in 0..2 { delegation::member_layout::seed_old_position(&id,(worker(n),worker(n))); }
        let remaining=delegation::position(&id,&worker(1),&worker(1)).stake;
        assert!(remaining > 0);
        let before=subnets::get(&id).unwrap().issued;
        let cost=settlement(&id);
        let schedule=plan(18,MAX_BUDGET);
        assert!(!schedule.assets.contains(&id));
        execute(18,schedule).unwrap();
        assert_eq!(subnets::get(&id).unwrap().issued,before);
        // The holder withdraws normally despite the overdue scoring window.
        delegation::dispatch(&worker(1),18,&DelegationCall::Withdraw{
            asset:id.clone(),validator:worker(1),amount:None
        }).unwrap();
        assert_eq!(subnets::balance(&id,&worker(1)),remaining);
        assert_eq!(delegation::position(&id,&worker(1),&worker(1)).stake,0);
        // The user's write promoted one row; one background step rewrites the other.
        delegation::member_layout::step().unwrap();
        delegation::member_layout::step().unwrap();
        assert!(!delegation::member_layout::pending());
        let after=settlement(&id);
        let schedule=plan(20,MAX_BUDGET);
        assert!(schedule.assets.contains(&id));
        execute(20,schedule).unwrap();
        assert_eq!(state(&id).unwrap().through,18);
        assert_eq!(subnets::get(&id).unwrap().issued-before,4*crate::INITIAL_SUBSIDY);
        assert_eq!(NextClose::get(&id),Some(22));
        std::println!("512-member Null cleanup reservation pending vs completed: {:?} / {:?}; max {:?}",cost,after,MAX_BUDGET);
    });
}
