import { createHash, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { address, canonical, fields, need, PQ_ADDRESS_PREFIX } from './common.mjs';
import { encodeSs58 } from './ss58.mjs';

const ED_PREFIX = Buffer.from('302a300506032b6570032100', 'hex'); // RFC 8410 Ed25519 SPKI
// DER SubjectPublicKeyInfo with the id-ml-dsa-65 OID and a 1,952-byte BIT STRING.
const PQ_PREFIX = Buffer.from('308207b2300b0609608648016503040312038207a100', 'hex');
const PQ_ALGORITHM = 'ml-dsa-65';
const PQ_PUBLIC_BYTES = 1952;
const PQ_SIGNATURE_BYTES = 3309;

function rawPublic(privateKey) {
  need(privateKey?.type === 'private', 'expected a private signing key');
  const pq = privateKey.asymmetricKeyType === PQ_ALGORITHM;
  need(pq || privateKey.asymmetricKeyType === 'ed25519', 'unsupported signing key');
  const der = createPublicKey(privateKey).export({type: 'spki', format: 'der'});
  const prefix = pq ? PQ_PREFIX : ED_PREFIX;
  need(der.length === prefix.length + (pq ? PQ_PUBLIC_BYTES : 32) &&
    der.subarray(0, prefix.length).equals(prefix), 'unexpected signing key encoding');
  return der.subarray(prefix.length);
}

function pqAddress(raw, protocol) {
  if (protocol === 9) {
    const id = createHash('sha384').update('silt-ml-dsa-65-account-v9\0').update(raw).digest().subarray(0, 32);
    return encodeSs58(id);
  }
  return PQ_ADDRESS_PREFIX + createHash('sha384').update('silt-ml-dsa-65-account-v5\0').update(raw).digest('hex');
}

export function publicAddress(privateKey, protocol) {
  const raw = rawPublic(privateKey);
  const who = privateKey.asymmetricKeyType === PQ_ALGORITHM ? pqAddress(raw, protocol) : raw.toString('hex');
  return address(who, protocol);
}

export function wallet(protocol) {
  const {privateKey} = generateKeyPairSync(PQ_ALGORITHM);
  return {privateKey, address: publicAddress(privateKey, protocol)};
}

export function legacyWallet() {
  const {privateKey} = generateKeyPairSync('ed25519');
  return {privateKey, address: publicAddress(privateKey)};
}

function bytes(version, domain, data) {
  return Buffer.from(canonical(['silt-protocol', version, domain, data]));
}

export function signData(privateKey, domain, data) {
  if (privateKey?.asymmetricKeyType === PQ_ALGORITHM) {
    const publicKey = rawPublic(privateKey).toString('hex');
    const signature = sign(null, bytes(5, domain, data), privateKey).toString('hex');
    return {publicKey, signature};
  }
  need(privateKey?.type === 'private' && privateKey.asymmetricKeyType === 'ed25519', 'unsupported signing key');
  return sign(null, bytes(1, domain, data), privateKey).toString('hex');
}

function exactHex(value, length) {
  return typeof value === 'string' && value.length === length * 2 && !/[^0-9a-f]/.test(value);
}

export function verifyPqData(who, domain, data, signature) {
  const protocol = typeof who === 'string' && who.length === 48 ? 9 : 5;
  address(who, protocol);
  fields(signature, ['publicKey', 'signature']);
  need(exactHex(signature.publicKey, PQ_PUBLIC_BYTES) && exactHex(signature.signature, PQ_SIGNATURE_BYTES),
    'invalid ML-DSA-65 signature encoding');
  const raw = Buffer.from(signature.publicKey, 'hex');
  need(who === pqAddress(raw, protocol), 'signature public key does not match account address');
  const key = createPublicKey({key: Buffer.concat([PQ_PREFIX, raw]), type: 'spki', format: 'der'});
  need(verify(null, bytes(5, domain, data), key, Buffer.from(signature.signature, 'hex')),
    'invalid ' + domain + ' signature');
}

export function verifyData(who, domain, data, signature) {
  address(who);
  if (who.startsWith(PQ_ADDRESS_PREFIX) || who.length === 48)
    return verifyPqData(who, domain, data, signature);
  need(exactHex(signature, 64), 'invalid signature encoding');
  const key = createPublicKey({key: Buffer.concat([ED_PREFIX, Buffer.from(who, 'hex')]), type: 'spki', format: 'der'});
  need(verify(null, bytes(1, domain, data), key, Buffer.from(signature, 'hex')), 'invalid ' + domain + ' signature');
}

export function transaction(privateKey, chain, nonce, action, fee) {
  // A chain object supplies the address rules committed by genesis. Historical
  // callers signing with just a hash retain the original account encoding.
  const byHash = typeof chain === 'string';
  const actor = publicAddress(privateKey, byHash ? undefined : chain.protocol);
  const body = {chain: byHash ? chain : chain.id, actor, nonce, action};
  if (fee !== undefined) body.fee = fee;
  return {body, signature: signData(privateKey, 'transaction', body)};
}
