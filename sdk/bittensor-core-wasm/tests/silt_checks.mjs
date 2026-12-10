import assert from "node:assert/strict";
// Run: node tests/silt_checks.mjs <path to pkg-node/bittensor_core_wasm.js>
const core = await import(process.argv[2]);
const C = core.CryptoType;
const results = [];
const ok = (name) => { results.push(`ok   ${name}`); };
// Receiving-address vectors (sdk/bittensor-core keys/receiving.rs and keys/mldsa.rs).
const classical = "silt_AQEHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHB5Pe67H0woWt";
const mldsa = "silt_AgQHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHR47Q4qOeF2M";
const d1 = core.decodeReceivingAddress(classical);
assert.deepEqual(Array.from(d1.slice(0, 2)), [1, 1]); assert.equal(d1.length, 34);
const d2 = core.decodeReceivingAddress(mldsa);
assert.deepEqual(Array.from(d2.slice(0, 2)), [2, 4]); assert.equal(d2.length, 66);
ok("decodeReceivingAddress accepts silt_AQEH… (34-byte descriptor) and silt_AgQH… (66-byte descriptor)");
for (const bad of ["tao_" + classical.slice(5), "bth2_" + mldsa.slice(5), "bth1_" + classical.slice(5),
                   "SILT_" + classical.slice(5), " " + classical, classical.slice(0, -1) + "A"]) {
  assert.throws(() => core.decodeReceivingAddress(bad), undefined, bad.slice(0, 8));
}
ok("decodeReceivingAddress refuses tao_, bth2_, bth1_, SILT_, whitespace, bad checksum");
// Fixed ML-DSA-65 signs (signMldsa) and the envelope verifies.
const payload = new Uint8Array(300).fill(7);
const fixed = core.Keypair.fromSeed(new Uint8Array(32).fill(11), C.MlDsa65Fixed);
const proof = fixed.signMldsa(payload);
assert.equal(core.verifyMldsaAuthorization(proof, payload, fixed.hashedDescriptor, 0n, fixed.hashedCommitment(0n)), true);
assert.equal(core.verifyMldsaAuthorization(proof, new Uint8Array(300).fill(8), fixed.hashedDescriptor, 0n, fixed.hashedCommitment(0n)), false);
ok(`fixed ML-DSA-65 signMldsa: ${fixed.ss58Address}, envelope ${proof.length} bytes, verifies; wrong payload refused`);
// Same seed as the live dev-chain run (examples/silt_accounts_live.rs, seed 11): same address.
assert.equal(fixed.ss58Address, "5E3BtD3Qgm77fg2kov7CJ6YqSC7ogn9RC8pW2vWUf5ue2wya");
ok("fixed ML-DSA-65 address matches the native SDK's live-tested account (seed 11)");
const rot = core.Keypair.fromSeed(new Uint8Array(32).fill(12), C.MlDsa65);
assert.equal(rot.ss58Address, "5E5XbejW6TY3Pru8bAvedpWtJQr8A3pSsSbbVSxxFBF1HWzp");
const g1 = rot.atGeneration(1n);
const p1 = g1.signMldsa(payload);
assert.equal(core.verifyMldsaAuthorization(p1, payload, rot.hashedDescriptor, 1n, rot.hashedCommitment(1n)), true);
assert.equal(rot.hashedReceivingAddress().startsWith("silt_") && rot.hashedReceivingAddress().length, 104);
assert.deepEqual(Array.from(core.decodeReceivingAddress(rot.hashedReceivingAddress())), Array.from(rot.hashedDescriptor));
ok("rotating ML-DSA-65: live-tested address, generation-1 signature verifies, silt_ receiving address 104 chars round-trips");
// Falcon in wasm.
const live = {9: "5GyneABaBTz3w1fWG7znReRpjWERmKYyzEyYt94JvJoVefys", 10: "5EUiCVEz9hFCwFBvHADPvx3rqQYDdqKX4z1at2UeEkoZH5kQ",
              11: "5DwhMGkYybgUcjRmcau955kZM7t4Brbzsqx91NVLoGT4qPJE", 12: "5Eu7LkiAg1EhR5BLB8qmq5pxcgoEYrfN1Z2pWpUuA7AAcsxD"};
const seeds = {9: 13, 10: 14, 11: 15, 12: 16};
for (const t of [C.Falcon512, C.Falcon512Hashed, C.Falcon1024, C.Falcon1024Hashed]) {
  try {
    const k = core.Keypair.fromSeed(new Uint8Array(32).fill(seeds[t]), t);
    assert.equal(k.ss58Address, live[t]);
    const rotating = t === C.Falcon512Hashed || t === C.Falcon1024Hashed;
    const signer = rotating ? k.atGeneration(1n) : k;
    const g = rotating ? 1n : 0n;
    const p = signer.signMldsa(payload);
    assert.equal(core.verifyMldsaAuthorization(p, payload, k.hashedDescriptor, g, k.hashedCommitment(g)), true);
    ok(`Falcon type ${t}: address matches the live-tested account, signs (${p.length} bytes) and verifies`);
  } catch (e) {
    results.push(`FAIL Falcon type ${t}: ${e && e.message || e}`);
  }
}
// Off-chain post-quantum proofs (docs/design/pq-offchain-signatures.md).
{
  const enc = new TextEncoder();
  const MSG = enc.encode("silt/msg/v1"), HTTP = enc.encode("silt/http/v1");
  const lengths = {[C.MlDsa65Fixed]: 5263, [C.Falcon512]: 1565, [C.Falcon1024]: 3075};
  for (const t of [C.MlDsa65Fixed, C.Falcon512, C.Falcon1024]) {
    const k = core.Keypair.fromSeed(new Uint8Array(32).fill(21), t);
    const proof = k.signOffchain(MSG, enc.encode("hello silt"));
    assert.equal(proof.length, lengths[t]);
    assert.equal(core.verifyOffchain(MSG, k.ss58Address, enc.encode("hello silt"), proof), true);
    assert.equal(core.verifyOffchain(HTTP, k.ss58Address, enc.encode("hello silt"), proof), false);
    assert.equal(core.verifyOffchain(MSG, k.ss58Address, enc.encode("hello silT"), proof), false);
    ok(`off-chain proof type ${t}: ${proof.length} bytes, verifies; other domain and other message refused`);
  }
  assert.throws(() => core.Keypair.fromSeed(new Uint8Array(32).fill(21), C.MlDsa65).signOffchain(MSG, enc.encode("x")));
  ok("rotating ML-DSA-65 cannot sign off-chain");
}
console.log(results.join("\n"));
