use silt_election::{elect, BondedPosition};
use std::io::Write;
use std::process::{Command, Stdio};

fn position(owner: u8, grains: u64, targets: &[u8]) -> BondedPosition {
    BondedPosition {
        owner: [owner; 32],
        id: 0,
        grains,
        targets: targets.iter().map(|target| [*target; 32]).collect(),
    }
}

fn comma_separated<T: ToString>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn fixture(seats: u16, self_bonds: &[u64], nominations: &[(u8, u64, Vec<u8>)]) -> String {
    let candidates: Vec<_> = (1..=self_bonds.len() as u8).collect();
    let mut positions = candidates
        .iter()
        .zip(self_bonds)
        .map(|(&validator, &grains)| position(validator, grains, &[validator]))
        .collect::<Vec<_>>();
    let mut ballots = Vec::new();
    for (owner, grains, targets) in nominations {
        positions.push(position(*owner, *grains, targets));
        ballots.push(format!("{owner}:{grains}:{}", comma_separated(targets)));
    }
    let exposures = elect(
        seats,
        candidates.iter().map(|&id| [id; 32]).collect(),
        positions,
    )
    .unwrap();
    let mut entries = Vec::new();
    for (validator, positions) in exposures {
        for (owner, grains) in positions {
            entries.push(format!("{},{},{}", validator[0], owner[0], grains));
        }
    }
    format!(
        "{seats}|{}|{}|{}\n",
        comma_separated(self_bonds),
        ballots.join("/"),
        entries.join("/")
    )
}

fn compare(cases: &str) {
    let mut js = Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("tests/compare.mjs")
        .stdin(Stdio::piped())
        .spawn()
        .expect("the cross-language test requires Node.js");
    js.stdin
        .take()
        .unwrap()
        .write_all(cases.as_bytes())
        .unwrap();
    assert!(
        js.wait().unwrap().success(),
        "JavaScript election disagrees with SDK fixtures"
    );
}

#[test]
fn two_seat_elections() {
    let mut cases = String::new();
    for a in [1, 10, 100, 10_000_000_000] {
        for b in [1, 10, 100, 9_999_999_999] {
            for c in [1, 10, 100, 12_345_678_901] {
                for n in [1, 2, 3, 5, 10, 100, 11_111_111_111] {
                    cases.push_str(&fixture(
                        2,
                        &[a, b, c],
                        &[(4, n, vec![1, 2]), (5, b, vec![2, 3])],
                    ));
                }
            }
        }
    }
    compare(&cases);
}

#[test]
fn larger_committees_with_ties_dust_and_nearly_equal_budgets() {
    let mut cases = String::new();
    let budgets = [1, 2, 7, 999_999_999, 1_000_000_000, 500_000_000_000_000];
    let mut seed = 20261127_u64;
    let mut next = |limit: usize| -> usize {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((seed >> 32) as usize) % limit
    };
    for case in 0..84 {
        let seats = 3 + case % 14;
        let candidates = seats + 1 + next(4);
        let self_bonds: Vec<_> = (0..candidates)
            .map(|_| {
                if case % 3 == 0 {
                    10_000_000_000 + next(2) as u64
                } else {
                    budgets[next(budgets.len())]
                }
            })
            .collect();
        let mut nominations = Vec::new();
        for i in 0..(2 * candidates) {
            let mut targets: Vec<_> = (1..=candidates as u8).collect();
            let target_count = 1 + next(usize::min(candidates, 16));
            for idx in 0..target_count {
                let j = idx + next(candidates - idx);
                targets.swap(idx, j);
            }
            targets.truncate(target_count);
            targets.sort_unstable();
            let amount = budgets[next(budgets.len())];
            nominations.push((100 + i as u8, amount, targets));
        }
        cases.push_str(&fixture(seats as u16, &self_bonds, &nominations));
    }
    compare(&cases);
}
