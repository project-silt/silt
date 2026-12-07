// Independently runnable with Node's built-in ML-DSA support. No dependencies.
import { createHash, createPublicKey, X509Certificate, verify as verifySignature } from "node:crypto"
import { constants } from "node:fs"
import { lstat, open, readdir, readFile } from "node:fs/promises"
import { join } from "node:path"
import { isIP } from "node:net"
import { parseArgs } from "node:util"

const roles = ["node", "runtime", "wallet", "genesis"]
const format = "silt-release-manifest-v1"
const siteFormat = "silt-reader-site-manifest-v1"
const maxManifestBytes = 8 * 1024 * 1024

function requireValue(condition, message) {
  if (!condition) throw new Error(message)
}

function filename(name) {
  requireValue(typeof name === "string" && /^[A-Za-z0-9_][A-Za-z0-9_.@+ -]*$/.test(name)
    && !name.endsWith(".") && !name.endsWith(" "), "Use portable release filenames")
}

async function publicKey(path) {
  const pem = await readFile(path, "utf8")
  requireValue(pem.trimStart().startsWith("-----BEGIN PUBLIC KEY-----"), "Expected a public SPKI PEM file")
  const key = createPublicKey(pem)
  requireValue(key.asymmetricKeyType === "ml-dsa-65", "Release verification requires an ML-DSA-65 public key")
  const der = key.export({ type: "spki", format: "der" })
  return { key, pin: createHash("sha256").update(der).digest("hex") }
}

async function digestFile(path) {
  const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
  try {
    const st = await file.stat()
    requireValue(st.isFile(), "Release artifacts must be regular files")
    const hash = createHash("sha256")
    let bytes = 0
    for await (const chunk of file.createReadStream({ autoClose: false })) {
      hash.update(chunk)
      bytes += chunk.length
    }
    const after = await file.stat()
    requireValue(bytes === st.size && after.size === st.size && after.mtimeMs === st.mtimeMs
      && after.ctimeMs === st.ctimeMs, "File changed during verification")
    return { bytes, sha256: hash.digest("hex") }
  } finally {
    await file.close()
  }
}

async function siteIdentity(bundle, genesisHash, files) {
  const required = ["index.html", "app.mjs", "reader.mjs", "reader-profile.mjs", "silt-pq/client.mjs",
    "silt-pq/client.wasm", "silt-pq/worker.js", "silt-pq/wasm_exec.js"]
  const paths = new Set(files.map(file => file.path))
  requireValue(required.every(name => paths.has(name)), "Missing required reader site asset")
  const module = await smallFile(join(bundle, "reader-profile.mjs"), 64 * 1024)
  const literal = /^export default (\{[^\n]*\});\n$/.exec(module.toString("utf8"))
  requireValue(literal, "Expected a staged reader profile literal")
  const profile = JSON.parse(literal[1])
  requireValue(profile.genesis === genesisHash && typeof profile.cert === "string", "Reader profile differs from release network")
  const endpoint = new URL(profile.endpoint)
  requireValue(endpoint.protocol === "https:" && !endpoint.username && !endpoint.password && endpoint.href === endpoint.origin + "/",
    "Invalid reader origin")
  const der = Buffer.from(profile.cert, "base64")
  requireValue(der.toString("base64") === profile.cert, "Invalid reader certificate encoding")
  const certificate = new X509Certificate(der)
  const host = endpoint.hostname.replace(/^\[|\]$/g, "")
  requireValue(certificate.raw.equals(der) && !certificate.ca && certificate.publicKey.asymmetricKeyType === "ml-dsa-65" &&
    (isIP(host) ? certificate.checkIP(host) : certificate.checkHost(host)), "Invalid ML-DSA-65 reader endpoint identity")
  return { endpoint: endpoint.href, certificateDerSha256: createHash("sha256").update(der).digest("hex") }
}

async function manifest(bundle, release, genesisHash, artifacts, site = false) {
  requireValue(/^[A-Za-z0-9][A-Za-z0-9._+-]{0,95}$/.test(release), "Invalid release identifier")
  requireValue(/^0x[0-9a-f]{64}$/.test(genesisHash), "Expected a lowercase 32-byte genesis block hash")
  requireValue((await lstat(bundle)).isDirectory(), "Expected a release artifact directory")
  if (!site) {
    for (const role of roles) filename(artifacts[role])
    requireValue(new Set(roles.map(role => artifacts[role])).size === roles.length, "Artifact roles must be distinct")
    for (const role of roles) {
      const st = await lstat(join(bundle, artifacts[role]))
      requireValue(st.isFile() || (role === "wallet" && st.isDirectory()), "Missing file or invalid artifact type for " + role)
    }
  }
  const files = []
  async function visit(prefix) {
    const names = (await readdir(join(bundle, prefix))).sort()
    requireValue(names.length > 0, "Empty release directory: " + prefix)
    const unique = new Set()
    for (const name of names) {
      filename(name)
      requireValue(!unique.has(name.toLowerCase()), "Case-ambiguous release filename: " + name)
      unique.add(name.toLowerCase())
      const path = prefix ? prefix + "/" + name : name
      const full = join(bundle, path)
      const st = await lstat(full)
      if (st.isDirectory()) await visit(path)
      else {
        requireValue(st.isFile(), "Links and special files cannot be release artifacts: " + path)
        files.push({ path, ...await digestFile(full) })
      }
    }
  }
  await visit("")
  const data = site ? { format: siteFormat, release, genesisHash, reader: await siteIdentity(bundle, genesisHash, files), files }
    : { format, release, genesisHash, artifacts: Object.fromEntries(roles.map(r => [r, artifacts[r]])), files }
  const bytes = Buffer.from(JSON.stringify(data, null, 2) + "\n")
  requireValue(bytes.length <= maxManifestBytes, "Release inventory exceeds 8 MiB")
  return bytes
}

