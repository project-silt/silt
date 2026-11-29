import { NATIVE, address, amount, canonical, credit, debit, fields, need, protocolDigest, subsidy, wireCopy } from './common.mjs';
import { verifyData } from './keys.mjs';
import { initStake, applyStake, snapshotStake, stakeHoldings, rewardStake } from './stake.mjs';
import { electCommittee, MAX_COMMITTEE } from './npos.mjs';
import { initSubnets, applySubnet, subnetHoldings } from './subnets.mjs';
import { initExchange, applyExchange, exchangeHoldings, settleBookFee } from './exchange.mjs';
import { initServices, applyService, serviceHoldings } from './services.mjs';
import { verifiedBonds } from './genesis.mjs';
import { GRAINS, SUPPLY_CAP, heightSubsidy, issuedThroughHeight, posBlockAllowance, posTicks, scheduled, slotAllowance } from './emission.mjs';
import { minePow, verifyPow } from './pow.mjs';
import { checkHandoff, initLaunch, miningAllowance, releaseCoinbases, settleMining } from './launch.mjs';

// Clients replaying protocols 1–3 use this historical native denomination.
// V4 wallet amounts use parseUnits() or the BigInt GRAINS from emission.mjs.
export const ATOMS = 1_000_000;
const LEGACY_BASE = {
  slotSeconds: 12,
  nativeReward: ATOMS, nativeHalving: 10_500_000, activation: 1_000_000 * ATOMS,
  minSelfBond: 10 * ATOMS, unbondDelay: 100,
  subnetReward: 64, subnetHalving: 10_500_000, txFee: 1_000,
};
export const LEGACY_DEFAULTS = Object.freeze({
  ...LEGACY_BASE, protocol: 3,
  registrationFloor: 100 * ATOMS, registrationBump: 100 * ATOMS, registrationDecayBlocks: 600,
});
export const POS_DEFAULTS = Object.freeze({
  protocol: 5, slotSeconds: 3, activation: Number(1_000_000n * GRAINS),
  minSelfBond: Number(10n * GRAINS), unbondDelay: 100, txFee: 1_000_000,
  registrationFloor: Number(100n * GRAINS), registrationBump: Number(100n * GRAINS), registrationDecayBlocks: 600,
});
const MINING_DEFAULTS = {
  slotSeconds: 3, powTargetSeconds: 30,
  minSelfBond: Number(10n * GRAINS), unbondDelay: 100, txFee: 1_000_000,
  powDifficulty: 4096, powMaturity: 12, minReadyValidators: 4, minReadyStake: Number(100_000n * GRAINS),
};
export const V6_DEFAULTS = Object.freeze({
  ...MINING_DEFAULTS, protocol: 6, activation: Number(1_000_000n * GRAINS),
});
export const V7_DEFAULTS = Object.freeze({
  ...MINING_DEFAULTS, protocol: 7, activationHeight: 400_000, posTargetSeconds: 30,
});
export const V8_DEFAULTS = Object.freeze({
  ...MINING_DEFAULTS, protocol: 8, slotSeconds: 1, powTargetSeconds: 3, posTargetSeconds: 3,
  activationHeight: 4_000_000, registrationCooldownSeconds: 6 * 3600,
});
export const DEFAULTS = Object.freeze({
  ...MINING_DEFAULTS, protocol: 9, slotSeconds: 1, powTargetSeconds: 3, posTargetSeconds: 3,
  activationHeight: 400_000, minReadyStake: Number(25_000n * GRAINS),
  maxActiveValidators: 16, sessionBlocks: 7_200, registrationDecaySeconds: 8 * 3600,
});
export const MAX_TXS = 128;
export const MAX_TX_BYTES = 16_384;
// A v5 service settlement can carry two complete ML-DSA key/signature pairs.
export const MAX_PQ_TX_BYTES = 32_768;

