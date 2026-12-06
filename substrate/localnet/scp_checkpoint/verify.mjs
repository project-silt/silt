// Independent reader for the private prototype's fixed, seven-validator rehearsal.
import assert from 'node:assert/strict';
import {createPublicKey, verify} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {pathToFileURL} from 'node:url';

const validators = ['founder', 'v1', 'v2', 'v3', 'v4', 'v5', 'v6'];
const context = Buffer.from('silt-scp-prototype/consensus-envelope/v1');
const mlDsa65SpkiPrefix = Buffer.from('308207b2300b0609608648016503040312038207a100', 'hex');

export function verifyCertificate(anchor, certificate) {
  assert.equal(anchor.network, 'silt-scp-private-rehearsal');
  assert.match(anchor.session, /^[0-9a-f]{64}$/);
  assert.ok(Number.isSafeInteger(anchor.slot) && anchor.slot > 0);
  assert.match(anchor.value, /^[0-9a-f]{64}$/);
  assert.equal(certificate.slot, anchor.slot, 'unexpected slot');
  assert.equal(certificate.value, anchor.value, 'unexpected candidate');
  assert.deepEqual(Object.keys(anchor.publicKeys).sort(), validators);
  const publicKeys = new Map();
  const uniqueKeys = new Set();
  for (const id of validators) {
    const raw = Buffer.from(anchor.publicKeys[id], 'base64');
    assert.equal(raw.length, 1952, 'expected an ML-DSA-65 public key');
    assert.equal(raw.toString('base64'), anchor.publicKeys[id]);
    assert.ok(!uniqueKeys.has(anchor.publicKeys[id]), 'validator identities share one key');
    uniqueKeys.add(anchor.publicKeys[id]);
    publicKeys.set(id, createPublicKey({key: Buffer.concat([mlDsa65SpkiPrefix, raw]), format: 'der', type: 'spki'}));
  }
  assert.ok(Array.isArray(certificate.envelopes) &&
    certificate.envelopes.length >= 5 && certificate.envelopes.length <= 7, 'five distinct votes required');
  const signedBy = new Set();
  for (const envelope of certificate.envelopes) {
    const wire = Buffer.from(envelope.statement, 'base64');
    const signature = Buffer.from(envelope.signature, 'base64');
    assert.ok(wire.length <= 4096 && signature.length === 3309, 'invalid envelope size');
    const body = JSON.parse(wire);
    assert.deepEqual(wire, Buffer.from(JSON.stringify(body)), 'unexpected statement encoding');
    assert.deepEqual(Object.keys(body), ['network','session','slot','sender','quorum','phase','topic']);
    const id = body.sender;
    assert.ok(publicKeys.has(id) && !signedBy.has(id), 'unknown or repeated signer');
    assert.equal(body.network, anchor.network, 'wrong network');
    assert.equal(body.session, anchor.session, 'wrong session');
    assert.equal(body.slot, anchor.slot, 'wrong signed slot');
    assert.equal(body.phase, 'externalize', 'EXTERNALIZE required');
    assert.deepEqual(body.quorum, {threshold: 4, members: validators.filter(v => v !== id).map(node_id => ({node_id}))});
    assert.deepEqual(Object.keys(body.topic), ['C','HN']);
    assert.deepEqual(Object.keys(body.topic.C), ['N','X']);
    assert.equal(body.topic.C.X, anchor.value, 'wrong signed candidate');
    assert.ok(Number.isSafeInteger(body.topic.C.N) && body.topic.C.N > 0 &&
      Number.isSafeInteger(body.topic.HN) && body.topic.HN >= body.topic.C.N, 'invalid commit interval');
    assert.ok(verify(null, wire, {key: publicKeys.get(id), context}, signature), 'invalid ML-DSA-65 signature');
    signedBy.add(id);
  }
  return {slot: anchor.slot, value: anchor.value, signedBy: [...signedBy].sort()};
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [anchor, certificate] = process.argv.slice(2);
  if (!anchor || !certificate) throw new Error('usage: node verify.mjs TRUST.json CERTIFICATE.json');
  console.log(JSON.stringify(verifyCertificate(JSON.parse(readFileSync(anchor)), JSON.parse(readFileSync(certificate)))));
}
