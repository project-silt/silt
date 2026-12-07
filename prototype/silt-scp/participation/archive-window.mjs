// Archival experiment for the fixed 100-account fixture, run with Node.js 26.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {session} from './bench.mjs';
import {DEFAULT_GENESIS, SUBSIDY, decodeProof, digest} from './ledger.mjs';

const size = 100;
const accounts = Array.from({length: size}, (_, i) => i);
const width = Math.ceil(size / 8);
const everyone = bitmap(accounts);

function bitmap(indices) {
  const bytes = Buffer.alloc(width);
  for (const i of indices) bytes[i >> 3] |= 1 << (i % 8);
  return bytes;
}

// Each chunk starts with a four-byte start height and a mode/count byte. Rows
// start from "everyone present" in sparse mode, independently of prior chunks.
function encode(start, rows) {
  assert.ok(rows.length >= 1 && rows.length <= 64);
  const dense = Buffer.concat(rows);
  const changes = [];
  let prior = everyone;
  for (const [offset, row] of rows.entries()) {
    for (const account of accounts) {
      if ((row[account >> 3] ^ prior[account >> 3]) & (1 << (account % 8))) {
        changes.push(offset, account);
      }
    }
    prior = row;
  }
  // Sparse pairs end with 255, outside the valid block-offset range.
  const options = [[1, Buffer.from([...changes, 255])], [2, dense]];
  if (rows.every(row => row.equals(rows[0]))) {
    options.push(rows[0].equals(everyone) ? [0, Buffer.alloc(0)] : [3, rows[0]]);
  }
  const [mode, payload] = options.sort((a, b) => a[1].length - b[1].length || a[0] - b[0])[0];
  const header = Buffer.alloc(5);
  header.writeUInt32BE(start);
  header[4] = (mode << 6) | (rows.length - 1);
  return Buffer.concat([header, payload]);
}

function decode(bytes) {
  assert.ok(bytes.length >= 5);
  const count = (bytes[4] & 63) + 1;
  const mode = bytes[4] >> 6;
  const rows = Array.from({length: count}, () => Buffer.from(everyone));
  if (mode === 0) {
    assert.equal(bytes.length, 5);
  } else if (mode === 1) {
    assert.equal(bytes.length % 2, 0);
    assert.equal(bytes.at(-1), 255);
    let cursor = 5;
    let prior = everyone;
    for (const [offset, row] of rows.entries()) {
      prior.copy(row);
      while (bytes[cursor] === offset) {
        const i = bytes[cursor + 1];
        assert.ok(i < size);
        row[i >> 3] ^= 1 << (i % 8);
        cursor += 2;
      }
      prior = row;
    }
    assert.equal(cursor, bytes.length - 1);
  } else {
    assert.equal(bytes.length, 5 + width * (mode === 2 ? count : 1));
    for (const [offset, row] of rows.entries()) {
      const position = 5 + (mode === 2 ? offset * width : 0);
      bytes.copy(row, 0, position, position + width);
      assert.equal(row.at(-1) & 0xf0, 0); // No bits for accounts 100–103.
    }
  }
  assert.ok(bytes.equals(encode(bytes.readUInt32BE(), rows)), 'noncanonical chunk');
  return rows;
}

function seal(startState, encoding, blocks) {
  const hash = createHash('sha256').update('silt-archive-v1').update(Buffer.from(DEFAULT_GENESIS, 'hex'));
  hash.update(Buffer.from(startState, 'hex')).update(encoding);
  for (const {head, proof} of blocks) {
    hash.update(Buffer.from(digest([head.height, head.parent, head.hash]), 'hex'));
    hash.update(createHash('sha256').update(proof).digest());
  }
  return hash.digest();
}

function receiptRow(proof) {
  return bitmap(decodeProof(proof, size).map(receipt => receipt.index));
}

