// Fixed-registry, single-phase vote encoding experiment. This fixture uses its
// own signed statement and does not implement SCP quorum or ballot verification.
import assert from 'node:assert/strict';
import {signData, verifyData} from '../../../src/keys.mjs';
import {DEFAULT_GENESIS, digest, fixtureKey, signBond} from './ledger.mjs';

const domain = 'silt-scp-compact-vote-fixture-v1';
const signatureBytes = 3309;
const quorum = 4;
const keys = Array.from({length: 5}, (_, i) => fixtureKey(i));
function member(key) {
  const bond = signBond(DEFAULT_GENESIS, key);
  return {address: key.address, publicKey: bond.publicKey};
}
const registry = keys.map(member);
function statement(members, head) {
  return {
    genesis: DEFAULT_GENESIS, height: 42, phase: 'commit', head,
    registry: digest([quorum, members.map(member => member.publicKey)])
  };
}

// Exact SCALE byte-vector length prefixes for the ranges in this fixture.
function scaleLength(length) {
  assert.ok(length >= 0 && length < 16384);
  if (length < 64) return Buffer.from([length * 4]);
  const prefix = Buffer.alloc(2);
  prefix.writeUInt16LE(length * 4 + 1);
  return prefix;
}

function legacy(votes) {
  const parts = [scaleLength(votes.length)];
  for (const {publicKey, signature} of votes) {
    for (const hex of [publicKey, signature]) {
      const bytes = Buffer.from(hex, 'hex');
      parts.push(scaleLength(bytes.length), bytes);
    }
  }
  return Buffer.concat(parts);
}

function compact(indices, votes) {
  const mask = Buffer.alloc(1);
  const parts = [mask];
  for (const index of indices) {
    mask[0] |= 1 << index;
    parts.push(Buffer.from(votes[index].signature, 'hex'));
  }
  return Buffer.concat(parts);
}

function unpack(bytes, members, head) {
  assert.ok(bytes.length >= 1 && bytes[0] >>> members.length === 0, 'invalid bitmap');
  const signers = members.filter((_, index) => bytes[0] & (1 << index));
  assert.ok(signers.length >= quorum, 'insufficient signatures for this fixture');
  assert.equal(bytes.length, 1 + signers.length * signatureBytes);
  const signed = statement(members, head);
  return signers.map(({address, publicKey}, order) => {
    const start = 1 + order * signatureBytes;
    const vote = {publicKey, signature: bytes.subarray(start, start + signatureBytes).toString('hex')};
    verifyData(address, domain, signed, vote);
    return vote;
  });
}

const head = digest('example finalized block');
const all = keys.map((key, index) => {
  const vote = signData(key.privateKey, domain, statement(registry, head));
  assert.equal(vote.publicKey, registry[index].publicKey);
  return vote;
});
const wrongRegistry = [...registry.slice(0, 4), member(fixtureKey(5))];
const results = [];
for (let absent = 0; absent < keys.length; absent++) {
  const active = keys.map((_, i) => i).filter(i => i !== absent);
  const votes = active.map(i => all[i]);
  const packed = compact(active, all);
  const before = legacy(votes);
  assert.deepEqual(unpack(packed, registry, head), votes);
  assert.equal(before.length, 21061);
  assert.equal(packed.length, 13237);
  assert.throws(() => unpack(packed, registry, digest('different finalized block')));
  assert.throws(() => unpack(packed, wrongRegistry, head));
  const damaged = Buffer.from(packed);
  damaged[1] ^= 1;
  assert.throws(() => unpack(damaged, registry, head));
  results.push({absent, legacyBytes: before.length, compactBytes: packed.length, savedBytes: before.length - packed.length});
}
assert.throws(() => unpack(compact([0, 1, 2], all), registry, head), /insufficient/);
console.log(JSON.stringify({phase: 'one common test statement', registered: keys.length, quorum, results}, null, 2));
