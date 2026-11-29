import assert from 'node:assert/strict';
import test from 'node:test';
import { credit, protocolDigest } from '../src/common.mjs';
import { legacyWallet, signData, verifyData, wallet } from '../src/keys.mjs';
import {
  acceptServiceOutput, applyService, authorizeDelivery, createDeliverySession, fulfillServiceOrder,
  getServiceOffer, initServices, serviceOrderId,
} from '../src/services.mjs';
import { contentHash, protocolContentHash } from '../src/work.mjs';

for (const protocol of [5, 9]) test('v' + protocol + ' service receipts and delivery verify a purchaser ML-DSA signature', () => {
  const provider = wallet(protocol), buyer = wallet(protocol), stranger = wallet(protocol), legacy = legacyWallet();
  const state = {chain: protocolDigest(protocol, ['local-service-test']), protocol, height: 1,
    subnets: {VEC: {}}, config: {txFee: 1}, balances: {}, nonces: {}};
  const chain = {id: state.chain, protocol, state, nonce: () => 1};
  initServices(state);
  credit(state, buyer.address, 'VEC', 1n);
  const publish = {type: 'publishService', service: 'single', subnet: 'VEC', terms: 'One response',
    endpoint: 'local:single', unitPrice: '1', deliveryBlocks: 4, sponsorFees: 0, settlement: 'buyerReceipt'};
  applyService(state, provider.address, publish, 1);
  const offer = getServiceOffer(state, 'VEC', provider.address, 'single');
  const id = serviceOrderId(chain.id, buyer.address, 1, offer.hash);
  assert.equal(offer.hash.length, 96);
  assert.equal(id.length, 96);
  assert.throws(() => serviceOrderId(chain.id, legacy.address, 1, offer.hash));
  const inputs = ['request'], outputs = ['response'];
  const request = {type: 'buyService', subnet: 'VEC', provider: provider.address, service: 'single',
    offerHash: offer.hash, requests: inputs.map(body => protocolContentHash(protocol, body)), sponsored: false};
  assert.throws(() => applyService(state, buyer.address, {...request, requests: inputs.map(contentHash)}, 2), /digest/);
  applyService(state, buyer.address, request, 2);
  state.height = 2;
  const acceptance = acceptServiceOutput(chain, buyer.privateKey, id, inputs, outputs);
  const tx = fulfillServiceOrder(chain, provider.privateKey, id, outputs, acceptance);
  verifyData(provider.address, 'transaction', tx.body, tx.signature);
  const action = tx.body.action;
  for (const receipt of [signData(legacy.privateKey, 'service-acceptance-v1', {}), tx.signature]) {
    assert.throws(() => applyService(state, provider.address, {...action, acceptance: receipt}, 3));
  }
  assert.throws(() => applyService(state, provider.address,
    {...action, results: [protocolContentHash(protocol, 'different response')]}, 3), /signature/);
  assert.equal(state.services.orders[id].status, 'paid');
  applyService(state, provider.address, action, 3);
  state.height = 3;
  const session = createDeliverySession(chain, offer.hash, id, inputs, outputs);
  assert.throws(() => session.receive(signData(stranger.privateKey, 'service-delivery', session.challenge)));
  assert.throws(() => session.receive(acceptance));
  const signed = authorizeDelivery(buyer.privateKey, chain.id, id, offer.hash, session.challenge);
  assert.deepEqual(session.receive(signed), outputs);
  assert.throws(() => session.receive(signed), /already used/);
});
