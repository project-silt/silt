import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { formatUnits, parseUnits } from '../src/units.mjs';

const cli = fileURLToPath(new URL('../src/cli.mjs', import.meta.url));
const run = (...args) => spawnSync(process.execPath, [cli, ...args], {encoding: 'utf8'});

test('the v5 service and order-book demo reconstructs the same head and supplies on a fresh replica', t => {
  const dir = mkdtempSync(join(tmpdir(), 'silt-cli-test-'));
  t.after(() => rmSync(dir, {recursive: true, force: true}));
  const path = join(dir, 'demo.json');
  const demo = run('demo-v5', '--save', path);
  assert.equal(demo.status, 0, demo.stderr);
  assert.match(demo.stdout, /ML-DSA-65 accounts and validator votes/);
  assert.match(demo.stdout, /0\.5 SILT\. Registration is open/);
  assert.match(demo.stdout, /Seller received 0\.12 SILT/);
  assert.match(demo.stdout, /0\.06 VEC offered at 3000 SILT grains per 1,000 VEC grains. The book has 0 bids/);
  assert.match(demo.stdout, /holding zero SILT prepaid 2,000 VEC grains/);
  assert.match(demo.stdout, /returned values 23 and 10/);
  assert.match(demo.stdout, /One operator earned [\d,.]+ SILT for certifying the block and 0\.0625 EDIT for grading the work/);
  assert.match(demo.stdout, /funded bid for 0\.003 VEC at 2 SILT per VEC. The customer holds 0\.039998 VEC and zero SILT/);
  assert.match(demo.stdout, /transferred 0\.001 VEC and sold 0\.0005 VEC into the bid. The chain fee was 0\.001 SILT and the customer received 0 SILT in change/);
  assert.match(demo.stdout, /Registrations\s+300 SILT burned/);
  assert.match(demo.stdout, /Best bid 2 SILT per VEC, best ask 3 SILT per VEC. Fee sale fills 500 lots at 2000 SILT grains per lot/);
  assert.match(demo.stdout, /Lifetime issue\s+1,410\.5 SILT including genesis/);
  assert.match(demo.stdout, /Total burned\s+300 SILT/);
  assert.match(demo.stdout, /Live SILT\s+1,110\.5 SILT including locked balances/);
  assert.match(demo.stdout, /worker paid the EDIT owner 0\.01 SILT/);
  const initial = readFileSync(path, 'utf8');
  const journal = JSON.parse(initial);
  assert.deepEqual(Object.keys(journal).sort(), ['blocks', 'genesis']);
  assert.equal(journal.genesis.config.protocol, 5);
  assert.equal(journal.blocks.length, 10);
  assert.ok(journal.blocks.every(entry => entry.signatures.length === 4));
  const fifth = journal.blocks[4].block;
  const ballots = fifth.transactions.filter(tx => tx.body.action.type === 'voteWork');
  assert.equal(ballots.length, 2);
  assert.equal(ballots.filter(tx => fifth.signers.includes(tx.body.actor)).length, 1);
  const {body: transfer} = journal.blocks[9].block.transactions[0];
  assert.equal(transfer.action.type, 'transfer');
  assert.deepEqual(transfer.fee, {asset: 'VEC', maxTokens: '500000', minPrice: '2000', maxChange: '0', validUntil: 10});
  assert.doesNotMatch(initial, /privateKey|PRIVATE KEY/);
  const genesis = /Genesis hash\s+([0-9a-f]{96})\n/.exec(demo.stdout)[1];
  const expected = demo.stdout.split('\n').filter(line => /^(Genesis hash|Final hash|Final height|Supply|PoS issuance|Lifetime issue|Total burned|Live SILT|Registrations)/.test(line));
  for (const flags of [[], ['--genesis', genesis]]) {
    const replay = run('replay', path, ...flags);
    assert.equal(replay.status, 0, replay.stderr);
    for (const line of expected) assert.ok(replay.stdout.split('\n').includes(line));
  }
  const existing = run('demo-v5', '--save', path);
  assert.notEqual(existing.status, 0);
  assert.equal(readFileSync(path, 'utf8'), initial);
  const mismatch = run('replay', path, '--genesis', '0'.repeat(64));
  assert.notEqual(mismatch.status, 0);
  assert.match(mismatch.stderr, /genesis hash mismatch/);

  // Keep the block and its other signatures intact to isolate the certificate check.
  const last = journal.blocks.at(-1);
  const signature = last.signatures[0].signature;
  assert.equal(signature.length, 2 * 3309);
  last.signatures[0].signature = (signature[0] === '0' ? '1' : '0') + signature.slice(1);
  writeFileSync(path, JSON.stringify(journal));
  const badCertificate = run('replay', path, '--genesis', genesis);
  assert.notEqual(badCertificate.status, 0);
  assert.match(badCertificate.stderr, /block 10 failed verification/);
  writeFileSync(path, '{');
  assert.notEqual(run('replay', path).status, 0);
});

