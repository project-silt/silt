// Measure encrypted TLS records on native, in-memory links. No TCP/IP or SCP traffic.
import assert from 'node:assert/strict';
import {createHash, createHmac, randomBytes, timingSafeEqual} from 'node:crypto';
import {once} from 'node:events';
import {Duplex} from 'node:stream';
import {setImmediate as nextTurn} from 'node:timers/promises';
import tls from 'node:tls';

const settings = {minVersion: 'TLSv1.3', maxVersion: 'TLSv1.3', ciphers: 'TLS_CHACHA20_POLY1305_SHA256'};
const accounts = 100;
const chain = createHash('sha256').update('local SILT check-in fixture').digest();
const challenge = height => createHash('sha256').update(chain).update(String(height)).digest();
const tag = (key, head, size) => createHmac('sha256', key).update(head).digest().subarray(0, size);

// Each end counts exactly the bytes the TLS implementation would hand to TCP.
function link() {
  const bytes = [0, 0];
  const ends = [0, 1].map(i => new Duplex({
    read() {},
    write(chunk, encoding, callback) {
      bytes[i] += chunk.length;
      ends[1-i].push(Buffer.from(chunk));
      callback();
    },
    final(callback) { ends[1-i].push(null); callback(); }
  }));
  return {ends, bytes};
}

async function transfer(sender, receiver, message) {
  const incoming = once(receiver, 'data');
  sender.write(message);
  const [received] = await incoming;
  assert.deepEqual(received, message);
  return received;
}

const totals = new Map();
const grouped = [];

// A single machine multiplexes separate, preprovisioned account-to-collector keys.
// The fixed 100-account registry defines bitmap order. Both peers know the current
// finalized head and derive the same per-connection context from their TLS channel.
async function measureGroup(client, collector, bytes) {
  const keys = Array.from({length: accounts}, () => randomBytes(32));
  const exportLabel = 'EXPORTER-SILT-group-checkin-v1';
  const clientContext = client.exportKeyingMaterial(32, exportLabel, chain);
  const validatorContext = collector.exportKeyingMaterial(32, exportLabel, chain);
  const bitmapBytes = Math.ceil(keys.length / 8);
  function makeTag(index, head, context, size) {
    const id = Buffer.alloc(4);
    id.writeUInt32BE(index);
    return createHmac('sha256', keys[index]).update('SILT-group-checkin-v1')
      .update(chain).update(context).update(id).update(head).digest().subarray(0, size);
  }
  function frame(active, head, size) {
    const roster = Buffer.alloc(bitmapBytes);
    const tags = [];
    for (const index of active) {
      roster[index >> 3] |= 1 << (index % 8);
      tags.push(makeTag(index, head, clientContext, size));
    }
    return Buffer.concat([roster, ...tags]);
  }
  function verify(message, head, size) {
    assert.ok(message.length >= bitmapBytes);
    const indices = [];
    for (let i = 0; i < bitmapBytes * 8; i++) {
      if (!(message[i >> 3] & (1 << (i % 8)))) continue;
      assert.ok(i < keys.length);
      indices.push(i);
    }
    assert.equal(message.length, bitmapBytes + indices.length * size);
    for (const [position, index] of indices.entries()) {
      const start = bitmapBytes + position * size;
      assert.ok(timingSafeEqual(message.subarray(start, start + size), makeTag(index, head, validatorContext, size)));
    }
    return indices;
  }
  const all = keys.map((_, index) => index);
  for (const size of [16, 32]) {
    const head = challenge(size);
    const outgoing = frame(all, head, size);
    const prior = [...bytes];
    const incoming = await transfer(client, collector, outgoing);
    assert.deepEqual(verify(incoming, head, size), all);
    grouped.push({tagBytes: size, applicationBytes: outgoing.length,
      accountToValidator: bytes[0] - prior[0], validatorToAccount: bytes[1] - prior[1]});
    const absent = all.filter(index => index !== 7);
    assert.deepEqual(verify(frame(absent, head, size), head, size), absent);
    const swapped = Buffer.from(incoming);
    swapped.subarray(bitmapBytes, bitmapBytes + size).set(incoming.subarray(bitmapBytes + size, bitmapBytes + size * 2));
    swapped.subarray(bitmapBytes + size, bitmapBytes + size * 2).set(incoming.subarray(bitmapBytes, bitmapBytes + size));
    assert.throws(() => verify(swapped, head, size));
    assert.throws(() => verify(incoming, challenge(size + 1), size));
  }
}

async function account(index) {
  const {ends, bytes} = link();
  // This fixture provisions a different 256-bit PSK per account/collector pair.
  // Production would need to bind that session to a bonded account.
  const identity = 'bond-' + index;
  const psk = randomBytes(32);
  const server = tls.createServer({...settings, pskCallback: (socket, id) => id === identity ? psk : null});
  const accepted = once(server, 'secureConnection');
  server.emit('connection', ends[1]);
  const client = tls.connect({...settings, socket: ends[0], pskCallback: () => ({identity, psk})});
  await once(client, 'secureConnect');
  const [collector] = await accepted;
  try {
    assert.equal(client.authorized, true);
    // Flush the TLS 1.3 session tickets before measuring attendance messages.
    await transfer(client, collector, Buffer.from([0]));
    await transfer(collector, client, Buffer.from([0]));
    await nextTurn();
    const note = (name, before) => {
      const total = totals.get(name) ?? {accountToValidator: 0, validatorToAccount: 0};
      total.accountToValidator += bytes[0] - before[0];
      total.validatorToAccount += bytes[1] - before[1];
      totals.set(name, total);
    };

    const firstHead = challenge(1);
    let before = [...bytes];
    await transfer(client, collector, firstHead);
    note('32-byte block hash', before);

    const label = 'EXPORTER-SILT-checkin-fixture-v1';
    const localKey = client.exportKeyingMaterial(32, label, chain);
    const verifyingKey = collector.exportKeyingMaterial(32, label, chain);
    for (const size of [16, 32]) {
      const currentHead = challenge(size);
      before = [...bytes];
      const checkin = await transfer(client, collector, tag(localKey, currentHead, size));
      assert.deepEqual(checkin, tag(verifyingKey, currentHead, size));
      assert.notDeepEqual(checkin, tag(verifyingKey, firstHead, size));
      note(size + '-byte tag of locally known head', before);
    }

    // Alternative: one outstanding exact head per connection. An honest client
    // compares against its local finalized head, then explicitly ACKs or closes.
    // Discard the connection after timeout so a late ACK cannot serve a new head.
    const localHead = challenge(3);
    before = [...bytes];
    const offeredHead = await transfer(collector, client, localHead);
    assert.deepEqual(offeredHead, localHead);
    await transfer(client, collector, Buffer.from([1]));
    note('32-byte challenge and one-byte reply', before);
    if (index === 0) await measureGroup(client, collector, bytes);
  } finally {
    client.destroy();
    collector.destroy();
    server.close();
  }
}

for (let i = 0; i < accounts; i++) await account(i);
assert.deepEqual([...totals.values()].map(x => [x.accountToValidator, x.validatorToAccount]),
  [[5400, 0], [3800, 0], [5400, 0], [2300, 5400]]);
assert.deepEqual(grouped.map(x => [x.accountToValidator, x.validatorToAccount]), [[1635, 0], [3235, 0]]);
console.log(JSON.stringify({accounts, collectors: 1, cipher: settings.ciphers,
  separateConnectionsTLSBytes: Object.fromEntries(totals), oneSharedConnection: grouped}, null, 2));