function checkedConfig(config) {
  if (Object.hasOwn(config, 'protocol')) {
    const schema = {2: LEGACY_DEFAULTS, 3: LEGACY_DEFAULTS, 4: POS_DEFAULTS, 5: POS_DEFAULTS,
      6: V6_DEFAULTS, 7: V7_DEFAULTS, 8: V7_DEFAULTS, 9: DEFAULTS}[config.protocol];
    need(Number.isSafeInteger(config.protocol) && schema, 'unsupported protocol version');
    const keys = Object.keys(schema);
    if (config.protocol === 6 && Object.hasOwn(config, 'posTargetSeconds')) keys.push('posTargetSeconds');
    // The first v8 genesis format omitted the cooldown and committed to 48 hours.
    if (config.protocol === 8 && Object.hasOwn(config, 'registrationCooldownSeconds')) keys.push('registrationCooldownSeconds');
    fields(config, keys);
  } else {
    // The original genesis format is itself signed into every legacy block.
    fields(config, [...Object.keys(LEGACY_BASE), 'registrationBond']);
  }
  for (const val of Object.values(config)) need(Number.isSafeInteger(val) && val > 0, 'invalid chain parameter');
  if (config.protocol >= 6) {
    need(config.powTargetSeconds % config.slotSeconds === 0, 'mining target must be a whole number of clock slots');
    need((config.posTargetSeconds ?? config.slotSeconds) % config.slotSeconds === 0,
      'PoS target must be a whole number of clock slots');
    let maximum = SUPPLY_CAP;
    if (config.protocol >= 7) {
      need(config.posTargetSeconds === config.powTargetSeconds, 'PoW and PoS block targets must match');
      // At most one block can use a clock tick. A finer tick lets the
      // retarget observe faster-than-target mining and raise the difficulty.
      need(config.slotSeconds < config.powTargetSeconds, 'mining target requires a finer clock tick');
      maximum = issuedThroughHeight(Number.MAX_SAFE_INTEGER, config);
      need(Number.isSafeInteger(config.activationHeight + Math.max(2, config.powMaturity)),
        'unreachable handoff height');
    }
    need(BigInt(config.minReadyValidators) * BigInt(config.minSelfBond) <= maximum &&
      BigInt(config.minReadyStake) <= maximum, 'unreachable handoff stake');
    if (config.protocol >= 9) {
      need(config.maxActiveValidators >= config.minReadyValidators && config.maxActiveValidators <= MAX_COMMITTEE,
        'invalid active validator limit');
      need(Number.isSafeInteger(config.activationHeight + config.sessionBlocks + config.unbondDelay + 1),
        'unreachable first session or withdrawal height');
    }
  }
  if (config.protocol >= 4) return config;
  let potential = 0n;
  for (let rate = BigInt(config.nativeReward); rate > 0n; rate >>= 1n) {
    potential += rate * BigInt(config.nativeHalving);
  }
  need(BigInt(config.activation) <= potential, 'unreachable subnet activation');
  return config;
}

function genesisState(genesis) {
  fields(genesis, ['network', 'startTime', 'config', 'allocations', 'bonds']);
  need(Number.isSafeInteger(genesis.startTime) && genesis.startTime >= 0, 'invalid genesis start time');
  need(typeof genesis.network === 'string' && /^[a-zA-Z0-9_-]{1,64}$/.test(genesis.network), 'invalid network name');
  const config = checkedConfig(genesis.config);
  need(Array.isArray(genesis.allocations) && Array.isArray(genesis.bonds), 'genesis requires allocation and bond lists');
  if (config.protocol >= 6) {
    need(genesis.allocations.length === 0 && genesis.bonds.length === 0, 'PoW genesis requires zero allocations and bonds');
  } else need(genesis.bonds.length > 0, 'genesis requires validator bonds');
  const chain = protocolDigest(config.protocol, ['silt-genesis-v1', genesis]);
  const state = {
    chain, head: chain, height: 0, slot: 0, startTime: genesis.startTime,
    config, nativeMinted: 0n, nativeBurned: 0n,
    genesisSupply: 0n, supply: {[NATIVE]: 0n}, balances: {}, nonces: {},
  };
  if (genesis.config.protocol >= 2) {
    state.protocol = genesis.config.protocol;
    state.registration = state.protocol >= 6 ? {burned: 0n} : {lastHeight: 0, premium: 0n, burned: 0n};
    initServices(state);
  }
  if (state.protocol >= 5) {
    state.nativeEarned = 0n;
    state.nativeFeeBurned = 0n;
  }
  if (state.protocol >= 6) state.launch = initLaunch(config);
  for (const allocation of genesis.allocations) {
    fields(allocation, ['owner', 'amount']);
    const who = address(allocation.owner, state.protocol ?? 1);
    need(!Object.hasOwn(state.balances, who), 'duplicate genesis allocation');
    const value = amount(allocation.amount);
    credit(state, who, NATIVE, value);
    state.genesisSupply += value;
  }
  state.supply[NATIVE] = state.genesisSupply;
  if (state.protocol >= 4) {
    need(state.genesisSupply <= SUPPLY_CAP, 'genesis exceeds SILT supply cap');
    if (state.protocol <= 6) need(BigInt(config.activation) <= SUPPLY_CAP - state.genesisSupply, 'unreachable subnet activation');
  }
  const signedBonds = state.protocol >= 2 && state.protocol <= 5;
  initStake(state, signedBonds ? verifiedBonds(genesis) : genesis.bonds);
  initSubnets(state);
  initExchange(state);
  auditSupply(state);
  return state;
}

