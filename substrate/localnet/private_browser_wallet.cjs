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
    await file({...profile,endpoint:profile.endpoint.replace('https:', 'http:')})
    await alert.filter({hasText:'HTTPS'}).waitFor()
    await file({...profile,endpoint:profile.endpoint.replace('127.', 'unused@127.')})
    await alert.filter({hasText:'HTTPS'}).waitFor()
    await file(JSON.parse(await fs.readFile('/exchange/wrong.json')))
    await connect.click()
    await alert.filter({hasText:/certificate|unknown authority/i}).waitFor()
    assert.equal(await page.evaluate(async () => (await chrome.storage.local.get('silt:network'))['silt:network']), undefined)
    await file({...profile,genesis:'0x'+'00'.repeat(32)})
    await connect.click()
    await alert.filter({hasText:'Genesis mismatch'}).waitFor()
    await file(profile)
    await connect.click()
    await connected()
    await page.locator('#silt-network').click()
    await page.locator('#silt-network-preset').selectOption('custom')
    await page.locator('#silt-endpoint').fill('http://localhost:'+new URL(profile.endpoint).port+'/rpc')
    await connect.click()
    await alert.filter({hasText:'authenticated wallet profile'}).waitFor()
    await page.locator('#silt-network-preset').selectOption('private-testnet')
    await file(profile)
    await connect.click()
    await connected()
    if (profile.scp) await page.locator("#silt-scp-finality").waitFor()
    const sender = await page.getByRole('combobox',{name:'Silt account'}).inputValue()
    assert.match(sender,/^5[1-9A-HJ-NP-Za-km-z]{46,49}$/)
    await fs.writeFile('/exchange/sender.tmp',sender)
    await fs.rename('/exchange/sender.tmp','/exchange/sender')
    await waitForFile('rotated.json')
    const next = JSON.parse(await fs.readFile('/exchange/rotated.json'))
    assert.notEqual(profile.cert,next.cert)
    assert.equal(profile.genesis,next.genesis)
    await page.reload()
    await select()
    await connect.click()
    await alert.filter({hasText:/certificate|unknown authority/i}).waitFor()
    await file({...next,genesis:'0x'+'00'.repeat(32)})
    await page.locator('#silt-replace-pin').check()
    await connect.click()
    await alert.filter({hasText:'different private genesis'}).waitFor()
    await file(next)
    await page.locator('#silt-replace-pin').waitFor()
    await connect.click()
    await alert.filter({hasText:'Confirm replacing'}).waitFor()
    await page.locator('#silt-replace-pin').check()
    await connect.click()
    await connected()
    await page.reload()
    await page.locator('#silt-send').click()
    await page.locator('#silt-ticker').selectOption('SILT')
    const recipient=process.argv[3]
    await page.locator('#silt-to').fill(recipient)
    await page.locator('#silt-amount').fill('0.01')
    await page.locator('#silt-review').click()
    await page.locator('#silt-password').fill(password)
    await page.locator('#silt-confirm').click()
    await page.locator('#silt-receipt').filter({hasText:'Transaction finalized'}).waitFor({timeout:90000})
    const receipt=await page.evaluate(async genesis=>{
      const prefix='silt:receipt:'+genesis+':'
      const ids=(await chrome.storage.local.getKeys()).filter(k=>k.startsWith(prefix))
      if(ids.length!==1)throw Error('Expected one finalized wallet transaction')
      const {hash,block,height,fee,error,kind}=(await chrome.storage.local.get(ids))[ids[0]]
      return {hash,block,height,fee,error,kind}
    },profile.genesis)
    const scpActions = []
    if (profile.scp) {
      async function signAndCheck(kind) {
        await page.locator('#silt-review').click()
        await page.locator('#silt-password').fill(password)
        await page.locator('#silt-confirm').click()
        const deadline = Date.now() + 60000
        while (Date.now() < deadline) {
          const saved = await page.evaluate(async ({genesis,kind}) => {
            const all = await chrome.storage.local.get(null)
            return Object.entries(all).find(([k,v]) => k.startsWith('silt:receipt:'+genesis+':') && v.kind === kind)?.[1]
          }, {genesis:profile.genesis,kind})
          if (saved) {
            assert.ok(!saved.error, saved.error)
            const {height,block,hash,fee} = saved
            scpActions.push({kind,height,block,hash,fee})
            return
          }
          await delay(200)
        }
        throw new Error('Missing finalized browser receipt for ' + kind + ': ' + (await alert.allTextContents()).join(' '))
      }
      await page.locator('#silt-stake').click()
      await page.locator('#silt-ticker').selectOption('SILT')
      await page.locator('#silt-operation').selectOption('join')
      assert.deepEqual(await page.locator('#silt-operation option').evaluateAll(xs=>xs.map(x=>x.value)),['join'])
      assert.equal(await page.locator('#silt-amount').count(), 0, 'attendance has a fixed bond')
      await signAndCheck('stake')
      await page.locator('#silt-plans').click()
      await page.locator('#silt-plans[aria-current=page]').waitFor()
      try {
        await page.locator('#silt-ticker').selectOption('SCPT')
        await page.locator('#silt-operation').selectOption('configure')
      } catch (e) {
        throw new Error(e.message + " " + JSON.stringify(await page.evaluate(() => ({
          errors:[...document.querySelectorAll('[role=alert]')].map(x=>x.innerText),
          page:document.querySelector('[aria-current=page]')?.innerText,
          actions:[...document.querySelectorAll('#silt-operation option')].map(x=>x.value),
          assets:[...document.querySelectorAll('#silt-ticker option')].map(x=>x.value)
        }))))
      }
      await page.locator('#silt-percent').fill('25')
      await page.getByLabel('Maximum SILT per token', {exact:true}).fill('3')
      await page.locator('#silt-cap').fill('0.1')
      await signAndCheck('plan')
    }
    console.log(JSON.stringify({manifestSha256,scpActions,independentQuorumVerified:!!profile.scp,genesis:profile.genesis,endpoint:profile.endpoint,
      wrongIdentityRejected:true,plaintextProfileRejected:true,plaintextAliasRejected:true,urlCredentialsRejected:true,
      wrongGenesisRejected:true,genesisReplacementRejected:true,oldCertificateRejected:true,
      explicitReplacementRequired:true,restoredAfterReload:true,transfer:{sender,recipient,amount:10000000,...receipt}}))
  } finally { await context.close() }
})().catch(error=>{console.error(error);process.exitCode=1})
