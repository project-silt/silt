// Read-only preflight for the wallet's HTTPS connection in a real Chromium browser.
import { X509Certificate } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { publicWalletPage, connectPreset } from './browser_wallet_connect.mjs';
import { checkExplorerRpc } from './check_explorer_rpc.mjs';

const { values } = parseArgs({ options: {
  endpoint: { type: 'string' }, genesis: { type: 'string' },
  browser: { type: 'string' }, extension: { type: 'string' }, 'wallet-root': { type: 'string' },
  explorer: { type: 'boolean' },
} });
const endpoint = new URL(values.endpoint);
if (endpoint.protocol !== 'https:' || endpoint.search || endpoint.hash || endpoint.username || endpoint.password)
  throw new Error('Supply an HTTPS endpoint without credentials, query, or fragment.');
if (!/^0x[0-9a-f]{64}$/i.test(values.genesis || '')) throw new Error('Supply an independently verified genesis hash.');
const walletRoot = resolve(values['wallet-root'] || 'tools/silt-wallet');
const wallet = await readFile(resolve(walletRoot, 'apps/extension/src/ui/domains/Silt/chain/network.js'), 'utf8');
const { chromium } = createRequire(resolve(walletRoot, 'package.json'))('playwright-core');
const extension = values.extension && resolve(values.extension);
const launch = { executablePath: values.browser, chromiumSandbox: process.getuid?.() !== 0 };
const browser = extension ? null : await chromium.launch(launch);
const context = extension ? await chromium.launchPersistentContext('', {
  ...launch, headless: true, ignoreDefaultArgs: ['--disable-extensions'],
  args: ['--headless=new', '--disable-extensions-except=' + extension, '--load-extension=' + extension],
}) : await browser.newContext({ serviceWorkers: 'block' });
try {
  context.setDefaultTimeout(25000);
  const installed = extension && await publicWalletPage(context, extension, endpoint, true);
  const page = installed ? installed.dashboard : await context.newPage();
  const session = await context.newCDPSession(page);
  await session.send('Network.enable');
  // Serve only our local test page and checked-out wallet module under this origin.
  // Every JSON-RPC response must travel through the browser's real TLS connection.
  const fixture = new URL('/.well-known/silt-browser-probe/page', endpoint).href;
  const module = new URL('/.well-known/silt-browser-probe/wallet.js', endpoint).href;
  if ([fixture, module].includes(endpoint.href)) throw new Error('Choose the actual RPC path.');
  const approved = new Set(['chain_getBlockHash', 'system_chain', 'state_getRuntimeVersion']);
  if (!extension) await context.route('**/*', async route => {
    const request = route.request();
    if (request.method() === 'GET' && request.url() === fixture)
      return route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>Silt RPC check</title>' });
    if (request.method() === 'GET' && request.url() === module)
      return route.fulfill({ contentType: 'text/javascript', body: wallet });
    if (request.method() === 'POST' && request.url() === endpoint.href && approved.has(request.postDataJSON()?.method))
      return route.continue();
    return route.abort();
  });
  const security = [];
  const failures = [];
  session.on('Network.responseReceived', ({ response }) => {
    if (response.url === endpoint.href) security.push({ state: response.securityState, ...response.securityDetails });
  });
  page.on('requestfailed', r => { if (r.url() === endpoint.href) failures.push(r.failure()?.errorText); });
  if (!extension) await page.goto(fixture);
  let identity;
  try {
    identity = extension ? await connectPreset(page, endpoint, values.genesis.toLowerCase()) : await page.evaluate(async ({ module, url, pin }) => {
      const wallet = await import(module);
      return wallet.identify(wallet.endpointConfig(url, pin));
    }, { module, url: endpoint.href, pin: values.genesis });
  } catch (error) {
    throw new Error([error.message, ...failures].join(' '));
  }
  if (security.length < 3 || security.some(s => s.state !== 'secure' || s.protocol !== 'TLS 1.3' ||
                                                s.keyExchangeGroup !== 'X25519MLKEM768'))
    throw new Error('Browser did not negotiate TLS 1.3 with X25519MLKEM768 on every wallet RPC response: ' +
                    JSON.stringify(security.map(s => [s.state, s.protocol, s.keyExchangeGroup])));
  const { tableNames: certificates } = await session.send('Network.getCertificate', { origin: endpoint.origin });
  if (!certificates.length) throw new Error('Browser did not report a server certificate.');
  const leaf = new X509Certificate(Buffer.from(certificates[0], 'base64'));
  const explorer = values.explorer && await checkExplorerRpc(context, endpoint, values.genesis.toLowerCase());
  console.log(JSON.stringify({ ...identity, browser: (await session.send('Browser.getVersion')).product, negotiatedProtocol: security[0].protocol,
    negotiatedKeyExchange: security[0].keyExchangeGroup, leafKeyType: leaf.publicKey.asymmetricKeyType,
    handshakeSignatureIds: [...new Set(security.map(s => s.serverSignatureAlgorithm))],
    leafFingerprintSha256: leaf.fingerprint256, manifestSha256: installed?.manifestSha256,
    verifiedRpcResponses: security.length, explorer: explorer || undefined }, null, 2));
} finally { await context.close(); await browser?.close(); }
