import assert from 'node:assert/strict';
import { after, test } from 'node:test';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createWallet, exportWalletKey, importWalletKey, importBittensorWallet, importBittensorKeyFile,
  exportBittensorKeyFile, parseAddress, signBuyPlan, signStake, signTrade, signTransfer, unlockWallet } from '../tools/browser-extension/wallet.js';
import { createHash } from 'node:crypto';

const artifact = new URL('../tools/browser-extension/wallet-crypto.wasm', import.meta.url);
const wasm = await readFile(artifact);
const originalFetch = globalThis.fetch;
globalThis.fetch = async url => {
  assert.equal(String(url), String(artifact));
  return new Response(wasm);
};
after(() => { globalThis.fetch = originalFetch; });
const password = 'disposable test password';
const seed = Uint8Array.from({ length: 32 }, (_, i) => i);
const id = { account: '3f5e9cbb4fca438316e0a1bede46c13c330aec2ccfd82e15f2de3d94cab0cd71',
  address: '5DVnymdWAz6kCRxKZj7VvrQQLGMgy9xivQ9LTYad2xbeQCy3' };
const common = { genesis: 'ab'.repeat(32), nonce: '18446744073709551614' };
const config = { operation: 'configure', ticker: 'VEC', bps: 1000, maxPrice: 800, maxSpend: 250000000 };

test('both signers encode the exact recipient and grain amount for native and alpha transfers', async () => {
  const to = 'f1'.repeat(32), amount = '18446744073709551615';
  const request = {...common,operation:'transfer',to,amount};
  const pq = await importWalletKey(seed,password);
  const sr = await importBittensorWallet('bottom drive obey lake curtain smoke basket hold race lonely fit walk',password,'//Alice');
  for (const {vault} of [pq,sr]) {
    for (const ticker of ['SILT','ABCDEFGHIJKL']) {
      const signed = await signTransfer(vault,password,{...request,ticker});
      const bytes = Buffer.from(signed.extrinsic.slice(2),'hex').subarray(5);
      const prefix = ticker === 'SILT' ? [3,0,3] : [3,0,0,1,48,...Buffer.from(ticker)];
      assert.equal(bytes.readBigUInt64LE(),BigInt(common.nonce));
      assert.deepEqual([...bytes.subarray(8,8 + prefix.length)],prefix);
      assert.equal(bytes.subarray(8 + prefix.length,40 + prefix.length).toString('hex'),to);
      assert.equal(bytes.readBigUInt64LE(40 + prefix.length),BigInt(amount));
    }
  }
  for (const malformed of [{to:'1234'},{amount:0},{nonce:(2n ** 64n)-1n},{ticker:'a'},{unknown:1}]) {
    await assert.rejects(signTransfer(pq.vault,password,{...request,ticker:'GAMMA',...malformed}));
  }
});

test('Bittensor recovery, explicit recipients, v2 backup and native sr25519 key files', async () => {
  // Published sp-core fixtures: these identities are public development accounts.
  const words = 'bottom drive obey lake curtain smoke basket hold race lonely fit walk';
  const raw = 'd43593c715fdd31c61141abd04a99fd6822c8558854ccde39a5684e7a56da27d';
  const hard = await importBittensorWallet(words,password,'//Alice');
  const soft = await importBittensorWallet(words,password,'/Alice');
  assert.equal((await parseAddress(soft.bittensorAddress)).account,'d6c71059dbbe9ad2b0ed3f289738b800836eb425544ce694825285b958ca755e');
  assert.equal((await parseAddress(hard.bittensorAddress)).account,raw);
  assert.equal(hard.account,createHash('sha384').update('silt-sr25519-account-v16\0').update(Buffer.from(raw,'hex')).digest('hex').slice(0,64));
  const {vault,...expected} = hard;
  assert.deepEqual(await parseAddress('bittensor:'+hard.bittensorAddress),expected);
  assert.notEqual(hard.bittensorAddress,hard.address);
  assert.deepEqual(await unlockWallet(vault,password),expected);
  assert.equal(JSON.stringify(vault).includes(words),false);
  await assert.rejects(unlockWallet({...vault,scheme:'ML-DSA-65'},password));
  await assert.rejects(unlockWallet({...vault,bittensorAddress:soft.bittensorAddress},password));
  const file = await exportBittensorKeyFile(vault,password);
  const imported = await importBittensorKeyFile(file,password);
  assert.equal(imported.account,hard.account);
  assert.equal(imported.bittensorAddress,hard.bittensorAddress);
  assert.notEqual(imported.vault.cipher.data,vault.cipher.data);
  assert.equal(Buffer.from(file.subarray(0,8)).toString(),'SILTSR16');
  assert.equal(Buffer.from(file.subarray(8,40)).toString('hex'),raw);
  file[15] ^= 1;
  await assert.rejects(importBittensorKeyFile(file,password));
  await assert.rejects(importBittensorWallet(words.replace('walk','drive'),password));
  await assert.rejects(importBittensorWallet(words,password,'Alice'));
  const signed = await signStake(vault,password,{...common,operation:'nominate',validator:id.account,amount:1});
  assert.equal(signed.account,hard.account);
  const wire = Buffer.from(signed.extrinsic.slice(2),'hex');
  assert.equal(wire.readUInt16LE(0)>>2,wire.length-2);
  assert.deepEqual([...wire.subarray(2,5)],[5,2,1]);
  const auth = wire.subarray(-99);
  assert.equal(auth[0],128); assert.equal(auth.subarray(1,33).toString('hex'),raw);
  assert.equal(auth.readUInt16LE(33),257);
});

