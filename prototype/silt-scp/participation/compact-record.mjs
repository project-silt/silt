// Compact reward history experiment. Full receipts are still supplied to each live verifier.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {session} from './bench.mjs';
import {DEFAULT_GENESIS, SUBSIDY, decodeProof, digest} from './ledger.mjs';

const registered = 100;
const producer = session(registered, DEFAULT_GENESIS);
const verifier = session(registered, DEFAULT_GENESIS, true);
const accounts = Array.from({length: registered}, (_, index) => index);

// Call only after settle has checked the receipts against this head and registry.
function rewardRecord(head, receipts, count) {
  const bitmap = Buffer.alloc(Math.ceil(count / 8));
  for (const {index} of decodeProof(receipts, count)) {
    bitmap[Math.floor(index / 8)] |= 1 << (index % 8);
  }
  const context = digest(['silt-reward-record-v1', DEFAULT_GENESIS, head.height, head.parent, head.hash, count]);
  const fingerprint = createHash('sha256').update(Buffer.from(context, 'hex')).update(bitmap).update(receipts).digest();
  return Buffer.concat([bitmap, fingerprint]);
}

// A returning verifier needs the receipts from a peer or an archive to replay this record.
function audit(ledger, head, record, receipts) {
  const staged = ledger.fork();
  const settlement = staged.settle(head, receipts);
  assert.deepEqual(rewardRecord(head, receipts, staged.count), record, 'reward record mismatch');
  return {ledger: staged, settlement};
}

let replay = verifier.ledger;
let parent = DEFAULT_GENESIS;
const rounds = [];
for (let height = 1; height <= 3; height++) {
  const head = {height, parent, hash: digest(['compact reward fixture', height, parent])};
  const active = height === 2 ? accounts.filter(index => index !== 7) : accounts;
  const live = producer.step({...head, active, emitEvidence: true});
  const receipts = Buffer.from(live.evidenceBase64, 'base64');
  const record = rewardRecord(head, receipts, registered);
  assert.equal(record.length, 45);
  assert.equal(Boolean(record[0] & 128), active.includes(7));
  const wrongRoster = Buffer.from(record);
  wrongRoster[0] ^= 128;
  assert.throws(() => audit(replay, head, wrongRoster, receipts), /reward record mismatch/);
  const corrupt = Buffer.from(receipts);
  corrupt[corrupt.length - 1] ^= 1;
  assert.throws(() => audit(replay, head, record, corrupt));
  const checked = audit(replay, head, record, receipts);
  assert.equal(checked.settlement.settlementDigest, live.settlementDigest);
  assert.equal(checked.settlement.shareCount, active.length);
  assert.equal(checked.settlement.paidGrains, SUBSIDY.toString());
  rounds.push({height, signers: live.shareCount, liveReceiptBytes: receipts.length,
    retainedRewardBytes: record.length, paidGrains: live.paidGrains});
  replay = checked.ledger;
  parent = head.hash;
}
assert.equal(replay.totalPaid, 3n * SUBSIDY);
console.log(JSON.stringify({registered, rounds}, null, 2));
