#![allow(dead_code)]
extern crate alloc;
// Original upstream functions are extracted by check.py into the scratch crate.
mod pinned {
    use primitive_types::U256;
    use substrate_fixed::{
        transcendental::exp,
        types::{I32F32, I64F64, I96F32},
    };
    type AlphaBalance = u64;
    // Equivalent checked division for the concrete positive inputs used by these functions.
    trait SafeDiv {
        fn safe_div(self, rhs: Self) -> Self;
    }
    macro_rules! checked_div {
        ($t:ty) => {
            impl SafeDiv for $t {
                fn safe_div(self, rhs: Self) -> Self {
                    self.checked_div(rhs).unwrap_or_default()
                }
            }
        };
    }
    checked_div!(I32F32);
    checked_div!(I64F64);
    checked_div!(usize);
    include!("upstream.rs");
}
include!("commission.rs");
use pinned::*;
use substrate_fixed::types::{I32F32 as Fixed, I64F64 as WideFixed};
#[derive(Copy, Clone, PartialEq, Eq)]
enum Consensus {
    Auto,
    Current,
    Previous,
}
#[derive(Copy, Clone, PartialEq, Eq)]
enum Mode {
    Yuma,
    Null,
    YumaLiquid {
        low: u16,
        high: u16,
        steepness: i16,
        consensus: Consensus,
    },
}
struct Config {
    mode: Mode,
    bonds_moving_average: u32,
    kappa: u16,
    bonds_penalty: u16,
}
mod scoring;

struct Display {
    incentive: Vec<u16>,
    dividends: Vec<u16>,
    trust: Vec<u16>,
    emission: Vec<u64>,
}

