import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, V8_DEFAULTS as DEFAULTS, V7_DEFAULTS, auditSupply, nativeSupply } from '../src/chain.mjs';
import { balance } from '../src/common.mjs';
import { ERA_SECONDS, GRAINS, SUPPLY_CAP, blocksPerEra, heightSubsidy, issuedThroughHeight } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { checkHandoff } from '../src/launch.mjs';

function setup(overrides = {}, defaults = V7_DEFAULTS) {
  const config = {...defaults, powDifficulty: 1, powMaturity: 1, minSelfBond: 1, minReadyValidators: 1,
    minReadyStake: 1, activationHeight: 3, ...overrides};
  const genesis = {network: 'height-test', startTime: 0, allocations: [], bonds: [], config};
  const clock = () => Number.MAX_SAFE_INTEGER;
  const chain = new Chain(genesis, clock);
  const miner = wallet(), secondMiner = wallet();
  const keys = new Map([miner, secondMiner].map(key => [key.address, key.privateKey]));
  function signed(who, actions) {
    return actions.map((action, i) => transaction(who.privateKey, chain.id, chain.nonce(who.address) + i, action));
  }
  function mine(slot, who = miner, transactions = []) {
    chain.finalize(chain.mine(who.address, transactions, slot));
  }
  function certificate(slot, transactions = []) {
    const block = chain.propose(transactions, undefined, slot);
    const id = chain.check(block);
    return {block, signatures: block.signers.map(who => signData(keys.get(who), 'block-vote', id))};
  }
  return {chain, genesis, clock, miner, secondMiner, signed, mine, certificate};
}

const bond = {type: 'bond', amount: '1000'};

test('v7 issuance uses exact rewarding heights, integer halvings and a permanent terminal cap', () => {
  assert.equal(V7_DEFAULTS.activationHeight, 400_000);
  assert.equal(V7_DEFAULTS.powTargetSeconds, 30);
  assert.equal(V7_DEFAULTS.posTargetSeconds, 30);
  assert.equal(issuedThroughHeight(0, V7_DEFAULTS), 0n);
  assert.equal(issuedThroughHeight(400_000, V7_DEFAULTS), 1_000_000n * GRAINS);
  const parent = {protocol: 7, config: V7_DEFAULTS, height: 399_999};
  const four = ['one', 'two', 'three', 'four'];
  assert.throws(() => checkHandoff(parent, four, BigInt(V7_DEFAULTS.minReadyStake)), /handoff height/);
  checkHandoff({...parent, height: 400_000}, four, BigInt(V7_DEFAULTS.minReadyStake));
  const interval = 4_200_000n;
  assert.equal(blocksPerEra(V7_DEFAULTS), interval);
  let expected = 0n;
  let reward = 2_500_000_000n;
  for (let era = 0n; era < 32n; era++) {
    const first = interval * era + 1n;
    const last = first + interval - 1n;
    assert.equal(heightSubsidy(first, V7_DEFAULTS), reward);
    assert.equal(heightSubsidy(last, V7_DEFAULTS), reward);
    assert.equal(issuedThroughHeight(first, V7_DEFAULTS), expected + reward);
    expected += reward * interval;
    assert.equal(issuedThroughHeight(last, V7_DEFAULTS), expected);
    reward /= 2n;
  }
  assert.equal(heightSubsidy(134_400_001, V7_DEFAULTS), 0n);
  assert.equal(issuedThroughHeight(Number.MAX_SAFE_INTEGER, V7_DEFAULTS), expected);
  assert.equal(SUPPLY_CAP - expected, 46_200_000n);
  assert.throws(() => heightSubsidy(0, V7_DEFAULTS), /positive/);
  assert.throws(() => setup({posTargetSeconds: 3}), /must match/);
  assert.throws(() => setup({powTargetSeconds: 3, posTargetSeconds: 3}), /finer clock/);
  assert.throws(() => setup({slotSeconds: 1, powTargetSeconds: 11, posTargetSeconds: 11}), /halving period/);
  assert.throws(() => setup({activationHeight: Number.MAX_SAFE_INTEGER}), /handoff height/);
});

test('the v8 launch defaults preserve one million mined SILT and the halving schedule at three seconds per block', () => {
  assert.equal(DEFAULTS.slotSeconds, 1);
  assert.equal(DEFAULTS.powTargetSeconds, 3);
  assert.equal(DEFAULTS.posTargetSeconds, 3);
  assert.equal(DEFAULTS.activationHeight, 4_000_000);
  const stake = BigInt(DEFAULTS.minReadyStake);
  const four = ['one', 'two', 'three', 'four'];
  const parent = {protocol: DEFAULTS.protocol, config: DEFAULTS, height: 3_999_999};
  assert.throws(() => checkHandoff(parent, four, stake), /handoff height/);
  checkHandoff({...parent, height: 4_000_000}, four, stake);
  assert.equal(issuedThroughHeight(4_000_000, DEFAULTS), 1_000_000n * GRAINS);
  assert.equal(heightSubsidy(1_176_000_000, DEFAULTS), 1n);
  assert.equal(heightSubsidy(1_176_000_001, DEFAULTS), 0n);
  assert.equal(SUPPLY_CAP - issuedThroughHeight(Number.MAX_SAFE_INTEGER, DEFAULTS), 546_000_000n);

  const {chain, genesis, mine, miner, signed, certificate} = setup({activationHeight: 2}, DEFAULTS);
  const config = genesis.config;
  assert.equal(blocksPerEra(config), 42_000_000n);
  assert.equal(heightSubsidy(42_000_000, config), GRAINS / 4n);
  assert.equal(heightSubsidy(42_000_001, config), GRAINS / 8n);
  mine(1);
  mine(2, miner, signed(miner, [bond]));
  assert.throws(() => certificate(4), /cadence/);
  chain.finalize(certificate(5));
  assert.equal(chain.state.launch.powIssued, GRAINS / 2n);
  assert.equal(chain.state.launch.posIssued, GRAINS / 4n);
  chain.finalize(certificate(8));
  assert.equal(nativeSupply(chain.state).lifetimeIssued, GRAINS);
});

