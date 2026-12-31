// Run after npm run build. Tests only a fresh, in-memory Worker and two temporary browser profiles.
import {strict as assert} from 'node:assert'
import {chromium} from 'playwright'
import {service} from '../test/service.mjs'

const {origin,key,close}=await service(true)
let browser
const failures=[]
const pages=[]
try {
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER || (process.platform==='win32'?'msedge':undefined),headless:true})
  const waitTitle=(page,title)=>page.waitForFunction(value=>document.querySelector('.title')?.value===value,title)
  const waitSaved=(page,rev)=>page.locator('.tools').getByText('已同步至第 '+rev+' 版',{exact:true}).waitFor()
  const write=async(page,text)=>{
    const body=page.locator('.cm-content')
    await body.click()
    await body.press('ControlOrMeta+a')
    await page.keyboard.insertText(text)
    await page.locator('.tools').getByText('草稿仅在本机').waitFor()
    await page.keyboard.press('ControlOrMeta+s')
  }
  const connect=async()=>{
    const context=await browser.newContext({locale:'zh-CN'})
    const page=await context.newPage()
    pages.push(page)
    page.setDefaultTimeout(8000)
    page.on('pageerror',e=>failures.push(e.message))
    page.on('dialog',d=>d.accept())
    await page.goto(origin)
    await page.locator('#key').fill(key)
    await page.locator('form button').click()
    await page.locator('.side .create').waitFor()
    return page
  }
  const first=await connect()
  await first.locator('.side .create').click()
  await waitTitle(first,'')
  await first.locator('.title').fill('样例 A')
  await write(first,'原文')
  await waitSaved(first,1)

  const second=await connect()
  await waitTitle(second,'样例 A')
  await second.locator('.cm-content').getByText('原文').waitFor()
  await second.context().setOffline(true)
  await write(second,'离线 1')
  await second.locator('.tools').getByText(/1 版待发送/).waitFor()
  const longTitle='🔖'.repeat(1023)+'终'
  await second.locator('.title').fill(longTitle)
  await write(second,'离线 2')
  await second.locator('.tools').getByText(/2 版待发送/).waitFor()

  await write(first,'另一端编辑')
  await waitSaved(first,2)
  await second.context().setOffline(false)
  await second.locator('.notice').getByText(/需要处理/).click()
  await second.getByText('对比云端').click()
  await second.locator('dialog .diff').getByText('另一端编辑').waitFor()
  await second.getByRole('button',{name:'保留为副本'}).click()
  await waitTitle(second,longTitle)
  await waitSaved(second,2)
  await second.reload()
  await waitTitle(second,longTitle)
  await second.locator('.cm-content').getByText('离线 2').waitFor()
  await second.locator('.item').filter({hasText:'另一端编辑'}).click()
  await second.locator('.cm-content').getByText('另一端编辑').waitFor()
  console.log('OK: offline branch, conflict preservation, ordered replay')

  await second.getByTitle('版本历史').click()
  await second.locator('dialog').getByRole('button',{name:'另存副本'}).click()
  await waitTitle(second,'样例 A · 副本')
  await waitSaved(second,1)
  await second.locator('.cm-content').getByText('原文').waitFor()
  await second.getByTitle('新建标签',{exact:true}).click()
  await second.locator('dialog input').fill('待办')
  await second.getByRole('button',{name:'创建',exact:true}).click()
  await second.locator('.tree .node').getByText('待办').waitFor()

  const items=second.locator('.item')
  await items.first().click()
  await items.nth(1).click({modifiers:['ControlOrMeta']})
  await second.locator('.batch').getByText('2 篇').waitFor()
  await items.last().click({modifiers:['Shift']})
  await second.locator('.batch').getByText('2 篇').waitFor()
  await second.getByTitle('批量修改标签').click()
  await second.locator('dialog').getByText('添加',{exact:true}).click()
  await second.waitForFunction(()=>document.querySelectorAll('.item small').length===3&&
    [...document.querySelectorAll('.item small')].filter(el=>el.textContent.includes('待办')).length===2)
  await second.locator('.tree .node').getByText('待办').click()
  assert.equal(await items.count(),2)
  await second.getByTitle('多选',{exact:true}).click()
  await second.getByTitle('全选',{exact:true}).click()
  await second.getByTitle('移至回收站').click()
  await second.locator('.results .empty').waitFor()
  await second.locator('.side nav').getByText('回收站').click()
  assert.equal(await items.count(),2)
  await second.getByTitle('多选',{exact:true}).click()
  await second.getByTitle('全选',{exact:true}).click()
  await second.getByTitle('恢复',{exact:true}).click()
  await second.locator('.results .empty').waitFor()
  await second.locator('.side footer').getByText('已同步',{exact:true}).waitFor()
  await first.getByTitle('立即同步').click()
  await first.locator('.tree .node').getByText('待办').click()
  await first.locator('.item').nth(1).waitFor()
  assert.equal(await first.locator('.item').count(),2)
  console.log('OK: restore as copy, selection, tags, bulk trash and restore')

  await first.locator('.side .create').click()
  await waitTitle(first,'')
  await first.locator('.title').fill('附件校验')
  await first.locator('.cm-content').waitFor()
  const payload='附件内容'
  await first.locator('input[type=file]').setInputFiles({name:'记录.txt',mimeType:'text/plain',buffer:Buffer.from(payload)})
  await first.locator('.cm-content').getByText(/记录.txt/).first().waitFor()
  await first.locator('.tools .primary').click()
  await waitSaved(first,1)
  await second.reload()
  await second.locator('.item').filter({hasText:'附件校验'}).click()
  await second.locator('.cm-content').getByText(/记录.txt/).first().waitFor()
  await second.getByTitle('预览 Markdown').click()
  const download=second.waitForEvent('download')
  await second.locator('.reader .attachment').click()
  const chunks=[]
  for await(const b of await (await download).createReadStream())chunks.push(b)
  assert.equal(Buffer.concat(chunks).toString('utf8'),payload)
  console.log('OK: verified attachment bytes in independent profiles')

  const request=await fetch(origin+'/v2/pair/request',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({name:'临时设备'})})
  const pair=await request.json()
  assert.equal(request.status,200)
  await first.goto(origin+'/#devices')
  await first.locator('dialog').getByText('临时设备').waitFor()
  await first.getByText('批准配对').click()
  await first.locator('dialog [role=status]').waitFor()
  const grant=await fetch(origin+'/v2/pair/poll',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({deviceCode:pair.deviceCode})})
  assert.equal(grant.status,200)
  const {libraryId,token}=await grant.json()
  const authorize=()=>fetch(origin+'/v2/libraries/'+libraryId+'/info',{headers:{authorization:'Bearer '+token}})
  assert.equal((await authorize()).status,200)
  await first.getByTitle('刷新',{exact:true}).click()
  await first.locator('dialog').getByText('撤销',{exact:true}).click()
  await first.locator('dialog').getByText('已失效',{exact:true}).waitFor()
  assert.equal((await authorize()).status,401)
  console.log('OK: device approval, pairing, revocation')
  assert.deepEqual(failures,[])
} catch (error) {
  for(const p of pages){
    if(!p.isClosed())console.error(await p.evaluate(()=>({
      alerts:Array.from(document.querySelectorAll('[role=alert]'),n=>n.textContent),
      title:document.querySelector('.title')?.value.slice(0,12),
      status:document.querySelector('.tools .muted')?.textContent,
      editor:document.querySelector('.cm-content')?.textContent.slice(0,50)
    })))
  }
  throw error
} finally {
  await browser?.close()
  await close()
}
