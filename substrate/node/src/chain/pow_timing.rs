//! Timestamped headers and work-based fork choice for the v9 localnet.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const ENGINE: [u8; 4] = *b"STIM";
const TARGET_MS: u64 = 3_000;
const WINDOW: u32 = 16;
const FUTURE_MS: u64 = 6_000;

#[derive(Clone, Copy, Debug, Encode, Decode, Eq, PartialEq)]
pub(super) struct Stamp {
    pub(super) ms: u64,
    pub(super) difficulty: u32,
}

fn now_ms() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "mining clock is before Unix epoch")?
        .as_millis()
        .try_into()
        .map_err(|_| "mining timestamp overflow".into())
}

fn adjusted(current: u32, elapsed: u64) -> u32 {
    let expected = u64::from(WINDOW) * TARGET_MS;
    let bounded = elapsed.clamp(expected / 4, expected * 4);
    (u64::from(current) * expected / bounded).clamp(1, u64::from(u32::MAX)) as u32
}

fn target_work(difficulty: u32) -> u64 {
    // The nonce verifier accepts exactly floor(2^64 / difficulty) top-word values.
    let outcomes = 1u128 << 64;
    (outcomes / (outcomes / u128::from(difficulty))) as u64
}

impl Chain {
    fn stamp_at(&self, height: u32) -> Result<Stamp> {
        if height == 0 {
            return Ok(Stamp {
                ms: self.config.mining_start_ms,
                difficulty: self.config.difficulty,
            });
        }
        self.state(height)?
            .stamp
            .ok_or("expected timed mining parent".into())
    }

    fn next_difficulty(&self, height: u32) -> Result<u32> {
        let parent_height = height.checked_sub(1).ok_or("expected a mining child")?;
        let parent = self.stamp_at(parent_height)?;
        // A median of three strictly increasing timestamps is its middle sample.
        // Windows share this boundary, so no elapsed intervals get discarded.
        if parent_height >= WINDOW + 2 && (parent_height - 2) % WINDOW == 0 {
            let right = self.stamp_at(parent_height - 1)?.ms;
            let left = self.stamp_at(parent_height - 1 - WINDOW)?.ms;
            return Ok(adjusted(
                parent.difficulty,
                right.checked_sub(left).ok_or("invalid work window")?,
            ));
        }
        Ok(parent.difficulty)
    }

    fn admissible_time(&self, height: u32, timestamp: u64, now: u64) -> Result<()> {
        if timestamp <= self.stamp_at(height - 1)?.ms {
            return Err("mining timestamp must increase".into());
        }
        // This is a temporary local admission bound. A clock-too-early node
        // can retry the unchanged block later. Historical difficulty uses only headers.
        if timestamp > now.saturating_add(FUTURE_MS) {
            return Err("mining timestamp too far in the future".into());
        }
        Ok(())
    }

    pub(super) fn prepare_work(&self, header: &mut Header, now: u64) -> Result<u32> {
        if self.config.mining_start_ms == 0 {
            return Ok(self.config.difficulty);
        }
        let height = *header.number();
        let ms = now.max(
            self.stamp_at(height - 1)?
                .ms
                .checked_add(1)
                .ok_or("timestamp exhausted")?,
        );
        self.admissible_time(height, ms, now)?;
        let difficulty = self.next_difficulty(height)?;
        header.digest_mut().push(DigestItem::PreRuntime(
            ENGINE,
            Stamp { ms, difficulty }.encode(),
        ));
        Ok(difficulty)
    }

    pub(super) fn verify_mining_header(&self, state: &mut State, claimed: &Header) -> Result<()> {
        let height = *claimed.number();
        let parent = self.state(height - 1)?;
        let logs = claimed.digest().logs.as_slice();
        let (seal, difficulty) = if self.config.mining_start_ms == 0 {
            let [seal] = logs else {
                return Err("invalid PoW seal".into());
            };
            (seal, self.config.difficulty)
        } else {
            let [DigestItem::PreRuntime(ENGINE, data), seal] = logs else {
                return Err("missing timed PoW digest".into());
            };
            let stamp = Stamp::decode_all(&mut &data[..]).map_err(|e| e.to_string())?;
            let expected = self.next_difficulty(height)?;
            if stamp.difficulty != expected {
                return Err("incorrect mining difficulty".into());
            }
            self.admissible_time(height, stamp.ms, now_ms()?)?;
            state.header.digest_mut().push(logs[0].clone());
            state.stamp = Some(stamp);
            (seal, expected)
        };
        let DigestItem::Seal(engine, bytes) = seal else {
            return Err("missing PoW seal".into());
        };
        if engine != b"SILT" {
            return Err("wrong engine".into());
        }
        let nonce = u64::decode_all(&mut &bytes[..]).map_err(|e| e.to_string())?;
        check_work(
            &self.genesis,
            parent.header.hash().as_fixed_bytes(),
            u64::from(height),
            state.header.hash().as_fixed_bytes(),
            difficulty,
            nonce,
        )?;
        state.header.digest_mut().push(seal.clone());
        state.total_work = parent
            .total_work
            .checked_add(target_work(difficulty))
            .ok_or("mining work overflow")?;
        Ok(())
    }

    pub(super) fn real_time(&self) -> Result<u64> {
        if self.config.mining_start_ms == 0 {
            Ok(0)
        } else {
            now_ms()
        }
    }

    pub(super) fn fork_weight(&self) -> u64 {
        if self.config.mining_start_ms == 0 {
            u64::from(self.height())
        } else {
            self.states.last().expect("genesis").total_work
        }
    }
}

#[cfg(test)]
mod tests;
