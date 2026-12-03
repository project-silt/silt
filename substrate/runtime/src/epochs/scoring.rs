//! YC3 with fixed bond smoothing, and Null. Source model: RaoFoundation/subtensor
//! 24e1fc7b12ea7ce9d390925dac602ba961997824, epoch/{run_epoch,null_epoch,math}.rs.
//! All normalized Yuma quantities use unsigned Q32 over the nonnegative domain of
//! Subtensor's I32F32. Stored bond proportions truncate to u16 between epochs.
use super::{Config, Consensus, Mode};
use alloc::{vec, vec::Vec};

const ONE: u64 = 1 << 32;
const U16_MAX: u64 = u16::MAX as u64;
fn fraction(value: u64, total: u64) -> u64 {
    if total == 0 {
        return 0;
    }
    // Submitted u16 weights and almost all Q32 fractions fit the native Wasm
    // division here. Keep the full-width route for stake and the exact value 1.0.
    if value <= u64::from(u32::MAX) {
        return (value << 32) / total;
    }
    ((u128::from(value) << 32) / u128::from(total)) as u64
}
fn mul(a: u64, b: u64) -> u64 {
    ((u128::from(a) * u128::from(b)) >> 32) as u64
}
fn normalize(values: &mut [u64]) {
    let total = values.iter().sum();
    if total == 0 {
        return;
    }
    for value in values {
        if *value != 0 {
            *value = fraction(*value, total);
        }
    }
}

// Prefix differences match Subtensor's apportion_units, including which UID
// receives the odd grain. Grains (<=2.1e16) and Q32 scores fit a u128 product.
pub(super) fn apportion(shares: &[u64], budget: u64) -> Vec<u64> {
    let total: u128 = shares.iter().copied().map(u128::from).sum();
    let mut prefix = 0u128;
    let mut paid = 0;
    shares
        .iter()
        .map(|s| {
            prefix += u128::from(*s);
            let through = (prefix * u128::from(budget))
                .checked_div(total)
                .unwrap_or(0) as u64;
            let payout = through - paid;
            paid = through;
            payout
        })
        .collect()
}

pub(super) fn winner(stakes: &[u64], eligible: &[bool]) -> Option<usize> {
    let mut winner = None;
    let mut high = 0;
    for (uid, &stake) in stakes.iter().enumerate() {
        if eligible[uid] && (winner.is_none() || stake > high) {
            winner = Some(uid);
            high = stake;
        }
    }
    winner
}

pub(super) struct Scores {
    pub miner: Vec<u64>,
    pub validator: Vec<u64>,
    pub bonds: Vec<Vec<u16>>,
    pub consensus: Vec<u16>,
    pub display: DisplayScores,
}

pub(super) struct DisplayScores {
    pub incentive: Vec<u16>,
    pub dividends: Vec<u16>,
    pub validator_trust: Vec<u16>,
    /// Yuma's normalized I+D (Q32), including any virtual burn UID.
    /// Null reports the two actual payouts instead.
    combined: Option<Vec<u64>>,
}

fn proportions(values: &[u64]) -> Vec<u16> {
    values.iter().map(|&v| mul(v, U16_MAX) as u16).collect()
}

impl DisplayScores {
    pub(super) fn emission(&self, uid: usize, participant_budget: u64, actual: u64) -> u64 {
        self.combined
            .as_ref()
            .map_or(actual, |shares| mul(shares[uid], participant_budget))
    }
}

