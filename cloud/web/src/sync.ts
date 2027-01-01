import { applyTags, digest, id, localEntry, Store, type Entry, type Info, type Issue, type Pending, type Ref, type Session, type Tree, type TreeEvent, type Version } from './model'

export class ApiError extends Error {
  constructor(readonly status:number,readonly problem:Issue){super(problem.message || '请求未成功，请稍后重试')}
}
class UploadInterrupted extends Error {}
export function unavailable(e:unknown) {
  return e instanceof ApiError ? e.status>=500||e.status===429||e.status===408 :
    e instanceof DOMException ? e.name==='AbortError'||e.name==='TimeoutError' :
    e instanceof TypeError&&/fetch|network|load failed/i.test(e.message)
}
export function reason(e:unknown) {
  if(e instanceof ApiError&&e.status===401)return '登录已过期，请重新登录'
  if(!(e instanceof ApiError)&&unavailable(e))return '无法连接服务器。未发送的保存版留在本机'
  return e instanceof Error ? e.message : '请求未完成'
}
export async function request<T>(url:string, method='GET', data?:unknown, csrf?:string, timeoutMs=120000):Promise<T> {
  const headers=new Headers()
  if(csrf && method!=='GET')headers.set('X-WNote-CSRF',csrf)
  if(data!==undefined)headers.set('Content-Type',data instanceof Blob?'application/octet-stream':'application/json')
  const stop=new AbortController()
  // Leave time for registration before the 15-minute upload lease expires.
  if(data instanceof Blob)timeoutMs=Math.min(14*60000,timeoutMs+Math.ceil(data.size/(96*1024)*1000))
  const timeout=setTimeout(()=>stop.abort(),timeoutMs)
  try {
    const response=await fetch('/v2'+url,{method,headers,body:data instanceof Blob?data:JSON.stringify(data),cache:'no-store',signal:stop.signal,redirect:'error'})
    if(!response.ok)throw new ApiError(response.status,await response.json().catch(()=>({code:'http',message:'服务器暂时不可用'})))
    if(response.status===204)return undefined as T
    return await (response.headers.get('content-type')?.includes('application/json')?response.json():response.blob())
  }finally{clearTimeout(timeout)}
}
export async function connect(credentials?:{username:string;password:string},cached?:Info) {
  // A trusted offline copy can open while the normal sync retries in the background.
  const timeout=cached?1200:undefined
  const session=await request<Session>('/session',credentials?'POST':'GET',credentials,undefined,timeout)
  if(cached&&cached.libraryId!==session.libraryId)throw Error('登录身份与本地库不符，请重新登录')
  const info=await request<Info>('/libraries/'+session.libraryId+'/info','GET',undefined,undefined,timeout).catch(e=>{
    if(credentials&&e instanceof ApiError&&e.status===401)
      throw Error('账号和密码已验证，但登录会话未生效。请允许本站使用 Cookie 后重新登录。')
    throw e
  })
  if(info.libraryId!==session.libraryId)throw Error('登录身份与云端库不符，请重新登录')
  validate(info)
  return {session,info}
}
export function canRead(info:Info) {
  return info.protocol===2&&(info.readSchema===2||info.readSchema===3)
}
function validate(info:Info) {
  if(!canRead(info))throw Error('网页版本过旧，请联网刷新后重试')
}
type Result={ok:true;receipt:{opId:string;entityId:string;seq:number;rev:number;epoch:string;requestHash:string}}|{ok:false;problem:Issue;opId:string}
type Page={epoch:string;through:number;tree?:Tree;notes:Entry[];next:string|null}
type Changes={epoch:string;through:number;cursor:number;more:boolean;events:(TreeEvent|Entry)[]}
export class Client {
  db:Store
  session?:Session
  base:string
  query:string
  constructor(readonly info:Info,session?:Session){
    this.db=new Store(info)
    this.session=session
    this.base='/libraries/'+info.libraryId
    this.query='?epoch='+encodeURIComponent(info.epoch)
  }
  async api<T>(path:string,method='GET',data?:unknown){
    if(!this.session)throw Error('尚未连接，联网后请重新登录')
    return request<T>(this.base+path,method,data,this.session.csrf)
  }
  async object(ref:Ref) {
    const cache=this.db.blobs
    const local=await cache.get(ref.sha256)
    if(local&&local.size===ref.bytes)return local
    if(!navigator.onLine)throw Error('当前离线，该文件尚未缓存')
    const b=await this.api<Blob>('/objects/'+ref.sha256+this.query)
    if(b.size!==ref.bytes||await digest(b)!==ref.sha256)throw Error('文件校验失败，请重试')
    await cache.put(b,ref.sha256)
    return b
  }
  async text(ref:Ref){
    return new TextDecoder('utf-8',{fatal:true,ignoreBOM:true}).decode(await (await this.object(ref)).arrayBuffer())
  }
  async version(noteId:string,rev:number){
    const v=await this.db.versions.get([noteId,rev])
    if(v&&!navigator.onLine)return v
    const fetched=await this.api<Version>('/notes/'+noteId+'/versions/'+rev+this.query)
    if(fetched.epoch!==this.info.epoch)throw Error('当前库已更换，需重新登录核对')
    await this.db.versions.put(fetched)
    return fetched
  }
  private async upload(ref:Ref,purpose:'asset'|'body'){
    const data=await this.db.blobs.get(ref.sha256)
    if(!data||data.size!==ref.bytes)throw new ApiError(422,{code:'missing_object',message:'本机缺少待上传的文件，请从原设备找回'})
    try{
      await this.api('/objects/'+ref.sha256+this.query+'&purpose='+purpose,'PUT',data)
    }catch(e){
      if(!navigator.onLine||!unavailable(e)||e instanceof ApiError&&e.status===429)throw e
      throw new UploadInterrupted('文件上传中断，未发送的版本已保留。请稍后重试。')
    }
  }
  private async prepare(op:Pending){
    if(op.kind!=='note')return
    for(const purpose of ['asset','body'] as const){
      const list:Ref[]=purpose==='body'?[op.state.body]:op.state.assets.map(({sha256,bytes})=>({sha256,bytes}))
      const unique=[...new Map(list.map(r=>[r.sha256,r])).values()]
      for(let i=0;i<unique.length;i+=256){
        const objects=unique.slice(i,i+256)
        const {missing}=await this.api<{missing:string[]}>('/objects/check'+this.query+'&purpose='+purpose,'POST',{objects})
        for(const ref of objects)if(missing.includes(ref.sha256))await this.upload(ref,purpose)
      }
    }
  }
  private async snapshot(){
    const db=this.db
    const notes:Entry[]=[]
    const visited=new Set<string>()
    let tree:Tree|undefined, page:string|null=null, through=-1
    do{
      const part:Page=await this.api('/snapshot'+this.query+(page?'&page='+encodeURIComponent(page):''))
      if(part.epoch!==this.info.epoch||!Number.isSafeInteger(part.through)||part.through<0||
        through>=0&&part.through!==through)throw Error('快照已变化，请重试')
      if(!Array.isArray(part.notes)||part.next!==null&&
        (typeof part.next!=='string'||!part.next||visited.has(part.next)))throw Error('快照分页无效，请重试')
      if(part.next)visited.add(part.next)
      for(const n of part.notes){
        if(n?.kind!=='note'||!n.noteId||n.noteId<=(notes.at(-1)?.noteId??'')||
          !Number.isSafeInteger(n.seq)||n.seq<1||n.seq>part.through)throw Error('快照笔记重复或超出范围，请重试')
        notes.push(n)
      }
      tree??=part.tree;through=part.through;page=part.next
    }while(page)
    if(!tree)throw Error('服务器没有返回标签树')
    const captured=tree
    await db.transaction('rw',[db.mirror,db.meta],async()=>{
      if(Number(await db.meta.get('cursor'))>through)return
      await db.mirror.clear()
      await db.mirror.bulkPut(notes)
      await db.meta.put(captured,'tree')
      await db.meta.put(through,'cursor')
    })
  }
  private async pull(){
    const db=this.db
    let after=Number(await db.meta.get('cursor'))
    if(!Number.isSafeInteger(after)){await this.snapshot();after=Number(await db.meta.get('cursor'))}
    let through:number|undefined
    for(;;){
      const delta:Changes=await this.api('/changes'+this.query+'&after='+after+(through===undefined?'':'&through='+through))
      // No filtered events in v2. Never advance past a missing or out-of-order save.
      if(delta.epoch!==this.info.epoch||!Number.isSafeInteger(delta.through)||through!==undefined&&through!==delta.through||
        !Array.isArray(delta.events)||delta.cursor!==after+delta.events.length||delta.cursor>delta.through||
        delta.more!==(delta.cursor<delta.through)||delta.more&&!delta.events.length||
        delta.events.some((e,i)=>e?.seq!==after+i+1||e.kind!=='note'&&e.kind!=='tags'))
        throw Error('增量位置有误，请重新核对库')
      through=delta.through
      await db.transaction('rw',[db.mirror,db.meta],async()=>{
        if(await db.meta.get('cursor')!==after)throw Error('另一个窗口已更新，请重试')
        for(const item of delta.events){
          if(item.kind==='tags'){
            const tree=await db.meta.get('tree') as Tree
            if(tree.rev<item.rev)await db.meta.put({rev:item.rev,nodes:applyTags(tree.nodes,item.state)},'tree')
          } else {
            const old=await db.mirror.get(item.noteId)
            if(!old||item.rev>=old.rev)await db.mirror.put(item)
          }
        }
        if(delta.cursor!==after)await db.meta.put(delta.cursor,'cursor')
      })
      after=delta.cursor
      if(!delta.more)return
    }
  }
  private async retiredTags(op:Pending,wire:string,problem:Issue){
    const ids=problem.invalidTags,rev=problem.currentRev
    if(op.kind!=='note'||op.restoreFrom||problem.code!=='stale_tag'||!Array.isArray(ids)||
      !ids.length||!ids.every(t=>op.state.tagIds.includes(t))||rev===undefined||!Number.isSafeInteger(rev)||rev<1)return
    const db=this.db
    if(((await db.meta.get('tree')) as Tree).rev<rev)await this.pull()
    return db.transaction('rw',[db.queue,db.meta],async()=>{
      // Only a definitive rejection of this exact wire permits replacing it.
      // A locally created tag may still be waiting for its own acknowledgement.
      const stored=await db.queue.get(op.key!)
      if(stored?.opId!==op.opId||stored.wire!==wire||stored.issue)return
      const tree=await db.meta.get('tree') as Tree
      const removed=new Set(ids)
      if(tree.rev<rev||tree.nodes.some(t=>removed.has(t.id)))return
      const patches=await db.queue.where('entity').equals('tags').toArray()
      if(patches.some(p=>p.kind==='tags'&&p.state.upsert.some(t=>removed.has(t.id))))return
      const chain=await db.queue.where('entity').equals(op.entity).toArray()
      const children=chain.filter(o=>o.parent===op.opId)
      if(children.some(o=>o.wire))return
      const state={...op.state,tagIds:op.state.tagIds.filter(t=>!removed.has(t))}
      const next={...op,state,wire:undefined,opId:id()}
      await db.queue.put(next)
      for(const child of children)await db.queue.update(child.key!,{parent:next.opId})
      return next
    })
  }
  private async send(op:Pending,repair=true):Promise<string|undefined> {
    const db=this.db
    // Only freeze after an earlier local revision has a verified receipt.
    const prior=op.parent?await db.receipts.get(op.parent):null
    if(op.parent&&!prior)return
    const baseRev=prior?.rev??op.baseRev
    const wire=op.wire??JSON.stringify({
      kind:op.kind,epoch:this.info.epoch,opId:op.opId,baseRev,writeSchema:2,state:op.state,
      ...op.kind==='note'?{noteId:op.entity,restoreFrom:op.restoreFrom}:{}
    })
    if(!op.wire){
      await this.prepare(op)
      const frozen=await db.transaction('rw',db.queue,async()=>{
        const current=await db.queue.get(op.key!)
        if(current?.opId!==op.opId||current.issue||current.wire&&current.wire!==wire)return
        return db.queue.update(op.key!,{wire})
      })
      if(!frozen)return
    }
    const commit=async()=>{
      const {results}=await this.api<{results:Result[]}>('/commit','POST',{ops:[wire]})
      const result=Array.isArray(results)&&results.length===1&&results[0]
      if(!result||typeof result.ok!=='boolean'||!result.ok&&(result.opId!==op.opId||
        typeof result.problem?.code!=='string'||typeof result.problem.message!=='string'))
        throw Error('回执校验失败，保留待发版本')
      return result
    }
    let result=await commit()
    // Unpublished object leases can expire while an immutable request is offline.
    if(!result.ok&&result.problem.code==='missing_object'){
      await this.prepare(op)
      result=await commit()
    }
    if(!result.ok){
      const next=repair&&await this.retiredTags(op,wire,result.problem)
      if(!next)throw new ApiError(409,result.problem)
      await this.send(next,false)
      return next.opId
    }
    const r=result.receipt
    if(r.opId!==op.opId||r.entityId!==op.entity||r.epoch!==this.info.epoch||r.requestHash!==await digest(wire)||r.rev!==baseRev+1||!Number.isSafeInteger(r.seq)||r.seq<1)throw Error('回执校验失败，保留待发版本')
    await db.transaction('rw',[db.receipts,db.queue,db.mirror,db.meta],async()=>{
      await db.receipts.put(r)
      // Keep the just accepted state visible, without skipping unrelated changes.
      if(op.kind==='note'){
        const prev=await db.mirror.get(op.entity)
        if(!prev||prev.rev<r.rev)await db.mirror.put({...localEntry(op,prev),rev:r.rev,seq:r.seq})
      }else{
        const tree=await db.meta.get('tree') as Tree
        if(tree.rev<r.rev)await db.meta.put({rev:r.rev,nodes:applyTags(tree.nodes,op.state)},'tree')
      }
      await db.queue.delete(op.key!)
    })
  }
  async sync(){
    if(!navigator.onLine)throw Error('当前离线，保存版将在联网后发送')
    if(!this.session)this.session=await request<Session>('/session')
    if(this.session.libraryId!==this.info.libraryId)throw Error('登录身份与本地库不符')
    const info=await this.api<Info>('/info')
    validate(info)
    if(info.epoch!==this.info.epoch)throw Error('云端库已更换，已暂停发送。请先导出未同步内容，再重新登录')
    try{await this.pull()}catch(e){
      if(!(e instanceof ApiError&&e.status===410))throw e
      await this.snapshot();await this.pull()
    }
    if(!info.writable||info.minWriterSchema>2)throw Error('服务只读或需要升级，已暂停推送')
    const queue=await this.db.queue.toArray()
    const blocked=new Set<string>(), dependent=new Set<string>()
    const replaced=new Map<string,string>()
    let interrupted:UploadInterrupted|undefined
    for(const op of queue){
      if(op.parent)op.parent=replaced.get(op.parent)??op.parent
      if(op.kind==='note'&&op.state.tagIds.some(t=>dependent.has(t)))blocked.add(op.entity)
      if(op.kind==='tags'&&op.state.removeIds.length&&blocked.size)blocked.add('tags')
      if(!op.issue&&!blocked.has(op.entity)){
        try{
          const replacement=await this.send(op)
          if(replacement)replaced.set(op.opId,replacement)
          continue
        }
        catch(e){
          if(e instanceof UploadInterrupted)interrupted=e
          else if(e instanceof ApiError&&[400,409,413,422].includes(e.status)&&!e.problem.retryable)
            await this.db.queue.update(op.key!,{issue:e.problem})
          else throw e
        }
      }
      blocked.add(op.entity)
      if(op.kind==='tags')for(const t of op.state.upsert)dependent.add(t.id)
    }
    if(queue.length)await this.pull()
    if(interrupted)throw interrupted
  }
}
