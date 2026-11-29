import { NATIVE, amount, debit, fields, need } from './common.mjs';
import { GRAINS, posTicks } from './emission.mjs';

const YEAR_SECONDS = 365n * 24n * 60n * 60n;
const CONGESTION_SECONDS = 48n * 60n * 60n;
const ORIGINAL_V8_COOLDOWN_SECONDS = 48n * 60n * 60n;
const ANNUAL_FLOORS = [10n * GRAINS, 5n * GRAINS, 5n * GRAINS / 2n, 5n * GRAINS / 4n, GRAINS];

function roundUp(numerator, denominator) {
  return (numerator + denominator - 1n) / denominator;
}

function floorAtAge(seconds) {
  const year = seconds / YEAR_SECONDS;
  if (year >= BigInt(ANNUAL_FLOORS.length - 1)) return GRAINS;
  const start = ANNUAL_FLOORS[Number(year)];
  const end = ANNUAL_FLOORS[Number(year) + 1];
  // Flooring the reduction rounds the descending base up to a single grain.
  return start - (start - end) * (seconds % YEAR_SECONDS) / YEAR_SECONDS;
}

// Quote an eligible slot, starting one PoS interval after the certified handoff.
// Future quotes assume no intervening registrations. Amounts are SILT grains.
export function registrationTermsAtSlot(state, slot) {
  need(state.protocol === 6, 'slot quotes require registration protocol 6');
  const open = state.launch.openSlot;
  need(Number.isSafeInteger(open), 'subnet registration has not opened');
  need(Number.isSafeInteger(slot) && slot >= open && slot >= state.slot, 'invalid registration quote slot');
  need((slot - open) % posTicks(state.config) === 0, 'registration quote requires a scheduled PoS slot');
  const secondsPerSlot = BigInt(state.config.slotSeconds);
  const floor = floorAtAge(BigInt(slot - open) * secondsPerSlot);
  const last = state.registration;
  if (last.lastSlot === undefined) return {floor, price: floor};
  const elapsed = BigInt(slot - last.lastSlot) * secondsPerSlot;
  if (elapsed >= CONGESTION_SECONDS) return {floor, price: floor};

  // Anchor the multiplier to the last charge actually paid. This keeps its
  // numerator/denominator bounded even across many same-slot registrations.
  // The multiplier jumps to min(4, 2 * paid/floor), then falls linearly to 1.
  const doubled = 2n * last.lastPrice;
  const maximum = 4n * last.lastFloor;
  const excess = (doubled < maximum ? doubled : maximum) - last.lastFloor;
  const premium = roundUp(floor * excess * (CONGESTION_SECONDS - elapsed), last.lastFloor * CONGESTION_SECONDS);
  return {floor, price: floor + premium};
}

// Retain fractional decay until the final division. This rounds the quote
// upward to a grain, including when a single block's reduction is sub-grain.
function decayedPrice(lastPrice, elapsedBlocks, interval, floor) {
  const price = 2n * lastPrice - lastPrice * BigInt(elapsedBlocks) / interval;
  return price < floor ? floor : price;
}

// During a v8 cooldown, price is null. nextEligiblePrice quotes the earliest
// permitted height at or after the requested height, assuming no intervening
// registration. The waiting period applies to every account and ticker.
function cooldownTerms(state, height, open) {
  const floor = GRAINS;
  const {lastHeight, lastPrice} = state.registration;
  let nextEligibleHeight = Math.max(open, height);
  let nextEligiblePrice = floor;
  if (lastHeight !== undefined) {
    need(height >= lastHeight, 'registration quote precedes the last registration');
    const blockSeconds = BigInt(state.config.powTargetSeconds);
    const cooldownSeconds = BigInt(state.config.registrationCooldownSeconds ?? ORIGINAL_V8_COOLDOWN_SECONDS);
    const cooldownBlocks = roundUp(cooldownSeconds, blockSeconds);
    const unlock = lastHeight + Number(cooldownBlocks);
    need(Number.isSafeInteger(unlock), 'next registration height exceeds the supported range');
    nextEligibleHeight = Math.max(nextEligibleHeight, unlock);
    // Scale the price reduction with the wait, rounding each up to a block independently.
    const interval = roundUp(4n * cooldownSeconds, 3n * blockSeconds);
    nextEligiblePrice = decayedPrice(lastPrice, nextEligibleHeight - lastHeight, interval, floor);
  }
  const eligible = height === nextEligibleHeight;
  return {floor, eligible, price: eligible ? nextEligiblePrice : null, nextEligibleHeight, nextEligiblePrice};
}

