// Run after npm run build. Disposable loopback Worker and isolated browser sessions.
import assert from 'node:assert/strict'
import {randomBytes} from 'node:crypto'
import {chromium} from 'playwright'
import {service} from './service.mjs'

const {origin,key,close}=await service(true)
const errors=[]
let browser
async function profile(){
  const context=await browser.newContext({locale:'zh-CN',serviceWorkers:'block'})
  context.setDefaultTimeout(15000)
  await context.addInitScript(()=>{
    if(location.protocol==='about:')return
    window.storageRequests=0
    navigator.storage.persist=async()=>{window.storageRequests++;return false}
  })
  context.on('page',p=>p.on('pageerror',e=>errors.push(e.message)))
  const page=await context.newPage()
  await page.goto(origin+'/#devices')
  return page
}
async function login(page,username,password){
  await page.locator('#username').fill(username)
  await page.locator('#password').fill(password)
  const response=page.waitForResponse(r=>r.url()===origin+'/v2/session'&&r.request().method()==='POST')
  await page.locator('.login .primary').click()
  return (await response).status()
}
async function desktop(username,password){
  const response=await fetch(origin+'/v2/device/login',{method:'POST',headers:{'content-type':'application/json'},
    body:JSON.stringify({name:'测试电脑',username,password})})
  assert.equal(response.status,200)
  const {libraryId,token}=await response.json()
  return async()=> (await fetch(origin+'/v2/libraries/'+libraryId+'/info',{headers:{authorization:'Bearer '+token}})).status
}
const session=page=>page.request.get(origin+'/v2/session')
try {
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  const page=await profile()
  assert.equal(await page.locator('#username').getAttribute('autocomplete'),'username')
  assert.match(await page.locator('#username').getAttribute('placeholder'),/admin/)
  assert.equal(await page.locator('#password').getAttribute('autocomplete'),'current-password')
  await page.locator('summary').click()
  await page.getByText(/部署时设置的完整 OWNER_KEY/).waitFor()
  const alert=page.getByRole('alert')
  assert.equal(await login(page,'admin','incorrect login'),401)
  await alert.filter({hasText:'账号或密码不正确'}).waitFor()
  // The server accepts the login, but the next request arrives without cookies.
  await page.route('**/libraries/*/info',async route=>{
    await page.context().clearCookies()
    const response=await fetch(route.request().url())
    assert.equal(response.status,401)
    await route.fulfill({status:response.status,json:await response.json()})
  },{times:1})
  assert.equal(await login(page,'admin',key),200)
  await alert.filter({hasText:'登录会话未生效'}).waitFor()
  const authorize=await desktop('admin',key)
  assert.equal(await authorize(),200)
  assert.equal(await login(page,'admin',key),200)
  const dialog=page.getByRole('dialog',{name:'账户与设备'})
  await dialog.getByText('测试电脑').waitFor()
  assert.equal(await page.evaluate(()=>window.storageRequests),1)
  assert.equal(await dialog.getByLabel('服务地址').inputValue(),origin)
  assert.equal(await dialog.locator('form').count(),0)
  assert.equal(await page.getByText(/配对/).count(),0)
  const peer=await profile()
  await peer.locator('.login input[type=checkbox]').uncheck()
  assert.equal(await login(peer,'admin',key),200)
  await peer.getByRole('dialog',{name:'账户与设备'}).waitFor()
  assert.equal(await peer.evaluate(()=>window.storageRequests),0)
  assert.equal(await peer.evaluate(()=>localStorage.getItem('wnote:local-library')),null)
  await peer.route('**/v2/session',route=>route.fulfill({status:503,json:{code:'test',message:'模拟异常'}}),{times:1})
  await peer.reload()
  await peer.locator('#username').waitFor()
  await peer.reload()
  await peer.getByRole('dialog',{name:'账户与设备'}).waitFor()
  const tab=await page.context().newPage()
  await tab.goto(origin+'/#devices')
  await tab.getByRole('dialog').getByText('admin',{exact:true}).waitFor()
  console.log('PASS shared desktop and browser account, wrong password, missing cookie and #devices')

  await page.setViewportSize({width:390,height:844})
  let writes=0
  page.on('request',r=>{if(r.url()===origin+'/v2/account'&&r.method()==='PUT')writes++})
  const edit=()=>dialog.getByRole('button',{name:'修改账号和密码'}).click()
  const save=()=>dialog.getByRole('button',{name:'保存修改'}).click()
  const input=name=>dialog.locator('input[name="'+name+'"]')
  await edit()
  await input('currentPassword').fill('discard me')
  await dialog.getByRole('button',{name:'取消'}).click()
  await edit()
  assert.equal(await input('currentPassword').inputValue(),'')
  assert.equal(await input('username').inputValue(),'admin')
  assert.equal(await dialog.locator('input[autocomplete="new-password"]').count(),2)
  assert(await dialog.evaluate(el=>el.scrollWidth<=el.clientWidth))
  const username='M'+'名'.repeat(62)+'📝'
  const password=' '+randomBytes(4).toString('hex')+'📝 '
  assert.equal([...password].length,11)
  await input('currentPassword').fill('wrong current password')
  await input('username').fill(username+'X')
  await input('password').fill('📝'.repeat(10))
  await input('confirmPassword').fill('incorrect confirmation')
  await save()
  await alert.filter({hasText:'1 至 64'}).waitFor()
  await input('username').fill(' '+username+' ')
  await save()
  await alert.filter({hasText:'11 至 256'}).waitFor()
  await input('password').fill('📝'.repeat(11))
  await save()
  await alert.filter({hasText:'弱密码'}).waitFor()
  await input('password').fill(password)
  await save()
  await alert.filter({hasText:'不一致'}).waitFor()
  assert.equal(writes,0)
  await input('confirmPassword').fill(password)
  await save()
  await alert.filter({hasText:'原密码不正确'}).waitFor()
  assert.equal(writes,1)
  assert.equal((await (await session(page)).json()).username,'admin')
  assert.equal((await session(peer)).status(),200)
  assert.equal(await authorize(),200)
  console.log('PASS cancel clears fields, validation and wrong current password leave all sessions intact')

  await input('currentPassword').fill(key)
  await save()
  await dialog.getByRole('status').filter({hasText:'需重新登录'}).waitFor()
  assert.equal(writes,2)
  assert.equal((await (await session(page)).json()).username,username)
  assert.equal((await session(peer)).status(),401)
  assert.equal(await authorize(),401)
  await tab.getByRole('dialog').getByTitle('刷新').click()
  await tab.getByRole('dialog').getByText(username,{exact:true}).waitFor()
  await tab.close()
  await page.reload()
  await dialog.getByText(username,{exact:true}).waitFor()
  assert(await dialog.evaluate(el=>el.scrollWidth<=el.clientWidth))
  await peer.reload()
  assert.equal(await login(peer,'admin',key),401)
  assert.equal(await login(peer,username,key),401)
  assert.equal(await login(peer,username.toLowerCase(),password),401)
  assert.equal(await login(peer,username,password),200)
  await peer.getByRole('dialog',{name:'账户与设备'}).waitFor()
  assert.equal(await (await desktop(username,password))(),200)
  await edit()
  await input('currentPassword').fill(password)
  await input('password').fill(key)
  await input('confirmPassword').fill(key)
  await save()
  await alert.filter({hasText:'初始密码'}).waitFor()
  assert.equal((await session(peer)).status(),200)
  await dialog.getByRole('button',{name:'取消'}).click()
  assert(await page.evaluate(secret=>![...Object.values(localStorage),...Object.values(sessionStorage),location.href].some(v=>v.includes(secret)),password))
  assert.deepEqual(errors,[])
  console.log('PASS update keeps current session, expires peers and Windows, rejects old password and accepts new login')
} finally {
  await browser?.close()
  await close()
}
