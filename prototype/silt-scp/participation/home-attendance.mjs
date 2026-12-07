import {decodeProof, encodeProof} from './ledger.mjs';

// One validator's observations for a single finalized parent. The transport
// supplies the local arrival tick for both direct and relayed packets.
export class AttendanceView {
  #ledger;
  #head;
  #deadline;
  #lastTick = 0;
  #closed = false;
  #received = new Map();

  constructor(ledger, head, deadline) {
    if (!Number.isSafeInteger(deadline) || deadline < 0) throw new Error('invalid attendance deadline');
    this.#ledger = ledger.fork();
    this.#head = this.#ledger.normalizeHead(head);
    this.#deadline = deadline;
  }

  receive(receipt, tick) {
    if (!Number.isSafeInteger(tick) || tick < this.#lastTick) throw new Error('invalid local arrival tick');
    this.#lastTick = tick;
    if (this.#closed || tick > this.#deadline) return 'late';
    if (!Number.isInteger(receipt.index) || receipt.index < 0 || receipt.index >= this.#ledger.count)
      throw new Error('unregistered receipt index');
    // Reuse the exact block/registry/signature checks from the payout ledger.
    // Discard the scratch state; receipt intake must never pay the sender.
    this.#ledger.fork().settle(this.#head, encodeProof([receipt]));
    if (this.#received.has(receipt.index)) return 'duplicate';
    this.#received.set(receipt.index, Buffer.from(receipt.signature));
    return 'accepted';
  }

  indices() {
    return [...this.#received.keys()].sort((a, b) => a - b);
  }

  proof() {
    return encodeProof(this.indices().map(index => ({index, signature: this.#received.get(index)})));
  }

  evaluate(proof) {
    // The harness opens voting only after the deadline. Never change the local
    // mandatory set between checking an initial proposal and a competing one.
    this.#closed = true;
    const staged = this.#ledger.fork();
    const settlement = staged.settle(this.#head, proof);
    const included = new Set(decodeProof(proof, staged.count).map(receipt => receipt.index));
    for (const index of this.#received.keys()) {
      if (!included.has(index)) throw new Error('proposal omits timely local receipt for account ' + index);
    }
    // A peer may have received an authentic signature on time even if this node
    // never saw it. The signature alone carries no verifiable arrival timestamp.
    return {ledger: staged, settlement};
  }
}
