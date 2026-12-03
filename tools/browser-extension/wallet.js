// This module has no storage or RPC access. The host keeps only the encrypted vault.
const VERSION = 1;
const ITERATIONS = 600_000;
const encoder = new TextEncoder();
const decoder = new TextDecoder("ascii");
const U64 = (1n << 64n) - 1n;
let compiled;

function hex(bytes) {
  return Array.from(bytes, byte => byte.toString(16).padStart(2, "0")).join("");
}

function hashBytes(value) {
  if (typeof value !== "string" || !/^(?:0x)?[0-9a-fA-F]{64}$/.test(value)) {
    throw new Error("Expected a 32-byte hex value.");
  }
  return Uint8Array.from(value.replace(/^0x/, "").match(/../g), pair => parseInt(pair, 16));
}

function b64(bytes) {
  return btoa(String.fromCharCode(...bytes));
}

function decode64(value, size) {
  if (typeof value !== "string" || value.length !== 4 * Math.ceil(size / 3)) {
    throw new Error("Invalid wallet backup.");
  }
  const bytes = Uint8Array.from(atob(value), char => char.charCodeAt(0));
  if (bytes.length !== size || b64(bytes) !== value) throw new Error("Invalid wallet backup.");
  return bytes;
}

async function localCrypto(run) {
  if (!compiled) {
    compiled = fetch(new URL("./wallet-crypto.wasm", import.meta.url))
      .then(response => {
        if (!response.ok) throw new Error("Packaged wallet cryptography could not be loaded.");
        return response.arrayBuffer();
      })
      .then(bytes => WebAssembly.compile(bytes))
      .catch(error => { compiled = undefined; throw error; });
  }
  const { exports: wasm } = await WebAssembly.instantiate(await compiled, {});
  const memory = new Uint8Array(wasm.memory.buffer);
  try {
    return run(wasm, memory.subarray(wasm.buffer(), wasm.buffer() + 5500));
  } finally {
    new Uint8Array(wasm.memory.buffer).fill(0);
  }
}

const SR = "sr25519";

function identity(wasm, io) {
  const account = hex(io.subarray(0, 32));
  const size = wasm.encode_address();
  if (!size) throw new Error("Could not encode the Silt address.");
  return { account, address: decoder.decode(io.subarray(0, size)) };
}

export async function parseAddress(value) {
  if (typeof value !== "string") throw new Error("Enter a prefix-42 address.");
  const typed = value.trim().startsWith("bittensor:");
  const text = typed ? value.trim().slice("bittensor:".length) : value.trim();
  return localCrypto((wasm, io) => {
    if (!typed && /^(?:0x)?[0-9a-fA-F]{64}$/.test(text)) {
      io.set(hashBytes(text));
    } else {
      if (!/^[1-9A-HJ-NP-Za-km-z]{45,50}$/.test(text)) throw new Error("Enter a prefix-42 address.");
      io.set(encoder.encode(text));
      if (!wasm.decode_address(text.length)) throw new Error("Invalid prefix-42 address or checksum.");
    }
    return typed ? srIdentity(wasm, io) : identity(wasm, io);
  });
}

function srIdentity(wasm, io) {
  const raw = io.slice(0, 32);
  const bittensorAddress = identity(wasm, io).address;
  io.set(raw);
  wasm.sr_ledger_account();
  return {...identity(wasm, io), bittensorAddress};
}

async function identityFromSeed(seed, scheme) {
  return localCrypto((wasm, io) => {
    io.set(seed);
    if (scheme === SR) {
      if (!wasm.sr_public()) throw new Error("Invalid sr25519 spending key.");
      return srIdentity(wasm, io);
    }
    wasm.account_from_seed();
    return identity(wasm, io);
  });
}

