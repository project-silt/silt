import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {DEFAULTS} from '../src/chain.mjs';
import {balance, credit, NATIVE} from '../src/common.mjs';
import {GRAINS, heightSubsidy} from '../src/emission.mjs';
import {encodeSs58} from '../src/ss58.mjs';
import {applySubnet, protocolContentHash} from '../src/subnets.mjs';

test('reference registration burns and work settlements match independently finalized native receipts', () => {
  const receipt = JSON.parse(readFileSync(new URL('../substrate/localnet/verified-subnet-economy.json', import.meta.url)));
  const address = hex => encodeSs58(Buffer.from(hex, 'hex'));
  const owner = address(receipt.operator);
  const worker = address(receipt.worker);
  const reviewers = receipt.reviewers.map(address);
  const handoff = receipt.firstStakingBlock;
  const state = {
    config: DEFAULTS, protocol: 9, height: 0, slot: 0, launch: {openHeight: handoff.height + 1},
    subnets: {}, balances: {}, supply: {[NATIVE]: 4n * GRAINS}, nativeBurned: 0n, registration: {burned: 0n},
  };
  credit(state, owner, NATIVE, state.supply[NATIVE]);
  const send = (label, actor, action) => {
    const height = receipt.actions[label].height;
    state.height = height;
    state.slot = height * 3;
    applySubnet(state, actor, action, height);
  };
  assert.equal(heightSubsidy(handoff.height, state.config), BigInt(handoff.posIssued));
  const rules = 'Independently inspect the submitted research artifact.';
  const policy = {kind: 'review', rules, rulesHash: protocolContentHash(9, rules), reviewers, threshold: 2};
  const registration = {type: 'registerSubnet', governance: 'fixed', lotSize: '1000', maxBurn: '2000000000'};
  send('register_vec', owner, {...registration, subnet:'VEC', policy:{kind:'dot'}});
  send('register_sci', owner, {...registration, subnet:'SCI', policy, split:{miners:5000,validators:5000,owner:0}});
  assert.equal(state.nativeBurned, BigInt(receipt.burnedGrains));
  assert.equal(state.supply[NATIVE] + state.nativeBurned, 4n * GRAINS);
  const assignment = {type:'openTask', bounty:'0', worker, deadline:receipt.finalized.height + 10};
  send('open_objective',owner,{...assignment,subnet:'VEC',spec:{left:[4,7],right:[-1,2]}});
  send('first_worker_submission',worker,{type:'submitWork',subnet:'VEC',task:1,result:'10'});
  assert.equal(state.supply.VEC,BigInt(receipt.assets.VEC.issued));
  assert.equal(balance(state,worker,'VEC'),state.supply.VEC);
  const briefHash = protocolContentHash(9,'brief');
  const result = protocolContentHash(9,'work delivered to both reviewers');
  send('open_research',owner,{...assignment,subnet:'SCI',spec:{briefHash}});
  send('submit_research',worker,{type:'submitWork',subnet:'SCI',task:1,result});
  const ballot={type:'voteWork',subnet:'SCI',task:1,result,approve:true};
  send('first_review',reviewers[0],ballot);
  send('second_review',reviewers[1],ballot);
  assert.equal(state.supply.SCI,BigInt(receipt.assets.SCI.issued));
  assert.equal(balance(state,worker,'SCI'),BigInt(receipt.assets.SCI.worker));
  for(const reviewer of reviewers) assert.equal(balance(state,reviewer,'SCI'),BigInt(receipt.assets.SCI.perReviewer));
});
