// Runs the released site bundle in Chromium with all non-loopback lookups disabled.
const assert = require("node:assert/strict");
const {chromium} = require("../../tools/silt-wallet/node_modules/playwright");
const {writeFileSync} = require("node:fs");
(async () => {
  const [site,genesis,mode,output] = process.argv.slice(2);
  assert.equal(new URL(site).hostname,"127.0.0.1");
  const browser = await chromium.launch({headless:true, executablePath:process.env.SILT_TEST_CHROMIUM,
    args:["--disable-background-networking","--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"]});
  try {
    const ctx=await browser.newContext(); const page=await ctx.newPage();
    const urls=new Set(),errors=[];
    page.on("pageerror",e=>errors.push(String(e)));
    await ctx.route("**/*",route=>{
      const u=new URL(route.request().url());
      if(u.hostname!=="127.0.0.1"){urls.add(u.hostname);return route.abort();}
      return route.continue();
    });
    await page.goto(site+"/#explorer");
    const capture=await page.evaluate(async({genesis,mode})=>{
      const {profile,readerRpc}=await import("./reader.mjs");
      const {loadNetwork,readBlock}=await import("./live.mjs");
      const {readHistory}=await import("./history-ui.mjs");
      if(mode!=="accept"){
        try {await loadNetwork(null,null,false);return {accepted:true};}
        catch(e){return {accepted:false,error:e.message};}
      }
      const view=await loadNetwork(),block=await readBlock(0,view);
      let status;
      for(let i=0;i<75;i++){
        status=await readHistory("/status",genesis);
        if(status.indexedHeight>=2)break;
        await new Promise(resolve=>setTimeout(resolve,250));
      }
      const indexed=await readHistory("/blocks/0",genesis);
      const code=await readerRpc(profile.endpoint,"state_getStorageHash","0x3a636f6465",view.hash);
      const version=await readerRpc(profile.endpoint,"state_getRuntimeVersion",view.hash);
      let refused=false;
      try {await readerRpc(profile.endpoint,"siltapp_unlistedRead");}catch(e){refused=e.message.includes("Unsupported reader method");}
      let wrongGenesis=false;try{await readHistory("/status","0x"+"0".repeat(64));}catch(e){wrongGenesis=e.message.includes("different or unrecognized network");}
      return {genesis:view.genesis,viewHeight:view.height,viewHash:view.hash,runtimeCode:code,fee:view.feeGrains,version:version.specVersion,
        blockZero:block.hash,indexedZero:indexed.block.hash,indexedHeight:status.indexedHeight,unlistedMethodRefused:refused,wrongHistoryGenesisRefused:wrongGenesis};
    },{genesis,mode});
    if(mode==="accept"){
      assert.equal(capture.genesis,genesis);assert.equal(capture.blockZero,genesis);assert.equal(capture.indexedZero,genesis);
      assert.equal(capture.version,38);assert.equal(capture.fee,"100000");assert(capture.indexedHeight>=2 && capture.unlistedMethodRefused && capture.wrongHistoryGenesisRefused);
      await page.waitForFunction(()=>document.getElementById("source-status").textContent.includes("Private observer"),{},{timeout:25000});
      capture.rendered=await page.locator("#source-status").textContent();
      await page.evaluate(()=>{location.hash="#explorer/0";});
      await page.waitForFunction(()=>document.querySelector("#block-history .history-content")?.textContent.includes("Finalized") &&
        document.querySelector("#block-history .index-note")?.textContent.startsWith("History through"),{},{timeout:25000});
      capture.renderedBlockActivity=await page.locator("#block-history .index-note").textContent();
      assert(capture.renderedBlockActivity.startsWith("History through"));
      assert.equal(capture.runtimeCode,"0x71a71b69c0fe3d10e01426b54dd2e171ed142b4bb53eb42d936ea7941312e8b6");
    }else {
      assert.equal(capture.accepted,false);
      if(mode==="missing") assert.match(capture.error,/operator-pinned reader/);
    }
    assert.deepEqual([...urls],[]);assert.deepEqual(errors,[]);
    writeFileSync(output,JSON.stringify({...capture,chromium:browser.version(),externalRequests:[...urls]},null,2)+"\n");
  }finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
