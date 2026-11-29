import assert from 'node:assert/strict';
import test from 'node:test';
import { verifyData, legacyWallet as wallet } from '../src/keys.mjs';
import { contentHash, mineDot, reviewArtifact } from '../src/work.mjs';

// Supply the finalized read interface. The CLI integration test submits both
// helpers' signed outputs through the chain and four local validator replicas.
function chainFor(subnet, policy, active) {
  return {id: 'a'.repeat(64), state: {height: 8, subnets: {[subnet]: {policy, active}}}, nonce: () => 6};
}

test('miner computes a negative dot product from its assignment and refuses an ineligible or expired job', () => {
  const miner = wallet();
  const chain = chainFor('VEC', {kind: 'dot'}, {
    task: 7, worker: miner.address, deadline: 9, result: null, spec: {left: [-7, 4], right: [6, 5]},
  });
  assert.throws(() => mineDot(chain, wallet().privateKey, 'VEC'), /for this miner/);
  const tx = mineDot(chain, miner.privateKey, 'VEC');
  verifyData(miner.address, 'transaction', tx.body, tx.signature);
  assert.deepEqual(tx.body, {chain: chain.id, actor: miner.address, nonce: 6,
    action: {type: 'submitWork', subnet: 'VEC', task: 7, result: '-22'}});
  chain.state.height = 9;
  assert.throws(() => mineDot(chain, miner.privateKey, 'VEC'), /window/);
  chain.state.subnets.VEC.active = null;
  assert.throws(() => mineDot(chain, miner.privateKey, 'VEC'), /no active/);
});

test('reviewer verifies raw materials and exact task before signing its chosen verdict', () => {
  const member = wallet();
  const review = {task: 4, rules: 'abc', brief: 'Rate the photograph.', artifact: Uint8Array.from([0, 255, 127]), approve: false};
  const result = contentHash(review.artifact);
  assert.equal(contentHash('abc'), 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
  const chain = chainFor('EDIT', {kind: 'review', rulesHash: contentHash(review.rules), reviewers: [member.address]}, {
    task: 4, spec: {briefHash: contentHash(review.brief)}, deadline: 9, result, votes: {},
  });
  const ballot = changes => reviewArtifact(chain, member.privateKey, 'EDIT', {...review, ...changes});
  assert.throws(() => ballot({task: 3}), /stale/);
  assert.throws(() => ballot({rules: 'abcd'}), /rules mismatch/);
  assert.throws(() => ballot({brief: review.brief + '\n'}), /brief mismatch/);
  assert.throws(() => ballot({artifact: 'different'}), /artifact mismatch/);
  const tx = ballot({rules: Buffer.from('abc')});
  verifyData(member.address, 'transaction', tx.body, tx.signature);
  assert.deepEqual(tx.body.action, {type: 'voteWork', subnet: 'EDIT', task: 4, result, approve: false});
  const fee = {asset:'EDIT', maxTokens:'2', minPrice:'1000', validUntil:9};
  const quoted = reviewArtifact(chain, member.privateKey, 'EDIT', review, fee);
  assert.deepEqual(quoted.body.fee, fee);
  verifyData(member.address, 'transaction', quoted.body, quoted.signature);
  assert.throws(() => verifyData(member.address, 'transaction',
    {...quoted.body, fee:{...fee, maxTokens:'3'}}, quoted.signature), /signature/);
  chain.state.subnets.EDIT.active.votes[member.address] = false;
  assert.throws(() => ballot({}), /already voted/);
});
