import { createHash } from 'node:crypto';
import {
  NATIVE, address, amount, balance, credit, debit, fields, need, subsidy,
} from './common.mjs';
import { burnRegistration } from './registration.mjs';
import { apportion } from './stake.mjs';
import { GRAINS, heightSubsidy, posBlockAllowance, posTicks, slotAllowance } from './emission.mjs';
import { DEFAULT_LOT_SIZE } from './exchange.mjs';
import { readCheckerPolicy, readCheckerSpec, calculateChecker } from './checker.mjs';
import { applyAdmission, checkFixedAdmission, initAdmission, updateAdmission } from './admission.mjs';

const MAX_REVIEWERS = 31;
const MAX_TASK_LIFETIME = 4_096;
const MAX_VECTOR_LENGTH = 64;
const DOT_VERIFIER = 'silt-dot-v1';
const MINER_ONLY = Object.freeze({miners: 10_000, validators: 0, owner: 0});

// Commit to exact UTF-8 text or binary bytes, including whitespace and line endings.
export function protocolContentHash(protocol, content) {
  need(typeof content === 'string' || content instanceof Uint8Array, 'expected UTF-8 text or bytes');
  return createHash(protocol >= 5 ? 'sha384' : 'sha256').update(content).digest('hex');
}

export const contentHash = content => protocolContentHash(4, content);

export function initSubnets(state) {
  state.subnets = {};
}

function optionalAmount(value) {
  return value === '0' ? 0n : amount(value);
}

function hash(value, protocol) {
  const length = protocol >= 5 ? 96 : 64;
  need(typeof value === 'string' && value.length === length && !/[^0-9a-f]/.test(value),
    'expected a SHA-' + (length * 4) + ' digest');
  return value;
}

function readPolicy(policy, protocol) {
  const versioned = protocol >= 2;
  if (versioned && policy?.kind === 'program') return readCheckerPolicy(policy);
  if (policy?.kind === 'dot') {
    if (versioned) {
      if (Object.hasOwn(policy, 'verifier')) {
        fields(policy, ['kind', 'verifier']);
        need(policy.verifier === DOT_VERIFIER, 'unknown dot verifier');
      } else fields(policy, ['kind']);
      return { kind: 'dot', verifier: DOT_VERIFIER };
    }
    fields(policy, ['kind']);
    return { kind: 'dot' };
  }
  need(policy?.kind === 'review', 'unknown work policy');
  fields(policy, versioned ? ['kind', 'rules', 'rulesHash', 'reviewers', 'threshold'] : ['kind', 'rulesHash', 'reviewers', 'threshold']);
  const { rulesHash, reviewers, threshold, rules } = policy;
  hash(rulesHash, protocol);
  if (versioned) {
    need(typeof rules === 'string' && rules.isWellFormed() && rules.trim().length > 0 &&
      Buffer.byteLength(rules, 'utf8') <= 8192, 'expected public rules of at most 8192 UTF-8 bytes');
    need(protocolContentHash(protocol, rules) === rulesHash, 'published rules hash mismatch');
  }
  need(Array.isArray(reviewers) && reviewers.length >= 1 && reviewers.length <= MAX_REVIEWERS, 'invalid reviewer count');
  for (const reviewer of reviewers) address(reviewer, protocol ?? 1);
  need(new Set(reviewers).size === reviewers.length, 'duplicate reviewer');
  need(Number.isSafeInteger(threshold) && threshold * 2 > reviewers.length && threshold <= reviewers.length,
    'threshold must be a reachable strict majority');
  const result = { kind: 'review', rulesHash, reviewers: [...reviewers].sort(), threshold };
  if (versioned) result.rules = rules;
  return result;
}

function readSplit(split, policy) {
  fields(split, ['miners', 'validators', 'owner']);
  const weights = Object.values(split);
  need(weights.every(x => Number.isSafeInteger(x) && x >= 0 && x <= 10_000) &&
    split.miners + split.validators + split.owner === 10_000, 'role shares must total 10000 basis points');
  need(policy.kind === 'review' || split.validators === 0, 'objective tasks have no subnet validators to pay');
  return {miners: split.miners, validators: split.validators, owner: split.owner};
}

