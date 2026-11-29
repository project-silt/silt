import assert from 'node:assert/strict';
import test from 'node:test';
import { NATIVE, balance, credit, debit } from '../src/common.mjs';
import { signData, verifyData, legacyWallet as wallet } from '../src/keys.mjs';
import {
  acceptServiceOutput, applyService, authorizeDelivery, createDeliverySession, dotService, fulfillServiceOrder, getServiceOffer,
  initServices, runPaidService, serviceHoldings, serviceOrderId, verifyServiceResponse,
} from '../src/services.mjs';
import { contentHash } from '../src/work.mjs';

function setup() {
  const provider = wallet(), buyer = wallet(), relayer = wallet(), collector = wallet();
  const state = {chain: 'c'.repeat(64), protocol: 2, height: 1, subnets: {VEC: {}, EDIT: {}},
    config: {txFee: 3}, balances: {}, nonces: {}, supply: {SILT: 100n, VEC: 500n, EDIT: 2n}};
  initServices(state);
  credit(state, provider.address, NATIVE, 100n);
  credit(state, buyer.address, 'VEC', 500n);
  credit(state, buyer.address, 'EDIT', 2n);
  const chain = {id: state.chain, get state() { return structuredClone(state); },
    nonce: who => (state.nonces[who] ?? 0) + 1};
  const listing = {type: 'publishService', subnet: 'VEC', service: 'dot-v1', terms: 'One vector dot product per request.',
    endpoint: 'local:vector-dot', unitPrice: '2', deliveryBlocks: 2, sponsorFees: 2};
  const bodies = ['{"left":[1,2],"right":[3,4]}', '{"left":[3,-1],"right":[4,2]}'];

  // Model the outer atomic transaction boundary and a separate fee recipient.
  // CLI coverage exercises these actions with the actual signed Chain verifier.
  function step(actor, action, height) {
    const draft = structuredClone(state);
    const receipt = applyService(draft, actor.address, action, height);
    if (!receipt?.feePrepaid) debit(draft, actor.address, NATIVE, 3n);
    credit(draft, collector.address, NATIVE, 3n);
    draft.nonces[actor.address] = chain.nonce(actor.address);
    draft.height = height;
    const locked = serviceHoldings(draft);
    for (const [asset, supply] of Object.entries(state.supply)) {
      const free = Object.keys(draft.balances).reduce((total, who) => total + balance(draft, who, asset), 0n);
      assert.equal(free + (locked.get(asset) ?? 0n), supply, 'conserve ' + asset);
    }
    Object.assign(state, draft);
  }
  function advertise(changes) {
    step(provider, {...listing, ...changes}, 1);
    return getServiceOffer(state, 'VEC', provider.address, changes?.service ?? listing.service);
  }
  function purchase(offer, changes = {}, height = 2) {
    const id = serviceOrderId(state.chain, buyer.address, chain.nonce(buyer.address), offer.hash);
    step(buyer, {type: 'buyService', subnet: 'VEC', service: offer.service, provider: provider.address,
      offerHash: offer.hash, requests: bodies.map(contentHash), sponsored: true, ...changes}, height);
    return id;
  }
  return {state, chain, provider, buyer, relayer, collector, listing, bodies, advertise, purchase, step};
}

