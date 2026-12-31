import assert from 'node:assert/strict'
import {createHash} from 'node:crypto'
import test from 'node:test'
import {service} from '../test/service.mjs'

const id = n=>String(n).padStart(26,'0')
const file = data=>({sha256:createHash('sha256').update(data).digest('hex'),bytes:Buffer.byteLength(data)})

async function browser({origin,key}) {
  const login = await fetch(origin+'/v2/session',{
    method:'POST', headers:{Origin:origin,'Content-Type':'application/json'}, body:JSON.stringify({key})
  })
  assert.equal(login.status,200)
  const {libraryId,csrf}=await login.json()
  const cookie=login.headers.getSetCookie().map(s=>s.split(';')[0]).join('; ')
  const base=origin+'/v2/libraries/'+libraryId+'/'
  async function api(path,method='GET',data,status=200){
    const binary=Buffer.isBuffer(data)
    const response=await fetch(base+path,{
      method,headers:{Origin:origin,Cookie:cookie,'X-WNote-CSRF':csrf,
        'Content-Type':binary?'application/octet-stream':'application/json'},
      body:binary?data:JSON.stringify(data)
    })
    if(response.headers.get('Content-Type')==='application/octet-stream'){
      assert.equal(response.status,status)
      return Buffer.from(await response.arrayBuffer())
    }
    const result=await response.json()
    assert.equal(response.status,status,method+' '+path.split('?')[0]+': '+(result.code??''))
    return result
  }
  const {epoch}=await api('info')
  const q='?epoch='+epoch
  const upload=(data,purpose='body',status=200,ref=file(data))=>
    api('objects/'+ref.sha256+q+'&purpose='+purpose,'PUT',Buffer.from(data),status)
  const commit=async op=>(await api('commit','POST',{ops:[JSON.stringify(op)]})).results[0]
  return {api,upload,commit,epoch,q}
}

test('Sequential failed uploads do not reserve concurrent upload slots',async t=>{
  const local=await service()
  t.after(local.close)
  const {upload,api,q}=await browser(local)
  const broken='![失效的本机附件](assets/invalid.png)'
  for(let i=0;i<64;i++){
    const issue=i%2===0?await upload(broken,'body',422)
      :await upload('invalid','asset',422,file('another'))
    assert.equal(issue.code,i%2===0?'invalid_path':'invalid_manifest')
  }
  await api('objects/'+file(broken).sha256+q,'GET',undefined,404)
  const data='可以继续同步的笔记'
  const ref=await upload(data)
  assert.deepEqual(await api('objects/'+ref.sha256+q),Buffer.from(data))
})

test('Independent sessions, duplicate commits and concurrent edits preserve a single history',async t=>{
  const local=await service()
  t.after(local.close)
  const [a,b]=await Promise.all([browser(local),browser(local)])
  const {q,epoch}=a
  const noteId=id(1)
  const text='跨端并发测试 📝'
  const body=await a.upload(text)
  const object='objects/'+body.sha256+q
  await b.api(object,'GET',undefined,404)
  const save=(n,baseRev,title='初稿')=>({
    epoch,kind:'note',writeSchema:2,noteId,opId:id(n),baseRev,
    state:{title,body,assets:[],tagIds:[],trashed:false}
  })
  const initial=save(2,0)
  assert.equal((await b.commit(initial)).problem.code,'missing_object')
  const retries=await Promise.all(Array.from({length:8},()=>a.commit(initial)))
  assert.equal(retries[0].receipt.seq,1)
  for(const result of retries)assert.deepEqual(result,retries[0])
  assert.equal((await b.commit(initial)).problem.code,'op_reused')
  assert.deepEqual(await b.api(object),Buffer.from(text))
  const race=await Promise.all([a.commit(save(3,1,'A 的修改')),b.commit(save(4,1,'B 的修改'))])
  assert.equal(race.filter(r=>r.ok).length,1)
  const loser=race.find(r=>!r.ok).problem
  assert.equal(loser.code,'stale_rev')
  assert.equal(loser.currentRev,2)
  const history='history/'+noteId+q
  const first=await a.api(history+'&limit=1')
  assert.deepEqual(first.events,[loser.serverHead])
  const changes=await a.api('changes'+q+'&after=0&limit=1')
  assert.equal(changes.cursor,1)
  assert.equal(changes.through,2)
  assert.ok((await b.commit(save(5,2,'分页过程中保存'))).ok)
  const next=history+'&page='+first.next
  const previous=await a.api(next)
  assert.deepEqual(await a.api(next),previous)
  assert.deepEqual(previous.events,changes.events)
  assert.equal(previous.next,null)
  const tail=await a.api('changes'+q+'&after=1&through='+changes.through)
  assert.deepEqual(tail.events,first.events)
  assert.equal(tail.more,false)
  assert.equal(tail.cursor,2)
  assert.deepEqual((await b.api(history)).events.map(e=>e.rev),[3,2,1])
})

test('History excerpts keep a full Unicode character at the preview boundary',async t=>{
  const local=await service()
  t.after(local.close)
  const {api,q,epoch,upload,commit}=await browser(local)
  const data=' '.repeat(510)+'a📝 中文'
  const body=await upload(data)
  const noteId=id(1)
  const created=await commit({
    epoch,kind:'note',writeSchema:2,noteId,opId:id(2),baseRev:0,
    state:{title:'摘要边界',body,assets:[],tagIds:[],trashed:false}
  })
  assert.equal(created.ok,true)
  const {version}=await api('notes/'+noteId+'/versions/1'+q)
  assert.deepEqual(await api('objects/'+body.sha256+q),Buffer.from(data))
  assert.equal(version.excerpt,'a📝')
})