fn oracle(
    config: &Config,
    historic: &[u16],
    stakes: &[u64],
    active: &[bool],
    rows: &[Vec<u16>],
    prior_bonds: &[Vec<u16>],
    present: &[Vec<bool>],
    budget: u64,
) -> (Vec<u64>, Vec<u64>, Vec<Vec<u16>>, Vec<u16>, Display) {
    let n = stakes.len();
    let size = n as u16;
    let mut wide_stake = stakes
        .iter()
        .copied()
        .map(WideFixed::from_num)
        .collect::<Vec<_>>();
    inplace_normalize_64(&mut wide_stake);
    let normalized_stake = wide_stake
        .into_iter()
        .map(Fixed::from_num)
        .collect::<Vec<_>>();
    let mut stake = normalized_stake
        .iter()
        .enumerate()
        .map(|(k, &w)| if active[k] { w } else { Fixed::from_num(0) })
        .collect::<Vec<_>>();
    inplace_normalize(&mut stake);
    let mut weights = rows
        .iter()
        .enumerate()
        .map(|(k, row)| {
            row.iter()
                .enumerate()
                .filter(|(i, _)| present[k][*i])
                .map(|(i, &w)| (i as u16, Fixed::from_num(w)))
                .collect()
        })
        .collect::<Vec<_>>();
    let old = prior_bonds
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .filter(|(_, w)| **w != 0)
                .map(|(i, &w)| (i as u16, u16_proportion_to_fixed(w)))
                .collect()
        })
        .collect::<Vec<_>>();
    inplace_row_normalize_sparse(&mut weights);
    let consensus = weighted_median_col_sparse(
        &stake,
        &weights,
        size,
        u16_proportion_to_fixed(config.kappa),
    );
    let clipped = col_clip_sparse(&weights, &consensus);
    let mut incentive = matmul_sparse(&clipped, &stake, size);
    inplace_normalize(&mut incentive);
    let penalized = interpolate_sparse(
        &weights,
        &clipped,
        size,
        u16_proportion_to_fixed(config.bonds_penalty),
    );
    let smooth = Fixed::from_num(1)
        - Fixed::from_num(
            WideFixed::from_num(config.bonds_moving_average) / WideFixed::from_num(1_000_000),
        );
    let mut bonds = mat_ema_sparse(&penalized, &old, smooth);
    if let Mode::YumaLiquid {
        low,
        high,
        steepness,
        consensus: choice,
    } = config.mode
    {
        let mut selected = consensus.clone();
        if !historic.is_empty()
            && (choice == Consensus::Previous
                || choice == Consensus::Auto && config.bonds_penalty == 65535)
        {
            selected = (0..n)
                .map(|i| u16_proportion_to_fixed(historic.get(i).copied().unwrap_or(0)))
                .collect();
        }
        if selected.iter().any(|v| *v != Fixed::from_num(0)) {
            let mut alphas = vec![vec![Fixed::from_num(0); n]; n];
            for i in 0..n {
                for j in 0..n {
                    let w = penalized[i]
                        .iter()
                        .find(|(t, _)| *t == j as u16)
                        .map(|(_, w)| *w)
                        .unwrap_or(Fixed::from_num(0));
                    let b = old[i]
                        .iter()
                        .find(|(t, _)| *t == j as u16)
                        .map(|(_, w)| *w)
                        .unwrap_or(Fixed::from_num(0));
                    alphas[i][j] = alpha_sigmoid(
                        selected[j],
                        w,
                        b,
                        u16_proportion_to_fixed(low),
                        u16_proportion_to_fixed(high),
                        Fixed::from_num(steepness),
                    );
                }
            }
            bonds = mat_ema_alpha_sparse(&penalized, &old, &alphas);
        }
    }
    let mut normalized = bonds.clone();
    inplace_col_normalize_sparse(&mut normalized, size);
    let mut dividends = vec_mul(
        &row_sum_sparse(&mat_vec_mul_sparse(&normalized, &incentive)),
        &stake,
    );
    inplace_normalize(&mut dividends);
    let display = Display {
        incentive: incentive
            .iter()
            .copied()
            .map(fixed_proportion_to_u16)
            .collect(),
        dividends: dividends
            .iter()
            .copied()
            .map(fixed_proportion_to_u16)
            .collect(),
        trust: row_sum_sparse(&clipped)
            .into_iter()
            .map(fixed_proportion_to_u16)
            .collect(),
        emission: display_emission(
            incentive.clone(),
            dividends.clone(),
            normalized_stake.clone(),
            stake.clone(),
            budget,
        ),
    };
    if dividends.iter().all(|v| *v == Fixed::from_num(0))
        && incentive.iter().all(|v| *v == Fixed::from_num(0))
    {
        dividends = if stake.iter().any(|v| *v > Fixed::from_num(0)) {
            stake.clone()
        } else {
            normalized_stake
        };
    }
    let u16score = |x: Fixed| (x * Fixed::from_num(u16::MAX)).to_num::<u16>();
    let mut stored = vec![vec![0; n]; n];
    for (i, row) in bonds.iter().enumerate() {
        for (j, val) in row {
            stored[i][*j as usize] = u16score(*val);
        }
    }
    (
        incentive.iter().map(|v| v.to_bits() as u64).collect(),
        dividends.iter().map(|v| v.to_bits() as u64).collect(),
        stored,
        consensus.into_iter().map(u16score).collect(),
        display,
    )
}
fn next_random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}
fn run_yuma(liquid: bool) {
    let mut seed = 17_477_331;
    for case in 0..4000 {
        let n = ((next_random(&mut seed) % 15) + 1) as usize;
        let choice = [Consensus::Auto, Consensus::Current, Consensus::Previous][case % 3];
        let mode = if !liquid {
            Mode::Yuma
        } else {
            Mode::YumaLiquid {
                low: [1639, 45875, 50000][case % 3],
                high: [54000, 59122, 65535][case / 3 % 3],
                steepness: [i16::MIN, -10000, -1, 0, 100, 751, 10000, i16::MAX][case / 7 % 8],
                consensus: choice,
            }
        };
        let hist = match case % 4 {
            0 => vec![],
            1 => vec![0; n],
            2 => (0..n).map(|_| next_random(&mut seed) as u16).collect(),
            _ => (0..n - 1).map(|_| next_random(&mut seed) as u16).collect(),
        };
        let config = Config {
            mode,
            kappa: [1, 32767, 32768, 65535][case % 4],
            bonds_penalty: [0, 1, 32767, 65535][case / 4 % 4],
            bonds_moving_average: [0, 333333, 975000, 999999][case / 16 % 4],
        };
        let stakes: Vec<_> = (0..n)
            .map(|_| {
                if next_random(&mut seed) % 5 == 0 {
                    0
                } else {
                    next_random(&mut seed) % 100000000000
                }
            })
            .collect();
        let active: Vec<_> = (0..n).map(|_| next_random(&mut seed) % 4 != 0).collect();
        let old: Vec<Vec<_>> = (0..n)
            .map(|_| {
                (0..n)
                    .map(|_| {
                        if next_random(&mut seed) % 4 == 0 {
                            0
                        } else {
                            next_random(&mut seed) as u16
                        }
                    })
                    .collect()
            })
            .collect();
        let present: Vec<Vec<_>> = (0..n)
            .map(|_| (0..n).map(|_| next_random(&mut seed) % 3 != 0).collect())
            .collect();
        let rows: Vec<Vec<_>> = present
            .iter()
            .map(|row_mask| {
                row_mask
                    .iter()
                    .map(|p| {
                        if *p && next_random(&mut seed) % 7 != 0 {
                            next_random(&mut seed) as u16
                        } else {
                            0
                        }
                    })
                    .collect()
            })
            .collect();
        let eligible = vec![true; n];
        let actual = scoring::evaluate(
            &config,
            &scoring::Inputs {
                eligible: &eligible,
                stakes: &stakes,
                active: &active,
                rows: &rows,
                previous: &old,
                present: &present,
                consensus: &hist,
            },
            false,
        );
        let budget = (u64::from(case as u32) + 1) * 4_999_999_999_999;
        let (expected_miner, expected_validator, expected_bonds, expected_consensus, display) =
            oracle(
                &config, &hist, &stakes, &active, &rows, &old, &present, budget,
            );
        assert_eq!(actual.display.incentive, display.incentive);
        assert_eq!(actual.display.dividends, display.dividends);
        assert_eq!(actual.display.validator_trust, display.trust);
        assert_eq!(
            (0..n)
                .map(|uid| actual.display.emission(uid, budget, 0))
                .collect::<Vec<_>>(),
            display.emission
        );
        for (what, ok) in [
            ("incentive", expected_miner == actual.miner),
            ("dividends", expected_validator == actual.validator),
            ("bonds", expected_bonds == actual.bonds),
            ("consensus", expected_consensus == actual.consensus),
        ] {
            if !ok {
                eprintln!(
                    "case {case} n {n} kappa {} penalty {} ema {} mismatch {what}: stake {stakes:?} active {active:?} rows {rows:?} prior_bonds {old:?}",
                    config.kappa, config.bonds_penalty, config.bonds_moving_average
                );
                eprintln!(
                    "upstream {expected_miner:?} {expected_validator:?} {expected_bonds:?} {expected_consensus:?}"
                );
                eprintln!(
                    "Silt {:?} {:?} {:?} {:?}",
                    actual.miner, actual.validator, actual.bonds, actual.consensus
                );
                std::process::exit(1)
            }
        }
    }
    println!(
        "4,000 YC3 {} cases matched consensus, miner scores, dividends, bonds, display emission, I, D and validator trust.",
        if liquid {
            "liquid-alpha"
        } else {
            "fixed-smoothing"
        }
    );
}

