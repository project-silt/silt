// Builds actual private runtime inherents. Disposable wallet and witness keys stay outside receipts.
import fs from 'node:fs';
import path from 'node:path';
import {createPrivateKey,randomBytes} from 'node:crypto';
import assert from 'node:assert/strict';
import {flatOpening,inherent,none,pageBytes,sealBytes} from './attendance_wire.mjs';
import {Witness,address,encodeVote,end,parentMessage,publicBytes,receipt,root} from './attendance_witness.mjs';

const [mode, directory, seedDirectory, genesisHex, heightText, parentHex] = process.argv.slice(2);
const read=name=>fs.readFileSync(path.join(directory,name));
const hex=data=>'0x'+data.toString('hex');
const unhex=data=>Buffer.from(data.replace(/^0x/,''),'hex');
const prefix=Buffer.from('3034020100300b060960864801650304031204228020','hex');
function key(seed) { return createPrivateKey({key:Buffer.concat([prefix,seed]),format:'der',type:'pkcs8'}); }
if(mode==='setup'){
  fs.mkdirSync(directory,{mode:0o700});
  const accounts=[];
  for(let i=0;i<65;i++) {
    const seed=randomBytes(32);
    fs.writeFileSync(path.join(directory,`wallet-${i}`),seed,{mode:0o600});
    accounts.push(hex(address(publicBytes(key(seed)))));
  }
  fs.writeFileSync(path.join(directory,'accounts.json'),JSON.stringify(accounts));
  process.exit();
}
if(mode==='first'){ console.log(JSON.stringify({inherent:inherent(none,none)})); process.exit(); }
const height=Number(heightText), genesis=unhex(genesisHex), parent=unhex(parentHex);
const context=parentMessage(genesis,height,parent);
const participants=Array.from({length:65},(_,i)=>key(read('wallet-'+i))).sort((a,b)=>address(publicBytes(a)).compare(address(publicBytes(b))));
if(mode==='wallet-votes'){
  fs.writeFileSync(1,JSON.stringify(participants.map(k=>encodeVote(receipt(k,context)))));process.exit();
}
const keys=Array.from({length:4},(_,i)=>key(unhex(fs.readFileSync(path.join(seedDirectory,'v'+i),'utf8').trim())));
const roster=keys.map(publicBytes);
const opening=flatOpening(3,Object.fromEntries(roster.map((pk,i)=>['v'+i,pk])));
const enrolled=new Set(JSON.parse(read('accounts.json')));
let time=1;
const open=(i,h=height,ctx=context)=>new Witness({database:path.join(directory,`${h}-${i}.sqlite`),key:keys[i],roster,threshold:3,parent:ctx,
    intakeUntil:10,certifyUntil:20,bonded:a=>enrolled.has(hex(a)),now:()=>time});
const witnesses=keys.map((_,i)=>open(i));
if(mode==='load'){
  const count=Number(process.argv[8]), old=JSON.parse(process.argv[9]);
  assert.ok(Number.isInteger(count)&&count>=0&&count<=participants.length);
  const votes=participants.slice(0,count).map((k,i)=>{
    const vote=receipt(k,context);
    return {vote,acks:witnesses.filter((_,j)=>j!==i%4).map(w=>w.receive(vote))};
  });
  time=11;
  for(const [i,item] of votes.entries())
    for(const [j,w] of witnesses.entries()) if(j!==(i+1)%4) w.protect(item);
  time=21;
  const owners=votes.map(v=>address(v.vote.pk)), commitment=root(owners);
  const seal=sealBytes(owners,commitment,opening,witnesses.slice(0,3).map(w=>w.seal(votes)));
  for(const w of witnesses) w.close();
  const savedFile=h=>path.join(directory,'load-round-'+h+'.json');
  if(count) fs.writeFileSync(savedFile(height),JSON.stringify({parent:parentHex,root:hex(commitment)}));
  let page=none, paid=[];
  if(old||count){
    const h=old?.height??height, offset=old?.offset??0;
    const saved=JSON.parse(fs.readFileSync(savedFile(h)));
    const survivor=open(2,h,parentMessage(genesis,h,unhex(saved.parent)));
    const all=survivor.recover(unhex(saved.root));
    survivor.close();
    const slice=all.slice(offset,offset+64);
    paid=slice.map(v=>hex(address(v.pk)));
    page=pageBytes(h,slice,root(all.slice(offset+slice.length).map(v=>address(v.pk))));
  }
  fs.writeFileSync(1,JSON.stringify({inherent:inherent(seal,page),paid,owners:owners.map(hex)}));
  process.exit();
}
let items=[];
if(mode==='cohort'){
  items=participants.map((k,i)=>{
    const v=receipt(k,context);
    return {vote:v,acks:witnesses.filter((_,j)=>j!==i%4).map(w=>w.receive(v))};
  });
  time=11;
  assert.throws(()=>witnesses[0].receive(items[0].vote),/after cutoff/);
  for(const [i,item] of items.entries()){
    for(const [j,witness] of witnesses.entries()) if(j!==(i+1)%4) witness.protect(item);
  }
  // The 65th receipt was acknowledged by 3 validators and protected by 3.
  // Restart one of those validators using its persisted local clock and protected set.
  witnesses[0].close(); witnesses[0]=open(0);
  time=21;
  const subset=items.slice(0,64);
  const approvals=witnesses.map(w=>{try{w.seal(subset); return 1;}catch(e){assert.match(e.message,/omits/);return 0;}});
  assert.ok(approvals.reduce((a,b)=>a+b,0)<3);
}
time=21;
const owners=items.map(i=>address(i.vote.pk));
const signatures=witnesses.slice(0,3).map(w=>w.seal(items));
for(const w of witnesses)w.close();
const seal=sealBytes(owners,root(owners),opening,signatures);
let page=none, oldPage;
if(mode==='cohort'){
  page=pageBytes(height,items.slice(0,64).map(i=>i.vote),root(owners.slice(64)));
  fs.writeFileSync(path.join(directory,'sealed-identity'),JSON.stringify({height,parent:parentHex,root:hex(root(owners))}));
  fs.writeFileSync(path.join(directory,'first-page'),page);
}
if(mode==='tail'||mode==='replay'){
  const saved=JSON.parse(read('sealed-identity'));
  const survivor=open(2,saved.height,parentMessage(genesis,saved.height,unhex(saved.parent)));
  const body=survivor.recover(unhex(saved.root));
  survivor.close();
  const recoveredTail=pageBytes(saved.height,body.slice(64),end);
  if(mode==='tail'){page=recoveredTail;oldPage=read('first-page');}
  else oldPage=recoveredTail;
}
const badSeal=sealBytes(owners,root(owners),opening,signatures.slice(0,2));
const result={inherent:inherent(seal,page),missingQuorum:inherent(badSeal,page)};
if(oldPage) result.replayedPage=inherent(seal,oldPage);
if(mode==='cohort'){
  result.omitted= inherent(seal,pageBytes(height,items.slice(0,63).map(i=>i.vote),root(owners.slice(64))));
  result.leaves=owners.map(hex);
}
console.log(JSON.stringify(result));