test('subnet-only buyer purchases two committed requests, receives checked numerical responses and authenticates delivery', () => {
  const {state, chain, provider, buyer, relayer, bodies, advertise, purchase, step} = setup();
  const offer = advertise();
  const id = purchase(offer);
  assert.equal(balance(state, buyer.address, NATIVE), 0n);
  assert.equal(balance(state, buyer.address, 'VEC'), 496n);
  assert.equal(balance(state, provider.address, 'VEC'), 0n);
  assert.equal(state.services.orders[id].status, 'paid');
  assert.equal(serviceHoldings(state).get('VEC'), 4n);
  assert.equal(serviceHoldings(state).get(NATIVE), 3n);

  const app = {offerHash: offer.hash, handler: dotService};
  assert.throws(() => runPaidService(chain, relayer.privateKey, id, bodies, app), /wrong service provider/);
  assert.throws(() => runPaidService(chain, provider.privateKey, id, bodies, {...app, offerHash: 'a'.repeat(64)}), /handler/);
  let ran = false;
  assert.throws(() => runPaidService(chain, provider.privateKey, id, [bodies[0], 'wrong'], {
    offerHash: offer.hash, handler: () => {ran = true; return '';},
  }), /payload hash/);
  assert.equal(ran, false);
  const {transaction: tx, outputs} = runPaidService(chain, provider.privateKey, id, bodies, app);
  assert.deepEqual(outputs, ['11', '10']);
  verifyData(provider.address, 'transaction', tx.body, tx.signature);
  assert.throws(() => verifyServiceResponse(chain, buyer.address, id, bodies, outputs), /fulfilled/);
  step(provider, tx.body.action, 4); // inclusive deadline
  assert.equal(balance(state, provider.address, 'VEC'), 4n);
  assert.equal(state.services.orders[id].status, 'fulfilled');
  assert.equal(serviceHoldings(state).get(NATIVE), 0n);
  assert.equal(verifyServiceResponse(chain, buyer.address, id, bodies, outputs), true);
  assert.throws(() => verifyServiceResponse(chain, buyer.address, id, bodies, ['11', 'wrong']), /payload hash/);
  assert.throws(() => verifyServiceResponse(chain, relayer.address, id, bodies, outputs), /buyer/);
  assert.throws(() => step(provider, tx.body.action, 4), /settled/);
  assert.throws(() => step(relayer, {type: 'refundService', order: id}, 5), /settled/);

  const start = () => createDeliverySession(chain, offer.hash, id, bodies, outputs);
  const session = start();
  const buyerSig = challenge => authorizeDelivery(buyer.privateKey, chain.id, id, offer.hash, challenge);
  const otherSig = signData(relayer.privateKey, 'service-delivery', session.challenge);
  assert.throws(() => session.receive(otherSig), /signature/);
  assert.throws(() => buyerSig({...session.challenge, order: 'b'.repeat(64)}), /unexpected/);
  assert.throws(() => start().receive(buyerSig(session.challenge)), /signature/);
  const sig = buyerSig(session.challenge);
  assert.deepEqual(session.receive(sig), outputs);
  assert.throws(() => session.receive(sig), /already used/);
});

test('sponsorship is capped, an exhausted quote never silently charges the buyer, closure preserves a free timeout refund', () => {
  const {state, provider, buyer, relayer, bodies, advertise, purchase, step} = setup();
  const offer = advertise({sponsorFees: 3});
  const id = purchase(offer);
  assert.equal(getServiceOffer(state, 'VEC', provider.address, offer.service).sponsoredBalance, 3n);
  assert.throws(() => purchase(offer), /sponsorship exhausted/);
  assert.throws(() => purchase(offer, {sponsored: false}), /insufficient SILT/);
  const funds = balance(state, buyer.address, 'VEC');
  step(provider, {type: 'closeService', subnet: 'VEC', service: offer.service}, 3);
  assert.equal(serviceHoldings(state).get(NATIVE), 3n); // the pending order's refund fee
  assert.throws(() => purchase(offer), /closed/);
  assert.throws(() => step(provider, {type: 'refundService', order: id}, 4), /not yet/);
  assert.throws(() => step(relayer, {type: 'fulfillService', order: id, results: bodies.map(contentHash)}, 4), /provider/);
  assert.throws(() => step(provider, {type: 'fulfillService', order: id, results: bodies.map(contentHash)}, 5), /expired/);
  assert.equal(balance(state, buyer.address, 'VEC'), funds);
  step(buyer, {type: 'refundService', order: id}, 5);
  assert.equal(balance(state, buyer.address, NATIVE), 0n);
  assert.equal(balance(state, buyer.address, 'VEC'), 500n);
  assert.equal(serviceHoldings(state).get(NATIVE), 0n);
  assert.equal(balance(state, relayer.address, 'VEC'), 0n);
  assert.throws(() => step(buyer, {type: 'refundService', order: id}, 5), /settled/);
});

