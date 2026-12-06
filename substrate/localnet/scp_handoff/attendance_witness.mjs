// Private v42 attendance witness. Peers sign for finalized parents, independently of block votes.
import {createHash, createPublicKey, sign, verify} from 'node:crypto';
import {DatabaseSync} from 'node:sqlite';

const receiptDomain = 'silt-scp/parent-attendance/v1';
const arrivalDomain = 'silt-scp/receipt-arrival/v1';
const manifestDomain = 'silt-scp/attendance-manifest/v1';
const spki = Buffer.from('308207b2300b0609608648016503040312038207a100', 'hex');
export const end = hash('silt-scp/attendance-end/v1');
function hash(...parts) {
  const digest = createHash('sha256');
  for (const part of parts) digest.update(part);
  return digest.digest();
}
function u32(n) {
  const bytes = Buffer.alloc(4);
  bytes.writeUInt32LE(n);
  return bytes;
}
export function address(raw) {
  return createHash('sha384').update('silt-ml-dsa-65-account-v9\0').update(raw).digest().subarray(0, 32);
}
export function publicBytes(key) {
  const publicKey = key.type === 'public' ? key : createPublicKey(key);
  if (publicKey.asymmetricKeyType !== 'ml-dsa-65') throw Error('expected ML-DSA-65 identity');
  return publicKey.export({format:'der',type:'spki'}).subarray(spki.length);
}
function check(pk, domain, message, signature) {
  if (pk.length !== 1952 || signature.length !== 3309) throw Error('invalid signature encoding');
  const key = createPublicKey({key:Buffer.concat([spki,pk]),format:'der',type:'spki'});
  if (!verify(null,message,{key,context:Buffer.from(domain)},signature)) throw Error('invalid ' + domain);
}
function attest(key, domain, message) {
  return {pk:publicBytes(key), signature:sign(null,message,{key,context:Buffer.from(domain)})};
}
export function parentMessage(genesis, height, parent) {
  if (genesis.length !== 32 || parent.length !== 32) throw Error('expected a chain and parent hash');
  return Buffer.concat([genesis,u32(height),parent]);
}
export function receipt(key, parent) { return attest(key,receiptDomain,parent); }
export function root(accounts) {
  return accounts.reduceRight((tail, account) => hash('silt-scp/attendance-entry/v1\0',account,tail),end);
}

