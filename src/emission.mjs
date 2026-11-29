import { need } from './common.mjs';

export const GRAINS = 1_000_000_000n;
export const SUPPLY_CAP = 21_000_000n * GRAINS;
export const ERA_SECONDS = 210_000n * 600n;
// At this boundary less than one grain of the ideal geometric series remains.
const FINAL_ERA = BigInt(SUPPLY_CAP.toString(2).length);

function exactNatural(value, name) {
  need((typeof value === 'bigint' || Number.isSafeInteger(value)) && value >= 0,
    'expected a nonnegative exact integer for ' + name);
  return BigInt(value);
}

// Cumulative allowance from the asset's start through elapsedSeconds. Within
// era k, the ideal remaining supply is C * (2E - secondsIntoEra) / (E * 2^(k+1)).
// Round that remainder up so cumulative issuance rounds down only once. At
// FINAL_ERA release the final grain and stop permanently.
export function scheduled(elapsedSeconds) {
  const seconds = exactNatural(elapsedSeconds, 'elapsed seconds');
  const era = seconds / ERA_SECONDS;
  if (era >= FINAL_ERA) return SUPPLY_CAP;
  const denominator = ERA_SECONDS << (era + 1n);
  const numerator = SUPPLY_CAP * (2n * ERA_SECONDS - seconds % ERA_SECONDS);
  return SUPPLY_CAP - (numerator + denominator - 1n) / denominator;
}

// The base clock may tick several times during one PoS block interval.
export function posTicks(config) {
  return (config.posTargetSeconds ?? config.slotSeconds) / config.slotSeconds;
}

// Pay the last complete PoS interval ending at this tick, including only
// its own side of any halving. The caller supplies the asset's local clock.
export function posBlockAllowance(endSlot, config) {
  const end = exactNatural(endSlot, 'PoS end tick');
  const ticks = BigInt(posTicks(config));
  const seconds = BigInt(config.slotSeconds);
  need(ticks > 0n && end >= ticks, 'incomplete PoS interval');
  return scheduled(end * seconds) - scheduled((end - ticks) * seconds);
}

// A slot receives its own interval. Missing a slot never adds its allowance to
// another slot. Genesis consumes the tail of the schedule, even after burns.
export function slotAllowance(slotIndex, slotSeconds, genesisAllocation = 0n) {
  const index = exactNatural(slotIndex, 'slot index');
  const duration = exactNatural(slotSeconds, 'slot duration');
  const genesis = exactNatural(genesisAllocation, 'genesis allocation');
  need(duration > 0n && genesis <= SUPPLY_CAP, 'invalid emission duration or genesis supply');
  const start = index * duration;
  const limit = SUPPLY_CAP - genesis;
  const before = scheduled(start);
  if (before >= limit) return 0n;
  const after = scheduled(start + duration);
  return (after < limit ? after : limit) - before;
}

// V7 fixes both the number of blocks per era and the reward per block at
// genesis. Missing clock slots have no effect on either value.
export function blocksPerEra(config) {
  const target = exactNatural(config.powTargetSeconds, 'block target');
  need(target > 0n && ERA_SECONDS % target === 0n, 'block target must divide the halving period');
  return ERA_SECONDS / target;
}

// Height one is the first paying block. At each completed era the per-block
// reward shifts right by one bit, truncating a fractional grain like Bitcoin.
export function heightSubsidy(height, config) {
  const count = exactNatural(height, 'reward height');
  need(count > 0n, 'reward height must be positive');
  const interval = blocksPerEra(config);
  return (SUPPLY_CAP / (2n * interval)) >> ((count - 1n) / interval);
}

// Reconstruct the exact gross prefix independently of how it was earned or
// burned. The loop ends once rewards fall below one grain.
export function issuedThroughHeight(height, config) {
  let remaining = exactNatural(height, 'issuance height');
  const interval = blocksPerEra(config);
  let total = 0n;
  for (let reward = SUPPLY_CAP / (2n * interval); remaining > 0n && reward > 0n; reward >>= 1n) {
    const blocks = remaining < interval ? remaining : interval;
    total += blocks * reward;
    remaining -= blocks;
  }
  return total;
}
