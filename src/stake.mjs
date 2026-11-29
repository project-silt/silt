import { NATIVE, address, amount, balance, credit, debit, fields, need } from './common.mjs';
import { electCommittee, MAX_NOMINEES } from './npos.mjs';

export function initStake(state, genesisBonds) {
  need(state.stake === undefined, 'stake already initialized');
  need(Number.isSafeInteger(state.config.minSelfBond) && state.config.minSelfBond > 0,
    'minSelfBond must be a positive safe integer');
  need(Number.isSafeInteger(state.config.unbondDelay) && state.config.unbondDelay > 0,
    'unbondDelay must be a positive safe integer');
  need(Array.isArray(genesisBonds) && (state.protocol >= 6 || genesisBonds.length > 0), 'genesis requires bonded validators');
  const validators = {};
  for (const bond of genesisBonds) {
    fields(bond, ['validator', 'amount']);
    const validator = address(bond.validator, state.protocol ?? 1);
    const self = amount(bond.amount);
    need(!validators[validator], 'duplicate genesis validator');
    need(self >= BigInt(state.config.minSelfBond), 'insufficient validator self-bond');
    need(balance(state, validator, NATIVE) >= self, 'unfunded genesis bond');
    validators[validator] = { [validator]: self };
  }
  for (const [validator, positions] of Object.entries(validators)) {
    debit(state, validator, NATIVE, positions[validator]);
  }
  state.stake = { validators, pending: {} };
  if (state.protocol >= 9) Object.assign(state.stake, {nominations: {}, session: null});
}

function queueWithdrawal(stake, owner, quantity, unlockHeight) {
  const pending = stake.pending[owner] ??= [];
  const last = pending.at(-1);
  if (last?.unlockHeight === unlockHeight) last.amount += quantity;
  else pending.push({ unlockHeight, amount: quantity });
}

function withdrawalHeight(state, height) {
  // A session can still sign with the exposure it started with. Keep all
  // unbonded positions locked through its final block and the normal delay.
  const result = Math.max(height, state.stake.session?.endHeight ?? height) + state.config.unbondDelay;
  need(Number.isSafeInteger(result), 'withdrawal height out of range');
  return result;
}

function unbond(state, owner, validator, quantity, height) {
  const { stake } = state;
  const positions = stake.validators[validator];
  need(positions && (positions[owner] ?? 0n) >= quantity, 'insufficient bonded stake');
  const remaining = positions[owner] - quantity;
  const unlockHeight = withdrawalHeight(state, height);

  if (owner === validator && remaining === 0n) {
    need(state.launch?.phase === 'pow' || Object.keys(stake.validators).length > 1, 'last validator must stay bonded');
    if (state.protocol >= 9 && state.launch.phase === 'pos') {
      need(Object.keys(stake.validators).length > state.config.minReadyValidators,
        'retirement would leave too few candidates for the next session');
    }
    // Retiring releases every delegator on the same schedule. A dust delegation
    // cannot veto retirement, and the retired key cannot withdraw their funds.
    for (const [delegator, delegated] of Object.entries(positions)) {
      queueWithdrawal(stake, delegator, delegated, unlockHeight);
    }
    delete stake.validators[validator];
    return;
  }
  if (owner === validator) {
    need(remaining >= BigInt(state.config.minSelfBond), 'insufficient remaining self-bond');
  }
  if (remaining > 0n) positions[owner] = remaining;
  else delete positions[owner];
  queueWithdrawal(stake, owner, quantity, unlockHeight);
}

function checkedTargets(state, targets) {
  need(Array.isArray(targets) && targets.length > 0 && targets.length <= MAX_NOMINEES, 'invalid nomination target count');
  for (const target of targets) {
    address(target, state.protocol);
    need(Object.hasOwn(state.stake.validators, target), 'unknown nomination target');
  }
  need(new Set(targets).size === targets.length, 'duplicate nomination target');
  return [...targets].sort();
}

