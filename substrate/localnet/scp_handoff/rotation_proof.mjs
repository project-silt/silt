// Proof from a disposable incoming key for the private SDK rotation rehearsal.
import fs from "node:fs";
import {createPrivateKey, sign} from "node:crypto";
import {publicBytes} from "./attendance_witness.mjs";
const [file, genesis, owner, at] = process.argv.slice(2);
if (!/^0x[0-9a-f]{64}$/.test(genesis) || !/^[0-9a-f]{64}$/.test(owner)) throw Error("invalid chain or owner");
const height = Buffer.alloc(4);
height.writeUInt32LE(Number(at));
const key = createPrivateKey({format:"der", type:"pkcs8", key:Buffer.concat([
  Buffer.from("3034020100300b060960864801650304031204228020","hex"), fs.readFileSync(file)
])});
const message = Buffer.concat([Buffer.from(genesis.slice(2),"hex"), Buffer.from(owner,"hex"), height]);
const signature = sign(null, message, {key, context:Buffer.from("silt-scp/voting-key-possession/v1")});
process.stdout.write(JSON.stringify({public_key:[...publicBytes(key)], signature:[...signature]}));
