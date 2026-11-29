import { fields, need } from './common.mjs';
import { publicAddress, transaction } from './keys.mjs';
import { dotProduct, protocolContentHash } from './subnets.mjs';
import { calculateChecker } from './checker.mjs';
export { contentHash, protocolContentHash } from './subnets.mjs';

function assignment(state, subnet, kind) {
  need(typeof subnet === 'string' && Object.hasOwn(state.subnets, subnet), 'unknown subnet');
  const net = state.subnets[subnet];
  need(net.policy.kind === kind && net.active !== null, 'no active assignment for this policy');
  // The earliest possible inclusion is in the next block.
  need(state.height < net.active.deadline, 'assignment has passed its submission window');
  return net;
}

function mine(chain, privateKey, subnet, kind, fee) {
  const { active, policy } = assignment(chain.state, subnet, kind);
  const miner = publicAddress(privateKey, chain.protocol);
  need(active.worker === miner && active.result === null, 'requires an unsubmitted assignment for this miner');
  return transaction(privateKey, chain, chain.nonce(miner), {
    type: 'submitWork', subnet, task: active.task,
    result: kind === 'dot' ? String(dotProduct(active.spec)) : calculateChecker(policy, active.spec),
  }, fee);
}

export function mineDot(chain, privateKey, subnet, fee) { return mine(chain, privateKey, subnet, 'dot', fee); }
export function mineProgram(chain, privateKey, subnet, fee) { return mine(chain, privateKey, subnet, 'program', fee); }

// The caller evaluates the work. Check that the exact materials being judged
// match the finalized assignment, then bind the verdict to that task and result.
export function reviewArtifact(chain, privateKey, subnet, review, fee) {
  fields(review, ['task', 'rules', 'brief', 'artifact', 'approve']);
  const state = chain.state;
  const {active, policy} = assignment(state, subnet, 'review');
  const reviewer = publicAddress(privateKey, state.protocol);
  need(policy.reviewers.includes(reviewer) && !Object.hasOwn(active.votes, reviewer), 'reviewer ineligible or already voted');
  need(review.task === active.task && active.result !== null, 'stale or unsubmitted assignment');
  need(typeof review.approve === 'boolean', 'expected reviewer verdict');
  need(protocolContentHash(state.protocol, review.rules) === policy.rulesHash, 'review rules mismatch');
  need(protocolContentHash(state.protocol, review.brief) === active.spec.briefHash, 'task brief mismatch');
  need(protocolContentHash(state.protocol, review.artifact) === active.result, 'submitted artifact mismatch');
  return transaction(privateKey, chain, chain.nonce(reviewer), {
    type: 'voteWork', subnet, task: active.task, result: active.result, approve: review.approve,
  }, fee);
}
