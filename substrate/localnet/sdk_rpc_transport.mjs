// Exercise the transport probe against a real loopback Silt node through disposable TLS gateways.
import assert from 'node:assert/strict';
import https from 'node:https';
import { once } from 'node:events';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { checkRpcTransport } from '../../packages/silt-testnet/check_rpc_transport.mjs';

const { values } = parseArgs({ options: {
  rpc: { type: 'string' }, genesis: { type: 'string' }, output: { type: 'string' },
} });
const upstream = new URL(values.rpc);
assert(upstream.protocol === 'http:' && upstream.hostname === '127.0.0.1');
const directory = await mkdtemp(join(tmpdir(), 'silt-rpc-transport-'));
const openssl = (...args) => execFileSync('openssl', args, { cwd: directory, stdio: 'pipe' });
try {
  const results = [];
  const negative = [];
  for (const type of ['ecdsa', 'ml-dsa-65']) {
    const generate = type === 'ecdsa' ? ['ec','-pkeyopt','ec_paramgen_curve:P-256'] : ['ML-DSA-65'];
    openssl('req','-x509','-new','-newkey',...generate,'-noenc','-days','1','-subj','/CN=Silt test CA',
            '-addext','basicConstraints=critical,CA:TRUE','-addext','keyUsage=critical,keyCertSign',
            '-keyout','ca.key','-out','ca.pem');
    openssl('req','-new','-newkey',...generate,'-noenc','-subj','/CN=localhost','-keyout','leaf.key','-out','leaf.csr');
    await writeFile(join(directory,'leaf.ext'), 'basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:localhost,IP:127.0.0.1\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n');
    openssl('x509','-req','-in','leaf.csr','-CA','ca.pem','-CAkey','ca.key','-set_serial','2','-days','1',
            '-extfile','leaf.ext','-out','leaf.pem');
    const ca = await readFile(join(directory,'ca.pem'));
    const tls = { key: await readFile(join(directory,'leaf.key')), cert: await readFile(join(directory,'leaf.pem')),
                  minVersion:'TLSv1.3', maxVersion:'TLSv1.3' };
    for (const group of (type === 'ecdsa' ? ['X25519','X25519MLKEM768'] : ['X25519MLKEM768'])) {
      const server = https.createServer({ ...tls, ecdhCurve: group }, async (request,response) => {
        try {
          const chunks = [];
          for await (const chunk of request) chunks.push(chunk);
          const data = JSON.parse(Buffer.concat(chunks).toString());
          assert.deepEqual(data, { jsonrpc:'2.0', id:1, method:'chain_getBlockHash', params:[0] });
          const raw = await fetch(upstream, { method:'POST', headers:{'content-type':'application/json'}, body:JSON.stringify(data) });
          response.writeHead(raw.status, { 'content-type':'application/json' }).end(await raw.text());
        } catch { response.writeHead(400).end(); }
      });
      server.listen(0,'127.0.0.1');
      await once(server,'listening');
      const endpoint = 'https://127.0.0.1:'+server.address().port;
      try {
        const options = { ca, requirePqAuthentication:type === 'ml-dsa-65' };
        if (group === 'X25519') {
          await assert.rejects(checkRpcTransport(endpoint,values.genesis,options), /handshake|alert/i);
          negative.push('classical-only key exchange refused');
        } else {
          results.push(await checkRpcTransport(endpoint,values.genesis,options));
          if (type === 'ecdsa') {
            await assert.rejects(checkRpcTransport(endpoint,values.genesis,{ca,requirePqAuthentication:true}), /handshake|alert|signature/i);
            negative.push('classical-only certificate rejected in strict mode');
          } else {
            await assert.rejects(checkRpcTransport(endpoint,values.genesis), /certificate|issuer/i);
            await assert.rejects(checkRpcTransport(endpoint,'0x'+'ab'.repeat(32),options), /different genesis/i);
            negative.push('untrusted CA refused','wrong genesis refused');
          }
        }
      } finally { await new Promise(resolve => server.close(resolve)); }
    }
  }
  await writeFile(values.output, JSON.stringify({ scope:'OpenSSL-backed TLS clients and private loopback CA; real Silt node', openssl:process.versions.openssl,
                                                    probes:results, rejected:negative },null,2)+'\n');
} finally { await rm(directory,{recursive:true,force:true}); }