async function smallFile(path, limit) {
  const st = await lstat(path)
  requireValue(st.isFile() && st.size <= limit, "Invalid release metadata file")
  return readFile(path)
}

async function verifyMainnetGenesis(bundle, inventory) {
  const { artifacts, files, genesisHash } = inventory
  const digest = role => files.find(file => file.path === artifacts[role]).sha256
  const report = JSON.parse(await smallFile(join(bundle, "genesis-report.json"), 1024 * 1024))
  requireValue(report.genesisHash === genesisHash && report.rawSpecSha256 === digest("genesis")
    && report.runtimeSha256 === digest("runtime"), "Genesis report differs from the release genesis, raw spec or runtime")
  const spec = JSON.parse(await smallFile(join(bundle, artifacts.genesis), 64 * 1024 * 1024))
  requireValue(spec.id === "silt-mainnet" && spec.chainType === "Live" && spec.protocolId === "silt-mainnet"
    && spec.properties?.tokenSymbol === "SILT" && spec.properties?.tokenDecimals === 9
    && spec.properties?.ss58Format === 42, "Expected a Silt mainnet raw specification")
  const embedded = spec.genesis?.raw?.top?.["0x3a636f6465"]
  requireValue(typeof embedded === "string" && embedded.length % 2 === 0 && /^0x[0-9a-fA-F]+$/.test(embedded), "Missing genesis runtime code")
  requireValue(createHash("sha256").update(Buffer.from(embedded.slice(2), "hex")).digest("hex") === digest("runtime"),
    "Distributed runtime differs from the code embedded at genesis")
}

async function main() {
  const [mode, ...argv] = process.argv.slice(2)
  const site = mode === "prepare-site" || mode === "verify-site"
  const verifyFields = ["bundle", "release", "manifest", "signature", "public-key", "pin"]
  const fields = {
    prepare: ["bundle", "release", "genesis-hash", ...roles],
    fingerprint: ["public-key"],
    verify: verifyFields,
    "prepare-site": ["bundle", "release", "genesis-hash"],
    "verify-site": [...verifyFields, "expected-genesis"],
  }[mode]
  requireValue(Array.isArray(fields), "Use prepare, verify, fingerprint, prepare-site or verify-site. See RELEASE-MANIFEST.md for the arguments.")
  const accepted = mode === "verify" ? [...fields, "expected-genesis"] : fields
  const options = Object.fromEntries(accepted.map(name => [name, { type: "string" }]))
  if (mode !== "fingerprint" && !site) options["mainnet-genesis"] = { type: "boolean" }
  const { values } = parseArgs({ args: argv, options })
  for (const name of fields) requireValue(values[name], "Expected --" + name)
  if (mode === "prepare" || mode === "prepare-site") {
    const bytes = await manifest(values.bundle, values.release, values["genesis-hash"], values, site)
    if (values["mainnet-genesis"]) await verifyMainnetGenesis(values.bundle, JSON.parse(bytes))
    process.stdout.write(bytes)
    return
  }
  const { pin, key } = await publicKey(values["public-key"])
  if (mode === "fingerprint") {
    console.log(pin)
    return
  }
  requireValue(values.pin === pin, "Release key differs from the trusted fingerprint")
  const bytes = await smallFile(values.manifest, maxManifestBytes)
  const signature = await smallFile(values.signature, 3309)
  requireValue(signature.length === 3309 && verifySignature(null, bytes, key, signature), "Invalid release signature")
  const data = JSON.parse(bytes)
  requireValue(data.format === (site ? siteFormat : format) && data.release === values.release, "Wrong release or manifest format")
  if (values["expected-genesis"] !== undefined) {
    requireValue(values["expected-genesis"] === data.genesisHash, "Genesis differs from the independently expected network")
  }
  const expected = await manifest(values.bundle, values.release, data.genesisHash, data.artifacts, site)
  requireValue(bytes.equals(expected), "Artifact inventory differs from the signed release")
  if (values["mainnet-genesis"]) await verifyMainnetGenesis(values.bundle, data)
  console.log("Verified %s (%d files). Genesis %s", data.release, data.files.length, data.genesisHash)
}

main().catch(error => {
  console.error("silt-release:", error.message)
  process.exitCode = 1
})
