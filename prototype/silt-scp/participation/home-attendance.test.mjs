import assert from 'node:assert/strict';
import test from 'node:test';
import {session} from './bench.mjs';
import {AttendanceView} from './home-attendance.mjs';
import {DEFAULT_GENESIS, SUBSIDY, decodeProof, digest, encodeProof, fixtureKey, signReceipt} from './ledger.mjs';

const deadline = 10;
const head = {height: 1, parent: DEFAULT_GENESIS, hash: digest('home test block')};
const receipt = (index, block = head) => signReceipt(DEFAULT_GENESIS, block, fixtureKey(index), index);

test('direct and relayed timely receipts protect the home account against an omitting proposal', () => {
  const {ledger} = session(2, DEFAULT_GENESIS);
  const dropper = new AttendanceView(ledger, head, deadline);
  const first = new AttendanceView(ledger, head, deadline);
  const relay = new AttendanceView(ledger, head, deadline);
  const other = receipt(1);
  for (const view of [dropper, first, relay]) view.receive(other, 2);
  const home = receipt(0);
  assert.equal(first.receive(home, 3), 'accepted');
  const forwarded = decodeProof(first.proof(), 2)[0];
  assert.equal(relay.receive(forwarded, deadline), 'accepted');
  assert.equal(relay.receive(home, deadline), 'duplicate');
  assert.deepEqual(dropper.indices(), [1]);
  const omission = dropper.proof();
  assert.equal(dropper.evaluate(omission).ledger.balance(fixtureKey(0).address), 0n);
  for (const honest of [first, relay]) assert.throws(() => honest.evaluate(omission), /omits timely local receipt/);
  const full = relay.proof();
  const outcomes = [first, relay, dropper].map(view => view.evaluate(full));
  assert.equal(new Set(outcomes.map(result => result.ledger.stateDigest)).size, 1);
  for (const {ledger: staged, settlement} of outcomes) {
    assert.equal(staged.balance(fixtureKey(0).address), SUBSIDY / 2n);
    assert.equal(staged.balance(fixtureKey(1).address), SUBSIDY / 2n);
    assert.equal(settlement.shareCount, 2);
  }
  assert.equal(ledger.totalPaid, 0n); // Candidate evaluation never commits actual balances.
});

test('duplicates count once; a different valid signature for the same key satisfies local inclusion', () => {
  const {ledger} = session(2, DEFAULT_GENESIS);
  const view = new AttendanceView(ledger, head, deadline);
  const original = receipt(0);
  const resigned = receipt(0);
  assert.equal(view.receive(original, 1), 'accepted');
  assert.equal(view.receive(resigned, 2), 'duplicate');
  original.signature.fill(0);
  assert.equal(view.evaluate(view.proof()).settlement.shareCount, 1);
  assert.equal(view.evaluate(encodeProof([resigned])).settlement.shareCount, 1);
  assert.throws(() => view.evaluate(encodeProof([resigned, resigned])), /unsorted|duplicate/);
});

test('unbonded, forged, wrong-head and replayed receipts never add an eligible home account', () => {
  const {ledger} = session(2, DEFAULT_GENESIS);
  const view = new AttendanceView(ledger, head, deadline);
  const invalid = receipt(0);
  invalid.signature[0] ^= 1;
  assert.throws(() => view.receive(invalid, 0));
  assert.throws(() => view.receive(receipt(2), 1), /unregistered/);
  assert.throws(() => view.receive({...receipt(0), index: '0'}, 1), /unregistered/);
  assert.throws(() => view.receive(receipt(0, {...head, hash: digest('other head')}), 2));
  assert.throws(() => view.receive({index: 0, signature: receipt(1).signature}, 2));
  assert.deepEqual(view.indices(), []);
  const good = receipt(0);
  view.receive(good, 3);
  const nextLedger = view.evaluate(view.proof()).ledger;
  assert.throws(() => new AttendanceView(nextLedger, head, deadline), /replayed/);
  const nextHead = {height: 2, parent: head.hash, hash: digest('next head')};
  const next = new AttendanceView(nextLedger, nextHead, deadline);
  assert.throws(() => next.receive(good, 1));
  assert.deepEqual(next.indices(), []);
});

test('a late check-in is absent from honest proposals; archived signatures cannot prove arrival time', () => {
  const {ledger} = session(2, DEFAULT_GENESIS);
  const views = [new AttendanceView(ledger, head, deadline), new AttendanceView(ledger, head, deadline)];
  const onTime = receipt(1);
  const late = receipt(0);
  for (const view of views) {
    assert.equal(view.receive(onTime, deadline), 'accepted');
    assert.equal(view.receive(late, deadline + 1), 'late');
    assert.throws(() => view.receive(late, deadline), /arrival tick/);
    assert.deepEqual(view.indices(), [1]);
    assert.equal(view.evaluate(view.proof()).ledger.balance(fixtureKey(0).address), 0n);
    // A dishonest proposer could insert a real late signature. Authenticity
    // alone cannot tell a receiver whether another peer saw it earlier.
    assert.equal(view.evaluate(encodeProof([late, onTime])).settlement.shareCount, 2);
  }
});
