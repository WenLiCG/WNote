import assert from 'node:assert/strict'
import {createHash,randomBytes} from 'node:crypto'
import {createRequire} from 'node:module'
import test from 'node:test'
import {service} from '../test/service.mjs'

const id = n=>String(n).padStart(26,'0')
const file = data=>({sha256:createHash('sha256').update(data).digest('hex'),bytes:Buffer.byteLength(data)})

async function browser({origin,key,send=fetch}) {
  const login = await send(origin+'/v2/session',{
    method:'POST', headers:{Origin:origin,'Content-Type':'application/json'}, body:JSON.stringify({username:"admin",password:key})
  })
  assert.equal(login.status,200)
  const {libraryId,csrf}=await login.json()
  const cookie=login.headers.getSetCookie().map(s=>s.split(';')[0]).join('; ')
  const base=origin+'/v2/libraries/'+libraryId+'/'
  async function api(path,method='GET',data,status=200){
    const binary=Buffer.isBuffer(data)
    const response=await send(base+path,{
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

test('Only a committed ordinary assets link upgrades the reading requirement',async t=>{
  const local=await service()
  t.after(local.close)
  const {api,upload,commit,epoch}=await browser(local)
  const make=(body,n,baseRev)=>({
    epoch,kind:'note',writeSchema:2,noteId:id(1),opId:id(n),baseRev,
    state:{title:'示例',body,assets:[],tagIds:[],trashed:false}
  })
  const plain=await upload('plain')
  const linked=await upload('![logo](assets/logo.png)')
  assert.ok((await commit(make(plain,2,0))).ok)
  assert.equal((await commit(make(linked,3,0))).problem.code,'stale_rev')
  assert.equal((await api('info')).readSchema,2)
  assert.ok((await commit(make(linked,4,1))).ok)
  assert.equal((await api('info')).readSchema,3)
  assert.ok((await commit(make(plain,5,2))).ok)
  assert.equal((await api('info')).readSchema,3)
})

test('Chunked JSON respects byte limits and UTF-8 boundaries without Content-Length',async t=>{
  const {origin,key,close}=await service()
  t.after(close)
  async function login(...parts){
    const response=await fetch(origin+'/v2/session',{method:'POST',duplex:'half',credentials:'omit',redirect:'manual',
      headers:{Origin:origin,'Content-Type':'application/json'},
      body:new ReadableStream({start(c){for(const part of parts)c.enqueue(Buffer.from(part));c.close()}})})
    return (await response.json()).code??response.status
  }
  const start='{"username":"admin","password":"'
  assert.equal(await login(start,key,'"}'),200)
  assert.equal(await login(start,[0xe4],[0xb8,0xad],'"}'),'unauthorized')
  assert.equal(await login(start,[0xe4],'"}'),'invalid_utf8')
  assert.equal(await login(start,'a'.repeat(16384),'"}'),'too_large')
})

test('Sequential failed uploads do not reserve concurrent upload slots',async t=>{
  const local=await service()
  t.after(local.close)
  const {upload,api,q}=await browser(local)
  const broken='![失效的本机附件](assets/../invalid.png)'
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
  assert.deepEqual(await b.commit(initial),retries[0])
  assert.equal((await b.commit({...initial,state:{...initial.state,title:'changed'}})).problem.code,'op_reused')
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

test('New bodies must be text, binary assets keep all bytes, and manifest checks respect ownership',async t=>{
  const local=await service()
  t.after(local.close)
  const a=await browser(local), b=await browser(local)
  const {api,q,epoch,upload,commit}=a
  const binary=Buffer.from('中文\0正文')
  const asset=await upload(binary,'asset')
  const missing=async (client,objects,purpose='asset')=>
    (await client.api('objects/check'+q+'&purpose='+purpose,'POST',{objects})).missing
  assert.deepEqual(await missing(a,[asset,asset]),[])
  assert.deepEqual(await missing(b,[asset,asset]),[asset.sha256])
  assert.deepEqual(await missing(a,[asset],'body'),[asset.sha256])
  assert.equal((await upload(binary,'body',422)).code,'invalid_text')
  assert.deepEqual(await missing(a,[asset],'body'),[asset.sha256])
  const path='assets/'+asset.sha256+'.bin'
  const body=await upload('[下载]('+path+')')
  const noteId=id(1)
  const op={epoch,kind:'note',writeSchema:2,noteId,opId:id(2),baseRev:0,
    state:{title:'附件',body,assets:[{...asset,path}],tagIds:[],trashed:false}}
  assert.deepEqual((await b.commit(op)).problem.missing,[body.sha256,asset.sha256])
  assert.equal((await commit(op)).ok,true)
  assert.deepEqual(await missing(b,[asset,file('a'),{...asset,bytes:0},file('a')]),[file('a').sha256,asset.sha256])
  assert.deepEqual(await b.api('objects/'+asset.sha256+q),binary)
  assert.equal((await api('notes/'+noteId+'/versions/1'+q)).restorable,true)
  const assets=Array.from({length:512},(_,i)=>({...asset,path:'assets/'+asset.sha256+'.'+String(i).padStart(3,'0')}))
  const full=await upload(assets.map(a=>'[文件]('+a.path+')').join('\n'))
  const next={...op,opId:id(3),baseRev:1,state:{...op.state,body:full,assets}}
  assets[511].bytes++
  assert.deepEqual((await commit(next)).problem.missing,[asset.sha256])
  await b.api('objects/'+full.sha256+q,'GET',undefined,404)
  assets[511].bytes--
  assert.equal((await commit(next)).receipt.rev,2)
  assert.equal((await api('notes/'+noteId+'/versions/2'+q)).restorable,true)
})

test('Tag promotion, rejected edits and historical reads keep revision-specific membership',async t=>{
  const local=await service()
  t.after(local.close)
  const {api,q,epoch,upload,commit}=await browser(local)
  let seq=0
  const base=()=>({opId:id(++seq),epoch,writeSchema:2})
  const tags=(baseRev,upsert,removeIds=[])=>commit({...base(),kind:'tags',baseRev,state:{upsert,removeIds}})
  const body=await upload('正文'), noteId=id(8)
  const save=(baseRev,tagIds)=>commit({...base(),kind:'note',noteId,baseRev,
    state:{title:'标题',body,assets:[],tagIds,trashed:false}})
  const [a,b,c]=[101,102,103].map(i=>({id:id(i),name:String(i),parentId:i===101?null:id(i-1)}))
  assert.equal((await tags(0,[a,b,c])).receipt.rev,1)
  assert.equal((await save(0,[a.id,c.id])).receipt.tagRev,1)
  assert.equal((await tags(1,[{...a,parentId:c.id}])).problem.code,'invalid_tag')
  assert.equal((await api('info')).treeRev,1)
  assert.equal((await tags(1,[{...c,name:'移动'}],[b.id,a.id])).receipt.rev,2)
  const {tree}=await api('snapshot'+q)
  assert.deepEqual(tree.nodes,[{...c,name:'移动',parentId:null}])
  const {atRevision}=await api('notes/'+noteId+'/versions/1'+q)
  assert.deepEqual(atRevision,[{id:a.id,path:'101'},{id:c.id,path:'101/102/103'}])
  assert.deepEqual((await save(1,[b.id])).problem.invalidTags,[b.id])
  assert.deepEqual((await tags(2,[b,a])).problem.invalidTags,[b.id])
  assert.equal((await save(1,[c.id])).receipt.tagRev,2)
  assert.deepEqual((await api('changes'+q+'&after=0')).events.map(x=>x.seq),[1,2,3,4])
})

test('Markdown managed attachments agree with desktop metadata and entity rules',async t=>{
  const local=await service()
  t.after(local.close)
  const {epoch,upload,commit}=await browser(local)
  const asset=await upload('attachment','asset')
  const path='assets/'+asset.sha256+'.png'
  const image='![图]('+path+')'
  // src/files/assets.rs: destinations() uses pulldown-cmark with YAML and
  // plus metadata enabled. A blank first line is a divider, not metadata.
  const examples=[
    ['plain text & assets/'+asset.sha256,false],
    ['---\n\n'+image+'\n\n---\n',true],
    ['+++\n \t\n'+image+'\n\n+++\n',true],
    ['---\ntitle: '+image+'\n...\n正文',false],
    ['\n---\ntitle: '+image+'\n---\n正文',false],
    ['\uFEFF---\ntitle: '+image+'\n---\n正文',true],
    ['---\rtitle: '+image+'\r---\r正文',true],
    ['---\ntitle: '+image+'\n---\t\n正文',true],
    ['# 标题\n\n---\n'+image+'\n---\n',false],
    ['+++\n'+image+'\n...\n',true],
    ['+++\n'+image+'\n+++\n',false],
    ['> ---\n> '+image+'\n> ---\n',true],
    ['~~~\n---\n'+image+'\n---\n~~~\n',false],
    [image.replace('assets','&#97;ssets'),true],
    [image.replace('/','&#x2F;'),true],
    [image.replace('/','\\&#47;'),false],
    [image.replace('/','&sol;').replace('.png','&period;png'),true],
    ['![图][pic]\n\n[pic]: '+path.replace('/','&#47;'),true]
  ]
  for(const [i,[text,managed]] of examples.entries()){
    const body=await upload(text)
    const result=await commit({
      epoch,kind:'note',writeSchema:2,noteId:id(100+i),opId:id(i),baseRev:0,
      state:{title:'Markdown '+i,body,assets:managed?[{...asset,path}]:[],tagIds:[],trashed:false}
    })
    assert.equal(result.ok,true,'desktop fixture '+i+': '+result.problem?.code)
  }
  const fixtures=createRequire(import.meta.url)('./asset-paths.json')
  const expand=s=>s.replaceAll('$hash',asset.sha256).replaceAll('$owner',id(7))
  for(const [i,[input,expected]] of fixtures.entries()){
    const text=expand(input)
    if(expected===null){
      assert.equal((await upload(text,'body',422)).code,'invalid_path',input)
      continue
    }
    const body=await upload(text)
    const assets=expected.map(expand).sort().map(path=>({...asset,path}))
    const result=await commit({
      epoch,kind:'note',writeSchema:2,noteId:id(200+i),opId:id(300+i),baseRev:0,
      state:{title:'Shared '+i,body,assets,tagIds:[],trashed:false}
    })
    assert.equal(result.ok,true,input+': '+result.problem?.code)
  }
})

test('A legacy body can be resubmitted without an upload and restored after re-registration',async t=>{
  const dep=createRequire(createRequire(import.meta.url).resolve('wrangler'))
  const {build}=dep('esbuild')
  const {Miniflare,convertV4MiniflareOptions}=dep('miniflare')
  const key=randomBytes(32).toString('hex')
  async function options(legacy){
    // Simulate a previous release recording an empty manifest between dividers.
    // The real Worker handles subsequent requests against the same DO and R2.
    const entry=legacy?`
      import worker, {Library as Base} from './cloud/worker/index.ts'
      export default worker
      export class Library extends Base {
        async execute(call) {
          if(call.registration)call.registration.paths=[]
          const reply=JSON.parse(await super.execute(call))
          delete reply.recheck
          return JSON.stringify(reply)
        }
      }`:"export {default,Library} from './cloud/worker/index.ts'"
    const bundle=await build({
      stdin:{contents:entry,resolveDir:process.cwd()},format:'esm',bundle:true,external:['cloudflare:*','node:*'],write:false
    })
    return convertV4MiniflareOptions({cf:false,host:'127.0.0.1',port:0,workers:[{
      modules:true,script:bundle.outputFiles[0].text,compatibilityDate:'2026-12-31',compatibilityFlags:['nodejs_compat'],
      bindings:{OWNER_KEY:key},r2Buckets:['BUCKET'],durableObjects:{LIBRARY:{className:'Library',useSQLite:true}}
    }]})
  }
  const mf=new Miniflare(await options(true))
  t.after(()=>mf.dispose())
  const {api,q,epoch,upload,commit}=await browser({origin:'https://wnote.test',key,send:(...args)=>mf.dispatchFetch(...args)})
  const asset=await upload('original bytes','asset')
  const path='assets/'+asset.sha256+'.png'
  const text='---\n\n![图]('+path+')\n\n---\n'
  const body=await upload(text)
  const noteId=id(1)
  const save=(n,baseRev,assets)=>({
    epoch,kind:'note',writeSchema:2,noteId,opId:id(n),baseRev,
    state:{title:'分隔线',body,assets,tagIds:[],trashed:false}
  })
  const frozen=save(3,1,[{...asset,path}])
  assert.equal((await commit(save(2,0,[]))).ok,true)
  assert.equal((await commit(frozen)).problem.code,'invalid_manifest')
  // Simulate an old registration for bytes that no longer qualify as text.
  const old=await upload('old\0text','asset')
  const original={...save(20,0,[]),noteId:id(21)}
  original.state.body=old
  assert.equal((await commit(original)).ok,true)
  await mf.setOptions(await options(false))
  assert.deepEqual(await api('objects/'+old.sha256+q),Buffer.from('old\0text'))
  const repaired=await upload('old text')
  assert.equal((await commit({...original,baseRev:1,opId:id(22),state:{...original.state,body:repaired}})).receipt.rev,2)
  assert.deepEqual((await api('history/'+id(21)+q)).events.map(v=>v.state.body),[repaired,old])
  const wrong=save(4,1,[{...asset,path:path+'.gif'}])
  assert.equal((await commit(wrong)).problem.code,'invalid_path')
  wrong.state.assets[0].path=path.replace('.png','.gif')
  assert.equal((await commit(wrong)).problem.code,'invalid_manifest')
  const result=await commit(frozen)
  assert.equal(result.receipt.rev,2)
  assert.deepEqual(await commit(frozen),result)
  const rename=save(6,2,frozen.state.assets)
  rename.state.title='只修改标题'
  const batch=await api('commit','POST',{ops:[JSON.stringify({...frozen,noteId:id(9),opId:id(10),baseRev:0}),JSON.stringify(rename)]})
  assert.equal(batch.results[0].problem.code,'invalid_manifest')
  assert.equal(batch.results[1].receipt.rev,3)
  await upload(text)
  const restore={...save(5,3,[]),restoreFrom:{noteId,rev:1,mode:'content'}}
  restore.state.title=rename.state.title
  assert.equal((await commit(restore)).receipt.rev,4)
  const history=await api('history/'+noteId+q)
  assert.deepEqual(history.events.map(x=>x.state.assets.length),[0,1,1,0])
})