function audit(checkpoint, archive, expectedSeal, blocks) {
  assert.ok(archive.length >= 37);
  const encoding = archive.subarray(0, -32);
  const storedSeal = archive.subarray(-32);
  assert.ok(storedSeal.equals(expectedSeal), 'unexpected anchor');
  assert.ok(seal(checkpoint.stateDigest, encoding, blocks).equals(storedSeal), 'different transcript');
  const rows = decode(encoding);
  assert.equal(rows.length, blocks.length);
  const start = encoding.readUInt32BE();
  const ledger = checkpoint.fork();
  for (const [i, {head, proof}] of blocks.entries()) {
    assert.equal(head.height, start + i);
    assert.equal(ledger.settle(head, proof).paidGrains, SUBSIDY.toString());
    assert.ok(rows[i].equals(receiptRow(proof)), 'different attendance');
  }
  return ledger;
}

function run(label, producer, count, select) {
  const checkpoint = producer.ledger.fork();
  const start = Number(checkpoint.totalPaid / SUBSIDY) + 1;
  let parent = checkpoint.lastHash ?? DEFAULT_GENESIS;
  const blocks = [];
  const expectedRows = [];
  for (let i = 0; i < count; i++) {
    const height = start + i;
    const head = {height, parent, hash: digest([label, height, parent])};
    const active = select(i);
    const settled = producer.step({...head, active, emitEvidence: true});
    assert.equal(settled.shareCount, active.length);
    assert.equal(settled.paidGrains, SUBSIDY.toString());
    blocks.push({head, proof: Buffer.from(settled.evidenceBase64, 'base64')});
    expectedRows.push(bitmap(active));
    parent = head.hash;
  }
  const encoding = encode(start, blocks.map(({proof}) => receiptRow(proof)));
  const reconstructed = decode(encoding);
  assert.deepEqual(reconstructed, expectedRows);
  // A deployed verifier would obtain this anchor from authenticated chain history.
  const expectedSeal = seal(checkpoint.stateDigest, encoding, blocks);
  const archive = Buffer.concat([encoding, expectedSeal]);
  const replay = audit(checkpoint, archive, expectedSeal, blocks);
  assert.equal(replay.stateDigest, producer.ledger.stateDigest);
  assert.equal(replay.totalPaid - checkpoint.totalPaid, BigInt(count) * SUBSIDY);
  const first = blocks[0];
  const damaged = Buffer.from(first.proof);
  damaged[damaged.length - 1] ^= 1;
  const altered = Buffer.from(archive);
  altered[4] ^= 1;
  assert.throws(() => audit(checkpoint, altered, expectedSeal, blocks));
  const falseRows = reconstructed.map(row => Buffer.from(row));
  falseRows[0][0] ^= 1;
  const falseEncoding = encode(start, falseRows);
  const falseSeal = seal(checkpoint.stateDigest, falseEncoding, blocks);
  assert.throws(() => audit(checkpoint, Buffer.concat([falseEncoding, falseSeal]), falseSeal, blocks), /different attendance/);
  assert.throws(() => audit(checkpoint, archive, expectedSeal, blocks.slice(1)));
  assert.throws(() => audit(checkpoint, archive, expectedSeal,
    [{head: {...first.head, height: start + 1}, proof: first.proof}, ...blocks.slice(1)]));
  assert.throws(() => audit(checkpoint, archive, expectedSeal, [{head: first.head, proof: damaged}, ...blocks.slice(1)]));
  assert.throws(() => audit(checkpoint, archive, expectedSeal,
    [{...first, proof: blocks[1].proof}, {...blocks[1], proof: first.proof}, ...blocks.slice(2)]));
  return {scenario: label, firstHeight: start, blocks: count, mode: ['all', 'changes', 'bitmap', 'constant'][encoding[4] >> 6],
    headerBytes: 5, attendanceBytes: encoding.length - 5, sealBytes: 32, archiveBytes: archive.length,
    bytesPerBlock: archive.length / count, liveReceiptBytes: blocks.reduce((sum, b) => sum + b.proof.length, 0),
    subsidyPaidGrains: (replay.totalPaid - checkpoint.totalPaid).toString()};
}

const stable = session(size, DEFAULT_GENESIS);
const example = [
  run('all present', stable, 64, () => accounts),
  run('partial window', stable, 3, () => accounts),
  run('one signer misses one block', session(size, DEFAULT_GENESIS), 64, i =>
    i === 31 ? accounts.filter(a => a !== 7) : accounts),
  run('alternating halves', session(size, DEFAULT_GENESIS), 64, i =>
    accounts.filter(a => a % 2 === i % 2)),
];
console.log(JSON.stringify(example, null, 2));
