import assert from 'node:assert/strict';
import test from 'node:test';
import { Chain, POS_DEFAULTS as DEFAULTS, MAX_PQ_TX_BYTES, auditSupply, nativeSupply } from '../src/chain.mjs';
import { NATIVE, balance } from '../src/common.mjs';
import { ERA_SECONDS, GRAINS } from '../src/emission.mjs';
import { enrollValidator, enrollmentContext } from '../src/genesis.mjs';
import { legacyWallet, signData, transaction, wallet } from '../src/keys.mjs';
import { protocolContentHash } from '../src/subnets.mjs';

function setup(protocol = 5, settings = {}) {
  const makeKey = protocol === 5 ? wallet : legacyWallet;
  const validators = Array.from({length: 4}, makeKey);
  const genesis = {network: 'pq-test', startTime: 0, config: {...DEFAULTS, protocol, activation: 1, ...settings},
    allocations: validators.map(({address}) => ({owner: address, amount: String(300n * GRAINS)}))};
  const context = enrollmentContext(genesis);
  genesis.bonds = validators.map(key => enrollValidator(key.privateKey, context, String(100n * GRAINS)));
  const chain = new Chain(genesis);
  const keys = new Map(validators.map(key => [key.address, key.privateKey]));
  function certify(block) {
    const head = chain.check(block);
    return {block, signatures: block.signers.map(who => signData(keys.get(who), 'block-vote', head))};
  }
  function commit(slot, txs = [], signers = validators) {
    const block = chain.propose(txs, signers.map(key => key.address), slot);
    const envelope = certify(block);
    chain.finalize(envelope);
    return envelope;
  }
  function tx(who, action, offset = 0) {
    return transaction(who.privateKey, chain.id, chain.nonce(who.address) + offset, action);
  }
  return {genesis, chain, validators, tx, commit, certify};
}

const register = {type: 'registerSubnet', subnet: 'VEC', policy: {kind: 'dot'}};
const transfer = (to, amount = '1') => ({type: 'transfer', asset: NATIVE, to, amount});

test('gross SILT rises as registration reduces existing SILT, and burning never delays a halving', () => {
  const {chain, validators, tx, commit} = setup(5, {activation: Number(GRAINS / 4n)});
  const [owner] = validators;
  commit(1, [], validators.slice(0, 3));
  const issued = nativeSupply(chain.state);
  assert.equal(issued.blockIssuance, GRAINS / 4n);
  assert.equal(issued.earned, 187_500_000n);
  assert.equal(issued.missedSubsidyBurned, 62_500_000n);
  // The gross post-genesis issuance gate is open despite the missed signer.
  commit(2, [tx(owner, register)]);
  const after = nativeSupply(chain.state);
  assert.equal(after.blockIssuance - issued.blockIssuance, 250_000_000n);
  assert.equal(after.registrationBurned, 100n * GRAINS);
  assert.equal(after.existing - issued.existing, -99_750_000_000n);
  assert.equal(after.lifetimeIssued - after.totalBurned, after.existing);
  const slot = Number(ERA_SECONDS / 3n) + 1;
  commit(slot, [tx(owner, transfer(validators[1].address))], validators.slice(0, 3));
  const later = nativeSupply(chain.state);
  assert.equal(later.blockIssuance - after.blockIssuance, 125_000_000n);
  assert.equal(later.missedFeesBurned, 250_000n);
  assert.equal(later.lifetimeIssued - later.totalBurned, later.existing);
  auditSupply(chain.state);
  const inconsistent = chain.state;
  inconsistent.nativeFeeBurned++;
  assert.throws(() => auditSupply(inconsistent), /burn breakdown/);
});

