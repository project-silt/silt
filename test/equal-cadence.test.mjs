import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, V6_DEFAULTS as DEFAULTS, auditSupply, nativeSupply } from '../src/chain.mjs';
import { ERA_SECONDS, GRAINS } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';

function example(overrides = {}) {
  const genesis = {network: 'cadence', startTime: 0, allocations: [], bonds: [],
    config: {...DEFAULTS, activation: Number(15n * GRAINS / 2n), minReadyValidators: 1, minReadyStake: 1,
      minSelfBond: 1, powDifficulty: 1, powMaturity: 1, posTargetSeconds: 30, ...overrides}};
  const clock = () => Number(2n * ERA_SECONDS);
  const chain = new Chain(genesis, clock);
  const miner = wallet();
  function work(slot, shouldBond = false) {
    const txs = shouldBond ? [transaction(miner.privateKey, chain.id, chain.nonce(miner.address),
      {type: 'bond', amount: '1'})] : [];
    chain.finalize(chain.mine(miner.address, txs, slot));
  }
  function certificate(slot) {
    const block = chain.propose([], undefined, slot);
    return {block, signatures: [signData(miner.privateKey, 'block-vote', chain.check(block))]};
  }
  return {chain, genesis, clock, work, certificate};
}

test('thirty-second PoW and PoS targets share a three-second clock and the initial 2.5 SILT subsidy', () => {
  const s = example();
  const reward = 5n * GRAINS / 2n;
  s.work(10);
  s.work(20, true);
  assert.equal(nativeSupply(s.chain.state).powIssued, 2n * reward);
  assert.throws(() => s.certificate(30), /milestone/);
  s.work(30);
  const atMilestone = s.chain.state;
  assert.equal(atMilestone.launch.powIssued, 3n * reward);
  assert.equal(atMilestone.launch.powIssued, BigInt(s.genesis.config.activation));
  assert.throws(() => s.certificate(39), /cadence/);
  assert.deepEqual(s.chain.state, atMilestone);
  s.chain.finalize(s.certificate(40));
  assert.equal(s.chain.state.launch.openSlot, 50);
  const supply = nativeSupply(s.chain.state);
  assert.equal(supply.powIssued, 3n * reward);
  assert.equal(supply.posIssued, reward);
  assert.equal(supply.lifetimeIssued, 4n * reward);
  assert.throws(() => s.certificate(49), /cadence/);
  s.chain.finalize(s.certificate(50));
  assert.equal(nativeSupply(s.chain.state).posIssued, 2n * reward);
});

test('a delayed first certificate sets its own cadence, removes overlapping work and skips missed subsidies', () => {
  const s = example();
  s.work(10);
  s.work(20, true);
  s.work(30);
  const late = s.certificate(42);
  s.work(34);
  s.work(49);
  s.chain.finalize(late);
  const checkpoint = s.chain.state;
  assert.equal(checkpoint.slot, 42);
  assert.equal(checkpoint.launch.openSlot, 52);
  assert.equal(checkpoint.launch.powIssued, 15n * GRAINS / 2n);
  assert.equal(checkpoint.launch.posIssued, 5n * GRAINS / 2n);
  for (const offSchedule of [43, 50, 51, 53, 61, 71]) {
    assert.throws(() => s.certificate(offSchedule), /cadence/);
  }
  s.chain.finalize(s.certificate(72)); // skip two eligible blocks, at 52 and 62
  assert.equal(nativeSupply(s.chain.state).posIssued, 5n * GRAINS);
  for (const key of ['firstPosHead', 'openSlot', 'phase']) {
    const invalid = s.chain.state;
    invalid.launch[key] = {firstPosHead: 'abc', openSlot: 53, phase: 'missing'}[key];
    assert.throws(() => auditSupply(invalid), /metadata/);
  }
});

test('PoS interval subsidies can straddle a halving on a delayed alignment without losing grains', () => {
  const s = example();
  s.work(10);
  s.work(20, true);
  s.work(30);
  const halving = Number(ERA_SECONDS / 3n);
  s.chain.finalize(s.certificate(halving + 3)); // 21 seconds at the old rate, 9 at the new rate
  assert.equal(s.chain.state.launch.posIssued, 17n * GRAINS / 8n);
  s.chain.finalize(s.certificate(halving + 13));
  assert.equal(s.chain.state.launch.posIssued, 27n * GRAINS / 8n);
});

test('alternate PoS targets and implicit one-tick cadence are genesis-bound and validate against the clock', () => {
  const s = example({slotSeconds: 2, powTargetSeconds: 12, posTargetSeconds: 6, activation: Number(2n * GRAINS)});
  s.work(6);
  s.work(12, true);
  assert.throws(() => s.certificate(14), /cadence/);
  s.chain.finalize(s.certificate(15));
  assert.equal(nativeSupply(s.chain.state).posIssued, GRAINS / 2n);
  assert.throws(() => s.certificate(19), /cadence/);
  s.chain.finalize(s.certificate(21));
  assert.equal(nativeSupply(s.chain.state).posIssued, GRAINS);
  const implicitGenesis = structuredClone(s.genesis);
  delete implicitGenesis.config.posTargetSeconds;
  const implicit = new Chain(implicitGenesis, s.clock);
  assert.notEqual(implicit.id, s.chain.id);
  const miner = wallet();
  implicit.finalize(implicit.mine(miner.address, [], 6));
  const bond = transaction(miner.privateKey, implicit.id, 1, {type: 'bond', amount: '1'});
  implicit.finalize(implicit.mine(miner.address, [bond], 12));
  const block = implicit.propose([], undefined, 13);
  implicit.finalize({block, signatures: [signData(miner.privateKey, 'block-vote', implicit.check(block))]});
  // Cumulative grain rounding across individual two-second ticks.
  assert.equal(nativeSupply(implicit.state).posIssued, 166_666_666n);
  assert.throws(() => example({posTargetSeconds: 1}), /whole number/);
  assert.throws(() => example({posTargetSeconds: 10}), /whole number/);
  assert.throws(() => example({posTargetSeconds: 0}), /invalid chain parameter/);
});