test('the actual parent height gates the handoff; delayed readiness and orphan rewards reconcile', () => {
  const {chain, mine, miner, secondMiner, signed, certificate} = setup({minReadyValidators: 2});
  // Many empty ticks can pass with the chain still two blocks below its gate.
  mine(42_000_000);
  mine(42_000_001, secondMiner, signed(miner, [bond]));
  assert.throws(() => certificate(840_000_000), /handoff height/);
  mine(42_000_002);
  assert.throws(() => certificate(840_000_000), /readiness/);
  mine(42_000_003, secondMiner, signed(secondMiner, [bond]));
  const terminal = chain.state;
  const firstPos = certificate(42_000_013);
  const orphanRecipient = wallet();
  mine(42_000_004, orphanRecipient, signed(miner, [
    {type: 'transfer', to: orphanRecipient.address, asset: 'SILT', amount: '1'},
  ]));
  mine(42_000_005);
  assert.ok(balance(chain.state, orphanRecipient.address, 'SILT') > 1n);
  chain.finalize(firstPos);
  const state = chain.state;
  assert.equal(state.height, 5);
  assert.equal(state.launch.openHeight, 6);
  assert.equal(state.launch.terminalPowHead, terminal.head);
  assert.equal(state.launch.powIssued, 10n * GRAINS);
  assert.equal(state.launch.posIssued, 2_500_000_000n);
  assert.equal(state.nativeMinted, 12_500_000_000n);
  assert.equal(balance(state, orphanRecipient.address, 'SILT'), 0n);
  assert.equal(chain.nonce(miner.address), 2);
  assert.throws(() => chain.finalize(firstPos), /parent/);
  assert.throws(() => mine(state.slot + 10), /closed/);
  chain.finalize(certificate(state.slot + 100_000_000));
  assert.equal(chain.state.nativeMinted, 15n * GRAINS);
  auditSupply(chain.state);
});

test('signed halving-boundary handoff and independently aged subnet reach their own terminal caps', () => {
  // With one block per era the ordinary chain and subnet transitions reach
  // the last payable grain in a few dozen blocks. Slots still use the real rules.
  const duration = Number(ERA_SECONDS);
  const {chain, mine, miner, signed, certificate} = setup({powTargetSeconds: duration, posTargetSeconds: duration,
    activationHeight: 2});
  const ticks = duration / V7_DEFAULTS.slotSeconds;
  const register = {type: 'registerSubnet', subnet: 'FAST', policy: {kind: 'dot'}};
  mine(1);
  mine(2, miner, signed(miner, [bond]));
  const initial = SUPPLY_CAP / 2n;
  assert.equal(chain.state.launch.powIssued, initial + initial / 2n);
  assert.throws(() => certificate(2 + ticks, signed(miner, [register])), /not opened/);
  chain.finalize(certificate(2 + ticks));
  assert.equal(chain.state.launch.posIssued, initial / 4n);

  function assignment(height, serial) {
    return [{type: 'openTask', subnet: 'FAST', worker: miner.address, deadline: height + 1, bounty: '0',
      spec: {left: [2], right: [3]}},
    {type: 'submitWork', subnet: 'FAST', task: serial, result: '6'}];
  }
  const first = [register, ...assignment(4, 1)];
  const openingSlot = chain.state.slot + ticks * 50;
  assert.throws(() => certificate(openingSlot, signed(miner, [...first, ...assignment(4, 2)])), /already paid/);
  assert.equal(chain.state.subnets.FAST, undefined);
  chain.finalize(certificate(openingSlot, signed(miner, first)));
  assert.equal(chain.state.supply.FAST, initial);
  assert.equal(chain.state.registration.burned, 1n);

  let expected = initial, payment = initial;
  for (let age = 2; payment > 0n; age++) {
    payment /= 2n;
    expected += payment;
    const height = chain.height + 1;
    const slot = chain.state.slot + ticks;
    chain.finalize(certificate(slot, signed(miner, assignment(height, age))));
    assert.equal(chain.state.subnets.FAST.lastSettlement.reward, payment);
    assert.equal(chain.state.supply.FAST, expected);
  }
  const supply = nativeSupply(chain.state);
  assert.equal(supply.lifetimeIssued, expected);
  assert.equal(supply.existing, expected - 1n);
  assert.equal(supply.powIssued + supply.posIssued, expected);
  const next = certificate(chain.state.slot + 17 * ticks);
  chain.finalize(next);
  assert.equal(nativeSupply(chain.state).lifetimeIssued, expected);
  auditSupply(chain.state);
});
