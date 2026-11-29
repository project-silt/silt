import { createHash } from 'node:crypto';
import { address, canonical, fields, need, wireCopy } from './common.mjs';

const HASH_SPACE = 1n << 384n;
const MAX_NONCE = (1n << 64n) - 1n;
const HEADER_FIELDS = ['chain', 'parent', 'height', 'slot', 'kind', 'miner', 'transactions'];

function threshold(difficulty) {
  need(typeof difficulty === 'bigint' && difficulty >= 1n && difficulty <= HASH_SPACE, 'invalid PoW difficulty');
  // Exactly floor(2^384 / difficulty) distinct hashes pass, including zero.
  const count = HASH_SPACE / difficulty;
  return {largest: Buffer.from((count - 1n).toString(16).padStart(96, '0'), 'hex'), work: HASH_SPACE / count};
}

function nonceValue(text) {
  need(typeof text === 'string' && text.length <= 20 && /^(0|[1-9][0-9]*)$/.test(text),
    'expected canonical unsigned PoW nonce');
  const value = BigInt(text);
  need(value <= MAX_NONCE, 'PoW nonce exceeds 64 bits');
  return value;
}

function prepare(header, protocol) {
  fields(header, HEADER_FIELDS);
  need(header.kind === 'pow', 'expected mining block');
  for (const hash of [header.chain, header.parent]) {
    need(typeof hash === 'string' && hash.length === 96 && !/[^0-9a-f]/.test(hash), 'invalid PoW parent or chain');
  }
  need(Number.isSafeInteger(header.height) && header.height > 0 &&
    Number.isSafeInteger(header.slot) && header.slot > 0, 'invalid PoW height or slot');
  address(header.miner, protocol);
  need(Array.isArray(header.transactions), 'invalid PoW transactions');
  const commitment = createHash('sha384').update('silt-pow-header-v6\0').update(canonical(header)).digest();
  return createHash('sha384').update('silt-pow-seal-v6\0').update(commitment);
}

// The work hash uses the binary commitment followed by an unsigned big-endian
// 64-bit nonce. It is distinct from the ledger's ordinary block identifier.
export function verifyPow(block, difficulty, protocol = 6) {
  fields(block, [...HEADER_FIELDS, 'nonce']);
  const {nonce, ...header} = block;
  const nonceBytes = Buffer.alloc(8);
  nonceBytes.writeBigUInt64BE(nonceValue(nonce));
  const target = threshold(difficulty);
  const hash = prepare(header, protocol).update(nonceBytes).digest();
  need(hash.compare(target.largest) <= 0, 'insufficient proof of work');
  return target.work;
}

// Bounded local miner. A caller may try another disjoint nonce range on
// exhaustion; successful mining requires no account balance or signature.
export function minePow(template, difficulty, {startNonce, maxAttempts = 1_000_000} = {}, protocol = 6) {
  const {nonce: templateNonce = '0', ...header} = wireCopy(template);
  const start = startNonce === undefined ? nonceValue(templateNonce) : startNonce;
  need(typeof start === 'bigint' && start >= 0n && start <= MAX_NONCE, 'invalid starting PoW nonce');
  need(Number.isSafeInteger(maxAttempts) && maxAttempts > 0, 'invalid PoW attempt budget');
  const target = threshold(difficulty);
  const prefix = prepare(header, protocol);
  const nonceBytes = Buffer.alloc(8);
  let nonce = start;
  for (let i = 0; i < maxAttempts && nonce <= MAX_NONCE; i++, nonce++) {
    nonceBytes.writeBigUInt64BE(nonce);
    if (prefix.copy().update(nonceBytes).digest().compare(target.largest) <= 0) {
      return {...header, nonce: String(nonce)};
    }
  }
  throw new Error('PoW nonce search exhausted');
}

export function initialPowWindow(difficulty, slot = 0) {
  threshold(difficulty);
  need(Number.isSafeInteger(slot) && slot >= 0, 'invalid PoW start slot');
  return {difficulty, startSlot: slot, blocks: 0};
}

// The block ending a window uses the old difficulty. The resulting difficulty
// applies to its child. A delayed start or missed clock slots enter the measured
// interval; the bounds limit any single retarget to a factor of four.
export function advancePowWindow(window, slot, targetSlots, interval = 32) {
  need(Number.isSafeInteger(targetSlots) && targetSlots > 0 &&
    Number.isSafeInteger(interval) && interval > 0, 'invalid PoW retarget parameters');
  need(Number.isSafeInteger(slot) && slot > window.startSlot &&
    Number.isSafeInteger(window.blocks) && window.blocks >= 0 && window.blocks < interval, 'invalid PoW window');
  const blocks = window.blocks + 1;
  if (blocks < interval) return {...window, blocks};
  const expected = BigInt(interval) * BigInt(targetSlots);
  const elapsed = BigInt(slot - window.startSlot);
  const estimate = window.difficulty * expected / elapsed;
  const minimum = (window.difficulty + 3n) / 4n;
  const maximum = 4n * window.difficulty;
  let difficulty = estimate < minimum ? minimum : estimate;
  if (difficulty > maximum) difficulty = maximum;
  if (difficulty > HASH_SPACE) difficulty = HASH_SPACE;
  return initialPowWindow(difficulty, slot);
}
