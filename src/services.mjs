import { randomBytes } from 'node:crypto';
import { NATIVE, address, amount, credit, debit, fields, need, protocolDigest } from './common.mjs';
import { publicAddress, signData, transaction, verifyData } from './keys.mjs';
import { dotProduct, readVectorSpec } from './subnets.mjs';
import { protocolContentHash } from './work.mjs';

const MAX_UNITS = 16;
const MAX_PENDING = 128;

function hexHash(value, protocol) {
  const digits = protocol >= 5 ? 96 : 64;
  need(typeof value === 'string' && value.length === digits && !/[^0-9a-f]/.test(value),
    'expected a ' + (digits * 4) + '-bit hex digest');
  return value;
}

function readHashes(protocol, values, length) {
  need(Array.isArray(values) && values.length > 0 && values.length <= MAX_UNITS, 'invalid number of service units');
  if (length !== undefined) need(values.length === length, 'expected one result per purchased request');
  return Array.from(values, value => hexHash(value, protocol));
}

function offerKey(state, subnet, provider, service) {
  need(typeof subnet === 'string' && Object.hasOwn(state.subnets, subnet), 'unknown service subnet');
  address(provider, state.protocol);
  need(typeof service === 'string' && /^[a-z][a-z0-9-]{0,47}$/.test(service), 'invalid service name');
  return protocolDigest(state.protocol, ['silt-service-key-v1', state.chain, subnet, provider, service]);
}

export function initServices(state) {
  state.services = {offers: {}, orders: {}};
}

export function getServiceOffer(state, subnet, provider, service) {
  const offer = state.services.offers[offerKey(state, subnet, provider, service)];
  need(offer !== undefined, 'unknown service offer');
  return offer;
}

export function serviceOrderId(chainId, buyer, nonce, offerHash, protocol) {
  // Offline callers can supply the published chain ID and buyer address alone.
  // The executing chain always supplies its genesis protocol explicitly.
  if (protocol === undefined) {
    protocol = chainId?.length === 96 ? (buyer?.length === 48 ? 9 : 5) : 4;
  }
  hexHash(chainId, protocol);
  address(buyer, protocol);
  need(Number.isSafeInteger(nonce) && nonce >= 1, 'invalid purchase nonce');
  return protocolDigest(protocol, ['silt-service-order-v1', chainId, buyer, nonce, hexHash(offerHash, protocol)]);
}

function getOrder(state, id) {
  const order = state.services.orders[hexHash(id, state.protocol)];
  need(order !== undefined, 'unknown service order');
  return order;
}

