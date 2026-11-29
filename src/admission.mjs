import { createHash } from 'node:crypto';
import { NATIVE, address, amount, canonical, credit, debit, fields, need } from './common.mjs';

function readAdmission(rule, subnet) {
  if (rule?.kind === 'open') {
    fields(rule, ['kind']);
    return {kind: 'open'};
  }
  need(rule?.kind === 'fee' || rule?.kind === 'pow', 'unknown miner admission rule');
  const keys = rule.kind === 'fee' ? ['kind', 'asset', 'amount'] : ['kind', 'bits'];
  const limited = Object.hasOwn(rule, 'capacity');
  fields(rule, limited ? [...keys, 'capacity'] : keys);
  if (limited) need(Number.isSafeInteger(rule.capacity) && rule.capacity >= 1, 'invalid miner capacity');
  if (rule.kind === 'fee') {
    need(rule.asset === NATIVE || rule.asset === subnet, 'admission fee must use SILT or this subnet token');
    amount(rule.amount);
  } else {
    need(Number.isSafeInteger(rule.bits) && rule.bits >= 1 && rule.bits <= 32, 'admission difficulty must be 1 to 32 bits');
  }
  return {...rule};
}

export function initAdmission(state, net, action) {
  const rule = readAdmission(Object.hasOwn(action, 'admission') ? action.admission : {kind: 'open'}, net.id);
  const hasSeed = Object.hasOwn(action, 'bootstrapMiner');
  need(!hasSeed || (rule.kind === 'fee' && rule.asset === net.id),
    'a bootstrap miner is only valid for admission charged in the new subnet token');
  net.admission = rule;
  net.miners = {};
  net.minerCount = 0;
  if (hasSeed) {
    const seed = address(action.bootstrapMiner, state.protocol);
    net.miners[seed] = true;
    net.minerCount = 1;
  }
}

export function updateAdmission(net, rule) {
  const next = readAdmission(rule, net.id);
  need(next.capacity === undefined || next.capacity >= net.minerCount, 'new capacity below occupied miner slots');
  // A changed rule applies to future applicants. Paid membership survives a
  // change of price, difficulty, or evaluation code, including a later freeze.
  net.admission = next;
}

export function checkFixedAdmission(net, supply) {
  if (supply > 0n || net.admission.kind !== 'fee' || net.admission.asset !== net.id) return;
  const reviewers = net.policy.reviewers ?? [];
  const registeredReviewers = reviewers.filter(who => Object.hasOwn(net.miners, who)).length;
  need(net.minerCount > registeredReviewers,
    'fixed admission in an unissued token requires an eligible bootstrap miner');
}

// Called by wallets and validators with the actor's signed transaction nonce.
// One SHA-384 evaluation checks an admission. Subsequent admissions use a fresh
// account nonce, including when a miner leaves and rejoins a fixed subnet.
export function minerProofHash(chain, subnet, actor, version, accountNonce, proofNonce) {
  need(typeof proofNonce === 'string' && /^(0|[1-9][0-9]{0,19})$/.test(proofNonce)
    && BigInt(proofNonce) < (1n << 64n), 'expected an unsigned 64-bit proof nonce');
  return createHash('sha384').update(canonical([
    'silt-miner-admission-pow-v5', chain, subnet, actor, version, accountNonce, proofNonce,
  ])).digest('hex');
}

export function applyAdmission(state, net, actor, action) {
  address(actor, state.protocol);
  const join = action.type === 'registerMiner';
  const rule = net.admission;
  const keys = ['type', 'subnet', 'version'];
  if (join && rule.kind === 'pow') keys.push('proofNonce');
  fields(action, keys);
  need(action.version === net.version, 'stale miner admission version');
  const occupied = Object.hasOwn(net.miners, actor);
  if (!join) {
    need(occupied, 'miner has no registered slot');
    need(net.active?.worker !== actor, 'assigned miner must settle or expire the task before leaving');
    delete net.miners[actor];
    net.minerCount--;
    return;
  }
  need(rule.kind !== 'open', 'open subnet requires no miner registration');
  need(!occupied, 'miner already registered');
  need(rule.capacity === undefined || net.minerCount < rule.capacity, 'subnet miner capacity reached');
  if (rule.kind === 'pow') {
    const nonce = (state.nonces[actor] ?? 0) + 1;
    const hex = minerProofHash(state.chain, net.id, actor, net.version, nonce, action.proofNonce);
    // Only up to 32 leading bits are requested. The first eight hex digits are
    // an exact unsigned integer in JS, including values above signed int32.
    need(Number.parseInt(hex.slice(0, 8), 16) < 2 ** (32 - rule.bits), 'insufficient miner admission proof');
  } else {
    const payment = amount(rule.amount);
    debit(state, actor, rule.asset, payment);
    credit(state, net.owner, rule.asset, payment);
  }
  net.miners[actor] = true;
  net.minerCount++;
}
