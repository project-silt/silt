// Offline decoder for wrapped Metadata_metadata_at_version(15) responses.
const { createHash } = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { gunzipSync } = require('node:zlib');
const { Metadata, TypeRegistry } = require('../../../tools/silt-wallet/node_modules/@polkadot/types');

const directory = path.join(__dirname, '../parity_catalog');
function variant({ name, index, fields }) {
  return { name, index, fields: fields.map(({ name, type, typeName }) => ({ name, type, typeName })) };
}
function decode(name) {
  const stored = gunzipSync(fs.readFileSync(path.join(directory, name + '-v15.scale.gz')));
  const anchor = JSON.parse(fs.readFileSync(path.join(directory, name + '-anchor.json'), 'utf8'));
  if (createHash('sha256').update(stored).digest('hex') !== anchor.wrappedMetadataSha256) {
    throw new Error('Captured metadata differs from its anchor: ' + name);
  }
  const registry = new TypeRegistry();
  const raw = registry.createType('Option<Bytes>', stored).unwrap().toU8a(true);
  const metadata = new Metadata(registry, raw).asV15.toJSON();
  const types = new Map(metadata.lookup.types.map(({ id, type }) => [id, type]));
  const pallets = metadata.pallets.map(p => ({
    name: p.name, index: p.index,
    calls: p.calls ? types.get(p.calls.type).def.variant.variants.map(variant) : [],
  }));
  const apis = metadata.apis.map(a => ({name: a.name, methods: a.methods.map(m => m.name)}));
  const nested = [];
  if (name.startsWith('silt')) {
    const frameTypes = new Set(metadata.pallets.filter(p => p.calls).map(p => p.calls.type));
    for (const [id, type] of types) {
      const qualified = type.path.join('::');
      const last = type.path.at(-1);
      if (!qualified.startsWith('silt_runtime::') || !type.def.variant || frameTypes.has(id) ||
          last === 'RuntimeCall' || !(last.endsWith('Call') || ['Action', 'Change', 'Grade'].includes(last))) continue;
      nested.push({id, type: qualified, variants: type.def.variant.variants.map(variant)});
    }
  }
  return {wireVersion: 15, sha256: createHash('sha256').update(raw).digest('hex'), pallets, apis, nested};
}
const labels = process.argv.slice(2);
if (!labels.length) throw new Error('supply the captured runtime labels');
for (const name of labels) fs.writeFileSync(path.join(directory, name + '-metadata.json'), JSON.stringify(decode(name)) + '\n');
