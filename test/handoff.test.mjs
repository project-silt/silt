import assert from 'node:assert/strict';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { Chain, V6_DEFAULTS as DEFAULTS, auditSupply, nativeSupply } from '../src/chain.mjs';
import { balance, NATIVE } from '../src/common.mjs';
import { ERA_SECONDS, GRAINS, SUPPLY_CAP } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { LocalVoter } from '../src/voter.mjs';

const powSubsidy = 5n * GRAINS / 2n;
const posSubsidy = GRAINS / 4n;
const bond = {type: 'bond', amount: String(GRAINS)};
const transfer = (to, amount) => ({type: 'transfer', asset: NATIVE, to, amount: String(amount)});

function setup(config = {}) {
  const genesis = {network: 'handoff', startTime: 0, allocations: [], bonds: [], config: {
    ...DEFAULTS, activation: Number(10n * GRAINS), powDifficulty: 1, minSelfBond: Number(GRAINS),
    minReadyStake: Number(3n * GRAINS), minReadyValidators: 3, powMaturity: 2, ...config,
  }};
  // A simulated clock still goes through the normal import-time slot check.
  const clock = () => Number(56n * ERA_SECONDS);
  const chain = new Chain(genesis, clock);
  const keys = Array.from({length: 3}, wallet);
  const journal = [];
  function tx(who, action) {
    return transaction(who.privateKey, chain.id, chain.nonce(who.address), action);
  }
  function mine(who, slot, signed = []) {
    const envelope = chain.mine(who.address, signed, slot);
    chain.finalize(envelope);
    journal.push(envelope);
    return envelope;
  }
  function prepareBonds() {
    mine(keys[0], 10);
    mine(keys[1], 20);
    mine(keys[2], 30, [tx(keys[0], bond)]);
    mine(keys[0], 40, [tx(keys[1], bond)]);
    mine(keys[1], 50, [tx(keys[2], bond)]);
  }
  function certify(slot) {
    const block = chain.propose([], undefined, slot);
    const id = chain.check(block);
    const signatures = block.signers.map(address => signData(keys.find(k => k.address === address).privateKey,
      'block-vote', id));
    return {block, signatures};
  }
  return {genesis, clock, chain, keys, journal, tx, mine, prepareBonds, certify};
}

test('PoW genesis starts unfunded and only matured coinbase can bond or pay a fee', () => {
  const {genesis, chain, keys: [miner, recipient], mine, tx} = setup();
  assert.equal(DEFAULTS.activation, Number(1_000_000n * GRAINS));
  assert.throws(() => new Chain({...genesis, allocations: [{owner: miner.address, amount: '1'}]}), /zero allocations/);
  assert.throws(() => new Chain({...genesis, bonds: [{validator: miner.address, amount: '1'}]}), /zero allocations/);
  assert.equal(nativeSupply(chain.state).lifetimeIssued, 0n);
  assert.deepEqual(chain.state.stake.validators, {});
  const initialBlock = mine(miner, 10);
  const parent = chain.state;
  assert.deepEqual(parent.launch.immature, [{miner: miner.address, height: 3, amount: powSubsidy}]);
  assert.equal(balance(parent, miner.address, NATIVE), 0n);
  assert.equal(parent.launch.totalWork, 1n);
  assert.throws(() => mine(miner, 20, [tx(miner, bond)]), /insufficient/);
  assert.throws(() => mine(miner, 20, [tx(miner, transfer(recipient.address, 1n))]), /insufficient/);
  assert.throws(() => chain.finalize(initialBlock), /parent/);
  assert.throws(() => mine(miner, 10), /slot/);
  assert.deepEqual(chain.state, parent);
  mine(recipient, 20);
  mine(recipient, 30, [tx(miner, bond)]);
  const state = chain.state;
  assert.equal(state.stake.validators[miner.address][miner.address], GRAINS);
  assert.equal(balance(state, miner.address, NATIVE), powSubsidy - GRAINS - BigInt(genesis.config.txFee));
  assert.equal(state.launch.immature.at(-1).amount, powSubsidy + BigInt(genesis.config.txFee));
  assert.equal(state.nativeMinted, 3n * powSubsidy);
  assert.equal(state.launch.posIssued, 0n);
  auditSupply(state);
});