// All figures are in native grains (legacy atoms for earlier journals).
export function nativeSupply(state) {
  const registrationBurned = state.registration?.burned ?? 0n;
  const earned = state.nativeEarned ?? state.nativeMinted;
  return {
    genesis: state.genesisSupply, blockIssuance: state.nativeMinted,
    ...(state.launch ? {powIssued: state.launch.powIssued, posIssued: state.launch.posIssued} : {}),
    lifetimeIssued: state.genesisSupply + state.nativeMinted, earned,
    registrationBurned, missedSubsidyBurned: state.nativeMinted - earned,
    missedFeesBurned: state.nativeFeeBurned ?? state.nativeBurned - registrationBurned,
    totalBurned: state.nativeBurned, existing: state.supply[NATIVE],
  };
}

// Count every custody location. Failed reconciliation invalidates the entire proposed block.
export function auditSupply(state) {
  const totals = new Map();
  function count(asset, value) {
    need(Object.hasOwn(state.supply, asset) && typeof value === 'bigint' && value >= 0n, 'invalid holdings');
    totals.set(asset, (totals.get(asset) ?? 0n) + value);
  }
  for (const row of Object.values(state.balances)) {
    for (const [asset, value] of Object.entries(row)) count(asset, value);
  }
  count(NATIVE, stakeHoldings(state));
  if (state.protocol >= 6) {
    const launch = state.launch;
    need(launch && typeof launch.powIssued === 'bigint' && launch.powIssued >= 0n &&
      typeof launch.posIssued === 'bigint' && launch.posIssued >= 0n &&
      launch.powIssued + launch.posIssued === state.nativeMinted, 'phase issuance mismatch');
    let previousHeight = state.height;
    for (const reward of launch.immature) {
      need(Number.isSafeInteger(reward.height) && reward.height > previousHeight && reward.amount > 0n,
        'invalid immature coinbase');
      address(reward.miner, state.protocol);
      count(NATIVE, reward.amount);
      previousHeight = reward.height;
    }
    need(typeof launch.totalWork === 'bigint' && (state.height === 0 ? launch.totalWork === 0n : launch.totalWork > 0n),
      'invalid cumulative mining work');
    if (launch.phase === 'pow') {
      need((state.protocol === 6 || launch.openHeight === null) && launch.posIssued === 0n &&
        launch.openSlot === null && launch.terminalPowHead === null &&
        launch.firstPosHead === null, 'invalid mining phase metadata');
    } else {
      const ticks = posTicks(state.config);
      const firstSlot = launch.openSlot - ticks;
      if (state.protocol >= 7) {
        const terminalHeight = launch.openHeight - 2;
        need(Number.isSafeInteger(launch.openHeight) && terminalHeight >= state.config.activationHeight &&
          terminalHeight < state.height && launch.powIssued === issuedThroughHeight(terminalHeight, state.config),
          'incorrect PoW checkpoint height or subsidy');
      } else need(launch.powIssued >= BigInt(state.config.activation), 'invalid PoS issuance milestone');
      need(launch.phase === 'pos' &&
        [launch.terminalPowHead, launch.firstPosHead].every(id => typeof id === 'string' && /^[0-9a-f]{96}$/.test(id)) &&
        launch.terminalPowHead !== launch.firstPosHead && Number.isSafeInteger(launch.openSlot) && firstSlot > 0 &&
        firstSlot <= state.slot && (state.slot - firstSlot) % ticks === 0, 'invalid PoS checkpoint metadata');
    }
  }
  for (const [asset, value] of subnetHoldings(state)) count(asset, value);
  for (const [asset, value] of exchangeHoldings(state)) count(asset, value);
  if (state.protocol >= 2) {
    for (const [asset, value] of serviceHoldings(state)) count(asset, value);
    const registrations = Object.values(state.subnets).reduce((sum, net) => sum + net.registrationBurn, 0n);
    need(registrations === state.registration.burned && registrations <= state.nativeBurned,
      'registration burn mismatch');
  }
  for (const [asset, supply] of Object.entries(state.supply)) {
    need(typeof supply === 'bigint' && supply >= 0n && (totals.get(asset) ?? 0n) === supply,
      'supply mismatch for ' + asset);
  }
  need(state.supply[NATIVE] === state.genesisSupply + state.nativeMinted - state.nativeBurned,
    'native issuance mismatch');
  if (state.protocol >= 5) {
    const money = nativeSupply(state);
    need(money.earned >= 0n && money.missedSubsidyBurned >= 0n && money.missedFeesBurned >= 0n &&
      money.totalBurned === money.registrationBurned + money.missedSubsidyBurned + money.missedFeesBurned,
      'native burn breakdown mismatch');
  }
  if (state.protocol >= 7) {
    need(state.genesisSupply === 0n && state.nativeMinted === issuedThroughHeight(state.height, state.config),
      'native issuance differs from height schedule');
    for (const net of Object.values(state.subnets)) {
      need(state.supply[net.id] <= issuedThroughHeight(state.height - net.born + 1, state.config),
        'subnet issuance exceeds height schedule');
    }
  } else if (state.protocol >= 4) {
    const seconds = BigInt(state.config.slotSeconds);
    need(state.genesisSupply + state.nativeMinted <= SUPPLY_CAP &&
      state.nativeMinted <= scheduled(BigInt(state.slot) * seconds), 'native issuance exceeds schedule or cap');
    for (const net of Object.values(state.subnets)) {
      const age = BigInt(state.slot - net.bornSlot) + BigInt(state.launch ? posTicks(state.config) : 1);
      need(state.supply[net.id] <= scheduled(age * seconds), 'subnet issuance exceeds schedule or cap');
    }
  }
}

