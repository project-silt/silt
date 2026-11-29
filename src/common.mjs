import { createHash } from 'node:crypto';
import { decodeSs58 } from './ss58.mjs';

export const NATIVE = 'SILT';

export function need(condition, message) {
  if (!condition) throw new Error(message);
}

export function fields(obj, names) {
  need(obj !== null && typeof obj === 'object' && !Array.isArray(obj), 'expected a record');
  need(Object.keys(obj).length === names.length && names.every(k => Object.hasOwn(obj, k)),
    'unexpected or missing fields');
}

export function amount(value) {
  need(typeof value === 'string' && value.length <= 30 && /^[1-9][0-9]*$/.test(value),
    'expected a positive integer amount in atoms');
  return BigInt(value);
}

export const PQ_ADDRESS_PREFIX = 'pq5_';

// Consensus callers supply the signed genesis version (1 for an unversioned
// legacy chain). Version-neutral wallet tools can inspect either encoding.
export function address(value, protocol) {
  if (protocol === 9 || (protocol === undefined && typeof value === 'string' && value.length === 48)) {
    decodeSs58(value);
    return value;
  }
  const validLegacy = typeof value === 'string' && value.length === 64 && !/[^0-9a-f]/.test(value);
  const validPQ = typeof value === 'string' && value.length === PQ_ADDRESS_PREFIX.length + 96
    && value.startsWith(PQ_ADDRESS_PREFIX) && !/[^0-9a-f]/.test(value.slice(PQ_ADDRESS_PREFIX.length));
  if (protocol === undefined) need(validLegacy || validPQ, 'invalid account address');
  else if ([5, 6, 7, 8].includes(protocol)) need(validPQ, 'expected a post-quantum address');
  else {
    need([1, 2, 3, 4].includes(protocol), 'unknown address protocol');
    need(validLegacy, 'expected a 32-byte lowercase hex address');
  }
  return value;
}

export function balance(state, who, asset) {
  return state.balances[who]?.[asset] ?? 0n;
}

export function credit(state, who, asset, value) {
  need(typeof value === 'bigint' && value >= 0n, 'invalid credit');
  if (value === 0n) return;
  const row = state.balances[who] ??= {};
  row[asset] = (row[asset] ?? 0n) + value;
}

export function debit(state, who, asset, value) {
  need(typeof value === 'bigint' && value >= 0n, 'invalid debit');
  if (value === 0n) return;
  const next = balance(state, who, asset) - value;
  need(next >= 0n, 'insufficient ' + asset);
  if (next > 0n) state.balances[who][asset] = next;
  else delete state.balances[who][asset];
}

// Only exact JSON data has a consensus encoding. Wire integers used as money are strings.
export function canonical(value, depth = 0) {
  need(depth <= 32, 'wire nesting limit');
  if (value === null || typeof value === 'boolean' || typeof value === 'string') {
    return JSON.stringify(value);
  }
  if (typeof value === 'number') {
    need(Number.isSafeInteger(value) && !Object.is(value, -0), 'expected an exact integer');
    return String(value);
  }
  need(typeof value === 'object', 'expected JSON data');
  if (Array.isArray(value)) {
    need(Object.keys(value).length === value.length, 'expected a dense array');
    const items = [];
    for (let i = 0; i < value.length; i++) {
      need(Object.hasOwn(value, i), 'invalid array');
      items.push(canonical(value[i], depth + 1));
    }
    return '[' + items.join(',') + ']';
  }
  const proto = Object.getPrototypeOf(value);
  need(proto === Object.prototype || proto === null, 'expected a plain record');
  return '{' + Object.keys(value).sort().map(key =>
    JSON.stringify(key) + ':' + canonical(value[key], depth + 1)).join(',') + '}';
}

export function digest(value) {
  return createHash('sha256').update(canonical(value)).digest('hex');
}

// Capture the exact consensus input once before verification and state changes.
export function wireCopy(value) {
  return JSON.parse(canonical(value));
}

export function protocolDigest(protocol, value) {
  if ([5, 6, 7, 8, 9].includes(protocol)) return createHash('sha384').update(canonical(value)).digest('hex');
  need(protocol === undefined || [1, 2, 3, 4].includes(protocol), 'unsupported protocol version');
  return digest(value);
}

// Age zero is the first eligible height. Integer truncation eventually ends issuance.
export function subsidy(initial, interval, age) {
  need(Number.isSafeInteger(initial) && initial >= 0 && Number.isSafeInteger(interval)
    && interval > 0 && Number.isSafeInteger(age) && age >= 0, 'invalid emission schedule');
  const era = BigInt(age) / BigInt(interval);
  return era >= 53n ? 0n : BigInt(initial) >> era;
}