function register(state, actor, action, height) {
  const versioned = state.protocol >= 2;
  const optional = versioned ? ['governance', 'split', 'maxBurn'].filter(k => Object.hasOwn(action, k)) : [];
  if (state.protocol >= 4 && Object.hasOwn(action, 'lotSize')) optional.push('lotSize');
  if (state.protocol >= 5) optional.push(...['admission', 'bootstrapMiner'].filter(k => Object.hasOwn(action, k)));
  fields(action, ['type', 'subnet', 'policy', ...optional]);
  const id = action.subnet;
  need(typeof id === 'string' && id.length >= 2 && id.length <= 12 && /^[A-Z]/.test(id)
    && !/[^A-Z0-9]/.test(id) && id !== NATIVE, 'invalid subnet asset');
  need(!Object.hasOwn(state.supply, id), 'asset already registered');
  let opened;
  if (state.protocol >= 7) opened = Number.isSafeInteger(state.launch.openHeight) && height >= state.launch.openHeight;
  else if (state.protocol === 6) opened = Number.isSafeInteger(state.launch.openSlot) && state.slot >= state.launch.openSlot;
  else opened = state.nativeMinted >= BigInt(state.config.activation);
  need(opened, 'subnet registration has not opened');
  const policy = readPolicy(action.policy, state.protocol);
  const net = { id, owner: actor, born: height, bond: 0n, policy, serial: 0, active: null, lastSettlement: null };
  if (state.protocol >= 5) initAdmission(state, net, action);
  if (state.protocol >= 4) {
    net.bornSlot = state.slot;
    net.lotSize = Object.hasOwn(action, 'lotSize') ? action.lotSize : DEFAULT_LOT_SIZE;
    const lot = amount(net.lotSize);
    need(GRAINS % lot === 0n, 'lot size must divide one subnet token exactly');
  }
  if (versioned) {
    net.governance = Object.hasOwn(action, 'governance') ? action.governance : 'fixed';
    need(net.governance === 'fixed' || net.governance === 'owner', 'unknown subnet governance mode');
    if (state.protocol >= 5 && net.governance === 'fixed') checkFixedAdmission(net, 0n);
    net.split = readSplit(Object.hasOwn(action, 'split') ? action.split : MINER_ONLY, policy);
    net.version = 1;
    net.registrationBurn = burnRegistration(state, actor, height, action.maxBurn);
  } else {
    net.bond = BigInt(state.config.registrationBond);
    debit(state, actor, NATIVE, net.bond);
  }
  state.subnets[id] = net;
  state.supply[id] = 0n;
}

function changePolicy(state, net, actor, action) {
  const freeze = action.type === 'freezeSubnet';
  const keys = freeze ? ['type', 'subnet', 'version'] : ['type', 'subnet', 'version', 'policy', 'split'];
  const editAdmission = state.protocol >= 5 && !freeze && Object.hasOwn(action, 'admission');
  if (editAdmission) keys.push('admission');
  fields(action, keys);
  need(net.governance === 'owner', 'subnet policy is fixed');
  need(net.owner === actor, 'only the owner may change subnet policy');
  need(action.version === net.version, 'stale policy version');
  need(net.active === null, 'an active task pins the current policy');
  need(net.version < Number.MAX_SAFE_INTEGER, 'policy version exhausted');
  if (freeze) {
    if (state.protocol >= 5) checkFixedAdmission(net, state.supply[net.id]);
    net.governance = 'fixed';
  } else {
    const policy = readPolicy(action.policy, state.protocol);
    const split = readSplit(action.split, policy);
    if (editAdmission) updateAdmission(net, action.admission);
    net.policy = policy;
    net.split = split;
  }
  net.version++;
}

export function readVectorSpec(spec) {
  fields(spec, ['left', 'right']);
  const { left, right } = spec;
  need(Array.isArray(left) && Array.isArray(right) && left.length === right.length
    && left.length >= 1 && left.length <= MAX_VECTOR_LENGTH, 'invalid vector dimensions');
  for (const entry of [...left, ...right]) {
    need(Number.isSafeInteger(entry) && Math.abs(entry) <= 1_000_000, 'invalid vector entry');
  }
  return { left: [...left], right: [...right] };
}

export function dotProduct({left, right}) {
  let sum = 0n;
  for (let i = 0; i < left.length; i++) sum += BigInt(left[i]) * BigInt(right[i]);
  return sum;
}

function reviewFeeAsset(state, net) {
  return state.protocol >= 3 ? net.id : NATIVE;
}

