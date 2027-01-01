import Dexie, { type Table } from 'dexie'
import { assetHash, assetPaths } from '../../worker/markdown'
import {applyTagPatch, encoder, Failure, hex, id, pathFor, updateTree, validateWrite, type Note, type Tree, type Change, type Asset, type NoteRead as Entry, type Restore} from '../../worker/protocol'
export type {Asset, FileRef as Ref, Note, NoteRead as Entry, Change, Tag, Tree, Restore, Problem as Issue} from '../../worker/protocol'
import type {Tag, Problem as Issue} from '../../worker/protocol'

export type Session = { username:string; libraryId:string; csrf:string; expiresAt:number }
export type Info = { libraryId: string; epoch: string; head: number; writable: boolean; minWriterSchema: number; readSchema: number; protocol: number; maxBodyBytes: number; maxAttachmentBytes: number }
export type TreeEvent = {kind:'tags'; rev:number; seq:number; state:Change}
export type Version = { version:Entry; atRevision:{id:string;path:string}[]; restorable:boolean; epoch:string }
type PendingBase = { key?:number; opId:string; entity:string; time:number; baseRev:number; parent?:string; wire?:string; issue?:Issue }
export type Pending = PendingBase & ({kind:'note';state:Note;restoreFrom?:Restore;excerpt:string}|{kind:'tags';state:Change})
type Enqueue=(noteId:string,state:Note,excerpt:string,restoreFrom?:Restore)=>void
export type Draft = { editorId:string; noteId:string; title:string; text:string; tagIds:string[]; assets:Asset[]; base:string; generation:number; updated:number }
export const editorLock=(editorId:string)=>'wnote:editor:'+editorId
export function sameDraft(a:Draft|undefined,b:Draft){
  return a===b || !!a && a.noteId===b.noteId && a.editorId===b.editorId && a.generation===b.generation &&
    a.base===b.base && a.title===b.title && a.text===b.text &&
    JSON.stringify(a.tagIds)===JSON.stringify(b.tagIds) && JSON.stringify(a.assets)===JSON.stringify(b.assets)
}
type Receipt = {opId:string; rev:number; requestHash:string; entityId:string; seq:number; epoch:string}
export type Mirror = {tree:Tree; notes:Map<string,Entry>; queue:Pending[]; drafts:Draft[]; cursor:number}
export const blank = (): Mirror => ({tree:{rev:0,nodes:[]},notes:new Map(),queue:[],drafts:[],cursor:-1})
export {id}
// The protocol counts Unicode code points. Bound the scan for long bodies.
function firstCharacters(text:string,count:number){
  return [...text.slice(0,count*2)].slice(0,count).join('')
}
export const excerptOf=(text:string)=>firstCharacters(text,200)
export function copyTitle(title:string,conflict=false){
  const suffix=conflict?' · 冲突副本':' · 副本'
  // Resolving a conflict replaces the local queue. Preserve its only title.
  if(conflict&&[...title].length+suffix.length>1024)return title
  return firstCharacters(title,1024-suffix.length)+suffix
}
export const digest = async (data:Blob|string) => {
  const raw=typeof data==='string'?encoder.encode(data):await data.arrayBuffer()
  return hex(await crypto.subtle.digest('SHA-256',raw))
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
  return new Map(nodes.map(t=>[t.id,pathFor(tags,t.id,false)]))
}
export function applyTags(nodes:Tag[], patch:Change) {
  return [...applyTagPatch(nodes,patch).values()]
}
export function localEntry(op:Pending & {kind:'note'},prev?:Entry):Entry {
  return {
    noteId:op.entity,kind:'note',rev:prev?.rev??0,seq:prev?.seq??0,tagRev:0,
    state:op.state,action:'save',acceptedAt:op.time,deviceLabel:'本机',excerpt:op.excerpt,
    createdAt:prev?.createdAt??op.time,
    updatedAt:prev && prev.state.body.sha256===op.state.body.sha256 && prev.state.title===op.state.title ? prev.updatedAt : op.time
  }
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
        else if(!op.restoreFrom || op.restoreFrom.mode==='copy')
          notes.set(op.entity,{...localEntry(op,notes.get(op.entity)),tagRev:tree.rev})
      }
      const ids=new Set(tree.nodes.map(t=>t.id))
      // The projected note can share its state with an immutable queued save.
      for(const n of notes.values())if(n.state.tagIds.some(t=>!ids.has(t)))
        n.state={...n.state,tagIds:n.state.tagIds.filter(t=>ids.has(t))}
      return {notes,tree,queue,drafts:includeDrafts?await this.drafts.toArray():[],cursor:(await this.meta.get('cursor') as number|undefined)??-1}
    })
  }
  async savedGeneration(editorId:string,noteId:string){
    return Number(await this.meta.get('saved:'+editorId+':'+noteId))||0
  }
  async finishDraft(d:Draft) {
    const key='saved:'+d.editorId+':'+d.noteId
    if(d.generation<=Number(await this.meta.get(key)))throw Error('草稿已被保存或放弃，请先查看最新内容')
    await this.meta.put(d.generation,key)
  }
  async draft(d:Draft,source?:Draft) {
    const write=(orphan?:Draft)=>this.transaction('rw',[this.drafts,this.meta],async()=>{
      const old=await this.drafts.get([d.editorId,d.noteId])
      if(d.generation<=await this.savedGeneration(d.editorId,d.noteId)||old&&old.generation>=d.generation)
        throw Error('草稿版本已变化，请核对后重试')
      await this.drafts.put(d)
      if(!orphan)return
      // Retire just the exact draft being continued, atomically with its successor.
      const key:[string,string]=[orphan.editorId,d.noteId]
      if(!sameDraft(await this.drafts.get(key),orphan))return
      await this.finishDraft(orphan)
      await this.drafts.delete(key)
    })
    if(source&&source.editorId!==d.editorId&&navigator.locks){
      return navigator.locks.request(editorLock(source.editorId),{ifAvailable:true},lock=>write(lock?source:undefined))
    }
    await write()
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
    if(/[\0\uD800-\uDFFF]/u.test(d.text))throw Error('正文含空字符或无效 Unicode，请修正后保存。草稿仍保留')
    const data=new Blob([d.text])
    if(data.size>this.info.maxBodyBytes)throw Error('正文超过当前服务支持的大小，草稿仍可导出')
    const sha256=await digest(data)
    const assets:Asset[]=[]
    const byPath=new Map(d.assets.map(a=>[a.path,a]))
    let references:string[]
    try{references=assetPaths(d.text)}catch{throw Error('附件链接格式无效，请通过插入附件重新添加')}
    if(references.length>512)throw Error('每篇笔记最多引用 512 个附件，草稿仍保留')
    for(const path of references) {
      const existing=byPath.get(path)
      const sha=assetHash(path)
      const blob=existing?null:await this.blobs.get(sha)
      if(!existing && !blob)throw Error('找不到附件，请重新插入或移除链接：'+path)
      assets.push(existing??{path,sha256:sha,bytes:blob!.size})
    }
    const state:Note={title:d.title,body:{sha256,bytes:data.size},tagIds:d.tagIds,assets,trashed:false}
    const next=stamp(state)
    await this.write(async (m,enqueue)=>{
      // Hashing can outlive the draft in another tab. Recheck inside the enqueue transaction.
      const old=await this.drafts.get([d.editorId,d.noteId])
      if(d.editorId!==editorId&&!sameDraft(old,d))throw Error('其他窗口已修改或放弃这份草稿，请先查看最新内容')
      const note=m.notes.get(d.noteId)
      if(stamp(note?.state)!==d.base)throw Error('保存版已有变化，草稿仍保留。请先另存副本或查看差异')
      if(next!==d.base){
        await this.blobs.put(data,sha256)
        enqueue(d.noteId,state,excerptOf(d.text))
      }
      if(old&&old.generation<=d.generation)await this.drafts.delete([d.editorId,d.noteId])
      else if(old&&old.base===d.base)await this.drafts.put({...old,base:next})
      await this.finishDraft(d)
    })
    return next
  }
  async write(fn:(m:Mirror,enqueue:Enqueue)=>Promise<void>|void) {
    if(!this.info.writable||this.info.minWriterSchema>2)throw Error('当前库只读或需要升级客户端')
    await this.transaction('rw',this.tables,async()=>{
      const m=await this.state()
      const tails=new Map(m.queue.map(op=>[op.entity,op]))
      const tags=new Set(m.tree.nodes.map(t=>t.id))
      const pending:Pending[]=[]
      // One transaction for the whole batch, including multiple versions of one copy.
      await fn(m,(noteId,state,excerpt,restoreFrom)=>{
        const prev=tails.get(noteId)
        if(prev?.kind==='note'&&prev.restoreFrom&&prev.restoreFrom.mode!=='copy')throw Error('正在核对恢复请求，请稍后重试')
        if(state.tagIds.some(t=>!tags.has(t)))throw Error('所选标签已移除，请重新选择')
        const opId=id(), baseRev=m.notes.get(noteId)?.rev??0
        try{
          validateWrite({kind:'note',noteId,opId,epoch:this.info.epoch,baseRev,writeSchema:2,state,restoreFrom})
        }catch(e){throw e instanceof Failure?Error(e.problem.message):e}
        const op:Pending={opId,entity:noteId,time:Date.now(),kind:'note',state,baseRev,parent:prev?.opId,excerpt,restoreFrom}
        pending.push(op)
        tails.set(noteId,op)
      })
      if(pending.length)await this.queue.bulkAdd(pending)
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
