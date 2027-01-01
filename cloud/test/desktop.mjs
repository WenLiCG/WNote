// Pass the path of the Windows test executable from cargo test --no-run.
import { spawn } from 'node:child_process'
import { service } from './service.mjs'
import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createInterface } from 'node:readline'
import { chromium } from 'playwright'

if (!process.argv[2]) throw new Error('Pass the path of the WNote test executable')
const web = process.argv[3] === '--browser'
const server = await service(web)
const { origin, key } = server
let browser, page, child
const errors=[]
try {
  let verifyDevice
  if (web) {
    browser = await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
    page = await browser.newPage({locale:'zh-CN'})
    page.setDefaultTimeout(20000)
    page.on('pageerror', e=>errors.push(e.message))
    page.on('dialog', d=>d.accept())
    await page.goto(origin)
    await page.locator('#username').fill('admin')
    await page.locator('#password').fill(key)
    await page.locator('.login button.primary').click()
    await page.locator('.workspace').waitFor()
    verifyDevice = async active=>{
      await page.goto(origin+'/#devices')
      const row=page.locator('dialog .device').filter({hasText:'WNote · Windows'})
      await row.getByText(active?'撤销':'已失效',{exact:true}).waitFor()
      assert.equal(await row.count(),1)
    }
  } else {
    const login = await fetch(origin+'/v2/session', {method:'POST',headers:{Origin:origin,'Content-Type':'application/json'},body:JSON.stringify({username:'admin',password:key})})
    assert.equal(login.status,200)
    const { libraryId } = await login.json()
    const cookie = login.headers.getSetCookie().map(v=>v.split(';')[0]).join('; ')
    verifyDevice = async active=>{
      const response = await fetch(origin+'/v2/libraries/'+libraryId+'/devices',{headers:{Cookie:cookie,Origin:origin}})
      assert.equal(response.status,200)
      const {devices} = await response.json()
      assert.equal(devices.length,1)
      assert.equal(devices[0].name,'WNote · Windows')
      assert.equal(devices[0].status,active?'active':'revoked')
    }
  }
  child = spawn(process.argv[2], ['--ignored','--nocapture','desktop_worker_roundtrip'], {
    env:{...process.env,WNOTE_LOCAL_TEST:origin,WNOTE_WEB_TEST:web?'1':'0'},stdio:['pipe','pipe','inherit'],windowsHide:true
  })
  const done=once(child,'close')
  child.stdin.write(key+'\n')
  let signedIn=false, returned=false, passed=false
  for await (const line of createInterface({input:child.stdout})) {
    if (line.includes('desktop signed in')) {
      await verifyDevice(true)
      child.stdin.write('ready\n')
      signedIn=true
    } else if (line.includes('browser restore requested')) {
      assert(web)
      await page.goto(origin+'/')
      await page.reload()
      await page.locator('.item').filter({hasText:'双端交接'}).click()
      await page.locator('.cm-content').getByText('离线最终版').waitFor()
      await page.getByTitle('版本历史').click()
      await page.locator('.versions button').filter({hasText:'第 8 版'}).click()
      await page.getByText('恢复第 8 版').click()
      await page.locator('.tools').getByText('已同步至第 10 版').waitFor()
      await page.locator('.cm-content').getByText(/离线中间版/).first().waitFor()
      await page.getByTitle('预览 Markdown').click()
      const download=page.waitForEvent('download')
      await page.locator('.reader .attachment').click()
      const chunks=[]
      for await (const b of await (await download).createReadStream()) chunks.push(b)
      assert.equal(Buffer.concat(chunks).toString(),'sample')
      child.stdin.end('restored\n')
      returned=true
    } else {
      if (/1 passed/.test(line)) passed=true
      console.log(line)
    }
  }
  assert.equal((await done)[0],0)
  assert(signedIn && passed && returned===web)
  await verifyDevice(false)
  assert.deepEqual(errors,[])
  if(web)console.log('PASS Windows → Worker → browser restore and download → both Windows libraries')
} finally {
  child?.stdin.end()
  await browser?.close()
  await server.close()
}
