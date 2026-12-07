// Reward-only block fixture. The first reward head is an agreed test checkpoint.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {session} from './bench.mjs';
import {BOND, DEFAULT_GENESIS, SUBSIDY, digest, fixtureKey} from './ledger.mjs';

const registered = 100;
const all = Array.from({length: registered}, (_, index) => index);
const checkpoint = {height: 1, parent: DEFAULT_GENESIS, hash: digest(['thin-block-start', DEFAULT_GENESIS])};
const hash = bytes => createHash('sha256').update(bytes).digest();

// The chain ID and serialization version are fixed by the fixture's genesis.
// 4 bytes height, 32 parent, 32 execution commitment. The execution commitment
// replaces the bare state digest; verifiers must know this fixture's encoding.
function executionCommitment(state, receipts) {
  return createHash('sha256').update('silt-thin-block-execution-v1\0')
    .update(Buffer.from(state, 'hex')).update(hash(receipts)).digest();
}

function makeBlock(previous, state, receipts) {
  const height = Buffer.alloc(4);
  height.writeUInt32BE(previous.height + 1);
  return Buffer.concat([height, Buffer.from(previous.hash, 'hex'), executionCommitment(state, receipts)]);
}

function nextHead(bytes, previous) {
  assert.equal(bytes.length, 68);
  const height = bytes.readUInt32BE(0);
  assert.equal(height, previous.height + 1, 'height mismatch');
  const parent = bytes.subarray(4, 36).toString('hex');
  assert.equal(parent, previous.hash, 'parent mismatch');
  return {height, parent, hash: hash(bytes).toString('hex')};
}

function verify(bytes, previous, ledger, archive) {
  const head = nextHead(bytes, previous);
  const receipts = readFileSync(join(archive, head.hash));
  const staged = ledger.fork();
  const payment = staged.settle(previous, receipts);
  assert.deepEqual(executionCommitment(staged.stateDigest, receipts), bytes.subarray(36), 'execution commitment mismatch');
  return {head, ledger: staged, payment};
}

const directory = mkdtempSync(join(tmpdir(), 'silt-thin-block-'));
try {
  const archive = join(directory, 'archive');
  const chain = join(directory, 'blocks');
  mkdirSync(archive);
  mkdirSync(chain);
  const producer = session(registered, DEFAULT_GENESIS);
  let producerHead = checkpoint;
  const initial = session(registered, DEFAULT_GENESIS, true).ledger;
  assert.equal(initial.count, registered);
  assert.equal(initial.locked, BOND * BigInt(registered));
  assert.equal(initial.stateDigest, producer.ledger.stateDigest);
  const summary = [];
  for (const active of [all, all.filter(index => index !== 7), all]) {
    const payment = producer.step({...producerHead, active, emitEvidence: true});
    const receipts = Buffer.from(payment.evidenceBase64, 'base64');
    const bytes = makeBlock(producerHead, producer.ledger.stateDigest, receipts);
    producerHead = nextHead(bytes, producerHead);
    writeFileSync(join(archive, producerHead.hash), receipts);
    writeFileSync(join(chain, String(producerHead.height)), bytes);
    summary.push({height: producerHead.height, accounts: payment.shareCount, blockBytes: bytes.length,
      receiptFileBytes: receipts.length, paidGrains: payment.paidGrains});
  }

  let parent = checkpoint;
  let replay = initial;
  for (const {height, accounts} of summary) {
    const bytes = readFileSync(join(chain, String(height)));
    if (height === 2) {
      const filename = join(archive, hash(bytes).toString('hex'));
      const original = readFileSync(filename);
      rmSync(filename);
      assert.throws(() => verify(bytes, parent, replay, archive), {code: 'ENOENT'});
      const corrupt = Buffer.from(original);
      corrupt[corrupt.length - 1] ^= 1;
      writeFileSync(filename, corrupt);
      assert.throws(() => verify(bytes, parent, replay, archive));
      writeFileSync(filename, original);
      const falsePayout = Buffer.from(bytes);
      executionCommitment('00'.repeat(32), original).copy(falsePayout, 36);
      writeFileSync(join(archive, hash(falsePayout).toString('hex')), original);
      assert.throws(() => verify(falsePayout, parent, replay, archive), /execution commitment mismatch/);
      const wrongParent = Buffer.from(bytes);
      wrongParent[4] ^= 1;
      assert.throws(() => verify(wrongParent, parent, replay, archive), /parent mismatch/);
    }
    const result = verify(bytes, parent, replay, archive);
    assert.equal(result.payment.paidGrains, SUBSIDY.toString());
    assert.equal(result.payment.shareCount, accounts);
    parent = result.head;
    replay = result.ledger;
  }
  assert.deepEqual(parent, producerHead);
  assert.equal(replay.totalPaid, 3n * SUBSIDY);
  assert.equal(replay.balance(fixtureKey(7).address), 2n * SUBSIDY / BigInt(registered));
  console.log(JSON.stringify({fixture: 'reward-only, no transactions or SCP certificates', sharedExecutionCommitmentBytes: 32,
    dedicatedRewardBytes: 0,
    lockedGrains: replay.locked.toString(), blocks: summary}, null, 2));
} finally {
  rmSync(directory, {recursive: true, force: true});
}
