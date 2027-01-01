// Two tabs share the same disposable IndexedDB and local Worker.
import assert from 'node:assert/strict'
import {chromium} from 'playwright'
import {service} from './service.mjs'

const {origin,key,close}=await service(true)
let browser
const errors=[]
const item=(page,name)=>page.locator('.item strong').getByText(name,{exact:true})
const title=(page,name)=>page.waitForFunction(t=>document.querySelector('.title')?.value===t,name)
const local=page=>page.locator('.tools').getByText('草稿仅在本机').waitFor()
const saved=(page,rev)=>page.locator('.tools').getByText('已同步至第 '+rev+' 版').waitFor()
async function write(page,name,rev=1){
  if(rev===1){
    await page.locator('.create').click()
    await title(page,'')
  }
  await page.locator('.title').fill(name)
  await local(page)
  await page.locator('.tools .primary').click()
  await saved(page,rev)
}
try {
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  const context=await browser.newContext({locale:'zh-CN'})
  context.setDefaultTimeout(15000)
  context.on('page',page=>{
    page.on('dialog',d=>d.accept())
    page.on('pageerror',e=>errors.push(e.message))
  })
  const first=await context.newPage()
  await first.goto(origin)
  await first.locator('#username').fill('admin')
  await first.locator('#password').fill(key)
  await first.locator('form button').click()
  await write(first,'甲')
  await write(first,'乙')
  const peer=await context.newPage()
  await peer.goto(origin)
  await title(peer,'乙')
  await peer.getByTitle('版本历史').click()
  await peer.locator('.versions').getByText('乙').waitFor()
  await write(first,'丙')
  await item(peer,'丙').waitFor()
  await peer.locator('dialog').getByRole('button',{name:'刷新'}).click()
  await peer.locator('.comparison').getByText('另存副本').waitFor()
  assert.equal(await peer.locator('.versions span').first().textContent(),'乙')
  await peer.getByLabel('关闭',{exact:true}).click()
  console.log('PASS history stays on the original note when another becomes newest')

  await peer.getByTitle('多选',{exact:true}).click()
  await item(peer,'甲').click()
  await item(peer,'乙').click()
  await item(first,'乙').click()
  await title(first,'乙')
  await write(first,'乙已更改',2)
  await item(peer,'乙已更改').waitFor()
  await peer.getByTitle('移至回收站').click()
  await peer.getByRole('alert').filter({hasText:'笔记已变更'}).waitFor()
  await peer.getByRole('alert').getByLabel('关闭').click()
  await peer.getByTitle('取消选择').click()
  await peer.reload()
  await item(peer,'乙已更改').waitFor()
  assert.equal(await peer.locator('.item').count(),3)
  console.log('PASS stale multi-selection rolls back the entire batch')

  await item(first,'丙').click()
  await title(first,'丙')
  await first.locator('.title').fill('即将放弃')
  await local(first)
  await item(peer,'即将放弃').click()
  await title(peer,'即将放弃')
  // Let the owner start hashing, then let the other tab discard the same draft.
  await first.evaluate(()=>{
    const read=Blob.prototype.arrayBuffer
    Blob.prototype.arrayBuffer=function(){
      Blob.prototype.arrayBuffer=read
      return new Promise(resolve=>window.resumeRead=()=>resolve(read.call(this)))
    }
  })
  await first.locator('.tools .primary').click()
  await first.waitForFunction(()=>!!window.resumeRead)
  await peer.getByTitle('更多操作').click()
  await peer.getByRole('button',{name:'放弃草稿'}).click()
  await title(peer,'丙')
  await first.evaluate(()=>window.resumeRead())
  await first.getByRole('alert').filter({hasText:'草稿已被保存或放弃'}).waitFor()
  await first.getByRole('button',{name:'查看最新内容'}).click()
  await title(first,'丙')
  await saved(first,1)
  await first.getByRole('alert').getByLabel('关闭').click()
  console.log('PASS the original window cannot revive a discarded draft after hashing')

  await first.locator('.cm-content').evaluate(el=>{
    const clipboardData=new DataTransfer()
    clipboardData.setData('text/plain','左\0右')
    el.dispatchEvent(new ClipboardEvent('paste',{clipboardData,bubbles:true,cancelable:true}))
  })
  await local(first)
  await first.locator('.tools .primary').click()
  await first.getByRole('alert').filter({hasText:'正文含空字符'}).waitFor()
  await first.reload()
  await local(first)
  await first.getByTitle('更多操作').click()
  const download=first.waitForEvent('download')
  await first.getByRole('button',{name:'导出 Markdown'}).click()
  const chunks=[]
  for await(const b of await (await download).createReadStream())chunks.push(b)
  assert.equal(Buffer.concat(chunks).toString('utf8'),'左\0右')
  console.log('PASS incompatible body stays in the local draft across reload')
  await context.close()

  const probe=await browser.newPage({locale:'zh-CN',serviceWorkers:'block'})
  probe.on('pageerror',e=>errors.push(e.message))
  probe.setDefaultTimeout(15000)
  let pageCount=0
  await probe.route('**/snapshot?*',route=>{
    const epoch=new URL(route.request().url()).searchParams.get('epoch')
    if(++pageCount>2)return route.continue()
    return route.fulfill({json:{epoch,through:0,tree:{rev:0,nodes:[]},notes:[],next:'repeat'}})
  })
  await probe.goto(origin)
  await probe.locator('#username').fill('admin')
  await probe.locator('#password').fill(key)
  await probe.locator('form button').click()
  const idle=probe.locator('.side footer').getByText('已同步',{exact:true})
  const sync=()=>probe.getByTitle('立即同步').click()
  await probe.locator('.notice').getByText(/快照分页无效/).waitFor()
  assert.equal(pageCount,2)
  await sync()
  await idle.waitFor()
  assert(pageCount>=3)
  console.log('PASS repeated snapshot page rejected before resetting the mirror')
  const cursors=[]
  await probe.route('**/changes?*',route=>{
    const q=new URL(route.request().url()).searchParams
    const after=Number(q.get('after'))
    cursors.push(after)
    if(cursors.length>1)return route.continue()
    const cursor=after+2
    return route.fulfill({json:{epoch:q.get('epoch'),through:cursor,cursor,more:false,events:[
      {kind:'tags',seq:cursor,rev:1,state:{upsert:[],removeIds:[]}}
    ]}})
  })
  await sync()
  await probe.locator('.notice').getByText(/增量位置有误/).waitFor()
  await sync()
  await idle.waitFor()
  assert.equal(cursors[1],cursors[0])
  console.log('PASS missing event cannot advance the cursor')

  // Exercise both the first receipt and the retry after a valid lease failure.
  const wires=[]
  await probe.route('**/commit',route=>{
    const {ops}=route.request().postDataJSON()
    wires.push(ops[0])
    if(wires.length>3)return route.continue()
    const lease=wires.length===2
    const opId=lease?JSON.parse(ops[0]).opId:'00000000000000000000000000'
    const problem={code:lease?'missing_object':'stale_rev',message:'模拟请求失败'}
    return route.fulfill({json:{results:[{ok:false,opId,problem}]}})
  })
  await probe.locator('.create').click()
  await title(probe,'')
  await probe.locator('.title').fill('重试仍使用同一原报文')
  await local(probe)
  await probe.locator('.tools .primary').click()
  const failed=probe.locator('.notice').getByText(/回执校验失败/)
  await failed.waitFor()
  const third=probe.waitForResponse(r=>r.url().endsWith('/commit')&&wires.length===3)
  await sync()
  await third
  await probe.locator('[title="立即同步"]:enabled').waitFor()
  await failed.waitFor()
  await sync()
  await saved(probe,1)
  assert.equal(wires.length,4)
  assert.equal(new Set(wires).size,1)
  assert.deepEqual(errors,[])
  console.log('PASS mismatched failure receipts retain one immutable request through retry')
} finally {
  await browser?.close()
  await close()
}
