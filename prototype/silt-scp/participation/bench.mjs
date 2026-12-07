import {readFileSync, writeFileSync} from 'node:fs';
import os from 'node:os';
import {createInterface} from 'node:readline';
import {parseArgs} from 'node:util';
import {performance} from 'node:perf_hooks';
import {fileURLToPath} from 'node:url';
import {BOND, DEFAULT_GENESIS, RewardLedger, digest, encodeProof, fixtureKey, hash32, signBond, signReceipt} from './ledger.mjs';

function boundedInt(value, maximum) {
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number < 1 || number > maximum) throw new Error('integer outside fixture limits');
  return number;
}
function stats(samples) {
  const sorted = [...samples].sort((a, b) => a - b);
  return {min: sorted[0], p50: sorted[Math.ceil(sorted.length * 0.5) - 1],
    p95: sorted[Math.ceil(sorted.length * 0.95) - 1], max: sorted.at(-1)};
}
export function session(count, genesis, verifyOnly = false) {
  const keys = Array.from({length: count}, (_, i) => fixtureKey(i));
  const ledger = new RewardLedger(genesis, keys.map(key => [key.address, BOND]));
  for (const key of keys) ledger.bond(key.address, signBond(ledger.genesis, key));
  // Public test keys are generated to build an identical funded genesis in each process.
  if (verifyOnly) keys.length = 0;
  function step(input) {
    const head = ledger.normalizeHead(input);
    let proof;
    const begin = performance.now();
    if (input.evidenceBase64 !== undefined) {
      if (input.active !== undefined) throw new Error('supply active or evidence, not both');
      if (typeof input.evidenceBase64 !== 'string' || input.evidenceBase64.length > Math.ceil((4 + 3313 * count) / 3) * 4)
        throw new Error('invalid base64 frame size');
      proof = Buffer.from(input.evidenceBase64, 'base64');
      if (proof.toString('base64') !== input.evidenceBase64) throw new Error('invalid base64 frame');
    } else {
      if (verifyOnly) throw new Error('this verifier requires evidenceBase64');
      const active = input.active ?? keys.map((_, index) => index);
      if (!Array.isArray(active) || active.length > count || active.some(index => !Number.isSafeInteger(index) || index < 0 || index >= count))
        throw new Error('invalid active signer list');
      const ordered = [...active].sort((a, b) => a - b);
      proof = encodeProof(ordered.map(i => signReceipt(ledger.genesis, head, keys[i], i)));
    }
    const verificationStart = performance.now();
    const settled = ledger.settle(head, proof);
    const end = performance.now();
    return {...settled, signAndEncodeMs: verificationStart - begin, verifyAndSettleMs: end - verificationStart,
      localTotalMs: end - begin, ...(input.emitEvidence === true ? {evidenceBase64: proof.toString('base64')} : {})};
  }
  return {ledger, step};
}

async function main() {
  const {values} = parseArgs({options: {
    accounts: {type: 'string', default: '100'}, rounds: {type: 'string', default: '60'},
    heads: {type: 'string'}, genesis: {type: 'string', default: DEFAULT_GENESIS},
    serve: {type: 'boolean'}, 'verify-only': {type: 'boolean'}, receipt: {type: 'string'}
  }});
  const count = boundedInt(values.accounts, 10000);
  const genesis = hash32(values.genesis);
  const start = performance.now();
  const {ledger, step} = session(count, genesis, values['verify-only']);
  const ready = {type: 'ready', genesis, accounts: ledger.count, bondGrainsPerKey: BOND.toString(),
    lockedGrains: ledger.locked.toString(), setupMs: performance.now() - start};
  if (values.serve) {
    console.log(JSON.stringify(ready));
    for await (const line of createInterface({input: process.stdin, crlfDelay: Infinity})) {
      if (!line.trim()) continue;
      try { console.log(JSON.stringify(step(JSON.parse(line)))); }
      catch (err) { console.log(JSON.stringify({type: 'error', error: err.message})); }
    }
    return;
  }
  const rounds = boundedInt(values.rounds, 100000);
  const heads = values.heads ? readFileSync(values.heads, 'utf8').split(/\r?\n/).filter(Boolean).map(line => JSON.parse(line)) :
    Array.from({length: rounds}, (_, i) => ({height: i + 1, hash: digest(['synthetic finalized fixture head', genesis, i + 1])}));
  if (!heads.length) throw new Error('no heads');
  const blocks = heads.map(step);
  const totalBytes = blocks.reduce((a, b) => a + b.proofBytes, 0);
  const report = {schema: 'silt-scp-prototype/mac-participation-v1',
    workload: values.heads ? 'external finalized heads' : 'synthetic heads, one shared state, no consensus/network I/O',
    machine: {platform: process.platform, arch: process.arch, cpu: os.cpus()[0].model, cpuCount: os.cpus().length,
      memoryBytes: os.totalmem(), node: process.version, openssl: process.versions.openssl},
    ...ready, rounds: blocks.length, totalPaidGrains: ledger.totalPaid.toString(),
    totalCompactProofBytes: totalBytes, peakResidentSetKiB: process.resourceUsage().maxRSS,
    millisecondsPerBlock: Object.fromEntries(['signAndEncodeMs','verifyAndSettleMs','localTotalMs']
      .map(field => [field, stats(blocks.map(b => b[field]))])),
    first: blocks[0], last: blocks.at(-1)};
  const text = JSON.stringify(report, null, 2) + '\n';
  if (values.receipt) writeFileSync(values.receipt, text);
  else process.stdout.write(text);
}
if (process.argv[1] === fileURLToPath(import.meta.url)) main().catch(err => { console.error(err); process.exitCode = 1; });
