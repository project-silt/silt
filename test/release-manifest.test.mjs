import assert from "node:assert/strict"
import { execFileSync, spawnSync } from "node:child_process"
import { createHash, generateKeyPairSync, sign } from "node:crypto"
import { mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

const verifier = fileURLToPath(new URL("../packages/silt-testnet/release_manifest.mjs", import.meta.url))
const release = "local-pq-v32"
const genesis = "0x" + "12".repeat(32)

test("an independently pinned release signature covers the exact distributed set", t => {
  const dir = mkdtempSync(join(tmpdir(), "silt-release-"))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const root = join(dir, "artifacts")
  const manifest = join(dir, "manifest.json")
  const signature = join(dir, "manifest.sig")
  const publicFile = join(dir, "release.pem")
  mkdirSync(join(root, "wallet"), { recursive: true })
  const paths = ["node", "runtime.wasm", "genesis.json", "wallet/manifest.json", "wallet/background.js"]
  for (const path of paths) writeFileSync(join(root, path), path)
  const make = ["prepare", "--bundle", root, "--release", release, "--node", "node", "--runtime", "runtime.wasm",
    "--genesis", "genesis.json", "--wallet", "wallet", "--genesis-hash", genesis]
  const bytes = execFileSync(process.execPath, [verifier, ...make])
  assert.deepEqual(execFileSync(process.execPath, [verifier, ...make]), bytes)
  const original = generateKeyPairSync("ml-dsa-65")
  const publicPem = original.publicKey.export({ format: "pem", type: "spki" })
  const pin = createHash("sha256").update(original.publicKey.export({ format: "der", type: "spki" })).digest("hex")
  writeFileSync(publicFile, publicPem)
  writeFileSync(manifest, bytes)
  const valid = sign(null, bytes, original.privateKey)
  writeFileSync(signature, valid)
  const verify = (version = release, pinned = pin, expectedGenesis = genesis) => spawnSync(process.execPath, [verifier, "verify", "--bundle", root,
    "--public-key", publicFile, "--pin", pinned, "--release", version, "--expected-genesis", expectedGenesis, "--manifest", manifest, "--signature", signature],
    { encoding: "utf8" })
  const reject = (result, pattern) => { assert.notEqual(result.status, 0); assert.match(result.stderr, pattern) }
  assert.match(verify().stdout, /Verified local-pq-v32 \(5 files\)/)
  reject(verify("mainnet"), /Wrong release/)
  reject(verify(release, pin, "0x" + "ab".repeat(32)), /independently expected network/)
  for (const path of paths) {
    writeFileSync(join(root, path), "different")
    reject(verify(), /inventory differs/)
    writeFileSync(join(root, path), path)
  }
  rmSync(join(root, "wallet/background.js"))
  reject(verify(), /inventory differs/)
  symlinkSync(join(root, "node"), join(root, "wallet/background.js"))
  reject(verify(), /special files/)
  rmSync(join(root, "wallet/background.js"))
  writeFileSync(join(root, "wallet/background.js"), "wallet/background.js")
  writeFileSync(join(root, "wallet/extra.js"), "extra")
  reject(verify(), /inventory differs/)
  rmSync(join(root, "wallet/extra.js"))
  writeFileSync(manifest, Buffer.concat([bytes, Buffer.from(" ")]))
  reject(verify(), /Invalid release signature/)
  writeFileSync(manifest, bytes)
  const other = generateKeyPairSync("ml-dsa-65")
  writeFileSync(publicFile, other.publicKey.export({ type: "spki", format: "pem" }))
  writeFileSync(signature, sign(null, bytes, other.privateKey))
  reject(verify(), /trusted fingerprint/)
  writeFileSync(publicFile, publicPem)
  reject(verify(), /Invalid release signature/)
  writeFileSync(signature, valid)
  const nonPq = generateKeyPairSync("ed25519")
  writeFileSync(publicFile, nonPq.publicKey.export({ type: "spki", format: "pem" }))
  reject(verify(), /requires an ML-DSA-65/)
  writeFileSync(publicFile, publicPem)
  assert.equal(readFileSync(signature).length, 3309)
  assert.equal(verify().status, 0)
})

test("a founding release must ship the code and block zero from the same mainnet preparation", t => {
  const root = mkdtempSync(join(tmpdir(), "silt-genesis-release-"))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  const wasm = Buffer.from("practice runtime")
  const spec = { id: "silt-mainnet", protocolId: "silt-mainnet", chainType: "Live",
    properties: { tokenSymbol: "SILT", tokenDecimals: 9, ss58Format: 42 },
    genesis: { raw: { top: { "0x3a636f6465": "0x" + wasm.toString("hex") } } } }
  const sha = data => createHash("sha256").update(data).digest("hex")
  const prepare = () => spawnSync(process.execPath, [verifier, "prepare", "--mainnet-genesis", "--bundle", root,
    "--node", "node", "--runtime", "runtime.wasm", "--wallet", "wallet.zip", "--genesis", "mainnet.json",
    "--genesis-hash", genesis, "--release", "silt-mainnet-practice"], { encoding: "utf8" })
  const stage = (declaredGenesis, runtime) => {
    writeFileSync(join(root, "node"), "node")
    writeFileSync(join(root, "wallet.zip"), "wallet")
    writeFileSync(join(root, "runtime.wasm"), runtime)
    writeFileSync(join(root, "mainnet.json"), JSON.stringify(spec))
    writeFileSync(join(root, "genesis-report.json"), JSON.stringify({ genesisHash: declaredGenesis,
      rawSpecSha256: sha(JSON.stringify(spec)), runtimeSha256: sha(runtime) }))
  }
  stage(genesis, wasm)
  assert.equal(prepare().status, 0)
  stage("0x" + "cc".repeat(32), wasm)
  assert.match(prepare().stderr, /Genesis report differs/)
  stage(genesis, Buffer.from("another reviewed binary"))
  assert.match(prepare().stderr, /differs from the code embedded/)
  spec.chainType = "Local"
  stage(genesis, wasm)
  assert.match(prepare().stderr, /Expected a Silt mainnet/)
})