test('a parent must already meet issuance, signer count, signed stake and strict quorum before handoff', () => {
  const milestone = setup({activation: Number(6n * powSubsidy)});
  milestone.prepareBonds();
  assert.throws(() => milestone.certify(51), /milestone/);
  milestone.mine(milestone.keys[0], 60);
  const envelope = milestone.certify(61);
  assert.throws(() => milestone.chain.check({...envelope.block, signers: envelope.block.signers.slice(0, 2)}),
    /two-thirds/);
  milestone.chain.finalize(envelope);
  assert.equal(milestone.chain.state.launch.powIssued, 6n * powSubsidy);

  const delayed = setup({activation: Number(powSubsidy), minReadyStake: Number(4n * GRAINS)});
  const [a, b, c] = delayed.keys;
  delayed.mine(a, 10);
  delayed.mine(b, 20);
  delayed.mine(c, 30, [delayed.tx(a, bond)]);
  assert.throws(() => delayed.certify(31), /readiness/);
  delayed.mine(a, 40, [delayed.tx(b, bond)]);
  delayed.mine(b, 50, [delayed.tx(c, bond)]);
  assert.throws(() => delayed.certify(51), /readiness/);
  delayed.mine(c, 60, [delayed.tx(a, {type: 'delegate', validator: c.address, amount: String(GRAINS)})]);
  assert.equal(delayed.chain.state.launch.powIssued, 6n * powSubsidy);
  // The two larger positions together hold 3/4 power but two keys are insufficient.
  assert.throws(() => delayed.chain.check(delayed.chain.propose([], [a.address, c.address], 61)), /readiness/);
  const ready = delayed.certify(61);
  const parent = delayed.chain.state;
  const wrong = signData(wallet().privateKey, 'block-vote', delayed.chain.check(ready.block));
  assert.throws(() => delayed.chain.finalize({...ready, signatures: [wrong, ...ready.signatures.slice(1)]}));
  assert.throws(() => delayed.chain.finalize({...ready, signatures: ready.signatures.slice(1)}), /incomplete/);
  assert.deepEqual(delayed.chain.state, parent);
  delayed.chain.finalize(ready);
  assert.equal(delayed.chain.state.launch.phase, 'pos');
  assert.equal(delayed.chain.state.nativeMinted, 6n * powSubsidy + posSubsidy);
});

test('the first certificate seals its terminal PoW parent and pays one three-second PoS subsidy', () => {
  const s = setup();
  s.prepareBonds();
  const terminal = s.chain.state;
  const envelope = s.certify(51);
  const workChild = s.chain.mine(s.keys[0].address, [], 51);
  assert.throws(() => s.chain.finalize({...workChild, signatures: envelope.signatures}), /fields/);
  assert.throws(() => s.chain.finalize({...envelope, block: {...envelope.block, kind: 'pow'}}), /fields/);
  assert.throws(() => s.chain.finalize({...envelope, block: {...envelope.block, slot: 50}}), /slot/);
  assert.deepEqual(s.chain.state, terminal);
  const firstHead = s.chain.finalize(envelope);
  const after = s.chain.state;
  assert.equal(after.launch.terminalPowHead, terminal.head);
  assert.equal(after.launch.firstPosHead, firstHead);
  assert.equal(after.launch.openSlot, 52);
  assert.equal(after.launch.totalWork, terminal.launch.totalWork);
  assert.equal(after.launch.powIssued, terminal.launch.powIssued);
  assert.equal(after.launch.posIssued, posSubsidy);
  assert.equal(after.supply.SILT - terminal.supply.SILT, posSubsidy);
  assert.throws(() => s.chain.finalize(envelope), /parent/);
  assert.throws(() => s.chain.finalize(workChild), /closed/);
  assert.throws(() => s.chain.adoptPowBranch(s.journal), /PoS checkpoint/);
  assert.deepEqual(s.chain.state, after);
  s.chain.finalize(s.certify(55));
  const later = s.chain.state;
  assert.equal(later.launch.powIssued, terminal.launch.powIssued);
  assert.equal(later.launch.posIssued, 2n * posSubsidy);
  assert.deepEqual(later.launch.immature, []);
  const replay = new Chain(s.genesis, s.clock);
  for (const entry of [...s.journal, envelope]) replay.finalize(JSON.parse(JSON.stringify(entry)));
  assert.deepEqual(replay.state, after);
  auditSupply(later);
});

test('a late genuine handoff removes every extra PoW reward, fee and transaction from the losing suffix', () => {
  const s = setup();
  s.prepareBonds();
  const terminal = s.chain.state;
  const proof = s.certify(51);
  const direct = new Chain(s.genesis, s.clock);
  for (const entry of s.journal) direct.finalize(entry);
  direct.finalize(proof);
  const orphanMiner = wallet();
  s.mine(orphanMiner, 60, [s.tx(s.keys[0], transfer(orphanMiner.address, 777n))]);
  s.mine(orphanMiner, 70);
  s.mine(orphanMiner, 80);
  const extended = s.chain.state;
  assert.equal(extended.launch.powIssued - terminal.launch.powIssued, 3n * powSubsidy);
  assert.equal(balance(extended, orphanMiner.address, NATIVE), powSubsidy + BigInt(s.genesis.config.txFee) + 777n);
  const invalid = {...proof, signatures: proof.signatures.toReversed()};
  assert.throws(() => s.chain.finalize(invalid), /signature/);
  const side = setup();
  side.prepareBonds();
  const otherCertificate = side.certify(51);
  assert.equal(side.chain.id, s.chain.id);
  assert.throws(() => s.chain.finalize(otherCertificate), /outside selected/);
  assert.deepEqual(s.chain.state, extended);
  s.chain.finalize(proof);
  assert.deepEqual(s.chain.state, direct.state);
  assert.equal(s.chain.nonce(s.keys[0].address), 2);
  assert.equal(balance(s.chain.state, orphanMiner.address, NATIVE), 0n);
  assert.equal(s.chain.state.nativeMinted, terminal.nativeMinted + posSubsidy);
  assert.throws(() => s.chain.adoptPowBranch(s.journal), /PoS checkpoint/);
});

