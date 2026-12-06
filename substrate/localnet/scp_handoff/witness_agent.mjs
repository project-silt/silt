// One witness per operator, reachable only on the signer's loopback interface.
// The local Python host restricts peers to the currently finalized parent.
import http from 'node:http';
import fs from 'node:fs';
import {createPrivateKey} from 'node:crypto';
import {Witness,address,decodeItem,decodeVote,encodeVote,parentMessage,publicBytes,root} from './attendance_witness.mjs';
import {flatOpening,inherent,none,pageBytes,sealBytes} from './attendance_wire.mjs';

const anchor=JSON.parse(fs.readFileSync('/keys/anchor.json'));
if (anchor.successor) throw Error('unattended witness requires a flat private roster');
const keys=Object.fromEntries(Object.entries(anchor.publicKeys).map(([id,s])=>[id,Buffer.from(s,'base64')]));
const seed=Buffer.from(fs.readFileSync('/keys/seed','utf8').trim(),'hex');
const key=createPrivateKey({key:Buffer.concat([Buffer.from('3034020100300b060960864801650304031204228020','hex'),seed]),format:'der',type:'pkcs8'});
const opening=flatOpening(anchor.threshold,keys);
const limit=8*1024*1024;
const intakeMs=Number(process.env.ATTENDANCE_INTAKE_MS||1000);
const certifyMs=Number(process.env.ATTENDANCE_CERTIFY_MS||2000);
let current;
function sdk(path, data) {
  return new Promise((resolve,reject)=>{
    const req=http.request({socketPath:'/ipc/verifier.sock',path,method:'POST',timeout:8000},res=>{
      let body='';res.on('data',b=>body+=b);
      res.on('end',()=>{
        try {if(res.statusCode!==200)throw Error('local SDK unavailable');resolve(JSON.parse(body));}
        catch(e){reject(e);}
      });
    });
    req.on('error',reject);req.on('timeout',()=>req.destroy(Error('local SDK timed out')));
    req.end(JSON.stringify(data));
  });
}
function getRound(height,parent) {
  if (!Number.isInteger(height)||height<400001||!/^[0-9a-f]{64}$/.test(parent)) throw Error('invalid attendance parent');
  const dir='/state/attendance';
  fs.mkdirSync(dir,{recursive:true,mode:0o700});
  const file=dir+'/'+height+'-'+parent;
  // The first observer of this locally finalized parent starts the private intake clock.
  // Deadlines are immutable across restarts and apply to all clients of this witness.
  let deadlines;
  try {deadlines=JSON.parse(fs.readFileSync(file+'.json'));}
  catch(e){
    if(e.code!=='ENOENT')throw e;
    const now=Date.now();
    deadlines={intakeUntil:now+intakeMs,certifyUntil:now+certifyMs};
    const staged=file+'.staged';
    fs.writeFileSync(staged,JSON.stringify(deadlines),{mode:0o600,flush:true});
    fs.renameSync(staged,file+'.json');
    const fd=fs.openSync(dir,'r');try{fs.fsyncSync(fd);}finally{fs.closeSync(fd);}
  }
  const bonds=new Set();
  const witness=new Witness({key,roster:Object.values(keys),threshold:anchor.threshold,
    parent:parentMessage(Buffer.from(anchor.genesis,'hex'),height,Buffer.from(parent,'hex')),
    database:file+'.sqlite',bonded:a=>bonds.has(a.toString('hex')),...deadlines});
  return {height,parent,bonds,witness,...deadlines};
}
async function qualifyBonds(round, votes) {
  for (const v of votes) {
    const owner=address(v.pk).toString('hex');
    if(round.bonds.has(owner))continue;
    const raw=Buffer.from((await sdk('/wallet',['0x'+owner,'0x'+round.parent])).slice(2),'hex');
    if(raw.length!==8||raw[0]!==1||raw[2]!==1||raw.readUInt32LE(3)>round.height)throw Error('wallet had no bond at parent');
    round.bonds.add(owner);
  }
}
async function handle(route, data){
  const {height,parent}=data;
  if(route==='first')return inherent(none,none);
  if(await sdk('/head',[])!=='0x'+parent)throw Error('attendance parent is not locally finalized');
  if(!current||current.height!==height||current.parent!==parent){
    current?.witness.close();
    current=getRound(height,parent);
  }
  const round=current;
  if(route==='open')return {intakeUntil:round.intakeUntil,certifyUntil:round.certifyUntil};
  if(route==='inventory')return round.witness.inventory();
  if(route==='ackBatch'){
    if(!Array.isArray(data.votes)||data.votes.length>128)throw Error('invalid intake batch');
    const votes=data.votes.map(decodeVote);
    await qualifyBonds(round,votes);return votes.map(v=>encodeVote(round.witness.receive(v)));
  }
  if(route==='protectBatch'){
    if(!Array.isArray(data.items)||data.items.length>128)throw Error('invalid certificate batch');
    const items=data.items.map(decodeItem);
    await qualifyBonds(round,items.map(i=>i.vote));items.forEach(item=>round.witness.protect(item));return true;
  }
  if(route==='ack'){
    const v=decodeVote(data.vote);await qualifyBonds(round,[v]);
    return encodeVote(round.witness.receive(v));
  }
  if(route==='protect'){
    const item=decodeItem(data.item);await qualifyBonds(round,[item.vote]);
    round.witness.protect(item);return true;
  }
  if(route==='seal'){
    const items=data.items.map(decodeItem);
    await qualifyBonds(round,items.map(i=>i.vote));
    return encodeVote(round.witness.seal(items));
  }
  if(route==='oldPage'){
    const q=await sdk('/queue',['0x'+parent]);
    if(!q)return null;
    const old=getRound(q.height,q.parent);
    try{
      // Each signing witness retained the signed body before returning its approval.
      for(const {root:hash} of old.witness.db.prepare('SELECT DISTINCT root FROM sealed').iterate()){
        const rows=old.witness.db.prepare('SELECT pk,signature FROM sealed WHERE root=? ORDER BY position').all(hash);
        const all=rows.map(({pk,signature})=>({pk:Buffer.from(pk),signature:Buffer.from(signature)}));
        if(all.length!==q.count)continue;
        const rest=all.slice(q.offset), accounts=rest.map(v=>address(v.pk));
        if(root(accounts).toString('hex')!==q.remaining)continue;
        await qualifyBonds(old,rest.slice(0,64));rest.slice(0,64).forEach(v=>old.witness.owner(v));
        return pageBytes(q.height,rest.slice(0,64),root(accounts.slice(64))).toString('base64');
      }
      throw Error('requested attendance page unavailable');
    }finally{old.witness.close();}
  }
  if(route==='build'){
    const items=data.items.map(decodeItem), owners=items.map(i=>address(i.vote.pk));
    const seal=sealBytes(owners,root(owners),opening,round.witness.manifestVotes(owners,data.approvals.map(decodeVote)));
    const page=data.oldPage ? Buffer.from(data.oldPage,'base64') :
      items.length ? pageBytes(height,items.slice(0,64).map(i=>i.vote),root(owners.slice(64))) : none;
    return inherent(seal,page);
  }
  throw Error('unknown witness operation');
}

const server=http.createServer(async(req,res)=>{
  try{
    if(req.method!=='POST')throw Error('expected POST');
    const n=Number(req.headers['content-length']);
    if(!Number.isInteger(n)||n<1||n>limit)throw Error('invalid witness request size');
    const parts=[];for await(const chunk of req)parts.push(chunk);
    const result=await handle(req.url.slice(1),JSON.parse(Buffer.concat(parts).toString()));
    res.writeHead(200);res.end(JSON.stringify(result));
  }catch(e){res.writeHead(400);res.end(JSON.stringify({error:e.message}));}
});
server.listen(30331,'127.0.0.1');
