// Compare public FRAME metadata snapshots obtained with Metadata_metadata_at_version(15).
// Usage: node subtensor_metadata.cjs FINNEY_RPC_RESPONSE SILT_RPC_RESPONSE
const fs = require("node:fs");
const crypto = require("node:crypto");
const { Metadata, TypeRegistry } = require("../../tools/silt-wallet/node_modules/@polkadot/types");

function inspect(path) {
    const result = JSON.parse(fs.readFileSync(path, "utf8")).result;
    if (!/^0x(?:[0-9a-f]{2})+$/.test(result)) throw new Error("expected a hex state_call result");
    const registry = new TypeRegistry();
    const wrapped = registry.createType("Option<Bytes>", Buffer.from(result.slice(2), "hex"));
    if (wrapped.isNone) throw new Error("runtime did not return metadata v15");
    const raw = wrapped.unwrap().toU8a(true);
    const metadata = new Metadata(registry, raw);
    if (metadata.version !== 15) throw new Error("expected FRAME metadata version 15");
    const source = metadata.asV15.toJSON();
    const types = new Map(source.lookup.types.map(({id, type}) => [id, type]));
    function variants(reference) {
        if (!reference) return [];
        return types.get(reference.type).def.variant.variants.map(v => ({
            name: v.name, index: v.index, fields: v.fields.map(f => [f.name, f.type, f.typeName]),
        }));
    }
    const pallets = source.pallets.map(p => ({
        name: p.name, index: p.index, calls: variants(p.calls), events: variants(p.events), errors: variants(p.errors),
        storagePrefix: p.storage?.prefix ?? null,
        storage: (p.storage?.items ?? []).map(({name, modifier, type, fallback}) => ({name, modifier, type, fallback})),
        constants: p.constants.map(({name, type, value}) => ({name, type, value})),
    }));
    const runtimeApis = source.apis.map(({name, methods}) => ({
        name, methods: methods.map(({name, inputs, output}) => ({name, inputs, output})),
    }));
    // Type IDs are local to each snapshot. Keep each complete graph for inspecting nested calls and wire types.
    const portableTypes = JSON.parse(JSON.stringify(source.lookup.types,
        (key, value) => key === "docs" ? undefined : value));
    return {
        sha256: crypto.createHash("sha256").update(raw).digest("hex"),
        counts: {
            pallets: pallets.length,
            ...Object.fromEntries(["calls", "events", "errors", "storage", "constants"].map(field =>
                [field, pallets.reduce((total, pallet) => total + pallet[field].length, 0)])),
            runtimeApis: runtimeApis.length, runtimeMethods: runtimeApis.reduce((n, api) => n + api.methods.length, 0),
        },
        pallets, runtimeApis, extrinsic: source.extrinsic, outerEnums: source.outerEnums, portableTypes,
    };
}

if (process.argv.length !== 4) throw new Error("supply the Finney and Silt v15 RPC responses");
const finney = inspect(process.argv[2]);
const silt = inspect(process.argv[3]);
function paths(runtime, group, field) {
    return new Set(runtime[group].flatMap(container =>
        container[field].map(entry => container.name + "." + entry.name)));
}
const sharedNames = {};
for (const field of ["calls", "events", "errors", "storage", "constants", "methods"]) {
    const group = field === "methods" ? "runtimeApis" : "pallets";
    const candidates = paths(silt, group, field);
    sharedNames[field] = [...paths(finney, group, field)].filter(name => candidates.has(name)).sort();
}
// One record per line keeps a large complete catalogue reviewable in diffs.
const fmt = value => JSON.stringify(value);
function render(record) {
    return "{\n" + Object.entries(record).map(([key, value]) =>
        "  " + fmt(key) + ": " + (Array.isArray(value) ?
            "[\n" + value.map(row => "    " + fmt(row)).join(",\n") + "\n  ]" : fmt(value))).join(",\n") + "\n}";
}
process.stdout.write('{"finney":' + render(finney) + ',"silt":' + render(silt)
    + ',"sharedNames":' + render(sharedNames) + "}\n");