test('Silt account derivation and SS58 validation agree with silt-wallet', async () => {
  assert.deepEqual(WebAssembly.Module.imports(await WebAssembly.compile(wasm)), []);
  const identity = await importWalletKey(seed, password);
  assert.equal(identity.account, id.account);
  assert.equal(identity.address, id.address);
  for (const address of [id.account, '0x' + id.account, id.address]) {
    assert.deepEqual(await parseAddress(address), id);
  }
  await assert.rejects(() => parseAddress(id.address.slice(0, -1) + '5'));
  await assert.rejects(() => parseAddress('0x12'));
  await assert.rejects(() => importWalletKey(new Uint8Array(64), password));
});

test('encrypted backups recover the CLI seed and reject password or metadata tampering', async () => {
  const { vault } = await importWalletKey(seed, password);
  const recovered = JSON.parse(JSON.stringify(vault));
  assert.deepEqual(await unlockWallet(recovered, password), id);
  assert.deepEqual(await exportWalletKey(recovered, password), seed);
  const another = await importWalletKey(seed, password);
  assert.notEqual(vault.kdf.salt, another.vault.kdf.salt);
  assert.notEqual(vault.cipher.iv, another.vault.cipher.iv);
  assert.notEqual(vault.cipher.data, another.vault.cipher.data);
  await assert.rejects(() => unlockWallet(vault, 'another test password'));
  const otherAccount = await createWallet(password);
  assert.notEqual(otherAccount.account, id.account);
  await assert.rejects(() => unlockWallet({ ...vault, account: otherAccount.account, address: otherAccount.address }, password));
  await assert.rejects(() => unlockWallet({ ...vault, kdf: { ...vault.kdf, iterations: 1 } }, password));
  const changed = Buffer.from(vault.cipher.data, 'base64');
  changed[0] ^= 1;
  await assert.rejects(() => unlockWallet({ ...vault, cipher: { ...vault.cipher, data: changed.toString('base64') } }, password));
});

test('only validated buy-plan configure and cancel can be signed; both match the native wallet', async () => {
  const { vault } = await importWalletKey(seed, password);
  for (const [plan, txId, extrinsicHash] of [
    [config, 'f2a7628dd57ce30ffa80ed617507740a42587292a550603e657295307f330922', '0xe557d852f253f94297c4cb130783b2abb9c696f69f97a737b1ac1c8c043609ca'],
    [{ operation: 'cancel' }, '8fa1e1156a083b455e355441de8673f09ab71c8c264fe772a955bf19ac243333', '0x0592558fc307e7e4eb88735dff47ad577aa1790d4cb1dbb371ea4530c10223db'],
  ]) {
    const result = await signBuyPlan(vault, password, { ...common, ...plan });
    assert.equal(result.tx_id, txId);
    assert.equal(result.extrinsic_hash, extrinsicHash);
  }
  for (const invalid of [
    { operation: 'transfer' }, { ...config, ticker: 'SILT' }, { ...config, bps: 0 }, { ...config, bps: 10001 },
    { ...config, maxPrice: 2n ** 64n }, { ...config, maxSpend: Number.MAX_SAFE_INTEGER + 1 },
    { ...config, nonce: 2n ** 64n - 1n }, { ...config, genesis: '0x1' }, { operation: 'cancel', to: 'third-party' },
  ]) await assert.rejects(() => signBuyPlan(vault, password, { ...common, ...invalid }));
});

