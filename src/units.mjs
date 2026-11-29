import { need } from './common.mjs';

const PRECISION = 9;

function checkPrecision(decimals) {
  need(Number.isInteger(decimals) && decimals >= 0 && decimals <= 30, 'invalid decimal precision');
}

// Wallet input is decimal text. Reject excess precision rather than silently
// changing the amount the user is about to sign. Zero is valid for display.
export function parseUnits(text, decimals = PRECISION) {
  checkPrecision(decimals);
  need(typeof text === 'string' && text.length <= 32 && /^(0|[1-9][0-9]*)(\.[0-9]+)?$/.test(text),
    'expected unsigned decimal text');
  const [whole, fraction = ''] = text.split('.');
  need(fraction.length <= decimals, 'amount exceeds decimal precision');
  const atoms = BigInt(whole + fraction.padEnd(decimals, '0'));
  need(atoms.toString().length <= 30, 'amount exceeds wire size');
  return atoms;
}

export function formatUnits(atoms, decimals = PRECISION) {
  checkPrecision(decimals);
  need(typeof atoms === 'bigint' && atoms >= 0n, 'expected unsigned integer grains');
  if (decimals === 0) return String(atoms);
  const scale = 10n ** BigInt(decimals);
  const fraction = String(atoms % scale).padStart(decimals, '0').replace(/0+$/, '');
  return String(atoms / scale) + (fraction ? '.' + fraction : '');
}
