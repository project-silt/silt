// Local application adapter for the SCP slot runner. All balances and keys are disposable.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {writeFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {parseArgs} from 'node:util';
import {once} from 'node:events';
import {BOND, DEFAULT_GENESIS, SUBSIDY, RewardLedger, digest, encodeProof,
  fixtureKey, signBond, signReceipt} from './participation/ledger.mjs';

const {values} = parseArgs({options: {
  engine: {type: 'string'}, receipt: {type: 'string'}, 'founder-fleet': {type: 'boolean'}
}});
if (!values.engine) throw new Error('Usage: node rehearse.mjs --engine PATH [--receipt FILE] [--founder-fleet]');
const members = ['founder', 'v1', 'v2', 'v3', 'v4', 'v5', 'v6'];
// In the fleet scenario 100 keys and a finalizer share the founder's failure domain.
const founderFleet = values['founder-fleet'] === true;
const accounts = Array.from({length: founderFleet ? 110 : 100}, (_, i) => fixtureKey(i));
const registry = new RewardLedger(DEFAULT_GENESIS, accounts.map(k => [k.address, BOND]));
for (const k of accounts) registry.bond(k.address, signBond(DEFAULT_GENESIS, k));
assert.equal(registry.locked, BigInt(accounts.length) * BOND);

// The app sends one vetted block digest to the engine per attempt. Each available
// peer checks the signed parent receipts against its own independently updated balances.
const peers = new Map(members.map(id => [id, {height: 0, ledger: registry.fork()}]));
const origin = {height: 0, hash: '0'.repeat(64)};
const history = [];
function tip() { return history.at(-1)?.head ?? origin; }
function appHash(height, parent, evidence, state) {
  const evidenceHash = createHash('sha256').update(evidence).digest('hex');
  return digest(['silt-scp-local-header-v1', DEFAULT_GENESIS, height, parent, evidenceHash, state]);
}
function validate(ledger, previous, evidence) {
  const staged = ledger.fork();
  if (previous.height) staged.settle(previous, evidence);
  else assert.equal(evidence.length, 0);
  return {ledger: staged, hash: appHash(previous.height + 1, previous.hash, evidence, staged.stateDigest)};
}
function catchUp(peer) {
  while (peer.height < history.length) {
    const entry = history[peer.height];
    const {ledger, hash} = validate(peer.ledger, entry.previous, entry.proof);
    assert.equal(hash, entry.head.hash, 'replayed reward block differs from externalized value');
    peer.ledger = ledger;
    peer.height++;
  }
}
function parentProof(head) {
  if (!head.height) return Buffer.alloc(0);
  const receipts = [];
  for (let index = 0; index < accounts.length; index++) {
    if (founderFleet ? head.height >= 4 && index < 100 : head.height === 4 && index === 0) continue;
    receipts.push(signReceipt(DEFAULT_GENESIS, head, accounts[index], index));
  }
  return encodeProof(receipts);
}

const engine = spawn(values.engine, [], {stdio: ['pipe', 'pipe', 'inherit']});
const exited = once(engine, 'close');
// Attach a handler immediately, even if spawning the external binary fails.
exited.catch(() => {});
const lines = createInterface({input: engine.stdout})[Symbol.asyncIterator]();
async function attempt(height, parent, value, offline) {
  engine.stdin.write(JSON.stringify({height, parent, value, offline}) + '\n');
  let alarm;
  try {
    const reply = await Promise.race([lines.next(), new Promise((_, reject) => {
      alarm = setTimeout(() => reject(new Error('SCP engine timed out')), 30000);
    })]);
    if (reply.done) throw new Error('SCP engine exited without a result');
    return JSON.parse(reply.value);
  } finally {
    clearTimeout(alarm);
  }
}

