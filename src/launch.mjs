import { NATIVE, credit, need } from './common.mjs';
import { scheduled } from './emission.mjs';
import { advancePowWindow, initialPowWindow } from './pow.mjs';

export function initLaunch(config) {
  return {phase: 'pow', powIssued: 0n, posIssued: 0n, totalWork: 0n,
    window: initialPowWindow(BigInt(config.powDifficulty)), immature: [],
    openSlot: null, ...(config.protocol >= 7 ? {openHeight: null} : {}),
    terminalPowHead: null, firstPosHead: null};
}

// A long gap cannot buy an unlimited coinbase. A short sequence of fast proofs
// cannot claim more coins than the ideal cumulative curve has released.
export function miningAllowance(state, slot) {
  const end = BigInt(slot) * BigInt(state.config.slotSeconds);
  const target = BigInt(state.config.powTargetSeconds);
  const endBudget = scheduled(end);
  const perBlock = endBudget - scheduled(end > target ? end - target : 0n);
  const remaining = endBudget - state.nativeMinted;
  need(remaining >= 0n, 'issuance ahead of mining clock');
  return perBlock < remaining ? perBlock : remaining;
}

export function releaseCoinbases(state, height) {
  const queue = state.launch.immature;
  let matured = 0;
  while (matured < queue.length && queue[matured].height <= height) {
    const {miner, amount} = queue[matured++];
    credit(state, miner, NATIVE, amount);
  }
  queue.splice(0, matured);
}

export function settleMining(state, block, work, subsidy, fees) {
  const launch = state.launch;
  const height = block.height + state.config.powMaturity;
  need(Number.isSafeInteger(height), 'coinbase maturity overflow');
  if (subsidy + fees > 0n) launch.immature.push({miner: block.miner, amount: subsidy + fees, height});
  launch.powIssued += subsidy;
  launch.totalWork += work;
  launch.window = advancePowWindow(launch.window, block.slot, state.config.powTargetSeconds / state.config.slotSeconds);
}

export function checkHandoff(parent, signers, signedPower) {
  if (parent.protocol >= 7) {
    need(parent.height >= parent.config.activationHeight, 'PoW handoff height has not been reached');
  } else {
    need(parent.launch.powIssued >= BigInt(parent.config.activation), 'PoW issuance milestone has not been reached');
  }
  need(signers.length >= parent.config.minReadyValidators &&
    signedPower >= BigInt(parent.config.minReadyStake), 'handoff validator readiness threshold not met');
}
