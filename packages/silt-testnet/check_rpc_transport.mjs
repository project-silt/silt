// Probe a read-only wallet RPC over one authenticated TLS 1.3 connection.
import https from 'node:https';
import { readFile } from 'node:fs/promises';
import { X509Certificate } from 'node:crypto';
import { pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';

const group = 'X25519MLKEM768';

export async function checkRpcTransport(endpoint, genesis, { ca, requirePqAuthentication = false } = {}) {
  const url = new URL(endpoint);
  if (url.protocol !== 'https:' || url.username || url.password || url.search || url.hash)
    throw new Error('Provide an HTTPS RPC URL without credentials, query or fragment.');
  if (!/^0x[0-9a-f]{64}$/i.test(genesis)) throw new Error('Provide the expected 32-byte genesis hash.');
  const body = JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'chain_getBlockHash', params: [0] });
  return new Promise((resolve, reject) => {
    const req = https.request(url, {
      method: 'POST', agent: false, rejectUnauthorized: true, ca,
      minVersion: 'TLSv1.3', maxVersion: 'TLSv1.3', ecdhCurve: group,
      ...(requirePqAuthentication ? { sigalgs: 'mldsa65' } : {}),
      headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(body) },
    }, res => {
      try {
        if (!res.socket.authorized || res.statusCode !== 200) throw new Error('TLS verification or HTTP request failed.');
        const chain = [];
        const seen = new Set();
        let cert = res.socket.getPeerCertificate(true);
        while (cert?.raw && !seen.has(cert.fingerprint256)) {
          seen.add(cert.fingerprint256);
          chain.push(new X509Certificate(cert.raw).publicKey.asymmetricKeyType);
          cert = cert.issuerCertificate;
        }
        if (!chain.length) throw new Error('Missing verified peer certificate.');
        if (requirePqAuthentication && chain.some(key => key !== 'ml-dsa-65'))
          throw new Error('The verified certificate path contains a key other than ML-DSA-65.');
        const tlsVersion = res.socket.getProtocol();
        const chunks = [];
        let length = 0;
        res.on('error', reject);
        res.on('data', chunk => {
          length += chunk.length;
          if (length > 8192) req.destroy(new Error('Oversized RPC reply.'));
          else chunks.push(chunk);
        });
        res.on('end', () => {
          try {
            const reply = JSON.parse(Buffer.concat(chunks).toString('utf8'));
            if (reply.jsonrpc !== '2.0' || reply.id !== 1 || reply.error || reply.result !== genesis.toLowerCase())
              throw new Error('RPC returned a different genesis or an invalid response.');
            resolve({ tlsVersion, requiredGroup: group, certificatePathKeyTypes: chain,
                      requiredHandshakeSignature: requirePqAuthentication ? 'mldsa65' : null, genesis: reply.result });
          } catch (err) { reject(err); }
        });
      } catch (err) { req.destroy(err); }
    });
    // A deadline also covers endpoints that keep sending a few bytes without finishing.
    const deadline = setTimeout(() => req.destroy(new Error('RPC transport check timed out.')), 10000);
    req.once('close', () => clearTimeout(deadline));
    req.on('error', reject);
    req.end(body);
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { values } = parseArgs({ options: {
    endpoint: { type: 'string' }, genesis: { type: 'string' }, ca: { type: 'string' },
    'require-pq-authentication': { type: 'boolean' },
  } });
  const result = await checkRpcTransport(values.endpoint, values.genesis, {
    ca: values.ca ? await readFile(values.ca) : undefined,
    requirePqAuthentication: values['require-pq-authentication'],
  });
  console.log(JSON.stringify(result, null, 2));
}
