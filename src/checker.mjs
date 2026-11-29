import { fields, need } from './common.mjs';

// A program is a tree of tagged JSON arrays. Leaves are ['input', index] or
// ['const', integer]. All arithmetic is signed, exact and checked at each node.
const MAX_ARITY = 32;
const MAX_DEPTH = 12;
const MAX_NODES = 127;
const MIN_VALUE = -(1n << 127n);
const MAX_VALUE = (1n << 127n) - 1n;

const operators = new Map([
  ['add', (a, b) => a + b],
  ['sub', (a, b) => a - b],
  ['mul', (a, b) => a * b],
  ['min', (a, b) => a < b ? a : b],
  ['max', (a, b) => a > b ? a : b],
  ['eq', (a, b) => a === b ? 1n : 0n],
  ['lt', (a, b) => a < b ? 1n : 0n],
]);

function wireInteger(value) {
  need(Number.isSafeInteger(value) && !Object.is(value, -0), 'expected an exact integer');
  return value;
}

export function readCheckerPolicy(policy) {
  fields(policy, ['kind', 'arity', 'expression']);
  const {kind, arity} = policy;
  need(kind === 'program' && Number.isSafeInteger(arity) && arity >= 1 && arity <= MAX_ARITY,
    'invalid checker kind or arity');
  let nodes = 0;
  function read(node, depth) {
    nodes++;
    need(depth <= MAX_DEPTH && nodes <= MAX_NODES, 'checker exceeds program limits');
    need(Array.isArray(node), 'expected a checker expression');
    const op = node[0];
    if (op === 'input' || op === 'const') {
      need(node.length === 2, 'invalid checker leaf');
      const value = wireInteger(node[1]);
      if (op === 'input') need(value >= 0 && value < arity, 'input index outside checker arity');
      return [op, value];
    }
    need(operators.has(op) && node.length === 3, 'unknown checker operator or operand count');
    return [op, read(node[1], depth + 1), read(node[2], depth + 1)];
  }
  return {kind, arity, expression: read(policy.expression, 1)};
}

function evaluate(node, inputs) {
  const [op, left, right] = node;
  if (op === 'input') return BigInt(inputs[left]);
  if (op === 'const') return BigInt(left);
  const value = operators.get(op)(evaluate(left, inputs), evaluate(right, inputs));
  need(value >= MIN_VALUE && value <= MAX_VALUE, 'checker arithmetic exceeds signed 128-bit range');
  return value;
}

function checkAssignment(policy, spec) {
  const program = readCheckerPolicy(policy);
  fields(spec, ['inputs']);
  need(Array.isArray(spec.inputs) && spec.inputs.length === program.arity, 'input count differs from checker arity');
  const inputs = Array.from(spec.inputs, wireInteger);
  return {inputs, value: evaluate(program.expression, inputs)};
}

// Admission and settlement share one evaluator. Even an otherwise well-formed
// program may overflow on a particular input, so opening a task evaluates it.
export function readCheckerSpec(policy, spec) {
  return {inputs: checkAssignment(policy, spec).inputs};
}

export function calculateChecker(policy, spec) {
  return String(checkAssignment(policy, spec).value);
}
