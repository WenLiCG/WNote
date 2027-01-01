// npm run build, then node cloud/test/large-library.mjs
// Local Worker and an isolated browser. Inject the server snapshot once so
// timing starts only after IndexedDB, the document and the list are ready.
import assert from 'node:assert/strict'
import {createHash} from 'node:crypto'
import {chromium} from 'playwright'
import {service} from './service.mjs'

const count=10000
const hash=text=>createHash('sha256').update(text).digest('hex')
const id=i=>String(i).padStart(26,'0')
const body='原始摘要'.repeat(60)+'仅正文可见'
const first={sha256:hash(body),bytes:Buffer.byteLength(body)}
const notes=Array.from({length:count},(_,i)=>({
  noteId:id(i),kind:'note',seq:i+1,rev:1,tagRev:1,deviceLabel:'测试',action:'create',
  state:{title:'记录 '+i,body:i?{sha256:hash('entry '+i),bytes:('entry '+i).length}:first,
    tagIds:[id(count)],assets:[],trashed:false},
  excerpt:i?'entry '+i:body.slice(0,200),createdAt:1,acceptedAt:1,updatedAt:1000000000000-i
}))
const tree={rev:1,nodes:[{id:id(count),name:'工作',parentId:null}]}
const {origin,key,close}=await service(true)
const errors=[]
let browser
try {
  browser=await chromium.launch({channel:process.env.WNOTE_BROWSER||'chrome',headless:true})
  const page=await browser.newPage({locale:'zh-CN',serviceWorkers:'block'})
  page.on('pageerror',e=>errors.push(e.message))
  page.setDefaultTimeout(60000)
  await page.route('**/snapshot?*',route=>{
    const epoch=new URL(route.request().url()).searchParams.get('epoch')
    return route.fulfill({json:{epoch,through:count,tree,notes,next:null}})
  })
  await page.route('**/changes?*',route=>{
    const epoch=new URL(route.request().url()).searchParams.get('epoch')
    return route.fulfill({json:{epoch,through:count,cursor:count,more:false,events:[]}})
  })
  await page.route('**/objects/*',route=>route.fulfill({contentType:'application/octet-stream',body}))
  await page.goto(origin)
  await page.locator('#username').fill('admin')
  await page.locator('#password').fill(key)
  await page.locator('form button').click()
  await page.locator('.list .foot').getByText(count+' 篇',{exact:true}).waitFor()
  await page.locator('.cm-content').getByText(/仅正文可见/).waitFor()
  await page.getByTitle('多选',{exact:true}).click()
  await page.getByTitle('全选',{exact:true}).waitFor()
  const times=await page.evaluate(async count=>{
    const results=document.querySelector('.results')
    const all=document.querySelector('.batch button')
    async function toggle(n) {
      await new Promise(resolve=>requestAnimationFrame(resolve))
      const start=performance.now()
      all.click()
      await Promise.resolve()
      if(all.textContent.trim()!==n+' 篇'||results.querySelector('.item').classList.contains('active')!==!!n)
        throw Error('Incorrect selection')
      // Flush style/layout before stopping the timer. This does not time paint.
      if(!results.scrollHeight)throw Error('Empty results')
      return +(performance.now()-start).toFixed(2)
    }
    const samples=[]
    for(let i=0;i<5;i++){
      samples.push(await toggle(count))
      await toggle(0)
    }
    return samples
  },count)
  console.log('Select all through layout (ms)',times,'median',times.toSorted((a,b)=>a-b)[2])
  await page.getByTitle('全选').click()
  await page.locator('.item').first().focus()
  const results=page.locator('.results')
  await results.evaluate(el=>el.scrollTop=el.scrollHeight)
  await results.locator('.item.active').getByText('记录 '+(count-1),{exact:true}).waitFor()
  await page.keyboard.press('Tab')
  assert.equal(await page.locator('.item:focus strong').textContent(),'记录 1')
  await page.getByTitle('取消选择').click()
  await page.locator('.search input').fill('仅正文可见')
  await page.locator('.list .foot').getByText('1 篇',{exact:true}).waitFor()
  assert.equal(await page.locator('.item strong').innerText(),'记录 0')
  await page.locator('.search input').clear()
  await page.locator('.list .foot').getByText(count+' 篇',{exact:true}).waitFor()
  await page.setViewportSize({width:390,height:844})
  await results.evaluate(el=>el.scrollTop=el.scrollHeight)
  await page.getByText('记录 '+(count-1),{exact:true}).waitFor()
  assert(await results.evaluate(el=>el.scrollWidth<=el.clientWidth))
  assert.deepEqual(errors,[])
  console.log('PASS',count,'notes, select all, keyboard focus, clear, cached search, last result on mobile width')
} finally {
  await browser?.close()
  await close()
}
