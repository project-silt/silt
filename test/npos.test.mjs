import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, DEFAULTS, auditSupply, nativeSupply } from '../src/chain.mjs';
import { balance } from '../src/common.mjs';
import { GRAINS } from '../src/emission.mjs';
import { signData, transaction, wallet } from '../src/keys.mjs';
import { electCommittee, MAX_COMMITTEE, MAX_NOMINEES } from '../src/npos.mjs';
import { snapshotStake } from '../src/stake.mjs';

test('sequential Phragmén elects the two winning candidates and distributes the shared budget once', () => {
  // Three candidates with overlapping approval ballots of 10, 20 and 30.
  const votes = [
    ['a', {amount: 10n, targets: ['1', '2']}],
    ['b', {amount: 20n, targets: ['1', '3']}],
    ['c', {amount: 30n, targets: ['2', '3']}],
  ];
  const expected = [
    {validator: '2', power: 25n, positions: [{owner: 'a', amount: 10n}, {owner: 'c', amount: 15n}]},
    {validator: '3', power: 35n, positions: [{owner: 'b', amount: 20n}, {owner: 'c', amount: 15n}]},
  ];
  for (const ballots of [votes, [...votes].reverse()]) {
    const state = {config: {maxActiveValidators: 2},
      stake: {validators: {'3': {}, '1': {}, '2': {}}, nominations: Object.fromEntries(ballots)}};
    assert.deepEqual(electCommittee(state), expected);
  }
});

test('SDK rounding drops all-zero approvals and assigns a surviving nominator budget only once', () => {
  for (const budget of [1n, 2n, 11n, 25_000n * GRAINS + 1n]) {
    const state = {config: {maxActiveValidators: 3}, stake: {
      validators: {a: {a: 30n}, b: {b: 30n}, c: {c: 30n}, d: {d: 1n}},
      nominations: {v: {amount: budget, targets: ['c', 'b', 'a']}, w: {amount: 1n, targets: ['d']}},
    }};
    const winners = electCommittee(state);
    assert.deepEqual(winners.map(member => member.validator), ['a', 'b', 'c']);
    const byOwner = new Map();
    for (const {positions, power} of winners) {
      assert.equal(positions.reduce((sum, p) => sum + p.amount, 0n), power);
      for (const {owner, amount} of positions) byOwner.set(owner, (byOwner.get(owner) ?? 0n) + amount);
    }
    assert.deepEqual(Object.fromEntries(byOwner), {a: 30n, b: 30n, c: 30n, ...(budget > 1n ? {v: budget} : {})});
  }
  // Pinned Rust adapter test tiny_split_budget_matches_sdk_rounding.
  const two = electCommittee({config: {maxActiveValidators: 2}, stake: {
    validators: {a: {a: 10n}, b: {b: 10n}}, nominations: {n: {amount: 1n, targets: ['a', 'b']}},
  }});
  assert.deepEqual(two, [
    {validator: 'a', power: 10n, positions: [{owner: 'a', amount: 10n}]},
    {validator: 'b', power: 10n, positions: [{owner: 'b', amount: 10n}]},
  ]);
});

function setup(overrides = {}) {
  const genesis = {network: 'npos-session-test', startTime: 0, allocations: [], bonds: [], config: {
    ...DEFAULTS, powDifficulty: 1, powMaturity: 1, minSelfBond: 10, maxActiveValidators: 2,
    minReadyStake: 100, minReadyValidators: 2, sessionBlocks: 3,
    activationHeight: 3, unbondDelay: 2, txFee: 1, ...overrides,
  }};
  const clock = () => 1_000_000;
  const chain = new Chain(genesis, clock);
  const [a, b, c, n] = Array.from({length: 4}, () => wallet(9));
  const keys = new Map([a, b, c, n].map(key => [key.address, key.privateKey]));
  const history = [];
  function tx(actor, action, offset = 0) {
    return transaction(actor.privateKey, chain, chain.nonce(actor.address) + offset, action);
  }
  function apply(envelope) {
    chain.finalize(envelope);
    history.push(envelope);
  }
  function mine(actions = []) {
    apply(chain.mine(a.address, actions, chain.state.slot + 3));
  }
  function certify(txs = [], signers) {
    const block = chain.propose(txs, signers, chain.state.slot + 3);
    const head = chain.check(block);
    return {block, signatures: block.signers.map(signer => signData(keys.get(signer), 'block-vote', head))};
  }
  return {a, b, c, n, chain, genesis, clock, history, tx, apply, mine, certify};
}