function validEndpoint(value) {
  if (typeof value !== 'string' || value.length > 512) return false;
  if (/^local:[a-z][a-z0-9-]{0,63}$/.test(value)) return true;
  if (!/^https:\/\/[^/?#\\]/.test(value) || /[^\x21-\x7e]|\\/.test(value) || !URL.canParse(value)) return false;
  const url = new URL(value);
  return Boolean(url.hostname) && !url.username && !url.password;
}

function publish(state, provider, action) {
  const names = ['type', 'subnet', 'service', 'terms', 'endpoint', 'unitPrice', 'deliveryBlocks', 'sponsorFees'];
  const hasMode = Object.hasOwn(action, 'settlement');
  fields(action, hasMode ? [...names, 'settlement'] : names);
  const settlement = hasMode ? action.settlement : 'provider';
  need(settlement === 'provider' || settlement === 'buyerReceipt', 'unknown service settlement mode');
  const {subnet, service, terms, endpoint, unitPrice, deliveryBlocks, sponsorFees} = action;
  const key = offerKey(state, subnet, provider, service);
  need(!Object.hasOwn(state.services.offers, key), 'service name already published by this provider');
  amount(unitPrice);
  need(typeof terms === 'string' && terms.trim().length > 0 && Buffer.byteLength(terms) <= 2048, 'invalid service terms');
  need(validEndpoint(endpoint), 'expected an HTTPS or local service locator');
  need(Number.isSafeInteger(deliveryBlocks) && deliveryBlocks >= 1 && deliveryBlocks <= 4096, 'invalid delivery window');
  need(Number.isSafeInteger(sponsorFees) && sponsorFees >= 0 && sponsorFees <= 1_000_000, 'invalid sponsor fee budget');
  const sponsoredBalance = BigInt(sponsorFees) * BigInt(state.config.txFee);
  const quote = {subnet, provider, service, terms, endpoint, unitPrice, deliveryBlocks, settlement};
  const hash = protocolDigest(state.protocol, ['silt-service-quote-v1', state.chain, quote]);
  debit(state, provider, NATIVE, sponsoredBalance);
  state.services.offers[key] = {...quote, hash, open: true, pending: 0, sponsoredBalance};
}

function close(state, provider, action) {
  fields(action, ['type', 'subnet', 'service']);
  const offer = getServiceOffer(state, action.subnet, provider, action.service);
  need(offer.open, 'service offer already closed');
  offer.open = false;
  credit(state, provider, NATIVE, offer.sponsoredBalance);
  offer.sponsoredBalance = 0n;
}

function buy(state, buyer, action, height) {
  fields(action, ['type', 'subnet', 'provider', 'service', 'offerHash', 'requests', 'sponsored']);
  const {subnet, provider, service, offerHash, sponsored} = action;
  const offer = getServiceOffer(state, subnet, provider, service);
  need(offer.open && offer.hash === offerHash, 'closed service or quote mismatch');
  need(offer.pending < MAX_PENDING, 'service pending capacity reached');
  need(typeof sponsored === 'boolean', 'expected an explicit sponsorship choice');
  const requests = readHashes(state.protocol, action.requests);
  const deadline = height + offer.deliveryBlocks;
  need(Number.isSafeInteger(deadline), 'invalid service deadline');
  const total = BigInt(offer.unitPrice) * BigInt(requests.length);
  const refundFee = sponsored ? BigInt(state.config.txFee) : 0n;
  const reservation = 2n * refundFee; // one fee now and one for a possible refund
  need(offer.sponsoredBalance >= reservation, 'service sponsorship exhausted');
  const nonce = (state.nonces[buyer] ?? 0) + 1;
  const id = serviceOrderId(state.chain, buyer, nonce, offerHash, state.protocol);
  need(!Object.hasOwn(state.services.orders, id), 'duplicate purchase');
  debit(state, buyer, subnet, total);
  offer.sponsoredBalance -= reservation;
  offer.pending++;
  state.services.orders[id] = {
    subnet, provider, service, buyer, offerHash, requests, total, deadline, refundFee,
    status: 'paid', results: null,
  };
  return {feePrepaid: sponsored};
}

function settle(state, actor, action, height) {
  const deliver = action.type === 'fulfillService';
  const order = getOrder(state, action.order);
  need(order.status === 'paid', 'service order already settled');
  const offer = getServiceOffer(state, order.subnet, order.provider, order.service);
  const sponsorReserve = order.refundFee;
  if (deliver) {
    const names = ['type', 'order', 'results'];
    fields(action, offer.settlement === 'buyerReceipt' ? [...names, 'acceptance'] : names);
    need(actor === order.provider, 'only the chosen provider may fulfill this order');
    need(height <= order.deadline, 'service delivery expired');
    const results = readHashes(state.protocol, action.results, order.requests.length);
    if (offer.settlement === 'buyerReceipt') {
      verifyData(order.buyer, 'service-acceptance-v1', acceptanceBody(state, action.order, order, results), action.acceptance);
    }
    order.results = results;
    order.status = 'fulfilled';
    credit(state, order.provider, order.subnet, order.total);
    credit(state, order.provider, NATIVE, sponsorReserve);
  } else {
    fields(action, ['type', 'order']);
    need(height > order.deadline, 'service refund not yet available');
    order.status = 'refunded';
    credit(state, order.buyer, order.subnet, order.total);
  }
  order.refundFee = 0n;
  offer.pending--;
  return {feePrepaid: !deliver && sponsorReserve > 0n};
}

export function applyService(state, actor, action, height) {
  address(actor, state.protocol);
  switch (action.type) {
    case 'publishService': return publish(state, actor, action);
    case 'closeService': return close(state, actor, action);
    case 'buyService': return buy(state, actor, action, height);
    case 'fulfillService': case 'refundService': return settle(state, actor, action, height);
    default: throw new Error('unknown service action');
  }
}

export function serviceHoldings(state) {
  const totals = new Map();
  if (!state.services) return totals;
  let native = 0n;
  for (const offer of Object.values(state.services.offers)) native += offer.sponsoredBalance;
  for (const order of Object.values(state.services.orders)) {
    if (order.status === 'paid') {
      totals.set(order.subnet, (totals.get(order.subnet) ?? 0n) + order.total);
      native += order.refundFee;
    }
  }
  totals.set(NATIVE, native);
  return totals;
}

function checkContents(protocol, bodies, hashes) {
  need(Array.isArray(bodies) && bodies.length === hashes.length, 'service payload count mismatch');
  for (let i = 0; i < hashes.length; i++) {
    need(protocolContentHash(protocol, bodies[i]) === hashes[i], 'service payload hash mismatch');
  }
}

function acceptanceBody(state, id, order, results) {
  return {chain: state.chain, order: id, offerHash: order.offerHash, buyer: order.buyer,
    provider: order.provider, requests: order.requests, results};
}

// Call only after evaluating the preview. This signature authorizes payment
// for exactly these outputs. A buyer can withhold it until timeout.
export function acceptServiceOutput(chain, privateKey, orderId, requestBodies, outputs) {
  const state = chain.state;
  const order = getOrder(state, orderId);
  const offer = getServiceOffer(state, order.subnet, order.provider, order.service);
  need(offer.settlement === 'buyerReceipt' && publicAddress(privateKey, state.protocol) === order.buyer, 'unexpected receipt signer or mode');
  need(order.status === 'paid' && state.height < order.deadline, 'order unavailable for acceptance');
  checkContents(state.protocol, requestBodies, order.requests);
  need(Array.isArray(outputs) && outputs.length === order.requests.length, 'service payload count mismatch');
  const results = Array.from(outputs, body => protocolContentHash(state.protocol, body));
  return signData(privateKey, 'service-acceptance-v1', acceptanceBody(state, orderId, order, results));
}

export function fulfillServiceOrder(chain, privateKey, orderId, outputs, acceptance, fee) {
  const state = chain.state;
  const order = getOrder(state, orderId);
  const offer = getServiceOffer(state, order.subnet, order.provider, order.service);
  need(publicAddress(privateKey, state.protocol) === order.provider, 'wrong service provider');
  need(order.status === 'paid' && state.height < order.deadline, 'order unavailable for fulfillment');
  need(Array.isArray(outputs) && outputs.length === order.requests.length, 'service payload count mismatch');
  const results = Array.from(outputs, body => protocolContentHash(state.protocol, body));
  const action = {type: 'fulfillService', order: orderId, results};
  if (offer.settlement === 'buyerReceipt') {
    verifyData(order.buyer, 'service-acceptance-v1', acceptanceBody(state, orderId, order, results), acceptance);
    action.acceptance = acceptance;
  } else need(acceptance === undefined, 'unexpected acceptance for provider settlement');
  return transaction(privateKey, chain, chain.nonce(order.provider), action, fee);
}

// Run a locally selected implementation. The provider explicitly supplies the
// handler; an on-chain endpoint or terms field is never executed or fetched.
export function runPaidService(chain, privateKey, orderId, requestBodies, {offerHash, handler, fee}) {
  const state = chain.state;
  const order = getOrder(state, orderId);
  need(publicAddress(privateKey, state.protocol) === order.provider, 'wrong service provider');
  need(order.offerHash === offerHash && typeof handler === 'function', 'wrong service handler or terms');
  need(order.status === 'paid' && state.height < order.deadline, 'order unavailable for fulfillment');
  checkContents(state.protocol, requestBodies, order.requests);
  const outputs = requestBodies.map((body, index) => handler(body, index));
  const offer = getServiceOffer(state, order.subnet, order.provider, order.service);
  return {outputs, transaction: offer.settlement === 'buyerReceipt' ? null :
    fulfillServiceOrder(chain, privateKey, orderId, outputs, undefined, fee)};
}

// Use the ID derived from the buyer's signed purchase nonce and approved
// quote. Success checks byte integrity. Evaluating service quality is separate.
export function verifyServiceResponse(chain, buyer, orderId, requestBodies, outputs) {
  const state = chain.state;
  const order = getOrder(state, orderId);
  need(order.buyer === address(buyer, state.protocol) && order.status === 'fulfilled', 'no fulfilled receipt for this buyer');
  checkContents(state.protocol, requestBodies, order.requests);
  checkContents(state.protocol, outputs, order.results);
  return true;
}

// Private responses can be released to a live buyer session after the
// service's fulfillment is finalized. A new authenticated download of the same
// response is fine: the purchase pays for the named requests exactly once.
export function createDeliverySession(chain, offerHash, orderId, requestBodies, outputs) {
  const state = chain.state;
  const order = getOrder(state, orderId);
  need(order.offerHash === offerHash && order.status === 'fulfilled', 'no fulfilled receipt for this service');
  checkContents(state.protocol, requestBodies, order.requests);
  checkContents(state.protocol, outputs, order.results);
  const payload = structuredClone(outputs);
  const challenge = Object.freeze({
    chain: chain.id, order: orderId, buyer: order.buyer, offerHash, random: randomBytes(32).toString('hex'),
  });
  let consumed = false;
  return {challenge, receive(signature) {
    need(!consumed, 'delivery session already used');
    verifyData(order.buyer, 'service-delivery', challenge, signature);
    consumed = true;
    return payload;
  }};
}

export function authorizeDelivery(privateKey, chainId, orderId, offerHash, challenge) {
  fields(challenge, ['chain', 'order', 'buyer', 'offerHash', 'random']);
  need(typeof challenge.random === 'string' && challenge.random.length === 64 &&
    !/[^0-9a-f]/.test(challenge.random), 'expected a 32-byte delivery challenge');
  const who = publicAddress(privateKey, typeof challenge.buyer === 'string' && challenge.buyer.length === 48 ? 9 : undefined);
  need(challenge.chain === chainId && challenge.order === orderId && challenge.offerHash === offerHash &&
    challenge.buyer === who, 'unexpected delivery challenge');
  return signData(privateKey, 'service-delivery', challenge);
}

// A reproducible numerical service for the local demo. Any service provider
// can publish a different application and implement the same settlement calls.
export function dotService(requestJson) {
  need(typeof requestJson === 'string' && Buffer.byteLength(requestJson) <= 4096, 'invalid numerical request');
  return String(dotProduct(readVectorSpec(JSON.parse(requestJson))));
}
