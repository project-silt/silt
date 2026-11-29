import assert from 'node:assert/strict';
import test from 'node:test';
import { calculateChecker, readCheckerPolicy, readCheckerSpec } from '../src/checker.mjs';

const policy = (expression, arity = 2) => ({kind: 'program', arity, expression});
const left = ['input', 0], right = ['input', 1];

test('published integer checkers compute exact signed results and comparison flags', () => {
  const spec = {inputs: [-5, 3]};
  for (const [op, expected] of [
    ['add', '-2'], ['sub', '-8'], ['mul', '-15'], ['min', '-5'], ['max', '3'], ['eq', '0'], ['lt', '1'],
  ]) {
    assert.equal(calculateChecker(policy([op, left, right]), spec), expected);
  }
  const square = policy(['mul', left, left], 1);
  assert.equal(calculateChecker(square, {inputs: [100_000_001]}), '10000000200000001');
  const clamp = policy(['max', ['const', 0], ['min', ['const', 10], ['sub', left, right]]]);
  assert.equal(calculateChecker(clamp, spec), '0');
  assert.equal(calculateChecker(clamp, {inputs: [21, 7]}), '10');
  assert.equal(calculateChecker(policy(['eq', left, right]), {inputs: [8, 8]}), '1');
});

test('registration rejects unknown operations, out-of-range references and oversized programs', () => {
  for (const bad of [
    policy(['external', left, right]), policy(['constructor', left, right]), policy(['add', left]),
    policy(['input', 2]), policy(['input', -1]), policy(['const', -0]), policy(['const', 0.25]),
    policy(['const', 1, 2]), policy(['input', 0], 0), policy(['input', 0], 33),
    {...policy(left), hidden: true}, policy([{}, left, right]),
  ]) assert.throws(() => readCheckerPolicy(bad));

  let deep = ['const', 1];
  for (let depth = 1; depth < 12; depth++) deep = ['add', deep, ['const', 1]];
  assert.equal(calculateChecker(policy(deep, 1), {inputs: [0]}), '12');
  assert.throws(() => readCheckerPolicy(policy(['add', deep, left])), /limits/);
  const tree = depth => depth === 1 ? ['const', 1] : ['add', tree(depth - 1), tree(depth - 1)];
  const full = tree(7); // 127 expression nodes.
  assert.equal(calculateChecker(policy(full, 1), {inputs: [0]}), '64');
  assert.throws(() => readCheckerPolicy(policy(['add', full, left])), /limits/);
});

test('task admission validates inputs and every intermediate before funding', () => {
  const cube = ['mul', left, ['mul', left, left]];
  const program = policy(['mul', cube, right]);
  assert.equal(calculateChecker(program, {inputs: [2 ** 42, -2]}), String(-(1n << 127n)));
  assert.throws(() => readCheckerSpec(program, {inputs: [2 ** 42, 2]}), /128-bit/);
  const clamped = policy(['min', ['const', 0], program.expression]);
  assert.throws(() => calculateChecker(clamped, {inputs: [2 ** 42, 2]}), /128-bit/);
  for (const bad of [[0], [0, 1, 2], [0, -0], [0, 0.25], [0, '1'], [0, 2 ** 53], Array(2)]) {
    assert.throws(() => readCheckerSpec(program, {inputs: bad}));
  }
  assert.throws(() => readCheckerSpec(program, {inputs: [0, 1], value: '77'}));
});

test('validated policy and spec contain independent copies of owner-supplied data', () => {
  const raw = policy(['add', ['input', 0], ['input', 1]]);
  const spec = {inputs: [7, 9]};
  const published = readCheckerPolicy(raw);
  const assigned = readCheckerSpec(published, spec);
  raw.expression[1][1] = 1;
  spec.inputs[1] = 99;
  assert.equal(calculateChecker(published, assigned), '16');
});
