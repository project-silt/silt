import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {verifyCertificate} from './verify.mjs';

const [anchor, certificate] = process.argv.slice(2).map(file => JSON.parse(readFileSync(file)));
const accepted = verifyCertificate(anchor, certificate);
const rejected = [];
function mustReject(name, change, reason) {
  const trust = structuredClone(anchor);
  const received = structuredClone(certificate);
  change(trust, received);
  assert.throws(() => verifyCertificate(trust, received), reason);
  rejected.push(name);
}
function editFirst(doc, edit) {
  const original = JSON.parse(Buffer.from(doc.envelopes[0].statement, 'base64'));
  edit(original);
  doc.envelopes[0].statement = Buffer.from(JSON.stringify(original)).toString('base64');
}
mustReject('four genuine votes', (_t, c) => { c.envelopes.length = 4; }, /five distinct/);
mustReject('repeated vote', (_t, c) => { c.envelopes[4] = c.envelopes[0]; }, /repeated signer/);
mustReject('different pinned session', t => { t.session = '0'.repeat(64); }, /wrong session/);
mustReject('different pinned slot', t => { ++t.slot; }, /unexpected slot/);
mustReject('different pinned value', t => { t.value = '0'.repeat(64); }, /unexpected candidate/);
mustReject('substituted validator keys', t => {
  [t.publicKeys.v1, t.publicKeys.v2] = [t.publicKeys.v2, t.publicKeys.v1];
}, /invalid ML-DSA/);
mustReject('one key at two roster positions', t => { t.publicKeys.v2 = t.publicKeys.v1; }, /share one key/);
mustReject('different signed network', (_t, c) => editFirst(c, s => { s.network = 'other'; }), /wrong network/);
mustReject('earlier phase', (_t, c) => editFirst(c, s => { s.phase = 'confirm'; }), /EXTERNALIZE/);
mustReject('different quorum threshold', (_t, c) => editFirst(c, s => { ++s.quorum.threshold; }), /deep-equal/);
mustReject('different signed candidate', (_t, c) => editFirst(c, s => { s.topic.C.X = '0'.repeat(64); }), /wrong signed candidate/);
mustReject('altered signature', (_t, c) => {
  const signature = Buffer.from(c.envelopes[0].signature, 'base64');
  signature[0] ^= 1;
  c.envelopes[0].signature = signature.toString('base64');
}, /invalid ML-DSA/);
console.log(JSON.stringify({accepted, rejected}));
