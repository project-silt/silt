// Exercise the actual read clients against a private launcher's pinned observer.
import assert from "node:assert/strict";
import {execFileSync} from "node:child_process";
import {createHash} from "node:crypto";
import {readFileSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {createExplorer} from "../../tools/siltapp/live.mjs";
import {Store} from "../../tools/siltapp/history/store.mjs";
import {syncStep} from "../../tools/siltapp/history/sync.mjs";
import {decodeBlock} from "../../tools/siltapp/history/decode.mjs";
import {rpc} from "../../tools/siltapp/vendor/wallet-network.mjs";

const [home, helper, output] = process.argv.slice(2);
assert(home && helper && output, "provide a private network directory, native PQ RPC helper, and receipt path");
const meta = JSON.parse(readFileSync(join(home,"network.json")));
const network = {endpoint:meta.endpoint, genesis:meta.genesis};
const url = new URL(meta.endpoint);
assert(meta.ready && meta.chain_id.startsWith("silt_private_") && meta.transport === "pq-tls-v1");
assert(url.protocol === "https:" && url.hostname === "127.0.0.1");
const pin = join(home, meta.rpc_certificate);
const digest = createHash("sha256").update(readFileSync(pin)).digest("hex");
assert.equal(meta.transport_pins["observer:rpc"], digest);

function pinned(method, ...params) {
  const wire = execFileSync(helper, ["-endpoint", network.endpoint, "-certificate", pin], {
    input:JSON.stringify({jsonrpc:"2.0", id:1, method, params}), encoding:"utf8", timeout:18000, maxBuffer:8*1024*1024,
  });
  const reply = JSON.parse(wire);
  assert.equal(reply.jsonrpc, "2.0");
  assert.equal(reply.id, 1);
  if (reply.error) throw Error(reply.error.message);
  return reply.result;
}
async function observed(run) {
  try { return {ok:true, result:await run()}; }
  catch (e) { return {ok:false, error:e.message, cause:e.cause?.code ?? e.cause?.message}; }
}
assert.equal(pinned("chain_getBlockHash", 0), meta.genesis);
const head = pinned("chain_getFinalizedHead");
const version = pinned("state_getRuntimeVersion", head);
assert.equal(version.specName, "silt-pq");
const record = {genesis:meta.genesis, finalizedHead:head, runtime:version.specVersion, pinSha256:digest,
  nativePinnedRpc:true, nodeVersion:process.version};
async function explorer(request) {
  const view = await createExplorer(network, request).loadNetwork(null, null, false);
  return {genesis:view.genesis, height:view.height};
}
async function history(call) {
  const store = new Store(":memory:", meta.genesis);
  try {
    await syncStep(store, call, decodeBlock, {batchSize:3});
    assert.equal(store.hashAt(0), meta.genesis);
    assert.equal(store.tip().height, 2);
    return store.tip();
  } finally { store.close(); }
}
record.explorerDefault = await observed(() => explorer());
record.explorerWithPinnedReader = await observed(() => explorer((_endpoint, ...args) => pinned(...args)));
record.historyDefault = await observed(() => history((...args) => rpc(meta.endpoint, ...args)));
record.historyWithPinnedReader = await observed(() => history(pinned));
writeFileSync(output, JSON.stringify(record, null, 2)+"\n");
console.log(JSON.stringify(record));
