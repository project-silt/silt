// Exercise the signed v42 attendance inherent across a private scheduled key change.
import assert from 'node:assert/strict';
import {createPrivateKey} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {join} from 'node:path';
import {inherent, none, pageBytes, rosterOpening, sealBytes} from './attendance_wire.mjs';
import {Witness, address, end, parentMessage, publicBytes, receipt, root} from './attendance_witness.mjs';

const [work, genesis, heightText, parent, include, stateJson] = process.argv.slice(2);
const height = Number(heightText);
if (height === 400000) {
  console.log(inherent(none, none));
  process.exit();
}
const state = JSON.parse(stateJson);
const members = Object.fromEntries(Object.entries(state.publicKeys).map(([id, pk]) => [id, Buffer.from(pk,'base64')]));
const seedPrefix = Buffer.from('3034020100300b060960864801650304031204228020','hex');
function privateKey(seed) {
  return createPrivateKey({key:Buffer.concat([seedPrefix,seed]),format:'der',type:'pkcs8'});
}
const wallet = privateKey(readFileSync(join(work,'wallet.seed')));
const owner = address(publicBytes(wallet));
const ctx = parentMessage(Buffer.from(genesis.slice(2),'hex'),height,Buffer.from(parent.slice(2),'hex'));
const required = Math.max(state.threshold, Math.floor(2*Object.keys(members).length/3)+1);
let now = 1;
const witnesses = Object.keys(members).sort().slice(0,required).map(id => {
  const name = state.start ? join('mesh-seeds-'+state.start,id) : 'founder.seed';
  const key = privateKey(Buffer.from(readFileSync(join(work,name),'utf8').trim(),'hex'));
  assert.deepEqual(publicBytes(key),members[id]);
  return new Witness({key, roster:Object.values(members),threshold:state.threshold,parent:ctx,
    database:join(work,'attendance-'+height+'-'+id+'.sqlite'),intakeUntil:10,certifyUntil:20,
    bonded:a=>a.equals(owner),now:()=>now});
});
try {
  const items = [];
  if (include === 'yes') {
    const vote = receipt(wallet,ctx);
    const item = {vote,acks:witnesses.map(w=>w.receive(vote))};
    now = 11;
    for (const witness of witnesses) witness.protect(item);
    items.push(item);
  }
  now = 21;
  const owners = items.map(item=>address(item.vote.pk));
  const opening = rosterOpening(state.threshold,members,state.before,state.after);
  const seal = sealBytes(owners,root(owners),opening,witnesses.map(w=>w.seal(items)));
  console.log(inherent(seal,items.length ? pageBytes(height,items.map(item=>item.vote),end) : none));
} finally {
  for (const witness of witnesses) witness.close();
}