test('four narrowly typed trade signatures match the native SDK vectors to the grain', async () => {
  const { vault } = await importWalletKey(seed, password);
  for (const [operation, tx, extrinsic] of [
    ['buy', 'c9c21da4bd78495e526d93ffcff5261e245d3de7453750843556f16911a2d44f', '0x9275809ecc145e6addcda19d9a456158d26d80fdc9907e005a154f5466188013'],
    ['bid', 'c593caeda3990db226d676ed9159be500ddf47ae5f19bd78e7901f51ef69ce72', '0x2bed603315459a92f4afe3268e68424c81cef6c08363ce7df9036887149201dc'],
    ['ask', 'fe73b737f8a2f5e4eaed69a85378a1e8780584a7ad64845cd54903583368e9dc', '0x2e6835c4f657687ff4654235e7ce58c2678c56a382a6994e2dcfdd3b21b64d2e'],
    ['cancelOrder', '1d5f94aa4797b4e9ee86bdfe9b1ed96ffa097a776a005b3152c94a3c0b17489f', '0x1d1b47d397035511561e2255e43f06876a06efa36066a2239e04751deddb9aad'],
  ]) {
    const args = operation === 'cancelOrder' ? {orderId:'17'} : {quantity:'250000000', price:'101'};
    const signed = await signTrade(vault, password, {...common, operation, ticker:'GAMMA', ...args});
    assert.equal(signed.tx_id, tx);
    assert.equal(signed.extrinsic_hash, extrinsic);
  }
  const buy = {...common, operation:'buy', ticker:'GAMMA', quantity:'250000000', price:'101'};
  for (const fields of [{min_fill:'1'}, {quantity:'0'}, {price:2n**64n}, {operation:'transfer'}, {ticker:'SILT'}, {nonce:-1}]) {
    await assert.rejects(signTrade(vault, password, {...buy,...fields}));
  }
});

test('seven staking encodings match independent silt-wallet signatures including two-byte compact lengths', async () => {
  const {vault} = await importWalletKey(seed,password);
  const validator = '29'.repeat(32), amount = '123456789', ticker = 'LONGALPHA123';
  for (const [request, id] of [
    [{operation:'nominate',validator,amount},'5aae9c0e47a790d2fc4611995965694e089829717589b138de173b3f5ad4bd0a'],
    [{operation:'unbond',amount},'3e76585374984879b108ad23949084f5319eafe02696cb6bb8a1c859b0138d38'],
    [{operation:'unbondSelf',amount},'0901b69fd39e22d4c34bd91d8b0f18a4a3e2e0be84f556cbd9f178c636b87e51'],
    [{operation:'withdraw'},'741e75a112e0aa919890faa3cd7ab3c87b3ceb38bdb13cb11e547d3e706f606a'],
    [{operation:'delegate',validator,amount,ticker},'9f91ea9d9378ab8c22c0ab55b2392b8aa0494e1f182f2eba1cbc4303e62d6fcf'],
    [{operation:'undelegate',validator,amount,ticker},'50e6af51ac0caf29ca14a59ebba69d9198df7d6284b273fca36924fbbe5605cf'],
    [{operation:'undelegate',validator,amount:null,ticker},'17ded0f43cd16c8af5d00ba697446f6a6eb54a4e4fbd0cb322814efa98f9e461']
  ]) {
    const signed = await signStake(vault,password,{...common,...request});
    assert.equal(signed.tx_id,id);
  }
  for (const request of [{operation:'withdraw',amount}, {operation:'delegate',ticker:'SILT',amount,validator},
    {operation:'unbond',amount:null}, {operation:['unbondSelf'],amount}, {operation:'unbondSelf',amount,validator},
    {operation:'nominate',amount,validator:'ab'}, {operation:'delegate',ticker,amount:0,validator}]) {
    await assert.rejects(signStake(vault,password,{...common,...request}));
  }
});