test('approval commits to network, provider, subnet, listing and price; stale or malformed purchases and deliveries fail', () => {
  const {state, chain, listing, provider, buyer, bodies, step, advertise, purchase} = setup();
  const offer = advertise();
  const high = advertise({service: 'dot-pro', unitPrice: '10'});
  assert.notEqual(offer.hash, high.hash);
  assert.throws(() => advertise({unitPrice: '10'}), /already published/);
  assert.throws(() => purchase(offer, {service: high.service}), /quote/);
  assert.throws(() => purchase(offer, {subnet: 'EDIT'}), /unknown/);
  assert.throws(() => purchase(offer, {provider: buyer.address}), /unknown/);
  assert.throws(() => purchase(offer, {requests: []}), /units/);
  assert.throws(() => purchase(offer, {requests: Array(17).fill(contentHash('x'))}), /units/);
  assert.throws(() => purchase(offer, {requests: ['wrong']}), /digest/);
  const id = purchase(offer);
  assert.notEqual(serviceOrderId('d'.repeat(64), buyer.address, 1, offer.hash), id);
  assert.throws(() => step(provider, {type: 'fulfillService', order: id, results: [contentHash('one')]}, 3), /one result/);
  assert.equal(balance(state, provider.address, 'VEC'), 0n);
  step(provider, {type: 'closeService', subnet: 'VEC', service: listing.service}, 3);
  const signed = runPaidService(chain, provider.privateKey, id, bodies, {offerHash: offer.hash, handler: dotService});
  step(provider, signed.transaction.body.action, 4);
  assert.equal(balance(state, provider.address, 'VEC'), 4n);
  assert.equal(balance(state, buyer.address, 'EDIT'), 2n);
  assert.throws(() => advertise(), /already published/);
});

test('listing validates publicly pinned terms, endpoint, unit price, budget and deadline', () => {
  for (const [changes, message] of [
    [{terms: '  '}, /terms/], [{endpoint: 'file:///private'}, /locator/], [{service: '__proto__'}, /name/],
    [{endpoint: 'https://example.org:99999/api'}, /locator/], [{endpoint: 'https://user@example.org/api'}, /locator/],
    [{unitPrice: '0'}, /positive/], [{sponsorFees: -1}, /budget/], [{sponsorFees: 101}, /insufficient/],
    [{deliveryBlocks: 4097}, /window/], [{settlement: 'unspecified'}, /settlement mode/],
  ]) {
    const {advertise} = setup();
    assert.throws(() => advertise(changes), message);
  }
  const {advertise} = setup();
  const published = advertise({endpoint: 'https://example.org/service/v1'});
  assert.equal(published.endpoint, 'https://example.org/service/v1');
});

test('buyer receipt requires the purchasing key to accept the exact results for that order before provider settlement', () => {
  const {state, chain, provider, buyer, relayer, bodies, advertise, purchase, step} = setup();
  const offer = advertise({settlement: 'buyerReceipt', sponsorFees: 4});
  const id = purchase(offer);
  const other = purchase(offer);
  const {outputs, transaction: previewTx} = runPaidService(chain, provider.privateKey, id, bodies,
    {offerHash: offer.hash, handler: dotService});
  assert.equal(previewTx, null);
  assert.throws(() => acceptServiceOutput(chain, relayer.privateKey, id, bodies, outputs), /signer/);
  assert.throws(() => acceptServiceOutput(chain, buyer.privateKey, id, bodies.toReversed(), outputs), /payload hash/);
  const accept = acceptServiceOutput(chain, buyer.privateKey, id, bodies, outputs);
  assert.equal(balance(state, buyer.address, NATIVE), 0n);
  assert.throws(() => fulfillServiceOrder(chain, provider.privateKey, id, outputs.toReversed(), accept), /signature/);
  assert.throws(() => fulfillServiceOrder(chain, provider.privateKey, other, outputs, accept), /signature/);
  const action = {type: 'fulfillService', order: id, results: outputs.map(contentHash)};
  assert.throws(() => step(provider, action, 3), /missing fields/);
  assert.throws(() => step(provider, {...action, order: other, acceptance: accept}, 3), /signature/);
  assert.throws(() => step(provider, {...action, results: action.results.toReversed(), acceptance: accept}, 3), /signature/);
  assert.equal(balance(state, provider.address, 'VEC'), 0n);
  const tx = fulfillServiceOrder(chain, provider.privateKey, id, outputs, accept);
  verifyData(provider.address, 'transaction', tx.body, tx.signature);
  step(provider, tx.body.action, 4);
  assert.equal(verifyServiceResponse(chain, buyer.address, id, bodies, outputs), true);
  assert.equal(balance(state, provider.address, 'VEC'), 4n);
  assert.throws(() => step(provider, tx.body.action, 4), /settled/);
  step(buyer, {type: 'refundService', order: other}, 5);
  assert.equal(balance(state, buyer.address, 'VEC'), 496n);
});
