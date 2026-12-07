// Run native SILT participation alongside live stock Core ledgers on the same host.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fileURLToPath} from 'node:url';
import {parseArgs} from 'node:util';
import {session} from './participation/bench.mjs';

const {values} = parseArgs({options: {receipt: {type: 'string'}}});
const temporary = mkdtempSync(join(tmpdir(), 'silt-live-scp-'));
const stream = join(temporary, 'heads.jsonl');
const outage = join(temporary, 'outage.json');
const harness = fileURLToPath(new URL('./stellar-core/rehearse.py', import.meta.url));
const core = spawn('python3', [harness, '--output', outage, '--live-heads', stream], {stdio: 'inherit'});
const closed = once(core, 'close');
closed.catch(() => {});
const rewards = [];
let accounts;
let network;
try {
  await once(core, 'spawn');
  do {
    await delay(75);
    if (!existsSync(stream)) continue;
    // Only process newline-terminated events flushed by the live observer.
    const lines = readFileSync(stream, 'utf8').split('\n').slice(0, -1);
    for (const line of lines.slice(rewards.length)) {
      const head = JSON.parse(line);
      if (!accounts) {
        network = head.network_id;
        accounts = session(100, network);
      }
      assert.equal(head.network_id, network);
      assert.equal(core.exitCode, null, 'processing fell behind the live Core experiment');
      const settled = accounts.step(head);
      assert.equal(settled.shareCount, 100);
      assert.equal(settled.paidGrains, '250000000');
      rewards.push({parent: head.parent, ...settled});
    }
  } while (core.exitCode === null && core.signalCode === null);
  const [code] = await closed;
  assert.equal(code, 0, 'stock Core experiment failed');
  const stock = JSON.parse(readFileSync(outage));
  assert.equal(stock.network_id, network);
  const identifiers = rows => rows.map(({height, parent, hash}) => [height, parent, hash]);
  assert.deepEqual(identifiers(rewards), identifiers(stock.founder_offline));
  assert.equal(rewards.length, 5);
  assert.equal(accounts.ledger.totalPaid, 1250000000n);
  const result = JSON.stringify({scope: 'Native reward sidecar following live finalized Stellar Core heads',
    lockedGrains: accounts.ledger.locked.toString(), totalPaidGrains: accounts.ledger.totalPaid.toString(),
    stock, rewards}, null, 2) + '\n';
  if (values.receipt) writeFileSync(values.receipt, result); else process.stdout.write(result);
} finally {
  // Give the bounded Python harness its own cleanup path, including container removal.
  await closed;
  rmSync(temporary, {recursive: true, force: true});
}