test('PoW locks funded nominations, the elected validators certify exactly one subsidy, and changes wait for rotation', () => {
  const {a, b, c, n, chain, genesis, clock, history, tx, apply, mine, certify} = setup();
  mine();
  mine([b, c, n].map((who, i) => tx(a, {type: 'transfer', to: who.address, asset: 'SILT', amount: '1000'}, i)));
  const candidacies = [[a, 60], [b, 30], [c, 10]].map(([who, amount]) => tx(who, {type: 'bond', amount: String(amount)}));
  const nominate = targets => tx(n, {type: 'nominate', amount: '90', targets});
  for (const targets of [[], [a.address, a.address], Array(MAX_NOMINEES + 1).fill(a.address), [n.address]]) {
    assert.throws(() => mine([...candidacies, nominate(targets)]), /target/);
    assert.equal(chain.height, 2);
  }
  mine([...candidacies, nominate([a.address, b.address])]);
  const pow = chain.state;
  assert.equal(pow.stake.session, null);
  assert.equal(pow.launch.posIssued, 0n);
  assert.equal(balance(pow, n.address, 'SILT'), 909n);
  const initial = snapshotStake(pow);
  assert.deepEqual(initial.map(m => m.validator), [a.address, b.address].sort());
  assert.equal(initial.reduce((sum, member) => sum + member.power, 0n), 180n);
  assert.throws(() => certify([], [a.address, c.address]), /active/);
  assert.throws(() => certify([], [a.address]), /thirds|readiness/);

  apply(certify([tx(n, {type: 'renominate', targets: [c.address]})]));
  assert.equal(chain.state.launch.posIssued, GRAINS / 4n);
  assert.equal(chain.state.launch.powIssued, 3n * GRAINS / 4n);
  assert.deepEqual(chain.state.stake.session, {firstHeight: 4, endHeight: 6, members: initial});
  assert.ok(balance(chain.state, n.address, 'SILT') > 909n);
  apply(certify([tx(n, {type: 'unbondNomination', amount: '30'})]));
  assert.equal(chain.state.stake.pending[n.address][0].unlockHeight, 8);
  assert.deepEqual(snapshotStake(chain.state), initial);
  apply(certify());
  const next = chain.state.stake.session;
  assert.deepEqual(next.members.map(m => m.validator), [a.address, c.address].sort());
  assert.equal(next.firstHeight, 7);
  assert.equal(next.members.find(m => m.validator === c.address).power, 70n);
  assert.throws(() => certify([], [a.address, b.address]), /active/);
  assert.throws(() => certify([tx(n, {type: 'withdraw'})]), /no matured/);
  apply(certify());
  apply(certify([tx(n, {type: 'withdraw'})]));
  assert.equal(chain.state.stake.pending[n.address], undefined);
  assert.equal(nativeSupply(chain.state).lifetimeIssued, 8n * GRAINS / 4n);
  auditSupply(chain.state);
  const peer = new Chain(genesis, clock);
  for (const envelope of history) peer.finalize(envelope);
  assert.deepEqual(peer.state, chain.state);
});

test('the v9 election size supports the configured handoff and bounds election rounds', () => {
  assert.throws(() => setup({maxActiveValidators: 1}), /validator limit/);
  assert.throws(() => setup({maxActiveValidators: MAX_COMMITTEE + 1}), /validator limit/);
  assert.throws(() => setup({sessionBlocks: Number.MAX_SAFE_INTEGER}), /unreachable/);
  assert.equal(DEFAULTS.minSelfBond, Number(10n * GRAINS));
  assert.equal(DEFAULTS.minReadyStake, Number(25_000n * GRAINS));
  assert.equal(DEFAULTS.activationHeight, 400_000);
});