function dispatch(state, actor, action, height) {
  switch (action.type) {
    case 'transfer': {
      fields(action, ['type', 'to', 'asset', 'amount']);
      const to = address(action.to, state.protocol ?? 1);
      need(typeof action.asset === 'string' && Object.hasOwn(state.supply, action.asset), 'unknown asset');
      const value = amount(action.amount);
      debit(state, actor, action.asset, value);
      credit(state, to, action.asset, value);
      return;
    }
    case 'nominate': case 'renominate': case 'unbondNomination':
      need(state.protocol >= 9, 'unknown transaction type');
      return applyStake(state, actor, action, height);
    case 'bond': case 'delegate': case 'unbond': case 'withdraw':
      return applyStake(state, actor, action, height);
    case 'registerSubnet': case 'openTask': case 'submitWork': case 'voteWork': case 'expireTask':
      return applySubnet(state, actor, action, height);
    case 'registerMiner': case 'leaveMiner':
      need(state.protocol >= 5, 'unknown transaction type');
      return applySubnet(state, actor, action, height);
    case 'updateSubnet': case 'freezeSubnet':
      need(state.protocol >= 2, 'unknown transaction type');
      return applySubnet(state, actor, action, height);
    case 'publishService': case 'buyService': case 'fulfillService': case 'refundService': case 'closeService':
      need(state.protocol >= 2, 'unknown transaction type');
      return applyService(state, actor, action, height);
    case 'order': case 'cancel':
      return applyExchange(state, actor, action, height);
    default: throw new Error('unknown transaction type');
  }
}

