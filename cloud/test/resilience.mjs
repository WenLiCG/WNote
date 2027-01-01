// Run after npm run build. In-memory service; every case gets a fresh browser profile.
import assert from 'node:assert/strict'
import {chromium} from 'playwright'
import {service} from './service.mjs'

const {origin,key,close}=await service(true)
let browser
const errors=[]
const saved=(page,rev)=>page.locator('.tools').getByText('已同步至第 '+rev+' 版',{exact:true}).waitFor()
const local=page=>page.locator('.tools').getByText('草稿仅在本机').waitFor()
const title=page=>page.locator('.title')
const seeTitle=(page,name)=>page.waitForFunction(text=>document.querySelector('.title')?.value===text,name)
const item=(page,name)=>page.locator('button.item').filter({hasText:name})
async function tab(context,login=false){
  const page=await context.newPage()
  page.on('pageerror',e=>errors.push(e.message))
  page.on('dialog',d=>d.accept())
  await page.goto(origin)
  if(login){
    await page.locator('#username').fill('admin')
    await page.locator('#password').fill(key)
    await page.locator('.login button.primary').click()
  }
  await page.locator('.side footer').getByText('已同步',{exact:true}).waitFor()
  await page.evaluate(()=>navigator.serviceWorker.ready.then(()=>true))
  return page
}
async function create(page,name){
  await page.locator('.create').click()
  await seeTitle(page,'')
  await title(page).fill(name)
  await local(page)
  await page.locator('.tools .primary').click()
  await saved(page,1)
}
async function exit(page) {
  await page.getByTitle('退出登录').click()
  await page.locator('dialog .primary').click()
}
async function countRecords(page){
  return page.evaluate(async()=>{
    const counts={}
    for(const {name} of await indexedDB.databases()){
      if(!name.startsWith('wnote:v2:'))continue
      const db=await new Promise((ok,fail)=>{
        const req=indexedDB.open(name)
        req.onsuccess=()=>ok(req.result)
        req.onerror=()=>fail(req.error)
      })
      try{
        for(const store of db.objectStoreNames)counts[store]=await new Promise((ok,fail)=>{
          const req=db.transaction(store).objectStore(store).count()
          req.onsuccess=()=>ok(req.result)
          req.onerror=()=>fail(req.error)
        })
      }finally{db.close()}
    }
    return counts
  })
}
async function spec(name,run){
  const context=await browser.newContext({locale:'zh-CN'})
  context.setDefaultTimeout(8000)
  try {
    const page=await tab(context,true)
    await run(page,context)
    console.log('PASS',name)
  } catch(e) {
    console.error('FAIL',name,e.message)
    process.exitCode=1
  } finally {await context.close()}
}
try{
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  await spec('long Unicode titles keep whole characters and room for copy suffixes',async page=>{
    const name='A'+'📝'.repeat(1023)
    await create(page,name)
    const expected=(suffix)=>[...name].slice(0,1024-[...suffix].length).join('')+suffix
    await page.getByTitle('更多操作').click()
    await page.getByText('另存副本',{exact:true}).click()
    await page.waitForFunction(()=>document.querySelector('.title')?.value.endsWith(' · 副本')||document.querySelector('[role=alert]'))
    assert.equal((await title(page).inputValue())===expected(' · 副本'),true,'editor copy title')
    await saved(page,1)
    await item(page,name).first().click()
    await seeTitle(page,name)
    await title(page).fill('新标题')
    await local(page)
    await page.locator('.tools .primary').click()
    await saved(page,2)
    await page.getByTitle('版本历史').click()
    await page.locator('dialog').getByRole('button',{name:'另存副本'}).click()
    await seeTitle(page,expected(' · 副本'))
    await saved(page,1)
    assert.equal((await title(page).inputValue()).includes('�'),false)
  })
  await spec('draft survives clock rollback and offline restart',async(page,context)=>{
    await create(page,'时钟测试')
    await create(page,'时钟对照')
    await context.setOffline(true)
    await page.clock.setFixedTime(new Date('2024-01-01T00:00:00Z'))
    await item(page,'时钟测试').click()
    await seeTitle(page,'时钟测试')
    assert.equal(await page.evaluate(()=>Date.now()),Date.parse('2024-01-01T00:00:00Z'))
    await title(page).fill('时钟回拨之后的草稿')
    await local(page)
    assert.equal((await countRecords(page)).drafts,1)
    await page.reload()
    await item(page,'时钟回拨之后的草稿').click()
    await seeTitle(page,'时钟回拨之后的草稿')
    assert.equal(await title(page).inputValue(),'时钟回拨之后的草稿')
  })
  await spec('stale tag dialog cannot overwrite another tab',async(page,context)=>{
    await page.getByTitle('新建标签',{exact:true}).click()
    await page.locator('dialog input').fill('改名前')
    await page.locator('dialog .primary').click()
    await page.getByTitle('编辑标签 改名前').waitFor()
    const peer=await tab(context)
    for(const p of [page,peer])await p.getByTitle('编辑标签 改名前').click()
    await page.locator('dialog input').fill('旧窗口编辑')
    await peer.locator('dialog input').fill('其他窗口新名称')
    await peer.locator('dialog .primary').click()
    await page.getByTitle('编辑标签 其他窗口新名称').waitFor()
    await page.locator('dialog .primary').click()
    await page.locator('dialog [role=alert], [title="编辑标签 旧窗口编辑"]').first().waitFor()
    assert.equal(await page.getByTitle('编辑标签 其他窗口新名称').count(),1)
  })
  await spec('a shared draft is rechecked during save and local branches stay independent',async(page,context)=>{
    await create(page,'双窗口原稿')
    await title(page).fill('共享草稿第一版')
    await local(page)
    const peer=await tab(context)
    await seeTitle(peer,'共享草稿第一版')
    // Pause the body read after the user clicks save but before the IndexedDB transaction.
    await peer.evaluate(()=>{
      const read=Blob.prototype.arrayBuffer
      Blob.prototype.arrayBuffer=function(){
        Blob.prototype.arrayBuffer=read
        return new Promise(resolve=>window.resumeRead=()=>resolve(read.call(this)))
      }
    })
    await peer.locator('.tools .primary').click()
    await peer.waitForFunction(()=>!!window.resumeRead)
    await title(page).fill('共享草稿第二版')
    await local(page)
    const latest=peer.getByRole('button',{name:'查看最新内容'})
    await latest.waitFor()
    await peer.evaluate(()=>window.resumeRead())
    await peer.locator('[role=alert]').filter({hasText:'其他窗口已修改'}).waitFor()
    assert(await peer.locator('.tools .primary').isDisabled())
    assert.equal((await countRecords(peer)).queue,0)
    await latest.click()
    await seeTitle(peer,'共享草稿第二版')
    await title(peer).fill('独立草稿')
    await local(peer)
    assert.equal((await countRecords(page)).drafts,2)
    await page.locator('.tools .primary').click()
    await saved(page,2)
    await peer.locator('.notice').filter({hasText:'草稿仍在本机'}).waitFor()
    assert.equal(await title(peer).inputValue(),'独立草稿')
    assert.equal((await countRecords(peer)).drafts,1)
  })
  await spec('discarded shared drafts cannot be revived by a stale tab',async(page,context)=>{
    await create(page,'保留已保存的内容')
    await title(page).fill('即将放弃的内容')
    await local(page)
    const peer=await tab(context)
    await seeTitle(peer,'即将放弃的内容')
    await page.getByTitle('更多操作').click()
    await page.getByRole('button',{name:'放弃草稿'}).click()
    const latest=peer.getByRole('button',{name:'查看最新内容'})
    await latest.waitFor()
    assert(await peer.locator('.tools .primary').isDisabled())
    await peer.keyboard.press('ControlOrMeta+s')
    await latest.click()
    await seeTitle(peer,'保留已保存的内容')
    await saved(peer,1)
    assert.equal((await countRecords(peer)).drafts,0)
  })
  await spec('quota error cannot silently discard an edit on navigation',async page=>{
    await create(page,'切换目标')
    await create(page,'切换来源')
    await page.evaluate(()=>{
      const put=IDBObjectStore.prototype.put
      IDBObjectStore.prototype.put=function(...args){
        if(this.name==='drafts')throw new DOMException('模拟存储不足','QuotaExceededError')
        return put.apply(this,args)
      }
      window.restoreStorage=()=>IDBObjectStore.prototype.put=put
    })
    await title(page).fill('无法落盘的修改')
    await page.locator('[role=alert]').waitFor()
    await item(page,'切换目标').click()
    await page.locator('.title').waitFor()
    assert.equal(await title(page).inputValue(),'无法落盘的修改')
    await page.evaluate(()=>window.restoreStorage())
    await page.getByRole('button',{name:'重试',exact:true}).click()
    await local(page)
    await item(page,'切换目标').click()
    await seeTitle(page,'切换目标')
    await item(page,'无法落盘的修改').click()
    await seeTitle(page,'无法落盘的修改')
  })
  for(const queue of [false,true])await spec('logout protects '+(queue?'queued saves':'drafts')+' written by another tab mid-request',async(page,context)=>{
    const peer=await tab(context)
    await page.evaluate(()=>{
      const send=window.fetch
      window.fetch=async(url,options)=>{
        if(url==='/v2/session'&&options?.method==='DELETE'){
          await new Promise(resolve=>window.finishLogout=resolve)
        }
        return send(url,options)
      }
    })
    await exit(page)
    await page.waitForFunction(()=>!!window.finishLogout)
    const name=queue?'退出时新增的待发版本':'退出时新增的草稿'
    await peer.locator('.create').click()
    await seeTitle(peer,'')
    await title(peer).fill(name)
    await local(peer)
    if(queue){
      await peer.locator('.tools .primary').click()
      await peer.locator('.tools').getByText('1 版待发送',{exact:false}).waitFor()
    }
    await page.evaluate(()=>window.finishLogout())
    await page.locator('dialog [role=alert]').filter({hasText:'已保留缓存'}).waitFor()
    assert.equal((await countRecords(page))[queue?'queue':'drafts'],1)
    await peer.close()
    await page.reload()
    await page.locator('#username').fill('admin')
    await page.locator('#password').fill(key)
    await page.locator('.login button.primary').click()
    await item(page,name).waitFor()
    if(queue)await saved(page,1)
    else await local(page)
  })
  await spec('normal logout clears local data and closes the other tab session',async(page,context)=>{
    await create(page,'正常退出')
    const peer=await tab(context)
    await seeTitle(peer,'正常退出')
    assert((await countRecords(page)).mirror>0)
    await exit(page)
    for(const p of [page,peer]){
      await p.locator('#username').waitFor()
      assert.equal(await p.evaluate(()=>localStorage.getItem('wnote:local-library')),null)
      assert(Object.values(await countRecords(p)).every(n=>n===0))
    }
  })
  assert.deepEqual(errors,[])
}finally{
  await browser?.close()
  await close()
}
