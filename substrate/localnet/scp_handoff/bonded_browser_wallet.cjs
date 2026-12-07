// Exercise the installed extension through its private network screen.
const { chromium } = require('/playwright')
const assert = require('node:assert/strict')
const fs = require('node:fs/promises')
const { setTimeout: delay } = require('node:timers/promises')

async function waitForFile(name) {
  const deadline = Date.now() + 150000
  while (Date.now() < deadline) {
    const entries = await fs.readdir('/exchange')
    if (entries.includes('aborted')) throw Error('Private launcher test stopped')
    if (entries.includes(name)) return
    await delay(250)
  }
  throw Error('Timed out waiting for ' + name)
}

;(async () => {
  const { publicWalletPage } = await import('/browser_wallet_connect.mjs')
  const profile = JSON.parse(await fs.readFile('/exchange/profile.json'))
  const context = await chromium.launchPersistentContext('', {executablePath:process.argv[2], headless:true,
    ignoreDefaultArgs:['--disable-extensions'],args:['--headless=new','--disable-extensions-except=/extension','--load-extension=/extension']})
  try {
    const { dashboard: page, password, manifestSha256 } = await publicWalletPage(context,'/extension',new URL(profile.endpoint),'private')
    page.on('pageerror', error => console.error(error.message))
    async function connected() {
      try { await page.locator("#silt-connect").waitFor({state:"hidden"}) }
      catch (e) { throw new Error(e.message + " " + (await page.getByRole("alert").allTextContents()).join(" ")) }
    }
    async function select() {
      await page.locator('#silt-network').click()
      await page.locator('#silt-network-preset').selectOption('private-testnet')
    }
    async function file(doc) {
      await page.locator('#silt-private-profile').setInputFiles({name:'browser-wallet.json',mimeType:'application/json',buffer:Buffer.from(JSON.stringify(doc))})
    }
    const connect = page.locator('#silt-connect'), alert = page.getByRole('alert')
    await select()
    await file(profile)
    await connect.click()
    await connected()
    const sender = await page.getByRole('combobox',{name:'Silt account'}).inputValue()
    await fs.writeFile('/exchange/sender',sender)
    await waitForFile('funded')
    await page.reload()
    const results=[]
    async function confirm(kind) {
      await page.locator('#silt-review').click()
      await page.locator('#silt-password').fill(password)
      await page.locator('#silt-confirm').click()
      let entry
      const deadline=Date.now()+90000
      while(Date.now()<deadline) {
        entry=await page.evaluate(async ({genesis,kind})=>{
          const data=await chrome.storage.local.get(null)
          const v=Object.entries(data).find(([k,v])=>k.startsWith('silt:receipt:'+genesis+':') && v.kind===kind)?.[1]
          if(v) return {kind:v.kind,hash:v.hash,block:v.block,height:v.height,fee:v.fee,error:v.error}
        },{genesis:profile.genesis,kind})
        if(entry?.block) break
        const error=(await page.getByRole("alert").allTextContents()).filter(Boolean)
        if(error.length) throw Error(error.join(" "))
        await delay(300)
      }
      assert.ok(entry?.block,"No finalized "+kind+" receipt")
      assert.ok(!entry.error,entry.error)
      results.push(entry)
    }
    await page.locator('#silt-send').click()
    await page.locator('#silt-ticker').selectOption('SILT')
    await page.locator('#silt-to').fill(process.argv[3])
    await page.locator('#silt-amount').fill('0.00002')
    await confirm('transfer')
    await page.locator('#silt-markets').click()
    await page.locator('#silt-ticker').selectOption('UXQA')
    await page.locator('#silt-operation').selectOption('bid')
    await page.locator('#silt-amount').fill('0.0000001')
    await page.locator('#silt-price').fill('2')
    await confirm('trade')
    console.log(JSON.stringify({sender, manifestSha256, results}))
  } catch(e) {
    const page=context.pages().at(-1)
    console.error('Visible wallet:',(await page.locator('body').innerText()).slice(-3000))
    throw e
  } finally { await context.close() }
})().catch(e=>{console.error(e);process.exitCode=1})