export function registrationTermsAtHeight(state, height) {
  need([7, 8, 9].includes(state.protocol), 'height quotes require registration protocol 7, 8 or 9');
  const open = state.launch.openHeight;
  need(Number.isSafeInteger(open), 'subnet registration has not opened');
  need(Number.isSafeInteger(height) && height >= state.height, 'invalid registration quote height');
  if (state.protocol === 8) return cooldownTerms(state, height, open);
  const floor = state.protocol === 7 ? 1n : GRAINS;
  if (height < open) {
    need(state.protocol === 9, 'invalid registration quote height');
    return {floor, eligible: false, price: null, nextEligibleHeight: open, nextEligiblePrice: floor};
  }
  const {lastHeight, lastPrice} = state.registration;
  let price = floor;
  if (lastHeight !== undefined) {
    need(height >= lastHeight, 'registration quote precedes the last registration');
    const seconds = state.protocol === 7 ? CONGESTION_SECONDS : BigInt(state.config.registrationDecaySeconds);
    const interval = roundUp(seconds, BigInt(state.config.powTargetSeconds));
    price = decayedPrice(lastPrice, height - lastHeight, interval, floor);
  }
  if (state.protocol === 7) return {floor, price};
  return {floor, eligible: true, price, nextEligibleHeight: height, nextEligiblePrice: price};
}

function requireAvailable(state, terms) {
  if (terms.price === null) {
    if (state.protocol === 8) throw new Error('subnet registration cooldown until height ' + terms.nextEligibleHeight);
    throw new Error('subnet registration has not opened');
  }
  return terms;
}

// Store the live surcharge as a numerator in atom-blocks. Keeping the fractional
// remainder makes the quote independent of how often a wallet reads it.
function premiumAt(state, height) {
  const { lastHeight, premium } = state.registration;
  need(Number.isSafeInteger(height) && height >= lastHeight, 'invalid registration quote height');
  const decay = BigInt(height - lastHeight) * BigInt(state.config.registrationBump);
  return premium > decay ? premium - decay : 0n;
}

export function registrationQuote(state, at) {
  if (state.protocol >= 7) {
    if (at !== undefined) fields(at, ['height']);
    return requireAvailable(state, registrationTermsAtHeight(state, at === undefined ? state.height + 1 : at.height)).price;
  }
  if (state.protocol === 6) {
    if (at !== undefined) fields(at, ['slot']);
    return registrationTermsAtSlot(state, at === undefined ? state.slot + posTicks(state.config) : at.slot).price;
  }
  need([2, 3, 4, 5].includes(state.protocol), 'registration burn requires protocol 2 or later');
  const height = at === undefined ? state.height + 1 : at;
  const window = BigInt(state.config.registrationDecayBlocks);
  return BigInt(state.config.registrationFloor) + (premiumAt(state, height) + window - 1n) / window;
}

export function burnRegistration(state, actor, height, maxBurn) {
  let terms;
  if (state.protocol >= 7) terms = requireAvailable(state, registrationTermsAtHeight(state, height));
  else if (state.protocol === 6) terms = registrationTermsAtSlot(state, state.slot);
  else terms = {floor: BigInt(state.config.registrationFloor), price: registrationQuote(state, height)};
  const {floor, price} = terms;
  const ceiling = maxBurn === undefined ? floor : amount(maxBurn);
  need(price <= ceiling, 'registration price exceeds signed maximum');
  debit(state, actor, NATIVE, price);
  state.supply[NATIVE] -= price;
  state.nativeBurned += price;
  if (state.protocol >= 7) {
    state.registration = {lastHeight: height, lastPrice: price, burned: state.registration.burned + price};
    return price;
  }
  if (state.protocol === 6) {
    state.registration = {lastSlot: state.slot, lastFloor: floor, lastPrice: price, burned: state.registration.burned + price};
    return price;
  }
  const window = BigInt(state.config.registrationDecayBlocks);
  state.registration = {
    lastHeight: height,
    premium: premiumAt(state, height) + BigInt(state.config.registrationBump) * window,
    burned: state.registration.burned + price,
  };
  return price;
}