export class Witness {
  constructor({database,key,roster,threshold,parent,intakeUntil,certifyUntil,bonded,now=Date.now}) {
    this.db = new DatabaseSync(database);
    this.key = key;
    this.roster = new Set(roster.map(k=>k.toString('hex')));
    this.q = Math.max(threshold,Math.floor(2*roster.length/3)+1);
    if (this.roster.size !== roster.length || !this.roster.has(publicBytes(key).toString('hex')) ||
        !Number.isInteger(threshold) || threshold <= roster.length/2 || threshold > roster.length ||
        roster.length > 64 || parent.length !== 68 || !Number.isSafeInteger(intakeUntil) ||
        !Number.isSafeInteger(certifyUntil) || certifyUntil <= intakeUntil) throw Error('invalid pinned witness configuration');
    Object.assign(this,{parent,intakeUntil,certifyUntil,bonded,now});
    this.db.exec('PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS config(id INTEGER PRIMARY KEY, value TEXT);' +
      'CREATE TABLE IF NOT EXISTS arrivals(owner TEXT PRIMARY KEY); CREATE TABLE IF NOT EXISTS qualified(owner TEXT PRIMARY KEY);' +
      'CREATE TABLE IF NOT EXISTS sealed(root BLOB, position INTEGER, pk BLOB, signature BLOB, PRIMARY KEY(root,position));' +
      'CREATE TABLE IF NOT EXISTS packets(owner TEXT PRIMARY KEY, body TEXT);' +
      'CREATE TABLE IF NOT EXISTS clock(id INTEGER PRIMARY KEY, tick INTEGER)');
    const value = JSON.stringify([parent.toString('hex'),publicBytes(key).toString('hex'),[...this.roster].sort(),this.q,intakeUntil,certifyUntil]);
    this.db.prepare('INSERT OR IGNORE INTO config VALUES(1,?)').run(value);
    if (this.db.prepare('SELECT value FROM config WHERE id=1').get().value !== value) throw Error('witness restart configuration changed');
  }
  tick() {
    const time = this.now();
    if (!Number.isSafeInteger(time)) throw Error('invalid local clock');
    this.db.prepare('INSERT INTO clock VALUES(1,?) ON CONFLICT(id) DO UPDATE SET tick=max(tick,excluded.tick)').run(time);
    return this.db.prepare('SELECT tick FROM clock WHERE id=1').get().tick;
  }
  owner(vote) {
    check(vote.pk,receiptDomain,this.parent,vote.signature);
    const owner = address(vote.pk);
    if (!this.bonded(owner)) throw Error('missing parent bond');
    return owner;
  }
  receive(vote) {
    const owner = this.owner(vote);
    if (this.tick() > this.intakeUntil) throw Error('arrival after cutoff');
    this.db.prepare('INSERT OR IGNORE INTO arrivals VALUES(?)').run(owner.toString('hex'));
    return attest(this.key,arrivalDomain,Buffer.concat([this.parent,owner]));
  }
  qualified(item) {
    const owner = this.owner(item.vote);
    if (item.acks.length < this.q || item.acks.length > this.roster.size) throw Error('missing timely quorum');
    const seen = new Set();
    for (const ack of item.acks) {
      const id = ack.pk.toString('hex');
      if (!this.roster.has(id) || seen.has(id)) throw Error('unknown or duplicate arrival witness');
      check(ack.pk,arrivalDomain,Buffer.concat([this.parent,owner]),ack.signature);
      seen.add(id);
    }
    return owner;
  }
  protect(item) {
    const owner = this.qualified(item);
    if (this.tick() > this.certifyUntil) throw Error('arrival certificate after cutoff');
    this.db.exec('BEGIN IMMEDIATE');
    try {
      this.db.prepare('INSERT OR IGNORE INTO packets VALUES(?,?)').run(owner.toString('hex'),JSON.stringify(encodeItem(item)));
      this.db.prepare('INSERT OR IGNORE INTO qualified VALUES(?)').run(owner.toString('hex'));
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); throw error; }
  }
  inventory() {
    return this.db.prepare('SELECT body FROM packets ORDER BY owner').all().map(row=>JSON.parse(row.body));
  }
  seal(items) {
    if (this.tick() <= this.certifyUntil) throw Error('qualification still open');
    const owners = items.map(item=>this.qualified(item));
    if (owners.some((o,i)=>i && o.compare(owners[i-1])<=0)) throw Error('unordered attendance manifest');
    const included = new Set(owners.map(o=>o.toString('hex')));
    for (const {owner} of this.db.prepare('SELECT owner FROM qualified').iterate()) {
      if (!included.has(owner)) throw Error('manifest omits a protected receipt');
    }
    // Retain the complete authenticated body before endorsing the manifest. Any
    // surviving honest endorser can supply a missing page even after a restart.
    const commitment = root(owners);
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const put = this.db.prepare('INSERT OR IGNORE INTO sealed VALUES(?,?,?,?)');
      items.forEach((item,i)=>put.run(commitment,i,item.vote.pk,item.vote.signature));
      this.db.exec('COMMIT');
    } catch (error) {
      this.db.exec('ROLLBACK');
      throw error;
    }
    return attest(this.key,manifestDomain,Buffer.concat([this.parent,u32(owners.length),commitment]));
  }
  recover(commitment) {
    const rows = this.db.prepare('SELECT pk,signature FROM sealed WHERE root=? ORDER BY position').all(commitment);
    const votes = rows.map(({pk,signature})=>({pk:Buffer.from(pk),signature:Buffer.from(signature)}));
    if (!root(votes.map(v=>this.owner(v))).equals(commitment)) throw Error('missing or damaged endorsed manifest');
    return votes;
  }
  manifestVotes(accounts, approvals) {
    const raw=Buffer.concat([this.parent,u32(accounts.length),root(accounts)]);
    const valid=new Map();
    for(const vote of approvals){
      try{
        const id=vote.pk.toString('hex');
        if(!this.roster.has(id)||valid.has(id))continue;
        check(vote.pk,manifestDomain,raw,vote.signature);valid.set(id,vote);
      }catch{continue;}
    }
    if(valid.size<this.q)throw Error('waiting for valid manifest signatures');
    return [...valid.values()].slice(0,this.q);
  }
  close() { this.db.close(); }
}

export const encodeVote=v=>({pk:v.pk.toString('base64'),signature:v.signature.toString('base64')});
export const decodeVote=v=>({pk:Buffer.from(v.pk,'base64'),signature:Buffer.from(v.signature,'base64')});
export const encodeItem=item=>({vote:encodeVote(item.vote),acks:item.acks.map(encodeVote)});
export const decodeItem=item=>({vote:decodeVote(item.vote),acks:item.acks.map(decodeVote)});
