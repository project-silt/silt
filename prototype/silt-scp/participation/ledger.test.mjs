import assert from 'node:assert/strict';
import test from 'node:test';
import {legacyWallet} from '../../../src/keys.mjs';
import {session} from './bench.mjs';
import {BOND, DEFAULT_GENESIS, SUBSIDY, RewardLedger, digest, encodeProof, fixtureKey, signBond, signReceipt} from './ledger.mjs';

test('a bond debits real fixture balance once and authenticates the owner', () => {
  const alice = fixtureKey(0), bob = fixtureKey(1);
  const ledger = new RewardLedger(DEFAULT_GENESIS, [[alice.address, BOND], [bob.address, BOND - 1n]]);
  const aliceBond = signBond(DEFAULT_GENESIS, alice);
  assert.throws(() => ledger.bond(alice.address, signBond(DEFAULT_GENESIS, bob)), /public key/);
  assert.throws(() => ledger.bond(bob.address, signBond(DEFAULT_GENESIS, bob)), /insufficient/);
  ledger.bond(alice.address, aliceBond);
  assert.equal(ledger.balance(alice.address), 0n);
  assert.equal(ledger.locked, BOND);
  assert.throws(() => ledger.bond(alice.address, aliceBond), /already bonded/);
});

test('a funded legacy signer cannot enter the reward registry or lock its balance', () => {
  const classic = legacyWallet();
  const ledger = new RewardLedger(DEFAULT_GENESIS, [[classic.address, BOND]]);
  const original = ledger.stateDigest;
  assert.throws(() => ledger.bond(classic.address, signBond(DEFAULT_GENESIS, classic)), /post-quantum address/);
  assert.equal(ledger.count, 0);
  assert.equal(ledger.locked, 0n);
  assert.equal(ledger.balance(classic.address), BOND);
  assert.equal(ledger.stateDigest, original);
});

test('settlement conservation, missed head, exact rounding, independence and replay rejection', () => {
  const count = 7, keys = Array.from({length: count}, (_, i) => fixtureKey(i));
  const {ledger, step} = session(count, DEFAULT_GENESIS);
  const head = {height: 1, parent: DEFAULT_GENESIS, hash: digest('test head 1')};
  const independent = ledger.fork();
  const a = step({...head, active: [3, 2, 1], emitEvidence: true});
  assert.equal(a.shareCount, 3);
  assert.equal(a.extraGrainRecipients, 1);
  assert.equal(ledger.balance(keys[0].address), 0n);
  assert.equal(ledger.balance(keys[1].address), 83_333_334n);
  assert.equal(ledger.balance(keys[2].address), 83_333_333n);
  assert.equal(ledger.balance(keys[3].address), 83_333_333n);
  assert.equal(independent.totalPaid, 0n);
  const proof = Buffer.from(a.evidenceBase64, 'base64');
  assert.equal(independent.settle(head, proof).settlementDigest, ledger.stateDigest);
  assert.throws(() => ledger.settle(head, proof), /replayed/);
  const next = {height: 2, parent: head.hash, hash: digest('test head 2')};
  assert.throws(() => ledger.settle(next, proof), /signature/);
  assert.throws(() => step({...next, parent: DEFAULT_GENESIS}), /parent mismatch/);
  assert.throws(() => step({...next, active: []}), /no eligible/);
  assert.equal(ledger.totalPaid, SUBSIDY);
  step(next);
  assert.equal(ledger.totalPaid, 2n * SUBSIDY);
  assert.equal(keys.reduce((sum, key) => sum + ledger.balance(key.address), 0n), 2n * SUBSIDY);
  assert.equal(independent.totalPaid, SUBSIDY);
});

test('malformed, duplicate, unbonded, tampered, wrong-head and wrong-chain receipts have zero effect', () => {
  const {ledger} = session(2, DEFAULT_GENESIS);
  const key = fixtureKey(1), other = fixtureKey(3);
  const head = {height: 1, parent: DEFAULT_GENESIS, hash: digest('test head')};
  const ok = signReceipt(DEFAULT_GENESIS, head, key, 1);
  const bad = Buffer.from(ok.signature); bad[100] ^= 1;
  const attempts = [
    Buffer.alloc(3), Buffer.concat([encodeProof([ok]), Buffer.from([0])]), encodeProof([ok, ok]),
    encodeProof([{index: 2, signature: ok.signature}]), encodeProof([{index: 1, signature: bad}]),
    encodeProof([signReceipt(DEFAULT_GENESIS, head, other, 1)]),
    encodeProof([signReceipt(digest('different chain'), head, key, 1)]),
    encodeProof([signReceipt(DEFAULT_GENESIS, {...head, hash: digest('different head')}, key, 1)])
  ];
  const before = ledger.stateDigest;
  for (const proof of attempts) {
    assert.throws(() => ledger.settle(head, proof));
    assert.equal(ledger.totalPaid, 0n);
    assert.equal(ledger.stateDigest, before);
  }
  assert.equal(ledger.settle(head, encodeProof([ok])).paidGrains, SUBSIDY.toString());
});

test('proof supplied to a fresh verify-only process reproduces the same ledger', () => {
  const sign = session(2, DEFAULT_GENESIS);
  const verify = session(2, DEFAULT_GENESIS, true);
  const head = {height: 1, hash: digest('common head')};
  const receipt = sign.step({...head, emitEvidence: true});
  assert.throws(() => verify.step(head), /requires evidence/);
  const independent = verify.step({...head, evidenceBase64: receipt.evidenceBase64});
  assert.equal(receipt.settlementDigest, independent.settlementDigest);
});