// The caller masks self weights, departed UIDs, rows older than registration,
// and expired activity. Null deliberately ignores validator inactivity.
pub(super) struct Inputs<'a> {
    pub eligible: &'a [bool],
    pub stakes: &'a [u64],
    pub active: &'a [bool],
    pub rows: &'a [Vec<u16>],
    pub previous: &'a [Vec<u16>],
    pub present: &'a [Vec<bool>],
    pub consensus: &'a [u16],
}
/// Null needs just its winning row; all other stakes contribute only to dividends.
pub(super) fn null_scores(stakes: &[u64], eligible: &[bool], mut miner: Vec<u64>, targets: usize) -> Scores {
    if miner.iter().all(|&v| v == 0) {
        miner = eligible.iter().copied().map(u64::from).collect();
    }
    let mut incentives = miner.clone();
    let mut dividends = stakes.to_vec();
    normalize(&mut incentives);
    normalize(&mut dividends);
    Scores {
        miner,
        validator: stakes.to_vec(),
        bonds: Vec::new(),
        consensus: vec![0; targets],
        display: DisplayScores {
            incentive: proportions(&incentives),
            dividends: proportions(&dividends),
            validator_trust: vec![0; stakes.len()],
            combined: None,
        },
    }
}
pub(super) fn evaluate(config: &Config, input: &Inputs<'_>, bootstrap: bool) -> Scores {
    let Inputs {
        eligible,
        stakes,
        active,
        rows,
        previous,
        present,
        consensus: old_consensus,
    } = *input;
    let n = stakes.len();
    // An explicit burn weight adds one target column, never a voter or an
    // eligible fallback miner. Ordinary epochs have one target per roster UID.
    let targets = rows.first().map_or(0, Vec::len);
    if config.mode == Mode::Null || bootstrap {
        let miner = winner(stakes, eligible).filter(|_| !bootstrap)
            .map(|uid| rows[uid].iter().copied().map(u64::from).collect()).unwrap_or_default();
        let mut scores = null_scores(stakes, eligible, miner, targets);
        scores.bonds = previous.to_vec();
        return scores;
    }

    let mut normalized_stake = stakes.to_vec();
    normalize(&mut normalized_stake);
    let mut active_stake: Vec<u64> = normalized_stake
        .iter()
        .zip(active)
        .map(|(&s, &yes)| if yes { s } else { 0 })
        .collect();
    normalize(&mut active_stake);
    let weights: Vec<Vec<u64>> = rows
        .iter()
        .map(|row| {
            let mut norm: Vec<_> = row.iter().copied().map(u64::from).collect();
            normalize(&mut norm);
            norm
        })
        .collect();
    let mut bonds = vec![vec![0; targets]; n];
    let mut incentive = vec![0; targets];
    let mut validator_trust = vec![0; n];
    let mut unscaled_divs = vec![0; n];
    let mut column_bonds = vec![vec![0; n]; targets];
    let penalty = fraction(u64::from(config.bonds_penalty), U16_MAX);
    let previous_weight = fraction(u64::from(config.bonds_moving_average), 1_000_000);
    let alpha = ONE - previous_weight;
    let active_sum: u64 = active_stake.iter().sum();
    let mut median_stake = active_stake.clone();
    normalize(&mut median_stake);
    let median_total: u64 = median_stake.iter().sum();
    let minority = median_total.saturating_sub(fraction(u64::from(config.kappa), U16_MAX));

    let mut consensus = vec![0; targets];
    for j in 0..targets {
        let mut votes: Vec<_> = (0..n)
            .filter(|&i| active_stake[i] > 0)
            .map(|i| (weights[i][j], median_stake[i]))
            .collect();
        votes.sort_unstable_by_key(|(weight, _)| *weight);
        let mut prefix = 0;

        for (weight, stake) in votes {
            prefix += stake;
            consensus[j] = weight;
            if prefix > minority {
                break;
            }
        }
    }
    let reported: Vec<_> = consensus
        .iter()
        .map(|x| ((u128::from(*x) * u128::from(u16::MAX)) >> 32) as u16)
        .collect();
    let mut selected = consensus.clone();
    if let Mode::YumaLiquid {
        consensus: selection,
        ..
    } = config.mode
    {
        if !old_consensus.is_empty()
            && (selection == Consensus::Previous
                || (selection == Consensus::Auto && config.bonds_penalty == u16::MAX))
        {
            for (j, slot) in selected.iter_mut().enumerate() {
                *slot = fraction(
                    u64::from(old_consensus.get(j).copied().unwrap_or(0)),
                    U16_MAX,
                );
            }
        }
    }
    let liquid_active =
        matches!(config.mode, Mode::YumaLiquid { .. }) && selected.iter().any(|&c| c > 0);
    for j in 0..targets {
        for i in 0..n {
            let weight = weights[i][j];
            if weight == 0 && previous[i][j] == 0 {
                continue;
            }
            let clipped = weight.min(consensus[j]);
            validator_trust[i] += clipped;
            incentive[j] += mul(active_stake[i], clipped);
            // Signed fixed-point interpolation v1 + ratio * (v2 - v1).
            let reduction =
                (u128::from(penalty) * u128::from(weight - clipped)).div_ceil(u128::from(ONE));
            let penalized = weight - reduction as u64;
            let prior = fraction(u64::from(previous[i][j]), U16_MAX);
            let mut smoothing = alpha;
            if liquid_active {
                // mat_ema_alpha_sparse emits bindings of the new penalized row.
                // In that representation an explicit zero can differ from an absent edge.
                let included = match config.bonds_penalty {
                    0 => present[i][j],
                    u16::MAX => present[i][j] && !(weight > 0 && consensus[j] == 0),
                    _ => penalized > 0,
                };
                if !included || (prior == 0 && penalized == 0) {
                    continue;
                }
                if let Mode::YumaLiquid {
                    low,
                    high,
                    steepness,
                    ..
                } = config.mode
                {
                    smoothing = bond_alpha(selected[j], penalized, prior, low, high, steepness);
                }
            }
            let next = mul(smoothing, penalized) + mul(ONE - smoothing, prior);
            bonds[i][j] = ((u128::from(next) * u128::from(u16::MAX)) >> 32) as u16;
            column_bonds[j][i] = next;
        }
        normalize(&mut column_bonds[j]);
    }
    normalize(&mut incentive);
    for i in 0..n {
        let merit = (0..targets)
            .map(|j| mul(column_bonds[j][i], incentive[j]))
            .sum();
        unscaled_divs[i] = mul(active_stake[i], merit);
    }
    normalize(&mut unscaled_divs);
    // Subtensor stores the original dividend score even when payment falls
    // back to stake. Its combined display also retains that fallback's exact
    // Q32 precision (normalizing the rounded stake again changes grains).
    let displayed_dividends = proportions(&unscaled_divs);
    let mut combined = incentive.clone();
    for (score, dividend) in combined.iter_mut().zip(&unscaled_divs) {
        *score += dividend;
    }
    if combined.iter().all(|&v| v == 0) {
        unscaled_divs = if active_sum > 0 {
            active_stake
        } else {
            normalized_stake
        };
        combined = unscaled_divs.clone();
        combined.resize(targets, 0);
    } else {
        normalize(&mut combined);
    }
    Scores {
        display: DisplayScores {
            incentive: proportions(&incentive),
            dividends: displayed_dividends,
            validator_trust: proportions(&validator_trust),
            combined: Some(combined),
        },
        miner: incentive,
        validator: unscaled_divs,
        bonds,
        consensus: reported,
    }
}