async function encryptionKey(password, salt) {
  if (typeof password !== "string" || password.length < 12) throw new Error("Use a password of at least 12 characters.");
  const bytes = encoder.encode(password);
  try {
    const input = await crypto.subtle.importKey("raw", bytes, "PBKDF2", false, ["deriveKey"]);
    return await crypto.subtle.deriveKey({ name: "PBKDF2", salt, iterations: ITERATIONS, hash: "SHA-256" },
      input, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
  } finally {
    bytes.fill(0);
  }
}

function cipherParams(iv, { account, address, bittensorAddress }) {
  return { name: "AES-GCM", iv, tagLength: 128,
    additionalData: encoder.encode(JSON.stringify(bittensorAddress
      ? ["silt-wallet", 2, SR, account, address, bittensorAddress]
      : ["silt-wallet", VERSION, "ML-DSA-65", account, address])) };
}

export async function importWalletKey(seed, password) {
  if (!(seed instanceof Uint8Array) || seed.length !== 32) throw new Error("A Silt wallet.key file contains exactly 32 bytes.");
  return encryptSpendingKey(seed, password);
}

async function encryptSpendingKey(seed, password, scheme) {
  const bytes = Uint8Array.from(seed);
  try {
    const id = await identityFromSeed(bytes, scheme);
    const salt = crypto.getRandomValues(new Uint8Array(16));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const key = await encryptionKey(password, salt);
    const encrypted = await crypto.subtle.encrypt(cipherParams(iv, id), key, bytes);
    return { ...id, vault: { type: "silt-wallet", ...(scheme === SR ? {version:2, scheme:SR} : {version:VERSION}), ...id,
      kdf: { name: "PBKDF2-SHA256", iterations: ITERATIONS, salt: b64(salt) },
      cipher: { name: "AES-256-GCM", iv: b64(iv), data: b64(new Uint8Array(encrypted)) } } };
  } finally {
    bytes.fill(0);
  }
}

export async function importBittensorWallet(phrase, password, path = "", phrasePassword = "") {
  const words = encoder.encode(phrase.normalize("NFKD").trim().split(/\s+/u).join(" "));
  const junctions = [...path.matchAll(/(\/\/|\/)([^/]+)/gu)];
  if (words.length > 256 || typeof phrasePassword !== "string" ||
      junctions.map(m => m[0]).join("") !== path || junctions.length > 64) {
    words.fill(0);
    throw new Error("Check the recovery phrase and Substrate derivation path.");
  }
  let entropy, seed, secret;
  const salt = encoder.encode("mnemonic" + phrasePassword);
  try {
    entropy = await localCrypto((wasm, io) => {
      io.set(words);
      const size = wasm.mnemonic_entropy(words.length);
      if (!size) throw new Error("Check the English recovery phrase and word order.");
      return io.slice(0, size);
    });
    // Substrate uses the checked mnemonic entropy as PBKDF2 input.
    const key = await crypto.subtle.importKey("raw", entropy, "PBKDF2", false, ["deriveBits"]);
    seed = new Uint8Array(await crypto.subtle.deriveBits({name:"PBKDF2",hash:"SHA-512",salt,iterations:2048},key,512));
    secret = await localCrypto((wasm, io) => {
      io.set(seed.subarray(0,32)); wasm.sr_expand();
      for (const [, separator, name] of junctions) {
        const label = encoder.encode(name);
        if (label.length > 512) throw new Error("Derivation junction is too long.");
        io.set(label,128);
        crypto.getRandomValues(io.subarray(64,96));
        if (!wasm.sr_derive(label.length, separator.length === 2)) throw new Error("Invalid derivation junction.");
      }
      return io.slice(0,64);
    });
    return await encryptSpendingKey(secret,password,SR);
  } finally {
    words.fill(0); salt.fill(0); entropy?.fill(0); seed?.fill(0); secret?.fill(0);
  }
}

export async function createWallet(password) {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  try { return await importWalletKey(seed, password); }
  finally { seed.fill(0); }
}

function hasExactFields(record, fields) {
  return record !== null && typeof record === "object" && !Array.isArray(record) &&
    Reflect.ownKeys(record).length === fields.length && fields.every(field => Object.hasOwn(record, field));
}

export async function exportWalletKey(vault, password) {
  // The validated envelope is also the backup the UI persists and exports.
  // Accept only the encrypted file format so plaintext annotations cannot follow it.
  const sr = vault?.version === 2 && vault.scheme === SR;
  if (!hasExactFields(vault, ["type", "version", "account", "address", "kdf", "cipher", ...(sr ? ["scheme", "bittensorAddress"] : [])]) ||
      !hasExactFields(vault.kdf, ["name", "iterations", "salt"]) ||
      !hasExactFields(vault.cipher, ["name", "iv", "data"]) ||
      vault.type !== "silt-wallet" || (!sr && vault.version !== VERSION) ||
      vault.kdf.name !== "PBKDF2-SHA256" || vault.kdf.iterations !== ITERATIONS ||
      vault.cipher.name !== "AES-256-GCM") throw new Error("Unsupported Silt wallet backup.");
  const id = await parseAddress(sr ? "bittensor:" + vault.bittensorAddress : vault.address);
  if (id.address !== vault.address || id.account !== vault.account || (sr && id.bittensorAddress !== vault.bittensorAddress)) {
    throw new Error("Invalid wallet identity.");
  }
  const salt = decode64(vault.kdf.salt, 16);
  const iv = decode64(vault.cipher.iv, 12);
  const encrypted = decode64(vault.cipher.data, sr ? 80 : 48);
  const key = await encryptionKey(password, salt);
  let bytes;
  try {
    bytes = new Uint8Array(await crypto.subtle.decrypt(cipherParams(iv, id), key, encrypted));
    const derived = await identityFromSeed(bytes, sr ? SR : undefined);
    if (derived.account !== id.account) throw new Error("Mismatched identity.");
    return bytes;
  } catch {
    bytes?.fill(0);
    throw new Error("Incorrect password or damaged wallet backup.");
  }
}

export async function unlockWallet(vault, password) {
  const bytes = await exportWalletKey(vault, password);
  bytes.fill(0);
  return { account: vault.account, address: vault.address, ...(vault.version === 2 ? {bittensorAddress:vault.bittensorAddress} : {}) };
}

const CLI_MAGIC = encoder.encode("SILTSR16");

export async function importBittensorKeyFile(file, password) {
  if (!(file instanceof Uint8Array) || file.length !== 148 || !CLI_MAGIC.every((b,i) => file[i] === b)) {
    throw new Error("Unrecognized siltcli sr25519 key file.");
  }
  const key = await encryptionKey(password,file.subarray(40,56));
  let secret;
  try {
    secret = new Uint8Array(await crypto.subtle.decrypt({
      name:"AES-GCM",iv:file.subarray(56,68),additionalData:file.subarray(0,40)
    },key,file.subarray(68)));
    const id = await identityFromSeed(secret,SR);
    const expected = await parseAddress(hex(file.subarray(8,40)));
    if (id.bittensorAddress !== expected.address) throw new Error("Key identity mismatch.");
    return await encryptSpendingKey(secret,password,SR);
  } catch {
    throw new Error("Incorrect password or damaged sr25519 key file.");
  } finally { secret?.fill(0); }
}

export async function exportBittensorKeyFile(vault, password) {
  if (vault?.scheme !== SR) throw new Error("Select an sr25519 wallet.");
  const secret = await exportWalletKey(vault,password);
  try {
    const file = new Uint8Array(148);
    file.set(CLI_MAGIC); file.set(hashBytes((await parseAddress(vault.bittensorAddress)).account),8);
    crypto.getRandomValues(file.subarray(40,68));
    const key = await encryptionKey(password,file.subarray(40,56));
    file.set(new Uint8Array(await crypto.subtle.encrypt({
      name:"AES-GCM",iv:file.subarray(56,68),additionalData:file.subarray(0,40)
    },key,secret)),68);
    return file;
  } finally { secret.fill(0); }
}

function integer(value, label, min, max) {
  if (typeof value !== "bigint" && !(typeof value === "number" && Number.isSafeInteger(value)) &&
      !(typeof value === "string" && /^(0|[1-9][0-9]{0,19})$/.test(value))) {
    throw new Error(`Invalid ${label}.`);
  }
  const n = BigInt(value);
  if (n < min || n > max) throw new Error(`Invalid ${label}.`);
  return n;
}

// Fee parameters are independent of the call's trading limits. Keep the checked values
// before awaiting the password so no mutable request object can change what is signed.
function bookFee(request) {
  if (!Object.hasOwn(request, "fee")) return null;
  const fee = request.fee;
  const fromStake = fee != null && Object.hasOwn(fee, "validator");
  if (!hasExactFields(fee, ["ticker","minPrice","maxTokens","maxChange","validUntil",...(fromStake ? ["validator"] : [])]) ||
      typeof fee.ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(fee.ticker) || fee.ticker === "SILT" ||
      request.operation === "nominate" || (fromStake && (request.operation !== "undelegate" ||
        request.validator !== fee.validator || request.ticker !== fee.ticker))) {
    throw new Error("Invalid fee funding for this transaction.");
  }
  return {kind:fromStake ? 4 : 1, ticker:encoder.encode(fee.ticker),
    minPrice:integer(fee.minPrice,"fee price floor",1n,U64),
    maxTokens:integer(fee.maxTokens,"fee sale cap",1n,U64),
    maxChange:integer(fee.maxChange,"fee change cap",0n,U64),
    validUntil:Number(integer(fee.validUntil,"fee expiration block",1n,0xffffffffn))};
}

export async function signBuyPlan(vault, password, request) {
  const configure = request?.operation === "configure";
  const fields = ["genesis", "nonce", "operation", ...(configure ? ["ticker", "bps", "maxPrice", "maxSpend"] : []),
    ...(request && Object.hasOwn(request,"fee") ? ["fee"] : [])];
  if ((!configure && request?.operation !== "cancel") || !hasExactFields(request,fields)) {
    throw new Error("Expected a Silt buy-plan configuration or cancellation.");
  }
  const genesis = hashBytes(request.genesis);
  const nonce = integer(request.nonce, "account nonce", 0n, U64 - 1n);
  if (configure && (typeof request.ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(request.ticker) || request.ticker === "SILT")) {
    throw new Error("Expected a registered alpha ticker.");
  }
  const ticker = configure ? encoder.encode(request.ticker) : new Uint8Array();
  const bps = configure ? Number(integer(request.bps, "reward percentage", 1n, 10_000n)) : 0;
  const price = configure ? integer(request.maxPrice, "price ceiling", 1n, U64) : 0n;
  const spend = configure ? integer(request.maxSpend, "spending cap", 1n, U64) : 0n;
  return signLocally(vault, password, genesis, ticker, bookFee(request),
    wasm => wasm.sign_buy_plan(configure ? 0 : 1, nonce, bps, price, spend, ticker.length));
}

export async function signTrade(vault, password, request) {
  const operations = ["buy", "bid", "ask", "cancelOrder"];
  const op = operations.indexOf(request?.operation);
  const cancel = op === 3;
  const fields = ["genesis", "nonce", "operation", "ticker", ...(cancel ? ["orderId"] : ["quantity", "price"]),
    ...(request && Object.hasOwn(request,"fee") ? ["fee"] : [])];
  if (op < 0 || !hasExactFields(request, fields)) throw new Error("Expected a Silt market order or cancellation.");
  if (typeof request.ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(request.ticker) || request.ticker === "SILT") {
    throw new Error("Expected a registered alpha ticker.");
  }
  const ticker = encoder.encode(request.ticker);
  const genesis = hashBytes(request.genesis);
  const nonce = integer(request.nonce, "account nonce", 0n, U64 - 1n);
  const amount = integer(cancel ? request.orderId : request.quantity, cancel ? "order ID" : "quantity", 1n, U64);
  const price = cancel ? 0n : integer(request.price, "limit price", 1n, U64);
  return signLocally(vault, password, genesis, ticker, bookFee(request), wasm => wasm.sign_trade(op, nonce, amount, price, ticker.length));
}

export async function signStake(vault, password, request) {
  const codes = {nominate:0,unbond:1,withdraw:2,delegate:3,undelegate:4,unbondSelf:6};
  const op = typeof request?.operation === "string" && Object.hasOwn(codes,request.operation) ? codes[request.operation] : -1;
  const alpha = op === 3 || op === 4, target = op === 0 || alpha;
  const fields = ["operation","genesis","nonce", ...(target ? ["validator"] : []),
    ...(op === 2 ? [] : ["amount"]), ...(alpha ? ["ticker"] : []), ...(request && Object.hasOwn(request,"fee") ? ["fee"] : [])];
  if (op < 0 || !hasExactFields(request, fields)) throw new Error("Expected a Silt staking instruction.");
  if (target && (typeof request.validator !== "string" || !/^[a-f0-9]{64}$/.test(request.validator))) {
    throw new Error("Expected a validator account.");
  }
  if (alpha && (typeof request.ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(request.ticker) || request.ticker === "SILT")) {
    throw new Error("Expected a subnet alpha ticker.");
  }
  const all = op === 4 && request.amount === null;
  const amount = op === 2 || all ? 0n : integer(request.amount, "staking amount", 1n, U64);
  const nonce = integer(request.nonce, "account nonce", 0n, U64 - 1n);
  const ticker = alpha ? encoder.encode(request.ticker) : new Uint8Array();
  const validator = target ? hashBytes(request.validator) : null;
  return signLocally(vault, password, hashBytes(request.genesis), ticker, bookFee(request), (wasm, io) => {
    if (validator) io.set(validator, 80);
    return wasm.sign_stake(all ? 5 : op, nonce, amount, ticker.length);
  });
}

export async function signTransfer(vault, password, request) {
  const fields = ["operation","genesis","nonce","ticker","to","amount",
    ...(request && Object.hasOwn(request,"fee") ? ["fee"] : [])];
  if (!hasExactFields(request, fields) || request.operation !== "transfer" ||
      typeof request.ticker !== "string" || !/^[A-Z][A-Z0-9]{1,11}$/.test(request.ticker) ||
      typeof request.to !== "string" || !/^[a-f0-9]{64}$/.test(request.to)) {
    throw new Error("Expected a transfer to a Silt receiving account.");
  }
  const target = hashBytes(request.to);
  const nonce = integer(request.nonce,"account nonce",0n,U64 - 1n);
  const amount = integer(request.amount,"transfer amount",1n,U64);
  const ticker = request.ticker === "SILT" ? new Uint8Array() : encoder.encode(request.ticker);
  return signLocally(vault, password, hashBytes(request.genesis), ticker, bookFee(request), (wasm, io) => {
    io.set(target, 80);
    return wasm.sign_transfer(nonce, amount, ticker.length);
  });
}

async function signLocally(vault, password, genesis, ticker, fee, sign) {
  const seed = await exportWalletKey(vault, password);
  try {
    return await localCrypto((wasm, io) => {
      if (vault.version === 2) {
        io[154] = 1; io.set(seed,256); crypto.getRandomValues(io.subarray(320,352));
      } else {
        io.set(seed);
      }
      io.set(genesis, 32); io.set(ticker, 64);
      if (fee) {
        io[112] = fee.kind; io[113] = fee.ticker.length; io.set(fee.ticker,114);
        const data = new DataView(io.buffer,io.byteOffset,io.byteLength);
        data.setBigUint64(126,fee.minPrice,true);
        data.setBigUint64(134,fee.maxTokens,true);
        data.setBigUint64(142,fee.maxChange,true);
        data.setUint32(150,fee.validUntil,true);
      }
      const len = sign(wasm, io);
      if (!len) throw new Error("Could not sign this transaction.");
      return { account: vault.account, address: vault.address, tx_id: hex(io.subarray(0, 32)),
        extrinsic_hash: "0x" + hex(io.subarray(32, 64)), extrinsic: "0x" + hex(io.subarray(64, 64 + len)) };
    });
  } finally {
    seed.fill(0);
  }
}
