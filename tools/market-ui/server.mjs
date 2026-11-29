import { randomBytes } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { pathToFileURL } from 'node:url';
import { DemoMarket } from './market.mjs';

const assets = new Map([
  ['/', ['index.html', 'text/html; charset=utf-8']],
  ['/index.html', ['index.html', 'text/html; charset=utf-8']],
  ['/styles.css', ['styles.css', 'text/css; charset=utf-8']],
  ['/app.js', ['app.js', 'text/javascript; charset=utf-8']],
  ['/api/rehearsal', ['verified-depth.json', 'application/json; charset=utf-8']],
]);

function json(response, status, body) {
  response.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8' });
  response.end(JSON.stringify(body));
}

async function input(request) {
  let size = 0;
  const chunks = [];
  for await (const bytes of request) {
    size += bytes.length;
    if (size > 2048) throw new Error('Order exceeds the request size limit.');
    chunks.push(bytes);
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'));
}

export function makeServer() {
  const market = new DemoMarket();
  const sessions = new Map();
  const server = createServer(async (request, response) => {
    response.setHeader('Cache-Control', 'no-store');
    response.setHeader('X-Content-Type-Options', 'nosniff');
    response.setHeader('Referrer-Policy', 'no-referrer');
    response.setHeader('Content-Security-Policy',
      "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'");
    const host = request.headers.host;
    const port = server.address().port;
    const validHosts = port === 80 ? ['localhost', '127.0.0.1'] : ['localhost:' + port, '127.0.0.1:' + port];
    if (!validHosts.includes(host)) return json(response, 403, { error: 'Open this demo on the loopback interface.' });
    const origin = 'http://' + host;
    const path = request.url.split('?', 1)[0];
    if (request.method === 'GET' && assets.has(path)) {
      const [file, mime] = assets.get(path);
      try {
        const contents = await readFile(new URL(file, import.meta.url));
        response.writeHead(200, { 'Content-Type': mime });
        response.end(contents);
      } catch {
        json(response, 404, { error: 'Market interface asset unavailable.' });
      }
      return;
    }
    const write = request.method === 'POST' && ['/api/orders', '/api/cancel'].includes(path);
    if (!write && !(request.method === 'GET' && path === '/api/state')) {
      return json(response, 404, { error: 'Unknown market route.' });
    }
    if (request.headers['sec-fetch-site'] === 'cross-site' ||
        (request.headers.origin && request.headers.origin !== origin) ||
        (write && request.headers.origin !== origin)) {
      return json(response, 403, { error: 'Use this local market window to place orders.' });
    }
    const cookie = (request.headers.cookie ?? '').split(';').map(part => part.trim())
      .find(part => /^silt_market=[0-9a-f]{48}$/.test(part));
    let actor = sessions.get(cookie?.slice('silt_market='.length));
    if (!actor) {
      if (write) return json(response, 403, { error: 'Reload this market to create a demo account.' });
      if (sessions.size >= 64) return json(response, 503, { error: 'All demo accounts are in use. Restart the local demo to reset it.' });
      const token = randomBytes(24).toString('hex');
      actor = market.openAccount();
      sessions.set(token, actor);
      response.setHeader('Set-Cookie', 'silt_market=' + token + '; Path=/api; HttpOnly; SameSite=Strict');
    }
    if (!write) return json(response, 200, market.view(actor));
    if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
      return json(response, 415, { error: 'Send an application/json order.' });
    }
    try {
      const body = await input(request);
      const message = path === '/api/orders' ? market.place(actor, body) : market.cancel(actor, body);
      json(response, 200, { state: market.view(actor), message });
    } catch (error) {
      json(response, 400, { error: error instanceof SyntaxError ? 'Unreadable order JSON.' : error.message });
    }
  });
  server.requestTimeout = 15_000;
  return server;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  if (args.length && (args.length !== 2 || args[0] !== '--port' || !/^\d+$/.test(args[1]) ||
      !Number.isSafeInteger(Number(args[1])) || Number(args[1]) > 65535)) {
    console.error('Usage: node tools/market-ui/server.mjs [--port 8787]');
    process.exitCode = args[0] === '--help' ? 0 : 1;
  } else {
    const port = args.length ? Number(args[1]) : 8787;
    const server = makeServer();
    server.on('error', error => {
      console.error('Could not start Silt market: ' + error.message);
      process.exitCode = 1;
    });
    server.listen(port, '127.0.0.1', () => {
      console.log('Silt reference market: http://127.0.0.1:' + server.address().port + '/');
    });
  }
}