// Subtensor first scales Yuma's largest submitted weight to u16::MAX. With
// maximum above 32768 its fixed-point path divides before multiplying. Round
// half up in Q32, matching positive substrate-fixed::round().
pub(super) fn upscale_row(row: &mut [(u16, u16)]) {
    let max = row.iter().map(|(_, weight)| *weight).max().unwrap_or(0);
    if max == 0 {
        return;
    }
    for (_, w) in row {
        let value = if max > 32768 {
            u128::from(*w) * u128::from(fraction(U16_MAX, u64::from(max)))
        } else {
            ((u128::from(*w) * u128::from(u16::MAX)) << 32) / u128::from(max)
        };
        *w = ((value + (1 << 31)) >> 32) as u16;
    }
}
fn bond_alpha(consensus: u64, weight: u64, bond: u64, low: u16, high: u16, steepness: i16) -> u64 {
    let diff = if weight >= bond {
        weight.saturating_sub(consensus)
    } else {
        bond - weight
    };
    let slope = -(i64::from(steepness) * ONE as i64) / 100;
    let offset = diff as i64 - (ONE / 2) as i64;
    let exponent = ((i128::from(slope) * i128::from(offset)) >> 32) as i64;
    let exponential = exp_clamped(exponent);
    let sigmoid = fraction(ONE, ONE.saturating_add(exponential).min(i64::MAX as u64));
    let low = fraction(u64::from(low), U16_MAX);
    let high = fraction(u64::from(high), U16_MAX);
    low + mul(sigmoid, high - low)
}

// Specialized positive-domain evaluation of substrate-fixed v0.6.0
// transcendental::exp (Alain Brenzikofer, 2019, Apache-2.0). Q32 has
// 30 Taylor terms after x. Matched clamping and overflow fallback to
// Subtensor epoch/math.rs::exp_safe. No floating point or libm on chain.
fn exp_clamped(x: i64) -> u64 {
    let x = x.clamp(-20 * (ONE as i64), 20 * ONE as i64);
    if x == ONE as i64 {
        return 22_802_600 << 9;
    } // upstream I9F23::E
    let operand = x.unsigned_abs();
    let mut term = operand;
    let mut sum = ONE + operand;
    for divisor in 2..32 {
        let product = (u128::from(term) * u128::from(operand)) >> 32;
        if product > i64::MAX as u128 {
            return if x < 0 { 0 } else { i64::MAX as u64 };
        }
        term = product as u64 / divisor;
        sum += term;
        if term == 0 {
            break;
        }
    }
    if x < 0 { fraction(ONE, sum) } else { sum }
}