test('encrypted backups reject unknown, missing and inherited fields before import', async () => {
  const {vault} = await importWalletKey(seed, password);
  for (const extra of [
    {...vault, memo: 'unprotected note'},
    {...vault, kdf: {...vault.kdf, memo: 'unprotected note'}},
    {...vault, cipher: {...vault.cipher, memo: 'unprotected note'}},
    {...vault, kdf: Object.assign(Object.create({salt: vault.kdf.salt}),
      {name: vault.kdf.name, iterations: vault.kdf.iterations})},
    {...vault, cipher: {name: vault.cipher.name, iv: vault.cipher.iv}},
  ]) await assert.rejects(unlockWallet(extra, password), /Unsupported Silt wallet backup/);
  assert.deepEqual(await unlockWallet(JSON.parse(JSON.stringify(vault)), password), id);
});

if (process.env.SILT_WALLET_BIN) {
  test('browser and native wallet unlock one another’s sr25519 files and verify the reviewed call', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'silt-browser-sr-roundtrip-'));
    const native = (args, input) => JSON.parse(execFileSync(process.env.SILT_WALLET_BIN, args,
      {input: JSON.stringify(input), encoding: 'utf8'}));
    const phrase = 'bottom drive obey lake curtain smoke basket hold race lonely fit walk';
    const path = '/Alice//17';
    const tx = {genesis:'ab'.repeat(32), nonce:1, action:{Paid:{fee:'Native',call:{Stake:{UnbondSelf:{amount:7}}}}}};
    try {
      const browser = await importBittensorWallet(phrase, password, path);
      const exported = join(dir, 'from-browser.key');
      await writeFile(exported, await exportBittensorKeyFile(browser.vault, password), {mode:0o600});
      const nativeSignature = native(['sign', exported], {...tx, wallet_password:password});
      assert.equal(nativeSignature.account, browser.account);
      const generated = join(dir, 'from-native.key');
      const identity = native(['import-sr25519', generated], {uri:phrase + path, password});
      assert.equal(identity.address, browser.address);
      const restored = await importBittensorKeyFile(new Uint8Array(await readFile(generated)), password);
      assert.equal(restored.bittensorAddress, identity.bittensor_address);
      const signed = await signStake(restored.vault, password,
        {operation:'unbondSelf', genesis:tx.genesis, nonce:tx.nonce, amount:7});
      const verified = native(['assemble-sr25519'], {...tx, public_key:identity.public_key, signature:signed.extrinsic.slice(-128)});
      assert.equal(verified.extrinsic, signed.extrinsic);
    } finally {
      await rm(dir, {recursive:true, force:true});
    }
  });

  test('random account signs plan, market and validator exit extrinsics identically to the native CLI', async () => {
    const dir = await mkdtemp(join(tmpdir(), 'silt-extension-roundtrip-'));
    const path = join(dir, 'wallet.key');
    const native = (args, input) => JSON.parse(execFileSync(process.env.SILT_WALLET_BIN, args,
      { input: input ? JSON.stringify(input) : undefined, encoding: 'utf8' }));
    try {
      const wallet = await createWallet(password);
      const raw = await exportWalletKey(wallet.vault, password);
      try { await writeFile(path, raw, { flag: 'wx', mode: 0o600 }); }
      finally { raw.fill(0); }
      assert.deepEqual(native(['address', path]), { account: wallet.account, address: wallet.address });
      for (const plan of [config, { operation: 'cancel' }]) {
        const genesis = '41'.repeat(32);
        const nonce = 7;
        const signed = await signBuyPlan(wallet.vault, password, { genesis, nonce, ...plan });
        const call = plan === config ? { Configure: { asset: [86, 69, 67], bps: 1000, max_price: 800, max_spend: 250000000 } } : 'Cancel';
        const expected = native(['sign', path], { genesis, nonce, action: { Paid: { fee: 'Native', call: { RewardBuy: call } } } });
        for (const key of ['account', 'tx_id', 'extrinsic_hash', 'extrinsic']) assert.equal(signed[key], expected[key]);
      }
      const asset = [...Buffer.from('GAMMA')];
      const genesis = '74'.repeat(32), nonce = 12, quantity = 94000, price = 13, orderId = 19;
      for (const [operation, action] of [
        ['buy', {Immediate:{asset,side:'Buy',price,quantity,min_fill:quantity}}],
        ['bid', {PassiveBuy:{asset,price,quantity}}],
        ['ask', {PassiveSell:{asset,price,quantity}}],
        ['cancelOrder',{Cancel:{asset,id:orderId}}],
      ]) {
        const request = {operation, genesis, nonce, ticker:'GAMMA', ...(operation === 'cancelOrder' ? {orderId} : {quantity, price})};
        const signed = await signTrade(wallet.vault,password,request);
        const expected = native(['sign', path], {genesis, nonce, action:{Paid:{fee:'Native',call:{Market:action}}}});
        for (const key of ['account','tx_id','extrinsic_hash','extrinsic']) assert.equal(signed[key],expected[key]);
      }
      const exit = await signStake(wallet.vault,password,{genesis,nonce,operation:"unbondSelf",amount:"150000000"});
      const nativeExit = native(["sign",path],{genesis,nonce,action:{Paid:{fee:"Native",call:{Stake:{UnbondSelf:{amount:150000000}}}}}});
      for (const key of ["account","tx_id","extrinsic_hash","extrinsic"]) assert.equal(exit[key],nativeExit[key]);
    } finally { await rm(dir, { recursive: true, force: true }); }
  });
}

