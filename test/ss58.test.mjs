import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import test from 'node:test';
import { address } from '../src/common.mjs';
import { legacyWallet, publicAddress, signData, verifyData, wallet } from '../src/keys.mjs';
import { decodeSs58, encodeSs58 } from '../src/ss58.mjs';

test('generic SS58 AccountId32 matches the Substrate Alice reference and rejects corrupted addresses', () => {
  const alice = '5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY';
  const id = Buffer.from('d43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d', 'hex');
  assert.equal(encodeSs58(id), alice);
  assert.deepEqual(decodeSs58(alice), id);
  for (const byte of [0, 1, 127, 255]) {
    const sample = Buffer.alloc(32, byte);
    assert.deepEqual(decodeSs58(encodeSs58(sample)), sample);
  }
  for (const invalid of [alice.slice(1), '1' + alice, alice.slice(0, -1) + 'Z', alice.slice(0, -1) + '0',
    '12bzRJfh7arnnfPPUZHeJUaE62QLEwhK48QnH9LXeK2m1iZU']) assert.throws(() => decodeSs58(invalid));
  assert.throws(() => encodeSs58(Buffer.alloc(33)));
});

test('v9 account IDs commit to the ML-DSA key across transaction, vote and receipt signatures', () => {
  const alice = wallet(9), bob = wallet(9);
  assert.equal(publicAddress(alice.privateKey, 9), alice.address);
  assert.equal(address(alice.address, 9), alice.address);
  assert.throws(() => address(alice.address, 8));
  assert.throws(() => address(publicAddress(alice.privateKey, 8), 9));
  assert.throws(() => publicAddress(legacyWallet().privateKey, 9));
  for (const purpose of ['transaction', 'block-vote', 'service-acceptance-v1', 'service-delivery']) {
    const auth = signData(alice.privateKey, purpose, 'payload');
    const accountId = createHash('sha384').update('silt-ml-dsa-65-account-v9\0')
      .update(Buffer.from(auth.publicKey, 'hex')).digest().subarray(0, 32);
    assert.deepEqual(decodeSs58(alice.address), accountId);
    verifyData(alice.address, purpose, 'payload', auth);
    assert.throws(() => verifyData(bob.address, purpose, 'payload', auth), /public key/);
    assert.throws(() => verifyData(alice.address, purpose, 'other', auth), /signature/);
  }
});
