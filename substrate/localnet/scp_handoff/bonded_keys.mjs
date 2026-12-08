// Disposable ML-DSA wallets for the private v43 test. Only public data leaves setup.
import fs from 'node:fs';
import path from 'node:path';
import {createPrivateKey,randomBytes} from 'node:crypto';
import {address,publicBytes,parentMessage,receipt} from './attendance_witness.mjs';
const [mode,work,genesis,height,hash]=process.argv.slice(2);
const dir=path.join(work,'page-accounts');
const prefix=Buffer.from('3034020100300b060960864801650304031204228020','hex');
function key(raw){return createPrivateKey({format:'der',type:'pkcs8',key:Buffer.concat([prefix,raw])})}
if(mode==='setup')fs.mkdirSync(dir,{mode:0o700});
const result=[];
for(let i=-1;i<100;i++){
  const file=i===-1?path.join(work,'wallet.seed'):path.join(dir,'wallet-'+i);
  if(mode==='setup' && i>=0)fs.writeFileSync(file,randomBytes(32),{mode:0o600});
  const k=key(fs.readFileSync(file)),pk=publicBytes(k),id=address(pk).toString('hex');
  const row={i,id,pk:pk.toString('base64')};
  if(mode==='checkin'){
    const vote=receipt(k,parentMessage(Buffer.from(genesis.slice(2),'hex'),Number(height),Buffer.from(hash.slice(2),'hex')));
    row.sig=vote.signature.toString('base64');
  }
  result.push(row);
}
if(mode==='setup')fs.writeFileSync(path.join(dir,'accounts.json'),JSON.stringify(result.slice(1).map(r=>'0x'+r.id)));
else process.stdout.write(JSON.stringify(result));
