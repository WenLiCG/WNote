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
  let approve
  if (web) {
    browser = await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
    page = await browser.newPage({locale:'zh-CN'})
    page.setDefaultTimeout(20000)
    page.on('pageerror', e=>errors.push(e.message))
    page.on('dialog', d=>d.accept())
    await page.goto(origin)
    await page.locator('#key').fill(key)
    await page.locator('.login button.primary').click()
    await page.locator('.workspace').waitFor()
  } else {
    const login = await fetch(origin+'/v2/session', {method:'POST',headers:{Origin:origin,'Content-Type':'application/json'},body:JSON.stringify({key})})
    assert.equal(login.status,200)
    const { csrf, libraryId } = await login.json()
    const cookie = login.headers.getSetCookie().map(v=>v.split(';')[0]).join('; ')
    approve = userCode=>fetch(origin+'/v2/pair/approve',{method:'POST',
      headers:{Cookie:cookie,Origin:origin,'Content-Type':'application/json','X-WNote-CSRF':csrf},
      body:JSON.stringify({libraryId,userCode})})
  }
  child = spawn(process.argv[2], ['--ignored','--nocapture','desktop_worker_roundtrip'], {
    env:{...process.env,WNOTE_LOCAL_TEST:origin,WNOTE_WEB_TEST:web?'1':'0'},stdio:['pipe','pipe','inherit'],windowsHide:true
  })
  const done=once(child,'close')
  let approved=false, returned=false, passed=false
  for await (const line of createInterface({input:child.stdout})) {
    const match=line.match(/approval ([A-Z0-9]+)/)
    if (match) {
      if (web) {
        await page.goto(origin+'/#devices')
        await page.locator('dialog').getByText('WNote · Windows').first().waitFor()
        assert((await page.locator('dialog').innerText()).includes(match[1]))
        await page.getByText('批准配对').click()
        await page.locator('dialog [role=status]').waitFor()
      } else {
        assert.equal((await approve(match[1])).status,204)
      }
      approved=true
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
  assert(approved && passed && returned===web)
  assert.deepEqual(errors,[])
  if(web)console.log('PASS Windows → Worker → browser restore and download → both Windows libraries')
} finally {
  child?.stdin.end()
  await browser?.close()
  await server.close()
}
