import { address, amount, protocolDigest, fields, need } from './common.mjs';
import { publicAddress, signData, verifyData } from './keys.mjs';

function enrollmentDomain(protocol) {
  return protocol === 5 ? 'genesis-enrollment-v5' : 'genesis-enrollment-v2';
}

// Operators can enroll independently against the same allocation manifest.
// The assembled bond roster and its signatures are committed by the final
// genesis hash. An enrollment alone cannot establish inclusion or independence.
export function enrollmentContext({network, startTime, config, allocations}) {
  need([2, 3, 4, 5].includes(config?.protocol), 'enrollment requires protocol 2, 3, 4 or 5');
  if (config.protocol === 5) {
    need(Array.isArray(allocations), 'expected genesis allocations');
    for (const row of allocations) address(row.owner, 5);
  }
  const domain = config.protocol === 5 ? 'silt-enrollment-context-v5' : 'silt-enrollment-context-v2';
  return protocolDigest(config.protocol, [domain, {network, startTime, config, allocations}]);
}

export function enrollValidator(privateKey, context, bondAmount) {
  need(typeof context === 'string' && [64, 96].includes(context.length) && !/[^0-9a-f]/.test(context),
    'invalid enrollment context hash');
  amount(bondAmount);
  const protocol = context.length === 96 ? 5 : 2;
  const validator = address(publicAddress(privateKey), protocol);
  const pledge = {context, validator, amount: bondAmount};
  return {validator, amount: bondAmount, signature: signData(privateKey, enrollmentDomain(protocol), pledge)};
}

// The staking module additionally checks funding and the minimum self-bond.
export function verifiedBonds(genesis) {
  const context = enrollmentContext(genesis);
  need(Array.isArray(genesis.bonds) && genesis.bonds.length > 0, 'genesis requires signed validator bonds');
  const seen = new Set();
  return genesis.bonds.map(row => {
    fields(row, ['validator', 'amount', 'signature']);
    const validator = address(row.validator, genesis.config.protocol);
    amount(row.amount);
    need(!seen.has(validator), 'duplicate genesis validator');
    seen.add(validator);
    verifyData(validator, enrollmentDomain(genesis.config.protocol), {context, validator, amount: row.amount}, row.signature);
    return {validator, amount: row.amount};
  });
}

// Thresholds are for the prototype's stake-weighted certificates. A person or
// organization may control several keys. This counts keys only.
export function genesisConcentration(bonds) {
  need(Array.isArray(bonds) && bonds.length > 0, 'expected a nonempty bond roster');
  const weights = new Map();
  let total = 0n;
  for (const row of bonds) {
    const who = address(row.validator);
    need(!weights.has(who), 'duplicate genesis validator');
    const weight = amount(row.amount);
    weights.set(who, weight);
    total += weight;
  }
  const ordered = [...weights.values()].sort((a, b) => a > b ? -1 : a < b ? 1 : 0);
  let held = 0n, keysToHalt = 0, keysToCertify = 0;
  for (const weight of ordered) {
    held += weight;
    keysToCertify++;
    if (!keysToHalt && 3n * held >= total) keysToHalt = keysToCertify;
    if (3n * held > 2n * total) break;
  }
  return {validatorKeys: weights.size, totalBonded: String(total), largestBond: String(ordered[0]),
    keysToHalt, keysToCertify};
}
