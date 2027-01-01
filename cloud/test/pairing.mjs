// Run after npm run build. All pairing and login requests use a disposable
// loopback Worker and a fresh browser context, with no system clipboard access.
import assert from 'node:assert/strict'
import {chromium} from 'playwright'
import {service} from './service.mjs'

const {origin,key,close}=await service(true)
const post=(path,payload)=>fetch(origin+'/v2/pair/'+path,{
  method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(payload)
})
const errors=[]
let browser
try {
  const a=await (await post('request',{name:'设备甲'})).json()
  const b=await (await post('request',{name:'设备乙'})).json()
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  const page=await browser.newPage({locale:'zh-CN',serviceWorkers:'block'})
  page.setDefaultTimeout(15000)
  page.on('pageerror',e=>errors.push(e.message))
  let logins=0, approvals=0
  page.on('request',request=>{
    if(request.method()==='POST'&&request.url()===origin+'/v2/session')logins++
    if(request.url()===origin+'/v2/pair/approve')approvals++
  })
  await page.goto(origin+'/#devices')
  await page.getByText(/登录后再核对桌面/).waitFor()
  const login=async value=>{
    await page.getByLabel('网页访问密钥').fill(value)
    await page.locator('.login .primary').click()
  }
  const alert=page.getByRole('alert')
  await login(a.userCode)
  await alert.filter({hasText:'这是桌面配对码'}).waitFor()
  assert.equal(logins,0)
  await login('this-is-a-deliberately-incorrect-login-key')
  await alert.filter({hasText:'网页访问密钥不正确'}).waitFor()
  assert.equal(logins,1)
  // The server accepts the login, but the next request arrives without cookies.
  await page.route('**/libraries/*/info',async route=>{
    await page.context().clearCookies()
    const response=await fetch(route.request().url())
    assert.equal(response.status,401)
    await route.fulfill({status:response.status,json:await response.json()})
  },{times:1})
  await login(key)
  await alert.filter({hasText:'登录会话未生效'}).waitFor()
  assert.equal(logins,2)
  await login(key)
  await page.getByRole('dialog',{name:'设备与配对'}).waitFor()
  console.log('PASS short code, rejected login and missing session are distinct')

  const lookup=page.getByLabel('按配对码查找',{exact:false})
  const approve=page.getByRole('button',{name:'批准配对',exact:true})
  await lookup.waitFor()
  assert.equal(await approve.count(),2)
  await page.setViewportSize({width:390,height:844})
  await lookup.fill('0')
  assert.equal(await approve.count(),0)
  const code=b.userCode.toLowerCase()
  await lookup.fill(' '+code.slice(0,5)+'-'+code.slice(5)+' ')
  await page.getByText('设备乙',{exact:true}).waitFor()
  assert.equal(await approve.count(),1)
  assert.equal(await page.getByText('设备甲',{exact:true}).count(),0)
  assert.equal(approvals,0)
  assert(await page.locator('dialog').evaluate(el=>el.scrollWidth<=el.clientWidth))
  page.once('dialog',d=>d.dismiss())
  await approve.click()
  assert.equal(approvals,0)
  page.once('dialog',d=>d.accept())
  await approve.click()
  await page.getByRole('status').filter({hasText:'已批准 设备乙'}).waitFor()
  assert.equal(approvals,1)
  assert.equal((await post('poll',{deviceCode:b.deviceCode})).status,200)
  assert.equal((await post('poll',{deviceCode:a.deviceCode})).status,202)
  await page.reload()
  await page.getByText('设备甲',{exact:true}).waitFor()
  assert.equal(await approve.count(),1)
  assert.deepEqual(errors,[])
  console.log('PASS #devices login, explicit approval, cancel and independent device polling')
} finally {
  await browser?.close()
  await close()
}
