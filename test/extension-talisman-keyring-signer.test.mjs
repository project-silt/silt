import assert from "node:assert/strict";
import {readFile} from "node:fs/promises";
import {test} from "node:test";
import {exportWalletKey, importWalletKey, importBittensorWallet, signTransfer} from "../tools/browser-extension/wallet.js";
import {identityFromSeed, signFromKeyring, withBittensorSecret} from "../tools/silt-wallet/apps/extension/src/core/domains/accounts/silt-wallet.js";

test("canonical Talisman keyring adapter preserves the existing Silt identities and reviewed transfer encoding", async t => {
  const url = new URL("../tools/browser-extension/wallet-crypto.wasm",import.meta.url);
  const forkWasm = new URL("../tools/silt-wallet/apps/extension/public/silt-crypto/wallet-crypto.wasm",import.meta.url);
  const bytes = await readFile(url);
  assert.deepEqual(await readFile(forkWasm),bytes);
  const originalFetch = globalThis.fetch, originalChrome = globalThis.chrome;
  globalThis.chrome = {runtime:{getURL:p=>"chrome-extension://test/"+p}};
  globalThis.fetch = async address => {
    assert.ok([url.href,"chrome-extension://test/silt-crypto/wallet-crypto.wasm"].includes(String(address)));
    return new Response(bytes);
  };
  t.after(()=>{globalThis.fetch=originalFetch;if(originalChrome) globalThis.chrome=originalChrome;else delete globalThis.chrome;});
  const request = {genesis:"ab".repeat(32),nonce:"9",ticker:"SILT",to:"f1".repeat(32),operation:"transfer",amount:"1"};
  const key = Uint8Array.from({length:32},(_,i)=>i);
  const pq = await importWalletKey(key,"disposable test password");
  const id = await identityFromSeed(key,"ml-dsa-65");
  assert.equal(id.address,pq.address);
  assert.deepEqual(await signFromKeyring(key.slice(),"ml-dsa-65",pq.address,"transfer",request),
    await signTransfer(pq.vault,"disposable test password",request));
  await assert.rejects(signFromKeyring(key.slice(),"ml-dsa-65","wrong","transfer",request),/does not match/);
  const words = "bottom drive obey lake curtain smoke basket hold race lonely fit walk";
  const legacy = await importBittensorWallet(words,"disposable test password","//Alice");
  await withBittensorSecret(words,"//Alice","",async privateKey => {
    const identity = await identityFromSeed(privateKey,"sr25519");
    assert.equal(identity.address,legacy.address);
    assert.equal(identity.bittensorAddress,"5GrwvaEF5zXb26Fz9rcQpDWS57CtERHpNehXCPcNoHGKutQY");
    const signed = await signFromKeyring(privateKey.slice(),"sr25519",identity.address,"transfer",request);
    assert.equal(signed.account,legacy.account);
    const original = await exportWalletKey(legacy.vault,"disposable test password");
    assert.deepEqual(privateKey,original);
    original.fill(0);
  });
});