export function applyStake(state, actor, action, height) {
  address(actor, state.protocol ?? 1);
  need(Number.isSafeInteger(height) && height >= 1, 'invalid block height');
  const { validators, pending } = state.stake;
  switch (action.type) {
    case 'bond': {
      fields(action, ['type', 'amount']);
      const quantity = amount(action.amount);
      if (!validators[actor]) {
        need(quantity >= BigInt(state.config.minSelfBond), 'insufficient validator self-bond');
      }
      debit(state, actor, NATIVE, quantity);
      const positions = validators[actor] ??= {};
      positions[actor] = (positions[actor] ?? 0n) + quantity;
      return;
    }
    case 'delegate': {
      fields(action, ['type', 'validator', 'amount']);
      const validator = address(action.validator, state.protocol ?? 1);
      const quantity = amount(action.amount);
      need(validator !== actor, 'use bond to self-stake');
      const positions = validators[validator];
      need(Boolean(positions), 'unknown validator');
      debit(state, actor, NATIVE, quantity);
      positions[actor] = (positions[actor] ?? 0n) + quantity;
      return;
    }
    case 'nominate': {
      need(state.protocol >= 9, 'unknown stake action');
      fields(action, ['type', 'targets', 'amount']);
      const quantity = amount(action.amount);
      const targets = checkedTargets(state, action.targets);
      const previous = state.stake.nominations[actor]?.amount ?? 0n;
      debit(state, actor, NATIVE, quantity);
      state.stake.nominations[actor] = {amount: previous + quantity, targets};
      return;
    }
    case 'renominate': {
      need(state.protocol >= 9, 'unknown stake action');
      fields(action, ['type', 'targets']);
      const nomination = state.stake.nominations[actor];
      need(nomination, 'no bonded nomination');
      nomination.targets = checkedTargets(state, action.targets);
      return;
    }
    case 'unbondNomination': {
      need(state.protocol >= 9, 'unknown stake action');
      fields(action, ['type', 'amount']);
      const quantity = amount(action.amount);
      const nomination = state.stake.nominations[actor];
      need(nomination && nomination.amount >= quantity, 'insufficient nominated stake');
      const unlockHeight = withdrawalHeight(state, height);
      nomination.amount -= quantity;
      if (nomination.amount === 0n) delete state.stake.nominations[actor];
      queueWithdrawal(state.stake, actor, quantity, unlockHeight);
      return;
    }
    case 'unbond':
      fields(action, ['type', 'validator', 'amount']);
      unbond(state, actor, address(action.validator, state.protocol ?? 1), amount(action.amount), height);
      return;
    case 'withdraw': {
      fields(action, ['type']);
      const withdrawals = pending[actor] ?? [];
      let matured = 0n;
      let count = 0;
      for (const item of withdrawals) {
        if (item.unlockHeight > height) break;
        matured += item.amount;
        count++;
      }
      need(matured > 0n, 'no matured stake');
      credit(state, actor, NATIVE, matured);
      if (count === withdrawals.length) delete pending[actor];
      else pending[actor] = withdrawals.slice(count);
      return;
    }
    default:
      throw new Error('unknown stake action');
  }
}

export function snapshotStake(state) {
  if (state.protocol >= 9) return state.stake.session?.members ?? electCommittee(state);
  return Object.keys(state.stake.validators).sort().map((validator) => {
    const bonded = state.stake.validators[validator];
    const positions = Object.keys(bonded).sort().map((owner) => ({ owner, amount: bonded[owner] }));
    const power = positions.reduce((sum, position) => sum + position.amount, 0n);
    return { validator, power, positions };
  });
}

export function stakeHoldings(state) {
  let total = 0n;
  for (const positions of Object.values(state.stake.validators)) {
    for (const quantity of Object.values(positions)) total += quantity;
  }
  for (const pending of Object.values(state.stake.pending)) {
    for (const item of pending) total += item.amount;
  }
  if (state.protocol >= 9) {
    for (const nomination of Object.values(state.stake.nominations)) total += nomination.amount;
  }
  return total;
}

// Highest-averages apportionment (D'Hondt). Each owner's first floor(R*w/W)
// quotients are >= W/R; there are at most R such quotients across all owners.
// Starting there leaves fewer than one heap allocation per owner on average,
// even when the subsidy is billions of atoms. Compare ratios exactly.
function outranks(a, b) {
  const left = a.weight * (b.payout + 1n);
  const right = b.weight * (a.payout + 1n);
  return left > right || (left === right && a.owner < b.owner);
}

function siftDown(heap, start) {
  let index = start;
  while (2 * index + 1 < heap.length) {
    let next = 2 * index + 1;
    if (next + 1 < heap.length && outranks(heap[next + 1], heap[next])) next++;
    if (!outranks(heap[next], heap[index])) return;
    [heap[index], heap[next]] = [heap[next], heap[index]];
    index = next;
  }
}

export function apportion(weights, pot) {
  const total = weights.reduce((sum, entry) => sum + entry.weight, 0n);
  let remainder = pot;
  const heap = weights.map(({ owner, weight }) => {
    const payout = pot * weight / total;
    remainder -= payout;
    return { owner, weight, payout };
  });
  for (let i = Math.floor(heap.length / 2) - 1; i >= 0; i--) siftDown(heap, i);
  while (remainder > 0n) {
    heap[0].payout++;
    siftDown(heap, 0);
    remainder--;
  }
  return heap;
}

export function rewardStake(state, snapshot, signerAddresses, pot) {
  need(typeof pot === 'bigint' && pot >= 0n, 'invalid reward pot');
  const signers = new Set(signerAddresses);
  need(signers.size > 0 && signers.size === signerAddresses.length, 'empty or duplicate signers');
  const validators = new Map(snapshot.map(entry => [entry.validator, entry]));
  for (const signer of signers) need(validators.has(signer), 'unknown or unbonded signer');
  if (pot === 0n) return 0n;

  // Each validator earns at most its full-participation allotment. Excluding
  // another signer cannot increase anyone's allotment or alter its rounding.
  const weights = snapshot.map(entry => ({ owner: entry.validator, weight: entry.power }));
  let paid = 0n;
  for (const { owner: validator, payout } of apportion(weights, pot)) {
    if (payout === 0n || !signers.has(validator)) continue;
    const positions = validators.get(validator).positions.map(
      ({ owner, amount: weight }) => ({ owner, weight }),
    );
    for (const share of apportion(positions, payout)) {
      if (share.payout > 0n) credit(state, share.owner, NATIVE, share.payout);
    }
    paid += payout;
  }
  return paid;
}