function executeTransaction(state, tx, height) {
  fields(tx, ['body', 'signature']);
  const {body, signature} = tx;
  const withBookFee = state.protocol >= 3 && body && Object.hasOwn(body, 'fee');
  fields(body, withBookFee ? ['chain', 'actor', 'nonce', 'action', 'fee'] : ['chain', 'actor', 'nonce', 'action']);
  need(body.chain === state.chain, 'transaction belongs to another chain');
  const who = address(body.actor, state.protocol ?? 1);
  need(Number.isSafeInteger(body.nonce) && body.nonce === (state.nonces[who] ?? 0) + 1, 'incorrect nonce');
  need(body.action && typeof body.action === 'object' && !Array.isArray(body.action), 'invalid action');
  verifyData(who, 'transaction', body, signature);
  if (withBookFee) {
    const feeFields = ['asset', 'maxTokens', 'minPrice', 'validUntil'];
    if (body.fee && Object.hasOwn(body.fee, 'maxChange')) feeFields.push('maxChange');
    fields(body.fee, feeFields);
    need(Number.isSafeInteger(body.fee.validUntil) && height <= body.fee.validUntil, 'book fee authorization expired');
  }
  // Settle against the balances and real bids left by this action. Either the
  // whole action and its fee commit, or the speculative block is discarded.
  const receipt = dispatch(state, who, body.action, height);
  if (withBookFee) {
    need(!receipt?.feePrepaid, 'transaction fee already sponsored');
    const {validUntil, ...payment} = body.fee;
    settleBookFee(state, who, payment);
  } else if (!receipt?.feePrepaid) {
    debit(state, who, NATIVE, BigInt(state.config.txFee));
  }
  state.nonces[who] = body.nonce;
}

function checkRoster(snapshot, signers, protocol) {
  need(Array.isArray(signers) && signers.length > 0 && signers.length <= snapshot.length, 'invalid signer roster');
  const powers = new Map(snapshot.map(entry => [entry.validator, entry.power]));
  const totalPower = snapshot.reduce((total, entry) => total + entry.power, 0n);
  let signedPower = 0n;
  for (let i = 0; i < signers.length; i++) {
    const who = address(signers[i], protocol);
    need(powers.has(who) && (i === 0 || signers[i - 1] < who), 'signers must be active, unique and sorted');
    signedPower += powers.get(who);
  }
  need(3n * signedPower > 2n * totalPower, 'certificate needs strictly more than two-thirds of parent stake');
  return signedPower;
}

function startStakeSession(state, firstHeight, members) {
  const endHeight = firstHeight + (state.config.sessionBlocks - 1);
  need(Number.isSafeInteger(firstHeight) && Number.isSafeInteger(endHeight), 'session height overflow');
  need(members.length >= state.config.minReadyValidators, 'too few elected validators for session');
  state.stake.session = {firstHeight, endHeight, members};
}

