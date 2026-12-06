import assert from 'node:assert/strict';
import {generateKeyPairSync} from 'node:crypto';
import {mkdtempSync, rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {Witness,address,parentMessage,publicBytes,receipt,root} from './attendance_witness.mjs';

test('independent arrival signatures, immutable cutoff and recovery of the complete body',t=>{
  const dir=mkdtempSync(join(tmpdir(),'silt-witness-test-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const fresh=()=>generateKeyPairSync('ml-dsa-65').privateKey;
  const keys=Array.from({length:4},fresh),roster=keys.map(publicBytes),wallet=fresh();
  const genesis=Buffer.alloc(32,1),hash=Buffer.alloc(32,2);
  const parent=parentMessage(genesis,400001,hash), vote=receipt(wallet,parent);
  const owner=address(vote.pk);
  let now=1;
  const open=(i,ctx=parent,file=String(i))=>new Witness({database:join(dir,file),key:keys[i],roster,
    threshold:3,parent:ctx,intakeUntil:10,certifyUntil:20,bonded:a=>a.equals(owner),now:()=>now});
  const peers=keys.map((_,i)=>open(i));
  t.after(()=>peers.forEach(p=>p.close()));
  const acks=peers.slice(0,3).map(p=>p.receive(vote));
  const item={vote,acks};
  assert.throws(()=>peers[0].protect({vote,acks:[acks[0],acks[0],acks[1]]}),/duplicate/);
  const other=open(0,parentMessage(genesis,400002,hash),'next');
  try {assert.throws(()=>other.protect(item),/invalid/);} finally {other.close();}
  peers.slice(0,3).forEach(p=>p.protect(item));
  now=21;
  assert.throws(()=>peers[0].seal([]),/omits/);
  const sigs=peers.slice(0,3).map(p=>p.seal([item]));
  const bad={...sigs[0],signature:Buffer.alloc(3309)};
  assert.equal(peers[0].manifestVotes([owner],[bad,...sigs]).length,3);
  assert.throws(()=>peers[0].manifestVotes([owner],[bad,sigs[1],sigs[2]]),/valid manifest signatures/);
  peers[0].close();peers[0]=open(0);
  assert.deepEqual(peers[0].recover(root([owner])),[vote]);
  now=1;
  assert.throws(()=>peers[0].receive(vote),/after cutoff/);
  assert.throws(()=>peers[0].protect(item),/after cutoff/);
});
