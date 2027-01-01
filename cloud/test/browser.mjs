import assert from 'node:assert/strict'
import { chromium } from 'playwright'
import { service } from './service.mjs'

const server = await service(true)
let browser, page
const errors = []
const shot = async name=> {
  if (process.env.WNOTE_SCREENSHOTS) await page.screenshot({path:'target/'+name+'.png'})
}
async function login(mobile=false){
  page=await browser.newPage({viewport:mobile?{width:390,height:844}:{width:1320,height:840}})
  page.setDefaultTimeout(12000)
  page.on('pageerror',e=>errors.push(e.message))
  page.on('dialog',d=>d.accept())
  await page.goto(server.origin)
  await page.locator('#username').waitFor()
  if(!mobile) await shot('login')
  await page.locator('#username').fill('admin')
  await page.locator('#password').fill(server.key)
  await page.locator('.login input[type=checkbox]').check()
  await page.locator('.login button.primary').click()
  await page.locator('.workspace').waitFor()
  await page.evaluate(()=>navigator.serviceWorker.ready.then(()=>true))
}
const text = async s=>page.getByText(s,{exact:false}).first().waitFor()
const save = async (value,expected)=>{
  const ed=page.locator('.cm-content')
  await ed.click()
  await page.keyboard.press('Control+a')
  await page.keyboard.insertText(value)
  await page.locator('button[title^="保存"]').click()
  await text(expected)
}
try {
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  await login()
  await page.locator('button.create').click()
  const title='项目周记 · 装配线'
  await page.getByLabel('笔记标题').fill(title)
  const a='## 现场记录\n\n- 完成传感器校准\n- 复查输送线速度\n\n下周安排设备复检。'
  await save(a,'已同步至第 1 版')
  await shot('desktop')
  await page.context().setOffline(true)
  await save('现场调整：离线第二版','1 版待发送')
  await save(a,'2 版待发送')
  await page.reload()
  await text(title)
  await page.context().setOffline(false)
  await text('已同步至第 3 版')
  await page.locator('[title="版本历史"]').click()
  await page.locator('.versions button').filter({hasText:'第 2 版'}).click()
  const restore=page.getByText('恢复第 2 版')
  await restore.waitFor()
  await shot('history')
  await restore.click()
  await text('已同步至第 4 版')
  assert.match(await page.locator('.cm-content').innerText(),/离线第二版/)
  const cachePaths=await page.evaluate(async()=>Promise.all((await caches.keys()).map(async k=>(await (await caches.open(k)).keys()).map(r=>new URL(r.url).pathname))))
  assert(cachePaths.flat().includes('/'))
  assert(!cachePaths.flat().some(p=>p.startsWith('/v2/')))
  await login(true)
  await page.locator('button.item').filter({hasText:title}).first().click()
  await page.locator('.cm-content').getByText(/离线第二版/).first().waitFor()
  assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth))
  await shot('mobile')
  assert.deepEqual(errors,[])
  console.log('PWA online → offline B → A → offline reload → online rev3 → restore rev2 as rev4 → fresh mobile read: OK')
} catch (e) {
  console.error(errors)
  if(page) {
    console.error((await page.locator('body').innerText()).slice(-600))
    await shot('browser-error')
  }
  throw e
} finally {
  await browser?.close()
  await server.close()
}