test('unelected stake cannot satisfy handoff readiness; a late certificate discards an orphan nomination and coinbase', () => {
  const {a, b, c, n, chain, genesis, clock, history, tx, apply, mine, certify} = setup();
  mine();
  mine([b, c, n].map((who, i) => tx(a, {type: 'transfer', to: who.address, asset: 'SILT', amount: '1000'}, i)));
  mine([[a, 40], [b, 40], [c, 20]].map(([who, amount]) => tx(who, {type: 'bond', amount: String(amount)})));
  // All three bonded 100 in aggregate. Only the elected 80 can sign.
  assert.throws(() => certify(), /readiness/);
  mine([tx(n, {type: 'nominate', targets: [a.address], amount: '20'})]);
  const powTip = chain.head;
  const handoff = certify();
  const late = new Chain(genesis, clock);
  for (const envelope of history) late.finalize(envelope);
  late.finalize(late.mine(c.address, [transaction(n.privateKey, late, late.nonce(n.address),
    {type: 'renominate', targets: [c.address]})], late.state.slot + 3));
  assert.equal(late.state.launch.powIssued, 5n * GRAINS / 4n);
  apply(handoff);
  late.finalize(handoff);
  assert.equal(late.state.launch.terminalPowHead, powTip);
  assert.deepEqual(late.state, chain.state);
  assert.equal(late.state.launch.powIssued, 4n * GRAINS / 4n);
  assert.equal(late.state.launch.posIssued, GRAINS / 4n);
  assert.throws(() => late.finalize(handoff), /wrong chain or parent/);
  assert.equal(nativeSupply(late.state).lifetimeIssued, 5n * GRAINS / 4n);
});

test('retiring in the handoff block honours the outgoing session and releases direct delegations only after the delay', () => {
  for (const sessionBlocks of [1, 3]) {
    const {a, b, c, n, chain, tx, apply, mine, certify} = setup({sessionBlocks});
    mine();
    mine([b, c, n].map((who, i) => tx(a, {type: 'transfer', to: who.address, asset: 'SILT', amount: '1000'}, i)));
    const bonds = [[a, 200], [b, 100], [c, 30]].map(([who, amount]) => tx(who, {type: 'bond', amount: String(amount)}));
    mine([...bonds, tx(c, {type: 'delegate', validator: a.address, amount: '20'}, 1),
      tx(n, {type: 'nominate', amount: '90', targets: [a.address]})]);
    const oldSet = [a.address, b.address].sort();
    const newSet = [b.address, c.address].sort();
    const end = 4 + sessionBlocks - 1;
    apply(certify([tx(a, {type: 'unbond', validator: a.address, amount: '200'})], oldSet));
    assert.deepEqual(chain.state.stake.pending[c.address], [{amount: 20n, unlockHeight: end + 2}]);
    assert.deepEqual(chain.state.stake.pending[a.address], [{amount: 200n, unlockHeight: end + 2}]);
    while (chain.height < end) {
      assert.deepEqual(snapshotStake(chain.state).map(e => e.validator), oldSet);
      apply(certify([], oldSet));
    }
    const next = snapshotStake(chain.state);
    assert.deepEqual(next.map(e => e.validator), newSet);
    assert.equal(next.reduce((sum, entry) => sum + entry.power, 0n), 130n);
    assert.equal(chain.state.stake.nominations[n.address].amount, 90n);
    assert.throws(() => certify([tx(c, {type: 'withdraw'})], newSet), /no matured/);
    apply(certify([tx(n, {type: 'renominate', targets: [c.address]})], newSet));
    apply(certify([tx(c, {type: 'withdraw'}), tx(a, {type: 'withdraw'})], newSet));
    assert.deepEqual(chain.state.stake.pending, {});
    auditSupply(chain.state);
  }
});
