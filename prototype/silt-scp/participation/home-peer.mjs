// Child processes in the home-node rehearsal use anonymous IPC on one machine.
import {createHash} from 'node:crypto';
import {AttendanceView} from './home-attendance.mjs';
import {BOND, RewardLedger, decodeProof, digest, fixtureKey, signBond, signReceipt} from './ledger.mjs';

const role = process.argv[2];
const homeKey = role === 'home' ? fixtureKey(0) : undefined;
let genesis, ledger, view, head, owner;
const candidates = new Map();

function dispatch({op, chain, registry, finalized, deadline, receipts, tick, proof, value}) {
  if (homeKey) {
    if (op === 'register') return {address: homeKey.address, bond: signBond(chain, homeKey)};
    if (op === 'sign') return signReceipt(chain, finalized, homeKey, 0);
    throw new Error('unknown home signer command');
  }
  switch (op) {
    case 'register': {
      genesis = chain;
      owner = registry[0].address;
      ledger = new RewardLedger(genesis, registry.map(({address}) => [address, BOND]));
      for (const {address, bond} of registry) ledger.bond(address, bond);
      return {state: ledger.stateDigest, locked: ledger.locked};
    }
    case 'open':
      head = finalized;
      view = new AttendanceView(ledger, head, deadline);
      return true;
    case 'deliver':
      // This validator deliberately discards the home account's receipt.
      return receipts.map(receipt => role === 'founder' && receipt.index === 0 ?
        'ignored' : view.receive(receipt, tick));
    case 'forwardHome':
      return decodeProof(view.proof(), ledger.count).find(r => r.index === 0);
    case 'propose':
      return {proof: view.proof(), observed: view.indices()};
    case 'evaluate': {
      try {
        const staged = view.evaluate(proof);
        if (role === 'founder' && staged.ledger.balance(owner) > ledger.balance(owner)) {
          return {rejected: 'censor refuses to vote for a payout to home'};
        }
        const proofHash = createHash('sha256').update(proof).digest('hex');
        const hash = digest(['silt-home-block-v1', genesis, head.height + 1, head.hash,
          proofHash, staged.ledger.stateDigest]);
        candidates.set(hash, staged);
        return {hash};
      } catch (err) {
        return {rejected: err.message};
      }
    }
    case 'finalize': {
      const staged = candidates.get(value);
      if (!staged) throw new Error('finalized a locally rejected or unknown value');
      const before = ledger.balance(owner);
      ledger = staged.ledger;
      candidates.clear();
      return {homeGrains: ledger.balance(owner) - before, totalGrains: ledger.totalPaid,
        shareCount: staged.settlement.shareCount, stateDigest: ledger.stateDigest};
    }
    default: throw new Error('unknown peer command');
  }
}

process.on('message', message => {
  try { process.send({value: dispatch(message)}); }
  catch (err) { process.send({error: err.message}); }
});