function open(state, net, actor, action, height) {
  const keys = ['type', 'subnet', 'worker', 'deadline', 'bounty', 'spec'];
  if (state.protocol >= 2 &&
      (net.governance === 'owner' || net.version > 1 || Object.hasOwn(action, 'version'))) {
    need(action.version === net.version, 'task must bind the current policy version');
    keys.push('version');
  }
  fields(action, keys);
  need(actor === net.owner, 'only the owner can assign a task');
  need(net.active === null, 'subnet already has an active task');
  need(net.lastSettlement?.verdict !== 'accepted' || net.lastSettlement.height !== height, 'subnet already paid at this height');
  const worker = address(action.worker, state.protocol ?? 1);
  if (state.protocol >= 5 && net.admission.kind !== 'open') {
    need(Object.hasOwn(net.miners, worker), 'assigned worker requires a registered miner slot');
  }
  const deadline = action.deadline;
  need(Number.isSafeInteger(deadline) && deadline > height && deadline - height <= MAX_TASK_LIFETIME, 'invalid deadline');
  const bounty = optionalAmount(action.bounty);
  let spec;
  let fee = 0n;
  let reviewEscrow = 0n;
  if (net.policy.kind === 'dot') {
    spec = readVectorSpec(action.spec);
  } else if (net.policy.kind === 'program') {
    spec = readCheckerSpec(net.policy, action.spec);
  } else {
    const given = action.spec;
    const feeField = state.protocol >= 3 ? 'reviewFeeSubnet' : 'reviewFeeNative';
    const hasFee = given != null && Object.hasOwn(given, feeField);
    fields(given, hasFee ? ['briefHash', feeField] : ['briefHash']);
    need(!net.policy.reviewers.includes(worker), 'assigned worker is a reviewer');
    spec = { briefHash: hash(given.briefHash, state.protocol) };
    if (hasFee) fee = optionalAmount(given[feeField]);
    reviewEscrow = fee * BigInt(net.policy.reviewers.length);
  }
  need(net.serial < Number.MAX_SAFE_INTEGER, 'task sequence exhausted');
  if (state.protocol >= 3) {
    debit(state, actor, net.id, bounty + reviewEscrow);
  } else {
    need(balance(state, actor, NATIVE) >= reviewEscrow, 'insufficient native review fee escrow');
    debit(state, actor, net.id, bounty);
    debit(state, actor, NATIVE, reviewEscrow);
  }
  net.serial += 1;
  net.active = { task: net.serial, worker, deadline, bounty, spec, result: null, votes: {}, fee, reviewEscrow };
  if (state.protocol >= 2) net.active.version = net.version;
}

// D'Hondt entitlements are monotone in the pot under a fixed tie-break. Their
// difference counts only the newly issued units. This handles repeated one-unit
// subsidies and permits a split change without reallocating any previous mint.
function entitlements(split, pot) {
  const weights = Object.entries(split).map(([owner, basisPoints]) => ({owner, weight: BigInt(basisPoints)}));
  return Object.fromEntries(apportion(weights, pot).map(({owner, payout}) => [owner, payout]));
}

function payRoles(state, net, work, reward) {
  const issued = state.supply[net.id];
  const before = entitlements(net.split, issued);
  const after = entitlements(net.split, issued + reward);
  const roles = {miners: after.miners - before.miners, validators: after.validators - before.validators,
    owner: after.owner - before.owner};
  credit(state, work.worker, net.id, roles.miners);
  credit(state, net.owner, net.id, roles.owner);
  if (roles.validators > 0n) {
    const voters = Object.keys(work.votes).sort();
    need(voters.length > 0, 'validator reward requires a recorded ballot');
    const count = BigInt(voters.length);
    const equal = roles.validators / count;
    const extra = Number(roles.validators % count);
    const start = Number(before.validators % count);
    for (let i = 0; i < voters.length; i++) {
      credit(state, voters[(start + i) % voters.length], net.id, equal + (i < extra ? 1n : 0n));
    }
  }
  return roles;
}

