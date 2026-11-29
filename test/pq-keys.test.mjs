import assert from 'node:assert/strict';
import { createHash, createPublicKey, verify } from 'node:crypto';
import test from 'node:test';
import { address, canonical, digest, protocolDigest } from '../src/common.mjs';
import { enrollValidator, enrollmentContext, verifiedBonds } from '../src/genesis.mjs';
import { legacyWallet, publicAddress, signData, transaction, verifyData, wallet } from '../src/keys.mjs';

test('new wallets produce compact ML-DSA-65 addresses and interoperable FIPS 204 signatures', () => {
  const owner = wallet();
  const payload = {units: '7', recipient: 'test'};
  const auth = signData(owner.privateKey, 'transaction', payload);
  assert.equal(owner.privateKey.asymmetricKeyType, 'ml-dsa-65');
  assert.deepEqual(Object.keys(auth).sort(), ['publicKey', 'signature']);
  assert.match(auth.publicKey, /^[0-9a-f]{3904}$/);
  assert.match(auth.signature, /^[0-9a-f]{6618}$/);
  const expected = createHash('sha384').update('silt-ml-dsa-65-account-v5\0')
    .update(Buffer.from(auth.publicKey, 'hex')).digest('hex');
  assert.equal(owner.address, 'pq5_' + expected);
  assert.equal(publicAddress(owner.privateKey), owner.address);
  assert.equal(address(owner.address, 5), owner.address);
  const message = Buffer.from(canonical(['silt-protocol', 5, 'transaction', payload]));
  assert.equal(verify(null, message, createPublicKey(owner.privateKey), Buffer.from(auth.signature, 'hex')), true);
  verifyData(owner.address, 'transaction', {recipient: 'test', units: '7'}, auth);
});

test('PQ authorizations bind account, payload and purpose across all signing paths', () => {
  const alice = wallet(), bob = wallet();
  const purposes = ['genesis-enrollment-v5', 'transaction', 'block-vote', 'service-acceptance-v1', 'service-delivery'];
  const data = {value: 'demo'};
  for (const purpose of purposes) {
    const auth = signData(alice.privateKey, purpose, data);
    verifyData(alice.address, purpose, data, auth);
    assert.throws(() => verifyData(bob.address, purpose, data, auth), /public key/);
    assert.throws(() => verifyData(alice.address, purpose, {value: 'changed'}, auth), /signature/);
    assert.throws(() => verifyData(alice.address, purpose + '-other', data, auth), /signature/);
  }
  const tx = transaction(alice.privateKey, 'a'.repeat(96), 1, {type: 'transfer'});
  verifyData(tx.body.actor, 'transaction', tx.body, tx.signature);
  assert.throws(() => verifyData(tx.body.actor, 'transaction', {...tx.body, chain: 'b'.repeat(96)}, tx.signature));
});

test('v5 rejects ambiguous encodings, altered keys, malformed signatures and classical authorizations', () => {
  const owner = wallet(), old = legacyWallet(), data = 'test data';
  const auth = signData(owner.privateKey, 'transaction', data);
  const legacy = signData(old.privateKey, 'transaction', data);
  const swapFirstByte = hex => (hex.startsWith('00') ? '01' : '00') + hex.slice(2);
  for (const malformed of [
    null, legacy, {}, {...auth, extra: 0}, {...auth, publicKey: auth.publicKey.slice(2)},
    {...auth, publicKey: swapFirstByte(auth.publicKey)}, {...auth, publicKey: 'G' + auth.publicKey.slice(1)},
    {...auth, signature: auth.signature.slice(2)}, {...auth, signature: swapFirstByte(auth.signature)},
    {...auth, signature: auth.signature + '00'}, {...auth, signature: 'Z' + auth.signature.slice(1)},
  ]) assert.throws(() => verifyData(owner.address, 'transaction', data, malformed));
  verifyData(old.address, 'transaction', data, legacy);
  assert.throws(() => verifyData(old.address, 'transaction', data, auth));
  assert.throws(() => address(old.address, 5), /post-quantum/);
  assert.throws(() => address(owner.address, 4), /32-byte/);
  for (const version of [6, 7, 8]) {
    assert.equal(address(owner.address, version), owner.address);
    assert.throws(() => address(old.address, version), /post-quantum/);
  }
  assert.throws(() => address(old.address, 9), /SS58/);
  assert.throws(() => address(old.address, 10), /unknown address protocol/);
  assert.throws(() => address('pq5_' + 'A'.repeat(96), 5));
  assert.throws(() => address('pq5_' + '0'.repeat(95), 5));
});

test('PQ genesis enrollment binds the signed manifest and requires PQ validator and allocation addresses', () => {
  const pq = wallet(), legacy = legacyWallet();
  const manifest = {network: 'pq-test', startTime: 1, config: {protocol: 5},
    allocations: [{owner: pq.address, amount: '1000'}]};
  const context = enrollmentContext(manifest);
  assert.equal(context.length, 96);
  const bond = enrollValidator(pq.privateKey, context, '100');
  assert.deepEqual(verifiedBonds({...manifest, bonds: [bond]}), [{validator: pq.address, amount: '100'}]);
  assert.throws(() => enrollValidator(legacy.privateKey, context, '100'), /post-quantum/);
  assert.throws(() => verifiedBonds({...manifest, startTime: 2, bonds: [bond]}), /signature/);
  assert.throws(() => verifiedBonds({...manifest, bonds: [{...bond, amount: '99'}]}), /signature/);
  assert.throws(() => verifiedBonds({...manifest, bonds: [{...bond, validator: legacy.address}]}), /post-quantum/);
  assert.throws(() => enrollmentContext({...manifest, allocations: [{owner: legacy.address, amount: '5'}]}), /post-quantum/);
  const oldContext = enrollmentContext({...manifest, config: {protocol: 4},
    allocations: [{owner: legacy.address, amount: '1000'}]});
  assert.equal(oldContext.length, 64);
  assert.throws(() => enrollValidator(pq.privateKey, oldContext, '100'), /32-byte/);
  for (const oldVersion of [undefined, 1, 2, 3, 4]) assert.equal(protocolDigest(oldVersion, manifest), digest(manifest));
  assert.throws(() => protocolDigest(10, manifest), /unsupported protocol/);
  for (const version of [5, 6, 7, 8, 9]) {
    assert.equal(protocolDigest(version, manifest), createHash('sha384').update(canonical(manifest)).digest('hex'));
  }
});
