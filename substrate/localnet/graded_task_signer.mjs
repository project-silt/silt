// Off-chain exercise only. Use the same ML-DSA key as the enrolled account.
import { createPrivateKey } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { publicAddress, signData, verifyData } from '../../src/keys.mjs';
import { encodeSs58 } from '../../src/ss58.mjs';

const domain = 'silt-localnet-graded-arithmetic-v1';
const actorFields = { task: 'owner', submission: 'miner', grade: 'validator' };

function run() {
  const [command, keyPath] = process.argv.slice(2);
  const { artifact, expected, signature } = JSON.parse(readFileSync(0, 'utf8'));
  if (!Object.hasOwn(actorFields, artifact.kind) || artifact[actorFields[artifact.kind]] !== expected ||
      typeof expected !== 'string' || !/^[0-9a-f]{64}$/.test(expected)) {
    throw new Error('unexpected role or account');
  }
  const address = encodeSs58(Buffer.from(expected, 'hex'));
  if (command === 'verify') {
    verifyData(address, domain, artifact, signature);
    return true;
  }
  if (command !== 'sign' || !keyPath) throw new Error('expected sign KEY or verify');
  const seed = readFileSync(keyPath);
  if (seed.length !== 32) throw new Error('expected a 32-byte SDK wallet seed');
  // RFC 9881 OneAsymmetricKey with the ML-DSA-65 OID and the seed-only private key.
  const der = Buffer.concat([Buffer.from('3034020100300b060960864801650304031204228020', 'hex'), seed]);
  seed.fill(0);
  const key = createPrivateKey({ key: der, type: 'pkcs8', format: 'der' });
  der.fill(0);
  if (publicAddress(key, 9) !== address) throw new Error('key does not own the named account');
  return signData(key, domain, artifact);
}

try {
  console.log(JSON.stringify(run()));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
