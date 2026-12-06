// Replay the shipped browser verifier offline from the public quorum rotation archive.
import assert from "node:assert/strict"
import {readFileSync} from "node:fs"
import {dirname, join} from "node:path"
import {fileURLToPath, pathToFileURL} from "node:url"
import {gunzipSync} from "node:zlib"
import {Worker as Thread} from "node:worker_threads"

const here = dirname(fileURLToPath(import.meta.url))
const extension = join(here, "../../../tools/silt-wallet/apps/extension")
const scripts = join(extension, "public/silt-pq")
const prefix = process.argv[2]
if (!prefix) throw new Error("Supply the rotation archive prefix from record_rotations.py")
const anchor = JSON.parse(readFileSync(prefix + "anchor.json"))
const history = gunzipSync(readFileSync(prefix + "history.ndjson.gz")).toString().trim().split("\n").map(JSON.parse)
const moduleUrl = pathToFileURL(join(extension, "src/ui/domains/Silt/chain/scp-finality.js")).href
const threads = [], storage = new Map()

class BrowserWorker {
  constructor() {
    const thread = new Thread(`
      const {workerData, parentPort} = require("node:worker_threads")
      const {readFileSync} = require("node:fs")
      const {join} = require("node:path")
      global.self = global
      global.importScripts = name => require("node:vm").runInThisContext(readFileSync(join(workerData,name),"utf8"))
      global.fetch = name => Promise.resolve(new Response(readFileSync(join(workerData,name)), {headers:{"Content-Type":"application/wasm"}}))
      global.postMessage = value => parentPort.postMessage(value)
      importScripts("scp-worker.js")
      parentPort.on("message", data => self.onmessage({data}))
    `, {eval:true, workerData:scripts})
    thread.on("message", data => this.onmessage({data}))
    thread.on("error", error => this.onerror(error))
    this.postMessage = data => thread.postMessage(data)
    this.terminate = () => thread.terminate()
    threads.push(thread)
  }
}

globalThis.Worker = BrowserWorker
globalThis.chrome = {runtime:{getURL:name=>name}, storage:{local:{
  get: async key => ({[key]:storage.get(key)}),
  set: async items => { for (const [key, value] of Object.entries(items)) storage.set(key,value) },
}}}
if (!navigator.locks) Object.defineProperty(navigator, "locks", {value:{request:(_,run)=>run()}})
const profile = {genesis:"0x"+anchor.genesis, scp:anchor}
const hashes = history.map(row => "0x"+row.certificate.value)
const first = history[0].certificate.slot
function rpc(omit) {
  return async (method, param) => {
    if (method === "chain_getBlockHash") return hashes[param-first]
    const row = history[hashes.indexOf(param)]
    if (method === "chain_getHeader") return row.header
    if (method === "chain_getBlock") {
      const justifications = row.certificate.slot === omit ? [] : [
        ["0x53534350","0x"+Buffer.from(JSON.stringify(row.certificate)).toString("hex")],
      ]
      return {justifications}
    }
    throw new Error("Unexpected RPC method " + method)
  }
}
try {
  const current = await import(moduleUrl)
  const tip = hashes.at(-1)
  assert.equal(await current.verifiedHead(rpc(),profile,tip), tip)
  assert.equal(storage.size, 1)
  const restarted = await import(moduleUrl + "?restart")
  await assert.rejects(restarted.verifiedHead(rpc(),profile,hashes.at(-2)), /backwards/)
  assert.equal(await restarted.verifiedHead(rpc(),profile,tip),tip)
  let missing = 0
  for (let next=anchor.successor; next; next=next.successor) {
    storage.clear()
    await assert.rejects(restarted.verifiedHead(rpc(next.startHeight-1),profile,tip), /certificate/)
    assert.equal(storage.size,0)
    missing++
  }
  console.log(JSON.stringify({headers:history.length,finalized:tip,departingCertificatesRequired:missing,
    olderCertifiedHeadRefusedAfterRestart:true, verifier:"extension JavaScript and Go Wasm under Node"}))
} finally {
  await Promise.all(threads.map(thread=>thread.terminate()))
}
