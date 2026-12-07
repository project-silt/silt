// Exercise independent application views and a competing SCP nomination on one host.
import assert from 'node:assert/strict';
import {fork, spawn} from 'node:child_process';
import {createHash} from 'node:crypto';
import {once} from 'node:events';
import {writeFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {parseArgs} from 'node:util';
import {BOND, SUBSIDY, digest, fixtureKey, signBond, signReceipt} from './participation/ledger.mjs';

const {values} = parseArgs({options: {engine: {type: 'string'}, receipt: {type: 'string'}}});
if (!values.engine) throw new Error('Usage: node home-node-rehearsal.mjs --engine PATH [--receipt FILE]');
const members = ['founder', 'v1', 'v2', 'v3', 'v4', 'v5', 'v6'];
const honest = members.slice(1);
const deadline = 10;
const fingerprint = bytes => createHash('sha256').update(bytes).digest('hex');

function startPeer(name) {
  const child = fork(new URL('./participation/home-peer.mjs', import.meta.url), [name],
    {serialization: 'advanced', stdio: ['ignore', 'ignore', 'inherit', 'ipc']});
  // Calls are sequential per child, so each pending reply belongs to one request.
  function call(message) {
    return new Promise((resolve, reject) => {
      const timeout = setTimeout(() => finish(new Error(name + ' timed out')), 15000);
      function finish(error, value) {
        clearTimeout(timeout);
        child.off('message', reply);
        child.off('exit', gone);
        child.off('error', finish);
        if (error) reject(error); else resolve(value);
      }
      function gone() { finish(new Error(name + ' exited before replying')); }
      function reply(result) { finish(result.error ? new Error(result.error) : null, result.value); }
      child.once('message', reply);
      child.once('exit', gone);
      child.once('error', finish);
      child.send(message, err => { if (err) finish(err); });
    });
  }
  return {call, stop: () => child.kill()};
}

async function run(route) {
  const peers = new Map(members.map(name => [name, startPeer(name)]));
  const home = startPeer('home');
  const engine = spawn(values.engine, ['-slot-timeout', '3s'], {stdio: ['pipe', 'pipe', 'inherit']});
  const closed = once(engine, 'close');
  closed.catch(() => {});
  const lines = createInterface({input: engine.stdout})[Symbol.asyncIterator]();
  async function slot(request) {
    engine.stdin.write(JSON.stringify(request) + '\n');
    const line = await lines.next();
    if (line.done) throw new Error('SCP engine exited before replying');
    const result = JSON.parse(line.value);
    assert.equal(result.status, 'externalized', JSON.stringify(result));
    assert.ok(result.verified_mldsa65_deliveries > 0);
    return result;
  }
  const call = (name, message) => peers.get(name).call(message);
  const each = message => Promise.all(members.map(name => call(name, message)));
  try {
    await once(engine, 'spawn');
    const chain = digest(['silt-home-omission-v1', route]);
    const otherKeys = Array.from({length: 9}, (_, i) => fixtureKey(i + 1));
    const registry = [await home.call({op: 'register', chain}), ...otherKeys.map(k =>
      ({address: k.address, bond: signBond(chain, k)}))];
    const registered = await each({op: 'register', chain, registry});
    for (const r of registered) {
      assert.equal(r.locked, 10n * BOND);
      assert.equal(r.state, registered[0].state);
    }

    const seedParent = '0'.repeat(64);
    const first = await slot({height: 1, parent: seedParent, value: digest([chain, registered[0].state])});
    const head = {height: 1, parent: seedParent, hash: first.value};
    await each({op: 'open', finalized: head, deadline});
    const ordinary = otherKeys.map((k, i) => signReceipt(chain, head, k, i + 1));
    const base = await each({op: 'deliver', receipts: ordinary, tick: 1});
    for (const outcomes of base) assert.deepEqual(outcomes, ordinary.map(() => 'accepted'));
    const receipt = await home.call({op: 'sign', chain, finalized: head});
    const send = (name, tick, packet = receipt) => call(name, {op: 'deliver', receipts: [packet], tick});
    assert.deepEqual(await send('founder', 2), ['ignored']);
    if (route === 'honest-relay') {
      assert.deepEqual(await send('v1', 2), ['accepted']);
      const forwarded = await call('v1', {op: 'forwardHome'});
      assert.deepEqual(forwarded, receipt);
      for (const name of honest.slice(1)) assert.deepEqual(await send(name, 3, forwarded), ['accepted']);
      assert.deepEqual(await send('v6', 4), ['duplicate']);
    } else if (route === 'after-cutoff') {
      for (const name of honest) assert.deepEqual(await send(name, deadline + 1), ['late']);
    } else {
      assert.equal(route, 'only-ignoring-validator');
    }

    // Each process proposes from its own inbox. Relay candidate bodies to the peers;
    // never merge attendance or manufacture a candidate in the test driver.
    const proposals = await each({op: 'propose'});
    const bodies = new Map(proposals.map(p => [fingerprint(p.proof), p.proof]));
    const nominations = {}, admissible = {}, rejectReasons = {};
    for (const [index, name] of members.entries()) {
      const mine = fingerprint(proposals[index].proof);
      admissible[name] = [];
      rejectReasons[name] = [];
      for (const [id, proof] of bodies) {
        const verdict = await call(name, {op: 'evaluate', proof});
        if (verdict.rejected) rejectReasons[name].push(verdict.rejected);
        else {
          admissible[name].push(verdict.hash);
          if (id === mine) nominations[name] = verdict.hash;
        }
      }
      assert.ok(nominations[name], 'a validator rejected its own nominee');
    }
    const consensus = await slot({height: 2, parent: head.hash, value: nominations.v1, nominations, admissible});
    const witnessedBy = members.filter((_, i) => proposals[i].observed.includes(0));
    const protectedHome = route === 'honest-relay';
    assert.deepEqual(witnessedBy, protectedHome ? honest : []);
    if (protectedHome) {
      assert.notEqual(nominations.founder, nominations.v1);
      assert.ok(consensus.signed_nomination_values.founder.includes(nominations.founder));
      for (const name of honest) {
        assert.ok(rejectReasons[name].some(r => r.includes('omits timely local receipt')));
        assert.ok(consensus.rejected_value_deliveries[name] > 0);
        assert.equal(admissible[name].includes(nominations.founder), false);
      }
      assert.deepEqual([...consensus.externalized_by].sort(), [...honest].sort());
    }
    assert.equal(consensus.value, nominations.v1);
    const balances = await Promise.all(consensus.externalized_by.map(name =>
      call(name, {op: 'finalize', value: consensus.value})));
    for (const balance of balances) {
      assert.equal(balance.homeGrains, protectedHome ? SUBSIDY / 10n : 0n);
      assert.equal(balance.totalGrains, SUBSIDY);
      assert.equal(balance.shareCount, protectedHome ? 10 : 9);
      assert.equal(balance.stateDigest, balances[0].stateDigest);
    }
    engine.stdin.end();
    assert.equal((await closed)[0], 0);
    return {route, witnessedBy, nominatedByValidator: nominations, rejectedByValidator: rejectReasons,
      consensus, paidAccounts: balances[0].shareCount, homeGrains: String(balances[0].homeGrains),
      distributedGrains: String(balances[0].totalGrains), payoutState: balances[0].stateDigest};
  } finally {
    for (const peer of peers.values()) peer.stop();
    home.stop();
    if (engine.exitCode === null) engine.kill();
  }
}

const scenarios = [];
for (const route of ['honest-relay', 'only-ignoring-validator', 'after-cutoff']) scenarios.push(await run(route));
const report = JSON.stringify({test: 'local home-node omission rehearsal', registered: 10,
  quorum: 'five of seven', clock: 'deterministic local arrival ticks', deadline, scenarios}, null, 2) + '\n';
if (values.receipt) writeFileSync(values.receipt, report); else process.stdout.write(report);