test('default demo replays the PoS handoff, two same-block subnet registrations and a VEC trade', t => {
  const dir = mkdtempSync(join(tmpdir(), 'silt-launch-test-'));
  t.after(() => rmSync(dir, {recursive: true, force: true}));
  const path = join(dir, 'launch.json');
  const demo = run('demo', '--save', path);
  assert.equal(demo.status, 0, demo.stderr);
  assert.match(demo.stdout, /Zero SILT and zero validators/);
  assert.match(demo.stdout, /Mining targets one block every 3 seconds on average\. PoS schedules one block every 3 seconds/);
  assert.match(demo.stdout, /earned 0\.25 SILT in immature coinbase/);
  assert.match(demo.stdout, /At height 40, two miners have bonded matured SILT. Mining continues/);
  assert.match(demo.stdout, /three elected keys sign with 3\.2 SILT of backing/);
  assert.match(demo.stdout, /paid 0\.25 SILT to PoS and 0 SILT to mining/);
  assert.match(demo.stdout, /VEC and EDIT registered in block 43 and burned 1 SILT and 2 SILT\. The next registration in the same block would cost 4 SILT/);
  assert.match(demo.stdout, /PoW issuance\s+10\.25 SILT/);
  assert.match(demo.stdout, /PoS issuance\s+0\.75 SILT/);
  assert.match(demo.stdout, /Live SILT\s+8 SILT including locked balances/);
  assert.match(demo.stdout, /buyer received 0\.01 VEC at 2 SILT per VEC/);
  const journal = JSON.parse(readFileSync(path, 'utf8'));
  assert.equal(journal.genesis.config.protocol, 9);
  assert.equal(journal.genesis.config.slotSeconds, 1);
  assert.equal(journal.genesis.config.powTargetSeconds, 3);
  assert.equal(journal.genesis.config.posTargetSeconds, 3);
  assert.equal(journal.genesis.config.registrationDecaySeconds, 28_800);
  assert.equal(journal.genesis.config.registrationCooldownSeconds, undefined);
  assert.deepEqual(journal.genesis.allocations, []);
  assert.deepEqual(journal.genesis.bonds, []);
  const firstPos = journal.blocks.findIndex(({block}) => block.kind === 'pos');
  assert.equal(journal.genesis.config.activationHeight, 40);
  assert.equal(firstPos, 41);
  assert.equal(journal.blocks.length, 44);
  assert.ok(journal.blocks.every(({block}, index) => block.slot === 3 * (index + 1)));
  assert.ok(journal.blocks.slice(0, firstPos).every(({block}) => block.kind === 'pow'));
  assert.ok(journal.blocks.slice(firstPos).every(({block, signatures}) => block.kind === 'pos' && signatures.length === 3));
  assert.deepEqual(journal.blocks.flatMap(({block}) => block.transactions)
    .filter(tx => tx.body.action.type === 'registerSubnet').map(tx => tx.body.action.subnet), ['VEC', 'EDIT']);
  assert.deepEqual(journal.blocks.at(-1).block.transactions.map(tx => tx.body.action.type),
    ['submitWork', 'order', 'order']);
  const genesis = /Genesis hash\s+([0-9a-f]{96})\n/.exec(demo.stdout)[1];
  const replay = run('replay', path, '--genesis', genesis);
  assert.equal(replay.status, 0, replay.stderr);
  for (const line of demo.stdout.split('\n').filter(s => /^(Genesis hash|Final hash|Final height|PoW issuance|PoS issuance|Lifetime issue|Total burned|Live SILT|Supply)/.test(s))) {
    assert.ok(replay.stdout.split('\n').includes(line));
  }
  journal.blocks[firstPos].block.kind = 'pow';
  writeFileSync(path, JSON.stringify(journal));
  assert.match(run('replay', path).stderr, /failed verification/);
});

test('the v7 demo retains its three same-block registrations and one-grain opening price', () => {
  const demo = run('demo-v7');
  assert.equal(demo.status, 0, demo.stderr);
  assert.match(demo.stdout, /VEC, EDIT, LAB registered\. Burns of 1 \+ 2 \+ 4 grains totaled 0\.000000007 SILT/);
  assert.match(demo.stdout, /Live SILT\s+19\.999999993 SILT including locked balances/);
});

test('the legacy v6 matched-cadence demo preserves the original 30-second settlement and registration burns', () => {
  const demo = run('demo-v6', '--same-cadence');
  assert.equal(demo.status, 0, demo.stderr);
  assert.match(demo.stdout, /Mining targets one block every 30 seconds on average\. PoS schedules one block every 30 seconds/);
  assert.match(demo.stdout, /paid 2\.5 SILT to PoS and 0 SILT to mining/);
  assert.match(demo.stdout, /Burns of 10 \+ 20 \+ 40 SILT totaled 70 SILT/);
  assert.match(demo.stdout, /buyer received 0\.01 VEC at 2 SILT per VEC/);
  assert.match(demo.stdout, /Live SILT\s+30 SILT including locked balances/);
  assert.match(demo.stdout, /Supply\s+2\.5 VEC/);
});

test('wallet decimal input and asset display preserve individual grains and 21 million tokens', () => {
  for (const [text, atoms] of [
    ['0', 0n], ['0.000000001', 1n], ['0.000001', 1_000n], ['0.0005', 500_000n],
    ['1', 1_000_000_000n], ['20999999.999999999', 20_999_999_999_999_999n],
    ['21000000', 21_000_000_000_000_000n],
  ]) {
    assert.equal(parseUnits(text), atoms);
    assert.equal(formatUnits(atoms), text);
  }
  assert.equal(parseUnits('1.200000000'), 1_200_000_000n);
  assert.equal(formatUnits(parseUnits('0.000001', 6), 6), '0.000001');
  assert.equal(formatUnits(parseUnits('123', 0), 0), '123');
  for (const bad of [0.5, '-1', '+1', '01', '.5', '1.', '1e-9', '1,000', ' 1', '0.0000000001', '1'.repeat(22)]) {
    assert.throws(() => parseUnits(bad));
  }
  for (const bad of [1, -1n, '1']) assert.throws(() => formatUnits(bad));
});