function settle(state, net, height, verdict) {
  const work = net.active;
  const accepted = verdict === 'accepted';
  let reward = 0n;
  let roleRewards;
  if (accepted) {
    if (state.protocol >= 7) {
      reward = heightSubsidy(height - net.born + 1, state.config);
    } else if (state.protocol === 6) {
      const age = BigInt(state.slot - net.bornSlot) + BigInt(posTicks(state.config));
      reward = posBlockAllowance(age, state.config);
    } else if (state.protocol >= 4) {
      reward = slotAllowance(state.slot - net.bornSlot, state.config.slotSeconds);
    } else {
      reward = subsidy(state.config.subnetReward, state.config.subnetHalving, height - net.born);
    }
    if (state.protocol >= 2) roleRewards = payRoles(state, net, work, reward);
    else credit(state, work.worker, net.id, reward);
    state.supply[net.id] += reward;
  }
  credit(state, accepted ? work.worker : net.owner, net.id, work.bounty);
  if (work.reviewEscrow) credit(state, net.owner, reviewFeeAsset(state, net), work.reviewEscrow);
  const paidField = state.protocol >= 3 ? 'reviewFeesPaidSubnet' : 'reviewFeesPaidNative';
  net.lastSettlement = {
    task: work.task, worker: work.worker, result: work.result, verdict, height, reward, bounty: work.bounty,
    [paidField]: work.fee * BigInt(Object.keys(work.votes).length),
  };
  if (state.protocol >= 2) {
    net.lastSettlement.version = work.version;
    if (accepted) net.lastSettlement.roleRewards = roleRewards;
  }
  net.active = null;
}

function submit(state, net, work, actor, action, height) {
  fields(action, ['type', 'subnet', 'task', 'result']);
  need(actor === work.worker && work.result === null, 'submission requires assigned worker and an unsubmitted task');
  if (net.policy.kind === 'review') {
    work.result = hash(action.result, state.protocol);
    return;
  }
  if (net.policy.kind === 'program') {
    need(action.result === calculateChecker(net.policy, work.spec), 'incorrect program output');
  } else {
    need(action.result === String(dotProduct(work.spec)), 'incorrect dot product');
  }
  work.result = action.result;
  settle(state, net, height, 'accepted');
}

function vote(state, net, work, actor, action, height) {
  fields(action, ['type', 'subnet', 'task', 'result', 'approve']);
  need(net.policy.kind === 'review' && net.policy.reviewers.includes(actor), 'only designated reviewers may vote');
  need(work.result !== null && action.result === work.result, 'vote must bind submitted artifact');
  need(typeof action.approve === 'boolean' && !Object.hasOwn(work.votes, actor), 'invalid or duplicate vote');
  work.votes[actor] = action.approve;
  if (work.fee) {
    work.reviewEscrow -= work.fee;
    credit(state, actor, reviewFeeAsset(state, net), work.fee);
  }
  const ballots = Object.values(work.votes);
  const approvals = ballots.filter(Boolean).length;
  if (approvals >= net.policy.threshold) settle(state, net, height, 'accepted');
  else if (ballots.length - approvals > net.policy.reviewers.length - net.policy.threshold) settle(state, net, height, 'rejected');
}

// Block execution authenticates actor and supplies a transactional state copy.
export function applySubnet(state, actor, action, height) {
  if (action.type === 'registerSubnet') return register(state, actor, action, height);
  need(typeof action.subnet === 'string' && Object.hasOwn(state.subnets, action.subnet), 'unknown subnet');
  const net = state.subnets[action.subnet];
  if (state.protocol >= 2 && (action.type === 'updateSubnet' || action.type === 'freezeSubnet')) {
    return changePolicy(state, net, actor, action);
  }
  if (state.protocol >= 5 && (action.type === 'registerMiner' || action.type === 'leaveMiner')) {
    return applyAdmission(state, net, actor, action);
  }
  if (action.type === 'openTask') return open(state, net, actor, action, height);
  const work = net.active;
  need(work !== null && action.task === work.task, 'unknown active task');
  if (action.type === 'expireTask') {
    fields(action, ['type', 'subnet', 'task']);
    need(height > work.deadline, 'task is still open');
    return settle(state, net, height, 'expired');
  }
  need(height <= work.deadline, 'task deadline passed');
  if (action.type === 'submitWork') return submit(state, net, work, actor, action, height);
  if (action.type === 'voteWork') return vote(state, net, work, actor, action, height);
  throw Error('unknown subnet action');
}

export function subnetHoldings(state) {
  const totals = new Map([[NATIVE, 0n]]);
  for (const net of Object.values(state.subnets)) {
    totals.set(NATIVE, totals.get(NATIVE) + net.bond);
    totals.set(net.id, net.active?.bounty ?? 0n);
    const feeAsset = reviewFeeAsset(state, net);
    totals.set(feeAsset, totals.get(feeAsset) + (net.active?.reviewEscrow ?? 0n));
  }
  return totals;
}
