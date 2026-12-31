import Dexie, { type Table } from 'dexie'
import { assetPaths } from '../../worker/markdown'
import {Failure, updateTree, validateWrite, type Note, type Tree, type Change, type Asset, type NoteRead as Entry, type Restore} from '../../worker/protocol'
export type {Asset, FileRef as Ref, Note, NoteRead as Entry, Change, Tag, Tree, Restore, Problem as Issue} from '../../worker/protocol'
import type {Tag, Problem as Issue} from '../../worker/protocol'

export type Session = { libraryId: string; csrf: string; expiresAt: number }
export type Info = { libraryId: string; epoch: string; head: number; writable: boolean; minWriterSchema: number; readSchema: number; protocol: number; maxBodyBytes: number; maxAttachmentBytes: number }
export type TreeEvent = {kind:'tags'; rev:number; seq:number; state:Change}
export type Version = { version:Entry; atRevision:{id:string;path:string}[]; restorable:boolean; epoch:string }
type PendingBase = { key?:number; opId:string; entity:string; time:number; baseRev:number; parent?:string; wire?:string; issue?:Issue }
export type Pending = PendingBase & ({kind:'note';state:Note;restoreFrom?:Restore;excerpt:string;base?:Note}|{kind:'tags';state:Change})
export type Draft = { editorId:string; noteId:string; title:string; text:string; tagIds:string[]; assets:Asset[]; base:string; generation:number; updated:number }
export function sameDraft(a:Draft|undefined,b:Draft){
  return a===b || !!a && a.noteId===b.noteId && a.editorId===b.editorId && a.generation===b.generation &&
    a.base===b.base && a.title===b.title && a.text===b.text &&
    JSON.stringify(a.tagIds)===JSON.stringify(b.tagIds) && JSON.stringify(a.assets)===JSON.stringify(b.assets)
}
type Receipt = {opId:string; rev:number; requestHash:string; entityId:string; seq:number; epoch:string}
export type Mirror = {tree:Tree; notes:Entry[]; queue:Pending[]; drafts:Draft[]; cursor:number}
export const blank = (): Mirror => ({tree:{rev:0,nodes:[]},notes:[],queue:[],drafts:[],cursor:-1})
export const id = () => {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  let time = Date.now()
  for (let i=5;i>=0;i--) { bytes[i]=time%256; time=Math.floor(time/256) }
  let value='', bits=2, bucket=0
  for (const byte of bytes) {
    bucket=bucket*256+byte; bits+=8
    while(bits>=5){bits-=5; value+='0123456789abcdefghjkmnpqrstvwxyz'[bucket>>>bits];bucket&=(1<<bits)-1}
  }
  return value
}
export const utf8 = (s:string) => new TextEncoder().encode(s)
// The protocol counts Unicode code points. Bound the scan for long bodies.
function firstCharacters(text:string,count:number){
  return [...text.slice(0,count*2)].slice(0,count).join('')
}
export const excerptOf=(text:string)=>firstCharacters(text,200)
export function copyTitle(title:string,conflict=false){
  const suffix=conflict?' · 冲突副本':' · 副本'
  return firstCharacters(title,1024-suffix.length)+suffix
}
export const digest = async (data:Blob|string) => {
  const raw=typeof data==='string'?utf8(data):await data.arrayBuffer()
  return Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',raw)),b=>b.toString(16).padStart(2,'0')).join('')
}
export function download(blob:Blob, name:string) {
  const url=URL.createObjectURL(blob), link=document.createElement('a')
  link.href=url;link.download=name.replace(/[\\/:*?"<>|]/g,'_');link.click()
  setTimeout(()=>URL.revokeObjectURL(url),30000)
}
export function stamp(note?:Note) {
  return note ? JSON.stringify([note.title,note.body.sha256,note.trashed,note.tagIds,note.assets.map(a=>[a.path,a.sha256])]) : ''
}
export function paths(nodes:Tag[]) {
  const tags=new Map(nodes.map(t=>[t.id,t]))
  const result=new Map<string,string>()
  for (const item of nodes) {
    const parts=[item.name]
    let t=item
    while(t.parentId && parts.length<=32){
      const parent=tags.get(t.parentId)
      if (!parent) break
      t=parent; parts.unshift(t.name)
    }
    result.set(item.id,parts.join('/'))
  }
  return result
}
export function applyTags(nodes:Tag[], patch:Change) {
  const map=new Map(nodes.map(t=>[t.id,t]))
  for(const key of patch.removeIds) {
    const parentId=map.get(key)?.parentId??null
    map.delete(key)
    for(const t of map.values()) if(t.parentId===key)map.set(t.id,{...t,parentId})
  }
  for(const t of patch.upsert)map.set(t.id,t)
  return [...map.values()]
}

export class Store extends Dexie {
  mirror!:Table<Entry,string>
  queue!:Table<Pending,number>
  drafts!:Table<Draft,[string,string]>
  blobs!:Table<Blob,string>
  receipts!:Table<Receipt,string>
  versions!:Table<Version,[string,number]>
  meta!:Table<unknown,string>
  readonly info:Info
  constructor(info:Info) {
    super('wnote:v2:'+JSON.stringify([location.origin,info.libraryId,info.epoch]))
    this.info=info
    this.version(1).stores({
      mirror:'noteId',queue:'++key,&opId,entity',drafts:'[editorId+noteId],noteId',
      blobs:'',receipts:'opId',versions:'[version.noteId+version.rev],version.noteId',meta:''
    })
  }
  async state(includeDrafts=true):Promise<Mirror> {
    return this.transaction('r',[this.meta,this.mirror,this.queue,this.drafts],async()=>{
      const queue=await this.queue.toArray()
      const tree=(await this.meta.get('tree') as Tree|undefined)??blank().tree
      const notes=new Map((await this.mirror.toArray()).map(n=>[n.noteId,n]))
      for (const op of queue) {
        if(op.kind==='tags')tree.nodes=applyTags(tree.nodes,op.state)
        else if(!op.restoreFrom || op.restoreFrom.mode==='copy') {
          const prev=notes.get(op.entity)
          notes.set(op.entity,{
            noteId:op.entity,kind:'note',rev:prev?.rev??0,seq:prev?.seq??0,tagRev:tree.rev,
            state:op.state,action:'save',acceptedAt:op.time,deviceLabel:'本机',excerpt:op.excerpt,
            createdAt:prev?.createdAt??op.time,
            updatedAt:prev && prev.state.body.sha256===op.state.body.sha256 && prev.state.title===op.state.title ? prev.updatedAt : op.time
          })
        }
      }
      const ids=new Set(tree.nodes.map(t=>t.id))
      for(const n of notes.values())n.state.tagIds=n.state.tagIds.filter(t=>ids.has(t))
      return {notes:[...notes.values()],tree,queue,drafts:includeDrafts?await this.drafts.toArray():[],cursor:(await this.meta.get('cursor') as number|undefined)??-1}
    })
  }
  async savedGeneration(editorId:string,noteId:string){
    return Number(await this.meta.get('saved:'+editorId+':'+noteId))||0
  }
  async draft(d:Draft) {
    await this.transaction('rw',[this.drafts,this.meta],async()=>{
      const old=await this.drafts.get([d.editorId,d.noteId])
      if(d.generation<=await this.savedGeneration(d.editorId,d.noteId)||old&&old.generation>=d.generation)
        throw Error('草稿版本已变化，请核对后重试')
      await this.drafts.put(d)
    })
  }
  async clearCache(){
    // Other tabs can edit while the server is invalidating the session.
    // Check and clear under one lock so no local save can land between them.
    await this.transaction('rw',this.tables,async()=>{
      if(await this.drafts.count()||await this.queue.count())throw Error('本机新增了草稿或待发版本，已保留缓存。请重新登录后处理')
      for(const table of this.tables)await table.clear()
    })
  }
  async save(d:Draft,editorId:string) {
    const data=new Blob([utf8(d.text)]), sha256=await digest(data)
    if(data.size>this.info.maxBodyBytes)throw Error('正文超过当前服务支持的大小，草稿仍可导出')
    const assets:Asset[]=[]
    let references:string[]
    try{references=assetPaths(d.text)}catch{throw Error('附件链接格式无效，请通过插入附件重新添加')}
    for(const path of references) {
      const existing=d.assets.find(a=>a.path===path)
      const sha=path.split('/').pop()!.split('.')[0]!.toLowerCase()
      const blob=existing?null:await this.blobs.get(sha)
      if(!existing && !blob)throw Error('找不到附件，请重新插入或移除链接：'+path)
      assets.push(existing??{path,sha256:sha,bytes:blob!.size})
    }
    const state:Note={title:d.title,body:{sha256,bytes:data.size},tagIds:d.tagIds,assets,trashed:false}
    await this.write(async m=>{
      // Hashing can outlive the draft in another tab. Recheck inside the enqueue transaction.
      const old=await this.drafts.get([d.editorId,d.noteId])
      if(d.editorId!==editorId&&!sameDraft(old,d))throw Error('其他窗口已修改或放弃这份草稿，请先查看最新内容')
      const note=m.notes.find(n=>n.noteId===d.noteId)
      if(stamp(note?.state)!==d.base)throw Error('保存版已有变化，草稿仍保留。请先另存副本或查看差异')
      if(d.tagIds.some(t=>!m.tree.nodes.some(n=>n.id===t)))throw Error('所选标签已移除，请重新选择')
      if(stamp(state)!==d.base){
        await this.blobs.put(data,sha256)
        await this.enqueue(m,d.noteId,state,excerptOf(d.text))
      }
      if(old&&old.generation<=d.generation)await this.drafts.delete([d.editorId,d.noteId])
      else if(old&&old.base===d.base)await this.drafts.put({...old,base:stamp(state)})
      await this.meta.put(d.generation,'saved:'+d.editorId+':'+d.noteId)
    })
    return stamp(state)
  }
  async write(fn:(m:Mirror)=>Promise<void>) {
    if(!this.info.writable||this.info.minWriterSchema>2)throw Error('当前库只读或需要升级客户端')
    await this.transaction('rw',this.tables,async()=>fn(await this.state()))
  }
  async enqueue(m:Mirror,noteId:string,state:Note,excerpt:string,restoreFrom?:Restore) {
    const source=m.notes.find(n=>n.noteId===noteId)
    const prev=m.queue.filter(x=>x.entity===noteId).at(-1)
    if(prev?.kind==='note'&&prev.restoreFrom&&prev.restoreFrom.mode!=='copy')throw Error('正在核对恢复请求，请稍后重试')
    const opId=id()
    try{
      validateWrite({kind:'note',noteId,opId,epoch:this.info.epoch,baseRev:source?.rev??0,writeSchema:2,state,restoreFrom})
    }catch(e){throw e instanceof Failure?Error(e.problem.message):e}
    await this.queue.add({
      opId,entity:noteId,time:Date.now(),kind:'note',state,base:source?.state,
      baseRev:source?.rev??0,parent:prev?.opId,excerpt,restoreFrom
    })
  }
  async tagEdit(patch:Change,expected:Tree){
    await this.write(async m=>{
      if(JSON.stringify(m.tree)!==JSON.stringify(expected))throw Error('标签树已变更，请重试')
      const opId=id()
      try{
        validateWrite({kind:'tags',opId,epoch:this.info.epoch,baseRev:m.tree.rev,writeSchema:2,state:patch})
        const {delta}=updateTree(m.tree,patch)
        if(!delta.upsert.length&&!delta.removeIds.length)return
      }catch(e){throw e instanceof Failure?Error(e.problem.message):e}
      await this.queue.add({opId,entity:'tags',time:Date.now(),kind:'tags',baseRev:m.tree.rev,
        state:patch,parent:m.queue.filter(o=>o.kind==='tags').at(-1)?.opId})
    })
  }
}
