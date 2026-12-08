// Install a disposable MV3 extension with the wallet's actual finality module and worker.
// Arguments are the public founding anchor and the headers, justifications and read proofs from the private SDK.
import assert from "node:assert/strict"
import {execFileSync} from "node:child_process"
import {cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from "node:fs"
import {tmpdir} from "node:os"
import {dirname, join, resolve} from "node:path"
import {fileURLToPath} from "node:url"
import {createRequire} from "node:module"

const root=resolve(dirname(fileURLToPath(import.meta.url)),"../../..")
const extension=join(root,"tools/silt-wallet/apps/extension")
const {chromium}=createRequire(join(root,"tools/silt-wallet/package.json"))("playwright")
const [anchor, records]=process.argv.slice(2).map(path=>JSON.parse(readFileSync(path)))
const work=mkdtempSync(join(tmpdir(),"silt-bonded-browser-"))
const pack=join(work,"extension")
mkdirSync(pack)
let context
try {
  cpSync(join(extension,"public/silt-pq"),join(pack,"silt-pq"),{recursive:true})
  const manifest={manifest_version:3,name:"Silt private finality rehearsal",version:"1.0",permissions:["storage"],background:{service_worker:"background.js"},
    content_security_policy:{extension_pages:"script-src 'self' 'wasm-unsafe-eval'; object-src 'self'"}}
  writeFileSync(join(pack,"manifest.json"),JSON.stringify(manifest))
  writeFileSync(join(pack,"background.js"),"chrome.runtime.onInstalled.addListener(()=>{})")
  execFileSync(join(extension,"node_modules/.bin/esbuild"),[join(extension,"src/ui/domains/Silt/chain/scp-finality.js"),
    "--bundle","--format=iife","--global-name=Silt","--outfile="+join(pack,"verify.js")],{stdio:"pipe"})
  execFileSync(join(extension,"node_modules/.bin/esbuild"),[join(extension,"src/ui/domains/Silt/chain/network.js"),
    "--bundle","--format=iife","--global-name=Network","--outfile="+join(pack,"network.js")],{stdio:"pipe"})
  writeFileSync(join(pack,"index.html"),'<script src="verify.js"></script><script src="network.js"></script>')
  context=await chromium.launchPersistentContext(join(work,"profile"),{channel:"chromium",executablePath:process.env.SILT_CHROMIUM,headless:true,
    args:["--disable-extensions-except="+pack,"--load-extension="+pack]})
  const worker=context.serviceWorkers()[0] || await context.waitForEvent("serviceworker")
  const page=await context.newPage()
  await page.goto(new URL("/index.html",worker.url()).href)
  const run=mode=>page.evaluate(async ({anchor,records,mode})=>{
    const values=Object.values(records)
    const byHash=new Map(values.map(row=>[row.hash,row]))
    const profile={genesis:"0x"+anchor.genesis,scp:anchor,consensus:"bonded-v45"}
    const target=values.at(mode==="backwards"?-2:-1).hash
    async function call(m,...p){
      if(m==="chain_getBlockHash") return records[p[0]].hash
      const row=byHash.get(p.at(-1))
      if(m==="chain_getHeader") return row.block.block.header
      if(m==="chain_getBlock") {
        if(mode==="missing-vote" && row===values[3]) return {...row.block,justifications:[]}
        return row.block
      }
      if(m==="state_getReadProof") {
        if(mode==="wrong-roster" && row===values[8]) return {...row.roster,proof:values[2].roster.proof}
        return row.roster
      }
      throw Error(m)
    }
    if(mode!=="backwards") await chrome.storage.local.clear()
    return await Silt.verifiedHead(call,profile,target)
  },{anchor,records,mode})
  const tip=Object.values(records).at(-1).hash
  assert.equal(await run("valid"),tip)
  let payout
  const last=Object.values(records).at(-1)
  if(last.payoutProof) {
    payout=await page.evaluate(async ({last,tip})=>{
      const s={height:parseInt(last.block.block.header.number,16),at:tip,call:async m=>{
        if(m==="chain_getHeader")return last.block.block.header
        if(m==="state_getReadProof")return last.payoutProof
        throw Error(m)
      }}
      return Network.bondedPayout(s,last.payoutAccount)
    },{last,tip})
    assert.deepEqual(payout,{paidAt:400012,voteHeight:400009,grains:"83333333"})
  }
  await page.reload()
  await assert.rejects(run("backwards"),/backwards/)
  await assert.rejects(run("missing-vote"),/certificate/)
  await assert.rejects(run("wrong-roster"),/parent state/)
  console.log(JSON.stringify({scope:"installed private Chromium verifier harness, archived SDK responses",height:Number(Object.keys(records).at(-1)),hash:tip,
    payout,certificates:Object.keys(records).length-1,missingCertificateRejected:true,wrongRosterProofRejected:true,rollbackRejectedAfterReload:true},null,2))
} finally {
  if(context) await context.close()
  rmSync(work,{recursive:true,force:true})
}