fn check_payouts() {
    use substrate_fixed::types::U96F32;
    let mut seed = 17_477_331;
    for case in 0..4000 {
        let count = (next_random(&mut seed) % 33) as usize;
        let shares: Vec<_> = (0..count)
            .map(|_| next_random(&mut seed) % 21_000_000_000_000_000)
            .collect();
        // Include frequent stake ties and the entirely unfunded epoch.
        let shares = match case % 4 {
            0 => vec![0; count],
            1 => vec![1; count],
            _ => shares,
        };
        let stake_bits: Vec<_> = shares.iter().map(|&v| u128::from(v) << 64).collect();
        let budget = next_random(&mut seed) % 21_000_000_000_000_001;
        assert_eq!(
            scoring::apportion(&shares, budget),
            apportion_units(&stake_bits, budget),
            "Null dividend {case}"
        );
        assert_eq!(
            scoring::apportion(&vec![1; count], budget),
            apportion_equal_units(count, budget),
            "Null equal miners {case}"
        );
        let eligible = vec![true; count];
        let mut rows = vec![vec![0; count]; count];
        for row in &mut rows {
            if case % 5 != 0 {
                for weight in row {
                    *weight = next_random(&mut seed) as u16;
                }
            }
        }
        let prior_bonds = vec![vec![0; count]; count];
        let present = vec![vec![true; count]; count];
        let config = Config {
            mode: Mode::Null,
            kappa: 32767,
            bonds_penalty: 0,
            bonds_moving_average: 975000,
        };
        let actual = scoring::evaluate(
            &config,
            &scoring::Inputs {
                eligible: &eligible,
                stakes: &shares,
                active: &eligible,
                rows: &rows,
                previous: &prior_bonds,
                present: &present,
                consensus: &[],
            },
            false,
        );
        let fixed_stake = shares
            .iter()
            .copied()
            .map(WideFixed::from_num)
            .collect::<Vec<_>>();
        let selected = null_validator_winner(&fixed_stake).map(|uid| &rows[uid]);
        let miner_shares = match selected {
            Some(row) if row.iter().any(|w| *w > 0) => row.clone(),
            _ => vec![1; count],
        };
        let expected = apportion_units(
            &miner_shares
                .iter()
                .copied()
                .map(u128::from)
                .collect::<Vec<_>>(),
            budget,
        );
        let reported = |mut raw: Vec<WideFixed>| {
            inplace_normalize_64(&mut raw);
            raw.into_iter()
                .map(|v| fixed_proportion_to_u16(Fixed::from_num(v)))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            actual.display.incentive,
            reported(
                miner_shares
                    .iter()
                    .copied()
                    .map(WideFixed::from_num)
                    .collect()
            )
        );
        assert_eq!(actual.display.dividends, reported(fixed_stake));
        assert_eq!(actual.display.validator_trust, vec![0; count]);
        let payouts = apportion_units(&stake_bits, budget);
        for uid in 0..count {
            let paid = payouts[uid] + expected[uid];
            assert_eq!(actual.display.emission(uid, 2 * budget, paid), paid);
        }
        assert_eq!(
            scoring::apportion(&actual.miner, budget),
            expected,
            "Null miner payout {case}"
        );
        assert_eq!(
            scoring::apportion(&actual.validator, budget),
            apportion_units(&stake_bits, budget),
            "Null staker payout {case}"
        );
        let take = (next_random(&mut seed) % 11_797) as u16;
        let fixed_take = U96F32::from_num(take)
            .checked_div(U96F32::from_num(u16::MAX))
            .unwrap();
        let upstream_operator = fixed_take
            .saturating_mul(U96F32::from_num(budget))
            .saturating_to_num::<u64>();
        assert_eq!(
            commission_grains(budget, take),
            upstream_operator,
            "operator take {case}"
        );
    }
    println!(
        "4,000 Null winner, funded payout, display emission, I, D, validator trust and operator commission cases matched."
    );
}
fn check_burn_disagreement() {
    let mut config = Config {
        mode: Mode::Yuma,
        kappa: 32_767,
        bonds_penalty: u16::MAX,
        bonds_moving_average: 0,
    };
    // Upstream has a registered burn recipient with no stake, Silt has a
    // fifth scoring column and only four voters. Both see the same weights.
    let mut rows = vec![vec![0u16; 5]; 5];
    rows[0][4] = u16::MAX;
    rows[1][2] = u16::MAX;
    rows[1][3] = 16_384; // 4:1, upscaled as a signed Subtensor row.
    let present: Vec<Vec<bool>> = rows
        .iter()
        .map(|row| row.iter().map(|w| *w != 0).collect())
        .collect();
    let previous = vec![vec![0; 5]; 5];
    let active = [true, true, false, false, false];
    let budget = 820_000_000;
    let compare = |config: &Config, stakes: &[u64; 5], previous: &[Vec<u16>]| {
        let (miner, vali, bonds, consensus, display) = oracle(
            config,
            &[],
            stakes,
            &active,
            &rows,
            previous,
            &present,
            budget,
        );
        let silt = scoring::evaluate(
            config,
            &scoring::Inputs {
                stakes: &stakes[..4],
                eligible: &[true; 4],
                active: &active[..4],
                rows: &rows[..4],
                previous: &previous[..4],
                present: &present[..4],
                consensus: &[],
            },
            false,
        );
        assert_eq!(silt.consensus, consensus);
        assert_eq!(silt.bonds, bonds[..4]);
        assert_eq!(silt.miner, miner);
        assert_eq!(silt.validator, vali[..4]);
        assert_eq!(
            (0..4)
                .map(|uid| silt.display.emission(uid, budget, 0))
                .collect::<Vec<_>>(),
            display.emission[..4]
        );
        let upstream_shares: Vec<u128> = miner.iter().copied().map(u128::from).collect();
        let upstream_payouts = apportion_units(&upstream_shares, budget);
        assert_eq!(scoring::apportion(&silt.miner, budget), upstream_payouts);
        (upstream_payouts, vali)
    };
    // Burner backing out of one million, burn allocation, gross burner dividend.
    for (backing, burned, dividend) in [
        (400_000, 0, 0),
        (500_000, 410_000_001, 410_000_000),
        (500_001, 410_000_821, 410_001_640),
        (500_007, 410_005_741, 410_011_480),
        (500_008, budget, budget),
        (600_000, budget, budget),
    ] {
        let stakes = [backing, 1_000_000 - backing, 0, 0, 0];
        let (payouts, vali) = compare(&config, &stakes, &previous);
        assert_eq!(payouts[4], burned);
        assert_eq!(scoring::apportion(&vali, budget)[0], dividend);
        println!(
            "Burner stake {backing}/1000000: upstream miner budget by UID {:?}; Yuma validator scores Q32 [{}, {}].",
            payouts, vali[0], vali[1]
        );
    }
    // A validator that used to score the winning miner can earn on that old
    // bond even after its present burn-only row is completely clipped.
    config.bonds_moving_average = 900_000;
    let mut historic_bonds = previous.clone();
    historic_bonds[0][2] = u16::MAX;
    let (payouts, vali) = compare(&config, &[400_000, 600_000, 0, 0, 0], &historic_bonds);
    assert_eq!(payouts[4], 0);
    assert!(vali[0] > 0 && vali[1] > 0);
    println!(
        "With 90% smoothing and an old bond on miner UID 2, the 40% burner burned zero and retained {} grains of the dividend budget.",
        scoring::apportion(&vali, budget)[0]
    );
    // One step above the default threshold, neither validator's half of the
    // active stake clears a disjoint target in an exact tie.
    config.kappa = 32_768;
    config.bonds_moving_average = 0;
    let (payouts, vali) = compare(&config, &[1, 1, 0, 0, 0], &previous);
    assert!(payouts.iter().all(|&x| x == 0));
    assert_eq!(vali, vec![1u64 << 31, 1u64 << 31, 0, 0, 0]);
    println!(
        "6 burn-versus-grade cases matched the pinned Subtensor scorer and miner apportionment. At kappa 32768, an exact tie produced zero miner incentives."
    );
}

fn main() {
    run_yuma(false);
    run_yuma(true);
    check_payouts();
    check_burn_disagreement();
}