export class Chain {
  #state;
  #genesis;
  #clock;
  #powHistory = [];
  constructor(genesis, clock = () => Math.floor(Date.now() / 1000)) {
    this.#genesis = wireCopy(genesis);
    this.#state = genesisState(this.#genesis);
    this.#clock = clock;
  }
  get id() { return this.#state.chain; }
  get protocol() { return this.#state.protocol ?? 1; }
  get height() { return this.#state.height; }
  get head() { return this.#state.head; }
  get state() { return structuredClone(this.#state); }
  nonce(who) { return (this.#state.nonces[address(who, this.#state.protocol ?? 1)] ?? 0) + 1; }

  slotAt(unixSeconds) {
    need(Number.isSafeInteger(unixSeconds) && unixSeconds >= 0, 'invalid clock');
    return Math.floor((unixSeconds - this.#state.startTime) / this.#state.config.slotSeconds);
  }

  propose(transactions = [], signers = snapshotStake(this.#state).map(v => v.validator),
    slot = this.slotAt(this.#clock())) {
    return {chain: this.id, parent: this.head, height: this.height + 1, slot,
      ...(this.#state.launch ? {kind: 'pos'} : {}),
      signers: [...signers].sort(), transactions: structuredClone(transactions)};
  }

  proposePow(miner, transactions = [], slot = this.slotAt(this.#clock())) {
    need(this.#state.launch?.phase === 'pow', 'mining phase is closed');
    return {chain: this.id, parent: this.head, height: this.height + 1, slot, kind: 'pow',
      miner: address(miner, this.protocol), transactions: wireCopy(transactions)};
  }

  mine(miner, transactions = [], slot, options) {
    const template = this.proposePow(miner, transactions, slot);
    return {block: minePow(template, this.#state.launch.window.difficulty, options, this.protocol)};
  }

  #inspect(block) {
    const launch = this.#state.launch;
    if (launch) {
      need(block.kind === 'pow' || block.kind === 'pos', 'unknown consensus phase');
      need(block.kind !== 'pow' || launch.phase === 'pow', 'mining phase is closed');
    }
    const auth = launch && block.kind === 'pow' ? ['miner', 'nonce'] : ['signers'];
    fields(block, ['chain', 'parent', 'height', 'slot', 'transactions', ...auth, ...(launch ? ['kind'] : [])]);
    need(block.chain === this.id && block.parent === this.head, 'wrong chain or parent');
    need(Number.isSafeInteger(block.height) && block.height === this.height + 1, 'invalid block height');
    need(Number.isSafeInteger(block.slot) && block.slot > this.#state.slot, 'slot must advance');
    if (launch) need(block.slot <= this.slotAt(this.#clock()), 'block is ahead of local clock');
    need(Array.isArray(block.transactions) && block.transactions.length <= MAX_TXS, 'transaction count limit');
    const maxBytes = this.#state.protocol >= 5 ? MAX_PQ_TX_BYTES : MAX_TX_BYTES;
    for (const tx of block.transactions) {
      need(Buffer.byteLength(canonical(tx)) <= maxBytes, 'transaction size limit');
    }
    const head = protocolDigest(this.#state.protocol, ['silt-block-v1', block]);
    if (launch && block.kind === 'pow') return {head, work: verifyPow(block, launch.window.difficulty, this.protocol)};
    if (launch) {
      const ticks = posTicks(this.#state.config);
      const elapsed = block.slot - this.#state.slot;
      // The first PoS block sets the alignment. Every descendant advances a whole
      // number of those intervals, including when one or more are skipped.
      need(elapsed >= ticks && (launch.phase === 'pow' || elapsed % ticks === 0),
        'block outside PoS target cadence');
    }
    const snapshot = snapshotStake(this.#state);
    const signedPower = checkRoster(snapshot, block.signers, this.#state.protocol ?? 1);
    if (launch?.phase === 'pow') checkHandoff(this.#state, block.signers, signedPower);
    return {snapshot, head};
  }

  #execute(block, {snapshot, head, work}) {
    const next = structuredClone(this.#state);
    next.slot = block.slot;
    if (next.launch) {
      releaseCoinbases(next, block.height);
      if (next.launch.phase === 'pow' && block.kind === 'pos') {
        next.launch.phase = 'pos';
        if (next.protocol >= 9) startStakeSession(next, block.height, snapshot);
        next.launch.terminalPowHead = block.parent;
        next.launch.firstPosHead = head;
        if (next.protocol >= 7) {
          next.launch.openHeight = block.height + 1;
          need(Number.isSafeInteger(next.launch.openHeight), 'registration opening height overflow');
        }
        next.launch.openSlot = block.slot + posTicks(next.config);
        need(Number.isSafeInteger(next.launch.openSlot), 'registration opening slot overflow');
      }
    }
    for (const tx of block.transactions) executeTransaction(next, tx, block.height);
    const fees = BigInt(block.transactions.length) * BigInt(next.config.txFee);
    let issued, earned, feeBurn;
    if (block.kind === 'pow') {
      issued = next.protocol >= 7 ? heightSubsidy(block.height, next.config) : miningAllowance(next, block.slot);
      earned = issued;
      feeBurn = 0n;
      settleMining(next, block, work, issued, fees);
    } else {
      let allowance;
      if (next.protocol >= 7) allowance = heightSubsidy(block.height, next.config);
      else if (next.launch) allowance = posBlockAllowance(block.slot, next.config);
      else if (next.protocol >= 4) allowance = slotAllowance(block.slot - 1, next.config.slotSeconds, next.genesisSupply);
      else allowance = subsidy(next.config.nativeReward, next.config.nativeHalving, block.height - 1);
      earned = rewardStake(next, snapshot, block.signers, allowance);
      feeBurn = fees - rewardStake(next, snapshot, block.signers, fees);
      issued = next.protocol >= 5 ? allowance : earned;
      if (next.launch) next.launch.posIssued += issued;
    }
    const missedSubsidy = issued - earned;
    // The outgoing committee certifies and earns the final block. Its executed
    // state supplies the roster and exposures for the next session's first block.
    if (next.protocol >= 9 && next.stake.session?.endHeight === block.height) {
      startStakeSession(next, block.height + 1, electCommittee(next));
    }
    if (next.protocol >= 5) {
      next.nativeEarned += earned;
      next.nativeFeeBurned += feeBurn;
    }
    next.supply[NATIVE] += earned - feeBurn;
    next.nativeMinted += issued;
    next.nativeBurned += missedSubsidy + feeBurn;
    next.height = block.height;
    next.head = head;
    auditSupply(next);
    return next;
  }

  // A validator executes the entire proposal before deciding whether to sign its hash.
  check(proposal) {
    const block = wireCopy(proposal);
    return this.#execute(block, this.#inspect(block)).head;
  }

  // Local fork choice accepts full candidate PoW journals from genesis. Replaying
  // reconstructs balances, nonces, bonds and immature rewards on the winning fork.
  adoptPowBranch(envelopes) {
    need(this.#state.launch?.phase === 'pow', 'cannot reorganize a PoS checkpoint');
    need(Array.isArray(envelopes) && envelopes.length > 0, 'expected a PoW journal');
    const candidate = new Chain(this.#genesis, this.#clock);
    for (const entry of envelopes) {
      const envelope = wireCopy(entry);
      need(envelope.block?.kind === 'pow', 'expected a work-only fork');
      candidate.finalize(envelope);
    }
    const ours = this.#state.launch.totalWork, theirs = candidate.#state.launch.totalWork;
    if (theirs < ours || (theirs === ours && candidate.head >= this.head)) return false;
    this.#state = candidate.#state;
    this.#powHistory = candidate.#powHistory;
    return true;
  }

  finalize(envelope) {
    const block = wireCopy(envelope.block);
    if (this.#state.launch && block.kind === 'pow') {
      fields(envelope, ['block']);
      const info = this.#inspect(block);
      this.#state = this.#execute(block, info);
      this.#powHistory.push({head: info.head, block});
      return info.head;
    }
    fields(envelope, ['block', 'signatures']);
    const signatures = wireCopy(envelope.signatures);
    need(Array.isArray(signatures) && Array.isArray(block?.signers) &&
      signatures.length === block.signers.length, 'incomplete certificate');
    // Some miners may have extended the terminal PoW block while its child's
    // votes were in flight. Only a certified handoff on our selected history
    // may supersede that suffix. Never perform this rollback after PoS starts.
    if (this.#state.launch?.phase === 'pow' && block.parent !== this.head && block.kind === 'pos') {
      const depth = block.height - 1;
      need(Number.isSafeInteger(depth) && depth > 0 && depth < this.height &&
        this.#powHistory[depth - 1]?.head === block.parent, 'handoff parent outside selected PoW history');
      const candidate = new Chain(this.#genesis, this.#clock);
      for (let i = 0; i < depth; i++) candidate.finalize({block: this.#powHistory[i].block});
      const head = candidate.finalize({block, signatures});
      this.#state = candidate.#state;
      this.#powHistory = [];
      return head;
    }
    const info = this.#inspect(block);
    for (let i = 0; i < signatures.length; i++) {
      verifyData(block.signers[i], 'block-vote', info.head, signatures[i]);
    }
    this.#state = this.#execute(block, info);
    if (this.#state.launch) this.#powHistory = [];
    return info.head;
  }
}
