// Compare the complete SCALE type reachable from SiltTransactions.submit(transaction).
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const {gunzipSync} = require('node:zlib');
const {Metadata, TypeRegistry} = require('../../../tools/silt-wallet/node_modules/@polkadot/types');
const directory = path.resolve(__dirname, '../parity_catalog');

function schema(version) {
  const prefix = path.join(directory, 'silt' + version);
  const wrapper = gunzipSync(fs.readFileSync(prefix + '-v15.scale.gz'));
  const anchor = JSON.parse(fs.readFileSync(prefix + '-anchor.json'));
  assert.equal(crypto.createHash('sha256').update(wrapper).digest('hex'), anchor.wrappedMetadataSha256);
  const registry = new TypeRegistry();
  const bytes = registry.createType('Option<Bytes>', wrapper).unwrap().toU8a(true);
  const meta = new Metadata(registry, bytes).asV15.toJSON();
  const types = new Map(meta.lookup.types.map(t => [t.id, t.type]));
  const pallet = meta.pallets.find(p => p.name === 'SiltTransactions');
  const submit = types.get(pallet.calls.type).def.variant.variants.find(v => v.name === 'submit');
  const ids = new Map();
  const graph = [];
  const fields = fs => fs.map(f => [f.name, resolve(f.type)]);
  function resolve(id) {
    if (ids.has(id)) return ids.get(id);
    const here = graph.length;
    ids.set(id, here);
    graph.push(null);
    const {path, def} = types.get(id);
    const [[kind, value]] = Object.entries(def);
    let shape;
    switch (kind) {
      case 'composite': shape = fields(value.fields); break;
      case 'variant': shape = value.variants.map(v => [v.index, v.name, fields(v.fields)]); break;
      case 'tuple': shape = value.map(resolve); break;
      case 'sequence': case 'compact': shape = resolve(value.type); break;
      case 'array': shape = [value.len, resolve(value.type)]; break;
      case 'primitive': shape = value; break;
      default: throw new Error('Unhandled SCALE type ' + kind);
    }
    graph[here] = [path, kind, shape];
    return here;
  }
  return {palletIndex:pallet.index, callIndex:submit.index, args:fields(submit.fields), graph};
}
const old = schema(41), current = schema(42);
assert.deepEqual(current, old);
process.stdout.write(JSON.stringify({specs:[41,42],palletIndex:current.palletIndex,callIndex:current.callIndex,
  reachableTypes:current.graph.length, signedCallSchemaSha256:crypto.createHash('sha256').update(JSON.stringify(current)).digest('hex')},null,2)+'\n');
