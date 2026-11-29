import assert from 'node:assert/strict';
import test from 'node:test';
import { advancePowWindow, initialPowWindow, minePow, verifyPow } from '../src/pow.mjs';

const template = {chain: 'ab'.repeat(48), parent: 'cd'.repeat(48), height: 5, slot: 32, kind: 'pow',
  miner: 'pq5_' + '03'.repeat(48), transactions: [{amount: '17', tag: 'unit vector'}]};

test('SHA-384 work matches an independently computed header and uint64 nonce vector', () => {
  // Python hashlib with sorted compact JSON gives work hash
  // 003679af58d5f8783623a2be5993bd1f3e52a3017670d736e3ba9bd22f973061b1ec03955b68db69073a9eac55d2498c.
  const sealed = minePow(template, 512n, {maxAttempts: 312});
  assert.equal(sealed.nonce, '311');
  assert.deepEqual(sealed.transactions, template.transactions);
  assert.notEqual(sealed.transactions, template.transactions);
  assert.equal(verifyPow(sealed, 512n), 512n);
  assert.equal(verifyPow(sealed, 1024n), 1024n);
  assert.throws(() => verifyPow(sealed, 2048n), /insufficient proof/);
  assert.throws(() => minePow(template, 512n, {maxAttempts: 311}), /exhausted/);
  assert.equal(minePow(template, 512n, {startNonce: 311n, maxAttempts: 1}).nonce, '311');
  assert.equal(minePow(sealed, 512n, {maxAttempts: 1}).nonce, '311');
});

test('the work binds every field of the proposal including the recipient and transactions', () => {
  const block = {...template, nonce: '311'};
  for (const change of [{chain: 'ef'.repeat(48)}, {parent: 'ef'.repeat(48)}, {height: 6}, {slot: 33},
    {miner: 'pq5_' + '04'.repeat(48)}, {transactions: []}, {nonce: '310'}]) {
    assert.throws(() => verifyPow({...block, ...change}, 512n), /insufficient proof/);
  }
  assert.throws(() => verifyPow({...block, kind: 'pos'}, 512n), /expected mining block/);
  assert.throws(() => verifyPow({...block, signers: []}, 512n), /fields/);
  assert.throws(() => verifyPow({...block, miner: '00'.repeat(32)}, 512n), /post-quantum/);
  assert.throws(() => verifyPow({...block, parent: '00'.repeat(32)}, 512n), /parent/);
  assert.throws(() => verifyPow({...block, height: 1.5}, 512n), /height/);
  assert.throws(() => verifyPow({...block, transactions: null}, 512n), /transactions/);
});

test('mining and verification reject noncanonical nonces and difficulty outside the hash space', () => {
  const max = (1n << 64n) - 1n;
  const block = minePow(template, 1n, {startNonce: max, maxAttempts: 1});
  assert.equal(block.nonce, String(max));
  assert.equal(verifyPow(block, 1n), 1n);
  for (const nonce of ['01', '-1', '+7', '3.0', String(max + 1n), 1]) {
    assert.throws(() => verifyPow({...block, nonce}, 1n), /nonce/);
  }
  for (const difficulty of [0, 1, 0n, -1n, 1n + (1n << 384n)]) {
    assert.throws(() => verifyPow(block, difficulty), /difficulty/);
  }
  assert.throws(() => minePow(template, 1n, {maxAttempts: 0}), /budget/);
  assert.throws(() => minePow(template, 1n, {startNonce: max + 1n}), /starting/);
  assert.throws(() => minePow(template, 1n << 384n, {startNonce: max, maxAttempts: 5}), /exhausted/);
});

test('retarget changes only the next window and measures elapsed slots against target inter-block time', () => {
  const genesis = initialPowWindow(256n, 10);
  const first = advancePowWindow(genesis, 20, 10, 2);
  assert.deepEqual(first, {difficulty: 256n, startSlot: 10, blocks: 1});
  assert.equal(genesis.blocks, 0);
  assert.deepEqual(advancePowWindow(first, 30, 10, 2), {difficulty: 256n, startSlot: 30, blocks: 0});
  assert.equal(advancePowWindow(first, 60, 10, 2).difficulty, 102n);
  assert.equal(advancePowWindow(genesis, 11, 10, 1).difficulty, 1024n);
  assert.equal(advancePowWindow(genesis, 1000, 10, 1).difficulty, 64n);
  assert.equal(advancePowWindow(initialPowWindow(7n), 1000, 1, 1).difficulty, 2n);
  assert.equal(advancePowWindow(initialPowWindow(1n), 1000, 1, 1).difficulty, 1n);
  assert.equal(advancePowWindow(initialPowWindow(1n << 384n), 1, 10, 1).difficulty, 1n << 384n);
  assert.throws(() => initialPowWindow(1n, -1), /start slot/);
  assert.throws(() => advancePowWindow(first, 10, 10, 2), /window/);
  assert.throws(() => advancePowWindow(first, 20, 0, 2), /retarget/);
});
