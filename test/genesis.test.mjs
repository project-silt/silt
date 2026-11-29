import assert from 'node:assert/strict';
import test from 'node:test';
import { enrollValidator, enrollmentContext, genesisConcentration, verifiedBonds } from '../src/genesis.mjs';
import { signData, legacyWallet as wallet } from '../src/keys.mjs';

function ceremony() {
  const members = [wallet(), wallet(), wallet()];
  const manifest = {network: 'local', startTime: 1700000000, config: {protocol: 2, minSelfBond: 1},
    allocations: members.map(member => ({owner: member.address, amount: '100'}))};
  const context = enrollmentContext(manifest);
  const bonds = members.map(member => enrollValidator(member.privateKey, context, '75'));
  return {members, manifest, context, bonds};
}

test('each genesis self-bond is signed by its operator for the manifest and exact amount', () => {
  const {manifest, members, context, bonds} = ceremony();
  assert.deepEqual(verifiedBonds({...manifest, bonds}), members.map(m => ({validator: m.address, amount: '75'})));
  assert.equal(enrollmentContext({...manifest, bonds}), context);
  for (const changes of [
    {network: 'other'}, {startTime: manifest.startTime + 1},
    {config: {...manifest.config, minSelfBond: 2}},
    {allocations: [{...manifest.allocations[0], amount: '101'}, ...manifest.allocations.slice(1)]},
  ]) assert.throws(() => verifiedBonds({...manifest, ...changes, bonds}), /signature/);
  for (const change of [
    {amount: '74'}, {validator: members[1].address},
    {signature: signData(members[0].privateKey, 'block-vote', {context, validator: members[0].address, amount: '75'})},
  ]) assert.throws(() => verifiedBonds({...manifest, bonds: [{...bonds[0], ...change}]}), /signature/);
});

test('v2 enrollment rejects incomplete or ambiguous signed rows', () => {
  const {manifest, members, context, bonds} = ceremony();
  assert.throws(() => verifiedBonds({...manifest, bonds: []}), /signed validator/);
  assert.throws(() => verifiedBonds({...manifest, bonds: [bonds[0], bonds[0]]}), /duplicate/);
  assert.throws(() => verifiedBonds({...manifest, bonds: [{validator: bonds[0].validator, amount: '75'}]}), /fields/);
  assert.throws(() => enrollmentContext({...manifest, config: {protocol: 1}}), /protocol 2/);
  assert.throws(() => enrollValidator(members[0].privateKey, context, '075'), /positive integer/);
  assert.throws(() => enrollValidator(members[0].privateKey, 'bad hash', '75'), /context/);
  // Inclusion of the other operators' valid pledges is a property of the final roster.
  assert.equal(verifiedBonds({...manifest, bonds: [bonds[1]]}).length, 1);
});

test('genesis concentration uses exact stake and respects the strict certificate threshold', () => {
  const roster = values => values.map((value, i) => ({validator: (i+1).toString(16).padStart(64, '0'), amount: String(value)}));
  for (const [values, halted, certified] of [
    [[1], 1, 1], [[1, 1, 1], 1, 3], [[1, 1, 1, 1], 2, 3],
    [[20, 40, 1, 30], 1, 2], [[1, 4, 1], 1, 2], [[1, 5, 1], 1, 1],
    [[9007199254740993n, 4503599627370496n], 1, 1],
  ]) {
    const rows = roster(values);
    const result = genesisConcentration(rows);
    assert.equal(result.keysToHalt, halted);
    assert.equal(result.keysToCertify, certified);
    assert.equal(result.validatorKeys, rows.length);
    assert.equal(result.totalBonded, String(values.reduce((a, b) => a + BigInt(b), 0n)));
    assert.equal(result.largestBond, String(values.reduce((a, b) => a > BigInt(b) ? a : BigInt(b), 0n)));
  }
  const [row] = roster([10]);
  assert.throws(() => genesisConcentration([row, row]), /duplicate/);
  assert.throws(() => genesisConcentration([{...row, amount: '0'}]), /positive integer/);
});
