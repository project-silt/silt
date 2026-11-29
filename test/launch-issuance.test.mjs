import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, V6_DEFAULTS as DEFAULTS, auditSupply, nativeSupply } from '../src/chain.mjs';
import { GRAINS, scheduled } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { miningAllowance } from '../src/launch.mjs';

test('the default million-SILT gate takes 400,000 on-target PoW intervals, or 138.89 ideal days', () => {
  const milestone = 1_000_000n * GRAINS;
  const interval = BigInt(DEFAULTS.powTargetSeconds);
  const slot = BigInt(DEFAULTS.slotSeconds);
  assert.equal(BigInt(DEFAULTS.activation), milestone);
  assert.equal(interval, 30n);
  assert.equal(slot, 3n);
  const reward = scheduled(interval);
  assert.equal(reward, 5n * GRAINS / 2n);
  const intervals = 400_000n;
  const seconds = intervals * interval;
  assert.equal(seconds, 12_000_000n);
  assert.equal(seconds * 9n, 1_250n * 86_400n); // exactly 1250/9 days
  assert.equal(scheduled(seconds - interval), milestone - reward);
  assert.equal(scheduled(seconds), milestone);
  assert.equal(miningAllowance({config: DEFAULTS, nativeMinted: milestone - reward}, seconds / slot), reward);

  // Real proof arrivals can miss this date. With one missed reward before
  // this final proof, the same wall clock leaves issuance one reward short.
  const delayed = {config: DEFAULTS, nativeMinted: milestone - 2n * reward};
  assert.equal(delayed.nativeMinted + miningAllowance(delayed, seconds / slot), milestone - reward);
});

test('a mined chain with full default stake requirements crosses the million-SILT gate exactly once', () => {
  // Accelerate the simulation by increasing the reward interval per proof.
  // Genesis, maturity, time grid, activation and readiness use the defaults.
  const config = {...DEFAULTS, powTargetSeconds: 600_000, powDifficulty: 8};
  let now = 0;
  const chain = new Chain({network: 'million-gate', startTime: 0, config, allocations: [], bonds: []}, () => now);
  const miners = Array.from({length: 4}, wallet);
  const bondAmount = 25_000n * GRAINS;
  assert.equal(BigInt(config.minReadyStake), 4n * bondAmount);
  assert.equal(config.minReadyValidators, 4);

  // The first four miners stake as soon as their first earnings mature.
  for (let height = 1; height <= 20; height++) {
    now = height * config.powTargetSeconds;
    if (height === 20) now -= config.slotSeconds;
    const miner = miners[(height - 1) % miners.length];
    const txs = [];
    const maturingMiner = miners[height - 1 - config.powMaturity];
    if (maturingMiner) {
      txs.push(transaction(maturingMiner.privateKey, chain.id, chain.nonce(maturingMiner.address),
        {type: 'bond', amount: String(bondAmount)}));
    }
    chain.finalize(chain.mine(miner.address, txs));
  }
  const milestone = BigInt(config.activation);
  const slotReward = GRAINS / 4n;
  assert.equal(chain.state.launch.powIssued, milestone - slotReward);
  assert.equal(chain.state.launch.posIssued, 0n);
  now += config.slotSeconds;
  assert.throws(() => chain.check(chain.propose()), /milestone/);

  // A real proof now has only a quarter SILT left in the clock allowance.
  chain.finalize(chain.mine(miners[0].address));
  const terminal = chain.state;
  assert.equal(terminal.launch.phase, 'pow');
  assert.equal(terminal.launch.powIssued, milestone);
  assert.equal(nativeSupply(terminal).lifetimeIssued, milestone);
  now += config.slotSeconds;
  const block = chain.propose();
  const digest = chain.check(block);
  const byAddress = new Map(miners.map(miner => [miner.address, miner]));
  const signatures = block.signers.map(address => signData(byAddress.get(address).privateKey, 'block-vote', digest));
  assert.equal(signatures.length, 4);
  chain.finalize({block, signatures});
  const certified = chain.state;
  assert.equal(certified.launch.phase, 'pos');
  assert.equal(certified.launch.terminalPowHead, terminal.head);
  assert.equal(certified.launch.powIssued, milestone);
  assert.equal(certified.launch.posIssued, slotReward);
  assert.equal(nativeSupply(certified).existing, milestone + slotReward);
  auditSupply(certified);
});
