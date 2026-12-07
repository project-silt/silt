// Run against the temporary chain and disposable wallets created by sdk_reward_destination.py.
import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {join} from "node:path";
import {setTimeout as delay} from "node:timers/promises";
import {signFromKeyring} from "../../tools/silt-wallet/apps/extension/src/core/domains/accounts/silt-wallet.js";
import {rpc} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/network.js";
import {reviewStake,submitStake} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/staking-rpc.js";
import {reviewTrade,submitTrade} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/trade-rpc.js";
import {locatePlanReceipt} from "../../tools/silt-wallet/apps/extension/src/ui/domains/Silt/chain/plan-rpc.js";

const [endpoint, genesis, home] = process.argv.slice(2);
assert.equal(new URL(endpoint).hostname,"127.0.0.1");
assert.match(home,/\/silt-payee-[\w-]+$/);
const actor = JSON.parse(await readFile(join(home,"wallets/accounts/backer/account.json"),"utf8"));
const validator = JSON.parse(await readFile(join(home,"wallets/accounts/operator/account.json"),"utf8"));
const seed = await readFile(join(home,"wallets/accounts/backer/wallet.key"));
assert.equal(seed.length,32);
const packaged = new URL("../../tools/silt-wallet/apps/extension/public/silt-crypto/wallet-crypto.wasm",import.meta.url);
const fetchNetwork = globalThis.fetch;
globalThis.chrome = {runtime:{getURL:() => packaged.href}};
globalThis.fetch = (url,opts) => url === packaged.href
  ? readFile(packaged).then(bytes => new Response(bytes)) : fetchNetwork(url,opts);
const call=(method,...params)=>rpc(endpoint,method,...params);
const records = [];
try {
  for (const options of [
    {operation:"nominate", amountInput:"0.01", validator:validator.account, destination:"Staked"},
    {operation:"setPayee",destination:"Free"},
    {operation:"sell",quantityInput:"0.005",priceInput:"0.09"},
  ]) {
    const trade = options.operation === "sell";
    const review = await (trade ? reviewTrade : reviewStake)(call,{
      genesis,account:actor.account,ticker:trade ? "GAMMA" : "SILT", ...options});
    if (trade) {
      assert.equal(review.quantity,"5000000");
      assert.equal(review.total,"450000");
    }
    const signed = await signFromKeyring(new Uint8Array(seed), "ml-dsa-65", actor.address, trade ? "trade" : "stake", review.request);
    await (trade ? submitTrade : submitStake)(call,review,signed);
    const deadline = Date.now()+45000;
    let receipt;
    while (!receipt && Date.now()<deadline) {
      await delay(350);
      receipt = await locatePlanReceipt(call,{...review,...signed});
    }
    assert.ok(receipt && !receipt.error,receipt?.error ?? "wallet receipt timeout");
    if (trade) {
      // Holding query 2: SCALE Vec<u8>("GAMMA"), then AccountId32.
      const payload = "0x021447414d4d41" + actor.account;
      const parent = (await call("chain_getHeader", receipt.block)).parentHash;
      const holding = async at => Buffer.from((await call("state_call","SiltApi_holder_query",payload,at)).slice(2),"hex");
      const before = await holding(parent), after = await holding(receipt.block);
      assert.equal(before[0],2); assert.equal(after[0],2);
      assert.equal(before.readBigUInt64LE(1)-after.readBigUInt64LE(1),5_000_000n);
    } else {
      const query = await call("state_call","SiltApi_holder_query","0x65"+actor.account,receipt.block);
      assert.equal(query, options.destination === "Free" ? "0x6500" : "0x6501");
    }
    records.push({operation:options.operation,destination:options.destination,height:receipt.height,tx:signed.extrinsic_hash});
  }
} finally {
  seed.fill(0);
}
console.log(JSON.stringify(records));