test('v5 enforces its key scheme at genesis, senders, recipients, assigned miners and reviewers', () => {
  const {chain, genesis, validators, commit, tx} = setup();
  const old = legacyWallet();
  assert.throws(() => new Chain({...genesis, allocations: [...genesis.allocations,
    {owner: old.address, amount: '1'}]}), /address|quantum|ML-DSA/i);
  const original = chain.state;
  const downgrade = transaction(old.privateKey, chain.id, 1, transfer(validators[0].address));
  assert.throws(() => commit(1, [downgrade]), /address|quantum|ML-DSA/i);
  assert.throws(() => commit(1, [tx(validators[0], transfer(old.address))]), /address|quantum|ML-DSA/i);
  assert.deepEqual(chain.state, original);
  commit(1);
  commit(2, [tx(validators[0], register)]);
  const assignment = {type: 'openTask', subnet: 'VEC', worker: old.address, deadline: 4, bounty: '0',
    spec: {left: [1], right: [1]}};
  assert.throws(() => commit(3, [tx(validators[0], assignment)]), /address|quantum|ML-DSA/i);
  const review = {kind: 'review', reviewers: [old.address], threshold: 1, rules: 'Published rubric',
    rulesHash: protocolContentHash(5, 'Published rubric')};
  assert.throws(() => commit(3, [tx(validators[0], {...register, subnet: 'OLD', policy: review})]),
    /address|quantum|ML-DSA/i);
  const v4 = setup(4);
  assert.throws(() => v4.commit(1, [v4.tx(v4.validators[0], transfer(validators[0].address))]), /address|Ed25519/i);
});

test('PQ certification authenticates the proposed block and transaction and reproduces the same tip on replay', () => {
  const {chain, genesis, validators, tx, certify} = setup();
  const block = chain.propose([tx(validators[0], transfer(validators[2].address))], undefined, 1);
  const envelope = certify(block), wrong = legacyWallet();
  const classicalVote = signData(wrong.privateKey, 'block-vote', chain.check(block));
  assert.throws(() => chain.finalize({...envelope, signatures: [classicalVote, ...envelope.signatures.slice(1)]}));
  const wrongDomain = signData(validators.find(key => key.address === block.signers[0]).privateKey,
    'transaction', chain.check(block));
  assert.throws(() => chain.finalize({...envelope, signatures: [wrongDomain, ...envelope.signatures.slice(1)]}));
  assert.equal(chain.height, 0);
  const altered = structuredClone(block);
  altered.transactions[0].body.action.amount = '2';
  assert.throws(() => chain.check(altered), /signature/);
  assert.throws(() => chain.check({...block, transactions: ['x'.repeat(MAX_PQ_TX_BYTES)]}), /size limit/);
  chain.finalize(envelope);
  assert.equal(chain.head.length, 96);
  const replay = new Chain(JSON.parse(JSON.stringify(genesis)));
  replay.finalize(JSON.parse(JSON.stringify(envelope)));
  assert.deepEqual(replay.state, chain.state);
});

test('subnet miner admission through a signed transaction pays locally and grants no base stake', () => {
  const {chain, validators, commit, tx} = setup();
  const [owner, payer] = validators;
  const miner = wallet(), amount = 4n * GRAINS;
  commit(1);
  commit(2, [tx(owner, {...register, admission: {kind: 'fee', asset: NATIVE, amount: String(amount), capacity: 1}}),
    tx(payer, transfer(miner.address, String(5n * GRAINS)))]);
  const before = chain.state;
  const assignment = {type: 'openTask', subnet: 'VEC', worker: miner.address, deadline: 6, bounty: '0',
    spec: {left: [1], right: [1]}};
  assert.throws(() => commit(3, [tx(owner, assignment)]), /register|admission|slot/i);
  commit(3, [tx(miner, {type: 'registerMiner', subnet: 'VEC', version: 1}), tx(owner, assignment)]);
  const after = chain.state;
  assert.equal(balance(after, miner.address, NATIVE), GRAINS - BigInt(DEFAULTS.txFee));
  assert.equal(nativeSupply(after).registrationBurned, nativeSupply(before).registrationBurned);
  assert.deepEqual(after.stake, before.stake);
  assert.equal(after.subnets.VEC.active.worker, miner.address);
});