test('the shorter branch with greater verified work replaces the prior work history without adding its supply', () => {
  const sparse = setup(), fast = setup();
  assert.equal(sparse.chain.id, fast.chain.id);
  const oldRecipient = wallet();
  for (let i = 1; i <= 35; i++) {
    const txs = i === 3 ? [sparse.tx(sparse.keys[0], transfer(oldRecipient.address, 123n))] : [];
    sparse.mine(sparse.keys[0], i * 10, txs);
  }
  for (let i = 1; i <= 33; i++) fast.mine(fast.keys[0], i);
  assert.equal(sparse.chain.state.launch.totalWork, 35n);
  assert.equal(fast.chain.state.launch.totalWork, 36n);
  const original = sparse.chain.state;
  assert.throws(() => sparse.chain.adoptPowBranch([...fast.journal, fast.journal.at(-1)]), /parent/);
  assert.deepEqual(sparse.chain.state, original);
  assert.equal(sparse.chain.adoptPowBranch(fast.journal), true);
  assert.deepEqual(sparse.chain.state, fast.chain.state);
  assert.equal(balance(sparse.chain.state, oldRecipient.address, NATIVE), 0n);
  assert.equal(sparse.chain.nonce(sparse.keys[0].address), 1);
  assert.equal(sparse.chain.adoptPowBranch(sparse.journal), false);
  assert.equal(sparse.chain.adoptPowBranch(fast.journal), false);
});

test('PoW and PoS on either side of a halving use the same issuance curve and cannot mint past its cap', () => {
  const s = setup();
  s.prepareBonds();
  const last = Number(ERA_SECONDS / 3n);
  const before = s.chain.state.nativeMinted;
  s.mine(s.keys[0], last);
  assert.equal(s.chain.state.nativeMinted - before, powSubsidy);
  s.chain.finalize(s.certify(last + 1));
  assert.equal(s.chain.state.launch.posIssued, posSubsidy / 2n);
  auditSupply(s.chain.state);

  // A deliberately long simulation target reaches the terminal grain in one
  // block. Coinbase maturity, bonding, fee recirculation and the handoff still
  // run through the production transitions.
  const end = 55n * ERA_SECONDS;
  const capped = setup({powTargetSeconds: Number(end), minReadyStake: 1, minReadyValidators: 1, powMaturity: 1});
  const targetSlot = Number(end / 3n);
  capped.mine(capped.keys[0], targetSlot);
  capped.mine(capped.keys[0], targetSlot + 1, [capped.tx(capped.keys[0], bond)]);
  capped.chain.finalize(capped.certify(targetSlot + 2));
  const supply = nativeSupply(capped.chain.state);
  assert.equal(capped.chain.state.launch.powIssued, SUPPLY_CAP);
  assert.equal(capped.chain.state.launch.posIssued, 0n);
  assert.equal(supply.lifetimeIssued, SUPPLY_CAP);
  assert.equal(supply.existing, SUPPLY_CAP);
  auditSupply(capped.chain.state);
});

test('an honest validator persistently pins its first handoff vote across different PoW heights', t => {
  const s = setup();
  s.prepareBonds();
  const directory = mkdtempSync(join(tmpdir(), 'silt-first-pos-vote-'));
  t.after(() => rmSync(directory, {recursive: true, force: true}));
  let now = 51 * s.genesis.config.slotSeconds;
  const voter = () => new LocalVoter(s.keys[0].privateKey, directory, () => now);
  const first = s.chain.propose([], undefined, 51);
  voter().vote(s.chain, first);
  voter().vote(s.chain, first);
  s.mine(s.keys[0], 60);
  now = 61 * s.genesis.config.slotSeconds;
  const later = s.chain.propose([], undefined, 61);
  assert.notEqual(first.height, later.height);
  assert.doesNotThrow(() => s.chain.check(later));
  assert.throws(() => voter().vote(s.chain, later), /conflicting|incomplete vote/);
  assert.equal(s.chain.state.launch.phase, 'pow');
});
