//! Measure the release miner's actual nonce loop, including winning nonces.
use silt_consensus::{check_work, mine_nonce};
use std::{env, time::Instant};

fn main() {
    let threads: u32 = env::args()
        .nth(1)
        .expect("threads")
        .parse()
        .expect("thread count");
    let rounds: u32 = env::args()
        .nth(2)
        .expect("blocks per thread")
        .parse()
        .expect("round count");
    let difficulty: u32 = env::args()
        .nth(3)
        .expect("difficulty")
        .parse()
        .expect("positive difficulty");
    assert!(threads > 0 && rounds > 0 && difficulty > 0);
    let started = Instant::now();
    let mut builders = Vec::new();
    for worker in 0..threads {
        builders.push(std::thread::spawn(move || {
            let mut trials = 0u64;
            for round in 0..rounds {
                let mut payload = [0u8; 32];
                payload[..4].copy_from_slice(&worker.to_be_bytes());
                payload[4..8].copy_from_slice(&round.to_be_bytes());
                let nonce = mine_nonce(&[1; 32], &[2; 32], 3, &payload, difficulty);
                trials += nonce + 1;
                check_work(&[1; 32], &[2; 32], 3, &payload, difficulty, nonce).unwrap();
            }
            trials
        }));
    }
    let trials: u64 = builders.into_iter().map(|b| b.join().unwrap()).sum();
    let seconds = started.elapsed().as_secs_f64();
    println!("{{\"threads\":{threads},\"rounds_per_thread\":{rounds},\"difficulty\":{difficulty},\"trials\":{trials},\"seconds\":{seconds},\"hashes_per_second\":{}}}", trials as f64 / seconds);
}
