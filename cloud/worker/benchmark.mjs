// From the repository root: node cloud/worker/benchmark.mjs [trusted git commit]
// The DO loop includes one local Miniflare request per batch. The parser
// benchmark times the shared client/server function directly in Node.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {createRequire} from 'node:module'
import {relative} from 'node:path'

const fromWrangler=createRequire(createRequire(import.meta.url).resolve('wrangler'))
const {build}=fromWrangler('esbuild')
const {Miniflare,convertV4MiniflareOptions}=fromWrangler('miniflare')
const rev=process.argv[2]
if(rev)assert.match(rev,/^[0-9a-f]{7,40}$/)
const options={format:'esm',bundle:true,write:false,plugins:rev?[{
  name:'baseline',setup(b){
    b.onLoad({filter:/\.ts$/},({path})=>{
      const file=relative(process.cwd(),path).replaceAll('\\','/')
      return {contents:execFileSync('git',['show',rev+':'+file]),loader:'ts'}
    })
  }
}]:[]}
async function time(label,n,run){
  const samples=[]
  await run()
  for(let i=0;i<7;i++){
    const start=performance.now()
    await run()
    samples.push((performance.now()-start)/n)
  }
  console.log(label,'ms/op',samples.map(x=>+x.toFixed(5)), 'median',samples.sort((a,b)=>a-b)[3])
}
console.log(process.version,rev??'working tree')
const parser=await build({...options,entryPoints:['cloud/worker/markdown.ts']})
const code=Buffer.from(parser.outputFiles[0].contents).toString('base64')
const {assetPaths}=await import('data:text/javascript;base64,'+code)
const plain='Plans & records for Tuesday.\n\n'.repeat(40000).slice(0,1048576)
const path='assets/'+'a'.repeat(64), image='![img]('+path+')\n\n'
const linked=plain.slice(0,-image.length)+image
const url='[website](https://example.org/?a=1&b=2)\n\n'
const external=plain.slice(0,-url.length)+url
await time('1 MiB no links',2,()=>{for(let i=0;i<2;i++)assert.deepEqual(assetPaths(plain),[])})
await time('1 MiB external link',1,()=>assert.deepEqual(assetPaths(external),[]))
await time('1 MiB one link',1,()=>assert.deepEqual(assetPaths(linked),[path]))

const entry=`
import {DurableObject} from 'cloudflare:workers'
import {Store} from './cloud/worker/store.ts'
const id=i=>String(i).padStart(26,'0')
const actor={id:'web',label:'Web',owner:true}
const body={sha256:'a'.repeat(64),bytes:42}
const objects=Array.from({length:256},(_,i)=>({sha256:String(i).padStart(64,'0'),bytes:i}))
export class Fixture extends DurableObject {
  seq=0
  constructor(ctx,env){
    super(ctx,env)
    const store=this.store=new Store(ctx.storage)
    const nodes=Array.from({length:2000},(_,i)=>({id:id(i),name:'The project tag for an individual record '+i,parentId:null}))
    store.sql.exec('INSERT INTO trees VALUES (1,?)',JSON.stringify({rev:1,nodes}))
    store.sql.exec('INSERT INTO objects VALUES (?,42,?,?,1)',body.sha256,'[]','excerpt')
  }
  run(name,n){
    const store=this.store
    let count=0
    for(let i=0;i<n;i++){
      if(name==='info')count+=store.info(true).treeRev
      else if(name==='missing')count+=store.missing({objects},actor,false).missing.length
      else{
        const opId=id(++this.seq)
        const data={kind:'note',noteId:opId,opId,writeSchema:2,baseRev:0,epoch:store.meta.epoch,
          state:{title:'test',body,tagIds:[id(100)],assets:[],trashed:false}}
        count+=this.ctx.storage.transactionSync(()=>store.commit(actor,{data,opId,hash:body.sha256},true)).tagRev
      }
    }
    return count
  }
}
export default {async fetch(req,env){
  const [,name,times]=new URL(req.url).pathname.split('/')
  return new Response(String(await env.TEST.getByName('local').run(name,Number(times))))
}}
`
const bundle=await build({...options,stdin:{contents:entry,resolveDir:process.cwd()},external:['cloudflare:*','node:*']})
const mf=new Miniflare(convertV4MiniflareOptions({cf:false,host:'127.0.0.1',port:0,workers:[{
  modules:true,script:bundle.outputFiles[0].text,compatibilityDate:'2026-12-31',compatibilityFlags:['nodejs_compat'],
  durableObjects:{TEST:{className:'Fixture',useSQLite:true}}
}]}))
try{
  for(const [name,n,result] of [['info',500,1],['save',200,1],['missing',150,256]]){
    await time(name,n,async()=>{
      const r=await mf.dispatchFetch('https://worker.test/'+name+'/'+n)
      assert.equal(r.status,200)
      assert.equal(await r.text(),String(n*result))
    })
  }
}finally{await mf.dispose()}