const attempts = [];
let rejectedTamper = false;
let founderBalanceAtOutage = null;
try {
  await once(engine, 'spawn');
  for (let height = 1; height <= 10; height++) {
    const previous = tip();
    const proof = parentProof(previous);
    const offline = height < 4 ? [] : height < 6 || height > 8 ? ['founder'] : ['founder', 'v1'];
    const online = members.filter(id => !offline.includes(id));
    const staged = new Map();
    for (const id of online) {
      const peer = peers.get(id);
      catchUp(peer);
      if (height === 3 && !rejectedTamper) {
        const corrupt = Buffer.from(proof);
        corrupt[corrupt.length - 1] ^= 1;
        const before = peer.ledger.stateDigest;
        assert.throws(() => validate(peer.ledger, previous, corrupt));
        assert.equal(peer.ledger.stateDigest, before);
        rejectedTamper = true;
      }
      staged.set(id, validate(peer.ledger, previous, proof));
    }
    const value = staged.get(online[0]).hash;
    for (const proposal of staged.values()) assert.equal(proposal.hash, value);
    if (height === 8) {
      // Simulate a third finalizer outage, then recover one signer and retry the same slot.
      const halted = await attempt(height, previous.hash, value, [...offline, 'v2']);
      assert.equal(halted.status, 'stalled', JSON.stringify(halted));
      assert.equal(halted.externalized_by?.length ?? 0, 0);
      assert.equal(tip().height, height - 1);
      attempts.push(halted);
    }
    const result = await attempt(height, previous.hash, value, offline);
    assert.equal(result.status, 'externalized', JSON.stringify(result));
    assert.equal(result.value, value);
    assert.ok(result.verified_mldsa65_deliveries > 0, 'expected authenticated SCP messages');
    assert.deepEqual([...result.externalized_by].sort(), [...online].sort());
    const priorLedger = peers.get(online[0]).ledger;
    for (const id of online) {
      const peer = peers.get(id);
      peer.ledger = staged.get(id).ledger;
      peer.height = height;
    }
    const head = {height, parent: previous.hash, hash: value};
    history.push({head, previous, proof});
    const ledger = peers.get(online[0]).ledger;
    assert.equal(ledger.totalPaid, BigInt(height - 1) * SUBSIDY);
    if (founderFleet && previous.height >= 3) {
      const founderBalance = accounts.slice(0, 100).reduce((sum, k) => sum + ledger.balance(k.address), 0n);
      if (previous.height === 3) founderBalanceAtOutage = founderBalance;
      else {
        assert.equal(founderBalance, founderBalanceAtOutage);
        assert.equal(proof.readUInt32BE(), 10);
        for (const {address} of accounts.slice(100)) {
          assert.equal(ledger.balance(address) - priorLedger.balance(address), SUBSIDY / 10n);
        }
      }
    }
    attempts.push({...result, parentPaid: previous.height, parentShares: proof.length ? proof.readUInt32BE() : 0,
      cumulativePaidGrains: ledger.totalPaid.toString(), stateDigest: ledger.stateDigest});
  }
  engine.stdin.end();
  const [code] = await exited;
  assert.equal(code, 0);
  assert.ok(rejectedTamper);
  const reference = peers.get('v6').ledger;
  const balances = accounts.map(k => reference.balance(k.address));
  assert.equal(balances.reduce((a,b) => a+b, 0n), reference.totalPaid);
  if (!founderFleet) assert.equal(balances[0], 8n * (SUBSIDY / 100n));
  const report = {format: 'silt-scp-application-rehearsal-v1', accounts: accounts.length,
    scenario: founderFleet ? 'founder offline with its 100 receipt keys; 10 reward accounts remain' :
      'founder finalizer offline; separate 100-key reward operator stays online',
    quorum: 'each finalizer plus four of its six peers', transport: 'in-memory, ML-DSA-65 authenticated',
    bondGrains: BOND.toString(), totalLockedGrains: reference.locked.toString(),
    settledBlocks: history.length - 1, pendingRewardForHead: tip().height,
    totalPaidGrains: reference.totalPaid.toString(), balancesGrains: balances.map(String),
    corruptedProofRejected: rejectedTamper, attempts};
  const output = JSON.stringify(report, null, 2) + '\n';
  if (values.receipt) writeFileSync(values.receipt, output); else process.stdout.write(output);
} finally {
  if (engine.exitCode === null && !engine.killed) engine.kill();
}
