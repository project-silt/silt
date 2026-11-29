import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {electCommittee} from '../../../src/npos.mjs';
import {encodeSs58} from '../../../src/ss58.mjs';

// The Rust fixture uses [i; 32] as AccountId. Use the corresponding wallet
// addresses so the comparison also covers canonical ordering when scores tie.
const addresses = Array.from({length: 256}, (_, i) => encodeSs58(Buffer.alloc(32, i)));
const fixtureId = new Map(addresses.map((address, i) => [address, i]));
for (const row of readFileSync(0, 'utf8').trimEnd().split('\n')) {
  const [seats, selfBonds, ballots, expected] = row.split('|');
  const validators = Object.fromEntries(selfBonds.split(',').map((grains, index) => {
    const who = addresses[index + 1];
    return [who, {[who]: BigInt(grains)}];
  }));
  const nominations = Object.fromEntries(ballots.split('/').map(ballot => {
    const [owner, grains, approvals] = ballot.split(':');
    const targets = approvals.split(',').map(id => addresses[Number(id)]);
    return [addresses[Number(owner)], {amount: BigInt(grains), targets}];
  }));
  const state = {config: {maxActiveValidators: Number(seats)}, stake: {validators, nominations}};
  const entries = electCommittee(state).flatMap(({validator, positions}) =>
    positions.map(({owner, amount}) => [fixtureId.get(validator), fixtureId.get(owner), amount].join(',')));
  assert.equal(entries.join('/'), expected, `different stake allocation for ${seats} seats, ${selfBonds}, ${ballots}`);
}
