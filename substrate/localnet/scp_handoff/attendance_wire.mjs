const hex=data=>"0x"+data.toString("hex");
export function u32(n){ const b=Buffer.alloc(4); b.writeUInt32LE(n); return b; }
function compact(n) {
  if(n<64) return Buffer.from([n*4]);
  if(n<16384) { const b=Buffer.alloc(2); b.writeUInt16LE(n*4+1); return b; }
  return u32(n*4+2);
}
export const vec=values=>Buffer.concat([compact(values.length),...values]);
export const bytes=b=>Buffer.concat([compact(b.length),b]);
export const vote=v=>Buffer.concat([bytes(v.pk),bytes(v.signature)]);
export const some=b=>Buffer.concat([Buffer.from([1]),b]);
export const none=Buffer.from([0]);
export function inherent(seal,page) { return hex(bytes(Buffer.concat([Buffer.from([5,2,9]),seal,page]))); }
export function pageBytes(height,votes,tail) { return some(Buffer.concat([u32(height),vec(votes.map(vote)),tail])); }
export function flatOpening(threshold, roster) {
  return rosterOpening(threshold,roster,[],null);
}
export function rosterOpening(threshold, roster, before, after) {
  const q=Buffer.alloc(2);
  q.writeUInt16LE(threshold);
  const members=vec(Object.keys(roster).sort().map(id=>Buffer.concat([bytes(Buffer.from(id)),bytes(roster[id])])));
  const prior=vec(before.map(([digest, height])=>Buffer.concat([Buffer.from(digest,'hex'),u32(height)])));
  const next=after ? some(Buffer.concat([u32(after[0]),Buffer.from(after[1],'hex')])) : none;
  return Buffer.concat([q,members,prior,next]);
}
export function sealBytes(owners, commitment, opening, signatures) {
  return some(Buffer.concat([u32(owners.length),commitment,opening,vec(signatures.map(vote))]));
}
