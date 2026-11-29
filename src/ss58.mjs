import { createHash } from 'node:crypto';

// Generic Substrate AccountId32. A fixed prefix of 42 makes the payload
// 35 bytes long and the Base58 representation exactly 48 characters.
const alphabet = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
export const SS58_PREFIX = 42;

function checksum(payload) {
  return createHash('blake2b512').update('SS58PRE').update(payload).digest().subarray(0, 2);
}

export function encodeSs58(accountId) {
  if (!(accountId instanceof Uint8Array) || accountId.length !== 32) throw new Error('expected a 32-byte account ID');
  const payload = Buffer.concat([Buffer.from([SS58_PREFIX]), accountId]);
  let value = BigInt('0x' + Buffer.concat([payload, checksum(payload)]).toString('hex'));
  let result = '';
  while (value > 0n) {
    result = alphabet[Number(value % 58n)] + result;
    value /= 58n;
  }
  return result;
}

export function decodeSs58(text) {
  if (typeof text !== 'string' || text.length !== 48 || text[0] !== '5') throw new Error('expected a prefix-42 SS58 address');
  let value = 0n;
  for (const c of text) {
    const digit = alphabet.indexOf(c);
    if (digit < 0) throw new Error('invalid SS58 character');
    value = value * 58n + BigInt(digit);
  }
  const bytes = Buffer.from(value.toString(16).padStart(70, '0'), 'hex');
  if (bytes.length !== 35 || bytes[0] !== SS58_PREFIX) throw new Error('expected SS58 network prefix 42');
  if (!bytes.subarray(33).equals(checksum(bytes.subarray(0, 33)))) throw new Error('invalid SS58 checksum');
  return bytes.subarray(1, 33);
}
