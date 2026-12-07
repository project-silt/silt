// In-memory prototype. Public, reproducible seeds must never hold real funds.
import {createHash, createPrivateKey} from 'node:crypto';
import {publicAddress, signData, verifyPqData} from '../../../src/keys.mjs';

export const GRAINS = 1_000_000_000n;
export const BOND = 10n * GRAINS;
export const SUBSIDY = GRAINS / 4n; // Prototype exercises only the initial subsidy era.
const BOND_DOMAIN = 'silt-scp-prototype/bond/v1';
const RECEIPT_DOMAIN = 'silt-scp-prototype/participation/v1';
export const DEFAULT_GENESIS = digest('local Silt SCP prototype, initial era v1');

export function digest(value) {
  return createHash('sha256').update(JSON.stringify(value)).digest('hex');
}
export function hash32(value) {
  if (typeof value !== 'string' || !/^(0x)?[0-9a-fA-F]{64}$/.test(value))
    throw new Error('expected 32-byte hex hash');
  return value.replace(/^0x/, '').toLowerCase();
}

export function fixtureKey(index) {
  const seed = createHash('sha256').update('PUBLIC SILT TEST FIXTURE ONLY / ' + index).digest();
  const pkcs8 = Buffer.concat([Buffer.from('3034020100300b060960864801650304031204228020', 'hex'), seed]);
  const privateKey = createPrivateKey({key: pkcs8, type: 'pkcs8', format: 'der'});
  return {privateKey, address: publicAddress(privateKey, 9)};
}

function bondPayload(genesis, address) {
  return {genesis, address, grains: BOND.toString()};
}
export function signBond(genesis, key) {
  return signData(key.privateKey, BOND_DOMAIN, bondPayload(genesis, key.address));
}
function receiptPayload(genesis, head) {
  return {genesis, parent: head.parent, height: head.height, hash: head.hash};
}
export function signReceipt(genesis, head, key, index) {
  const vote = signData(key.privateKey, RECEIPT_DOMAIN, receiptPayload(genesis, head));
  return {index, signature: Buffer.from(vote.signature, 'hex')};
}

// Frame = count (u32 BE), then sorted entries: registry index (u32 BE) + one signature.
// Signed block and chain context travel with the block/header, public keys with the bonds.
export function encodeProof(receipts) {
  const bytes = Buffer.alloc(4 + receipts.length * (4 + 3309));
  bytes.writeUInt32BE(receipts.length);
  let offset = 4;
  for (const {index, signature} of receipts) {
    if (!Buffer.isBuffer(signature) || signature.length !== 3309) throw new Error('wrong signature size');
    bytes.writeUInt32BE(index, offset);
    signature.copy(bytes, offset + 4);
    offset += 4 + 3309;
  }
  return bytes;
}
export function decodeProof(bytes, maximum) {
  if (!Buffer.isBuffer(bytes) || bytes.length < 4) throw new Error('invalid proof frame');
  const n = bytes.readUInt32BE();
  if (n > maximum || bytes.length !== 4 + n * (4 + 3309)) throw new Error('invalid proof length');
  const receipts = [];
  for (let offset = 4; offset < bytes.length; offset += 4 + 3309) {
    receipts.push({index: bytes.readUInt32BE(offset), signature: bytes.subarray(offset + 4, offset + 4 + 3309)});
  }
  return receipts;
}
export class RewardLedger {
  #funds;
  #registry = [];
  #registered = new Set();
  #paid = 0n;
  #last;
  #root;
  constructor(genesis, balances) {
    this.genesis = hash32(genesis);
    this.#funds = new Map(balances);
    this.#root = digest(['silt-scp-reward-genesis-v1', this.genesis,
      [...this.#funds].sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0).map(([a, b]) => [a, b.toString()])]);
  }
  get count() { return this.#registry.length; }
  get stateDigest() { return this.#root; }
  get locked() { return BOND * BigInt(this.count); }
  get lastHash() { return this.#last?.hash; }
  get totalPaid() { return this.#paid; }
  balance(address) { return this.#funds.get(address) ?? 0n; }

  fork() {
    const branch = new RewardLedger(this.genesis, this.#funds);
    branch.#registry = this.#registry.slice();
    branch.#registered = new Set(this.#registered);
    branch.#last = this.#last;
    branch.#paid = this.#paid;
    branch.#root = this.#root;
    return branch;
  }

  bond(address, proof) {
    if (this.#last) throw new Error('fixture registry is frozen at first block');
    if (this.#registered.has(address)) throw new Error('account already bonded');
    const free = this.balance(address);
    if (free < BOND) throw new Error('insufficient free balance for permanent 10-SILT bond');
    verifyPqData(address, BOND_DOMAIN, bondPayload(this.genesis, address), proof);
    this.#funds.set(address, free - BOND);
    this.#registered.add(address);
    this.#registry.push({address, publicKey: proof.publicKey});
    this.#root = digest(['bond', this.#root, this.count - 1, address, BOND.toString()]);
    // There is deliberately no unbond transaction.
  }
  normalizeHead(input) {
    const height = input.height;
    if (!Number.isSafeInteger(height) || height < 1) throw new Error('invalid height');
    if (this.#last && height !== this.#last.height + 1) throw new Error('nonconsecutive or replayed height');
    const parent = hash32(input.parent ?? this.#last?.hash ?? this.genesis);
    if (this.#last && parent !== this.#last.hash) throw new Error('parent mismatch');
    return {height, parent, hash: hash32(input.hash)};
  }
  settle(input, proof) {
    const head = this.normalizeHead(input);
    const receipts = decodeProof(proof, this.count);
    if (!receipts.length) throw new Error('no eligible recipients; cannot settle this block');
    const payload = receiptPayload(this.genesis, head);
    let previous = -1;
    for (const {index, signature} of receipts) {
      const row = this.#registry[index];
      if (!row || index <= previous) throw new Error('unregistered, duplicate, or unsorted receipt');
      verifyPqData(row.address, RECEIPT_DOMAIN, payload, {publicKey: row.publicKey, signature: signature.toString('hex')});
      previous = index;
    }
    // Remainders of less than one grain per signer rotate across the canonically ordered signers.
    const base = SUBSIDY / BigInt(receipts.length);
    const extraCount = Number(SUBSIDY % BigInt(receipts.length));
    const start = (head.height - 1) % receipts.length;
    const credits = receipts.map(({index}, position) => {
      const distance = (position - start + receipts.length) % receipts.length;
      return [index, base + (distance < extraCount ? 1n : 0n)];
    });
    // Verify the full input first. Invalid messages never change balances or advance the head.
    for (const [index, amount] of credits) {
      const {address} = this.#registry[index];
      this.#funds.set(address, this.balance(address) + amount);
    }
    this.#last = head;
    this.#paid += SUBSIDY;
    this.#root = digest(['settled', this.#root, head.height, head.parent, head.hash,
      credits.map(([i, value]) => [i, value.toString()])]);
    return {type: 'settled', height: head.height, hash: head.hash, shareCount: receipts.length,
      paidGrains: SUBSIDY.toString(), shareBaseGrains: base.toString(), extraGrainRecipients: extraCount,
      proofBytes: proof.length, signatureBytes: receipts.length * 3309, settlementDigest: this.#root,
      totalPaidGrains: this.#paid.toString()};
  }
}