test('reviewed book fee and staked-withdrawal limits match independent native signatures', async () => {
  const {vault} = await importWalletKey(seed, password);
  const fee = {ticker:'LONGALPHA123', minPrice:'27', maxTokens:'1234567000', maxChange:'0', validUntil:432};
  const validator = '29'.repeat(32), amount = '123456789', ticker = fee.ticker;
  const fromStake = {...fee,validator};
  for (const [sign,request,hash] of [
    [signTrade,{operation:'ask',quantity:'250000000',price:'101',ticker:'GAMMA',fee},'0x016f1960a4dcb4b6b280a35d0dc0dba83df135a7b07ea37331a2515ce41ef318'],
    [signBuyPlan,{...config,ticker:'GAMMA',fee},'0x733b51d3b8ff76afb99540d15b2c3e5e4b017d8fb64a3cb80058a813b7c0546b'],
    [signBuyPlan,{operation:'cancel',fee},'0xf12127f01fc7756f784ee4718313c193da7f9c240b1b9a8ec7d41084e67da82c'],
    [signStake,{operation:'delegate',validator,amount,ticker,fee},'0x081e3dea5eadea5bb2a7eb11fc5d42c761d90b53d0569927252653fabb23fbc2'],
    [signStake,{operation:'withdraw',fee},'0xe45c21fa8934d226fb1e15266ed38be376f03dae508c8794ce9432ef55b24d7b'],
    [signStake,{operation:'unbondSelf',amount,fee},'0x64611f5de809345fa3f2bda13e51dff884a8ca87b66fa98faaf21896ed1ba7b3'],
    [signStake,{operation:'undelegate',validator,amount,ticker,fee:fromStake},'0x3b755a826fd0d193697b07791a05bc3ede7e8e78d9857b08af86784733e151a0'],
    [signStake,{operation:'undelegate',validator,amount:null,ticker,fee:fromStake},'0x34fab2d2f00db81fb1b3fde9d7dfd8e3a57c8726ec2f95ef53f26537a937a204'],
  ]) {
    const signed = await sign(vault,password,{...common,...request});
    assert.equal(signed.extrinsic_hash,hash);
  }
  for (const patch of [{ticker:'SILT'},{minPrice:'0'},{maxTokens:'0'},{maxChange:null},{validUntil:0},
    {validUntil:2**32},{minPrice:'1.1'},{maxTokens:2n**64n},{asset:'GAMMA'}]) {
    await assert.rejects(signBuyPlan(vault,password,{...common,operation:'cancel',fee:{...fee,...patch}}));
  }
  for (const patch of [{operation:'delegate'}, {fee:{...fromStake,ticker:'VEC'}}, {fee:{...fromStake,validator:'30'.repeat(32)}}]) {
    await assert.rejects(signStake(vault,password,{...common,operation:'undelegate',ticker,validator,amount,fee:fromStake,...patch}));
  }
  await assert.rejects(signStake(vault,password,{...common,operation:'nominate',validator,amount,fee}));
});
