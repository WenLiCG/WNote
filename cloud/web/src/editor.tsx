import {useCallback, useEffect, useMemo, useRef, useState, type ReactNode} from 'react'
import CodeMirror, {type ReactCodeMirrorRef} from '@uiw/react-codemirror'
import {markdown} from '@codemirror/lang-markdown'
import {openSearchPanel} from '@codemirror/search'
import {EditorState} from '@codemirror/state'
import {EditorView} from '@codemirror/view'
import ReactMarkdown from 'react-markdown'
import gfm from 'remark-gfm'
import {ArchiveRestore, ArrowLeft, Check, ChevronDown, Copy, Download, Eye, FilePenLine, History, MoreHorizontal, Paperclip, Save, Search, Tag, Trash2, X} from 'lucide-react'
import {copyTitle,digest,download,id,paths,sameDraft,stamp,type Asset,type Draft,type Entry,type Mirror} from './model'
import {Dialog, Tags} from './panels'
import {reason,type Client} from './sync'

const extensions=[
  markdown(),EditorView.lineWrapping,
  EditorView.contentAttributes.of({'aria-label':'笔记正文'}),
  EditorState.phrases.of({
    'Find':'查找','Replace':'替换','next':'下一个','previous':'上一个','all':'全部','replace':'替换','replace all':'全部替换',
    'match case':'区分大小写','regexp':'正则表达式','by word':'全词匹配','close':'关闭','Go to line':'跳转到行'
  })
]
const setup={lineNumbers:false,foldGutter:false,highlightActiveLine:false,highlightActiveLineGutter:false,autocompletion:false,bracketMatching:false,closeBrackets:false}
const imageType=(path:string)=>/\.((?:png|jpe?g|gif|webp|avif))$/i.exec(path)?.[1]?.toLowerCase().replace(/^jpg$/,'jpeg')
function Image({asset,client,alt}:{asset:Asset;client:Client;alt:string}){
  const [src,useSource]=useState('')
  const [error,setError]=useState('')
  useEffect(()=>{
    let alive=true,url=''
    client.object(asset).then(blob=>{
      if(alive){
        url=URL.createObjectURL(blob.slice(0,blob.size,'image/'+imageType(asset.path)))
        useSource(url)
      }
    }).catch(e=>setError(reason(e)))
    return ()=>{alive=false;if(url)URL.revokeObjectURL(url)}
  },[client,asset])
  if(error)return <span>{error}</span>
  return src?<img src={src} loading="lazy" alt={alt}/>:<span>加载图片…</span>
}
export function Attachment({asset,client,children,warn}:{asset:Asset;client:Client;children?:ReactNode;warn:(e:unknown)=>void}){
  const filename=asset.path.split('/').pop()!
  return <button className="attachment" title={asset.path} onClick={()=>client.object(asset).then(b=>download(new Blob([b],{type:'application/octet-stream'}),filename)).catch(warn)}>
    <Download/>{children||filename.slice(0,8)+(filename.includes('.')?'.'+filename.split('.').pop():'')} · {Math.ceil(asset.bytes/1024)} KB
  </button>
}
function Preview({d,client,warn}:{d:Draft;client:Client;warn:(e:unknown)=>void}){
  function asset(path?:string){return d.assets.find(a=>a.path===path?.replace(/^\.\//,''))}
  return <article className="reader">
    <ReactMarkdown skipHtml remarkPlugins={[gfm]} components={{
      img({src,alt}){
        const a=asset(typeof src==='string'?src:'')
        return a&&imageType(a.path)?<Image client={client} asset={a} alt={alt||''}/>:<span>[未加载图片 {alt}]</span>
      },
      a({href,children}){
        const a=asset(href)
        if(a)return <Attachment asset={a} client={client} warn={warn}>{children}</Attachment>
        return href&&/^https?:\/\//i.test(href)?<a href={href} target="_blank" rel="noopener noreferrer nofollow">{children}</a>:<span>{children}</span>
      }
    }}>{d.text}</ReactMarkdown>
  </article>
}
type Props={client:Client;m:Mirror;current?:Entry;draft?:Draft;editorId:string;readonly:boolean;open:(key:string)=>void;warn:(e:unknown)=>void;back:()=>void;trash:()=>void;history:()=>void;protect:(key:string)=>void}
export function Editor({client,m,current,draft,editorId,readonly,open,warn,back,trash,history,protect}:Props){
  const {db}=client
  const [d,setD]=useState<Draft|undefined>(draft)
  const latest=useRef(d)
  const draftWrite=useRef(Promise.resolve())
  const source=useRef<Draft|undefined>(undefined)
  const [dirty,setDirty]=useState(!!draft)
  const [safe,setSafe]=useState(true)
  const [writeError,writeFailed]=useState('')
  const [busy,setBusy]=useState(false)
  const [preview,read]=useState(false)
  const [panel,show]=useState<'tags'|'newTag'|'more'|'compare'|null>(null)
  const [error,fail]=useState('')
  const [savedText,setSavedText]=useState('')
  const editor=useRef<ReactCodeMirrorRef>(null),file=useRef<HTMLInputElement>(null)
  const names=useMemo(()=>paths(m.tree.nodes),[m.tree.nodes])
  const state=current?.state,base=stamp(state)
  const outdated=dirty&&d?.base!==base
  // A peer can discard even the draft created by this window. Wait for liveQuery
  // to observe its first durable write before interpreting absence as removal.
  const observed=useRef(false)
  useEffect(()=>{
    if(!dirty)observed.current=false
    else if(draft?.editorId===editorId)observed.current=true
  },[draft,dirty,editorId])
  const stale=dirty&&d&&(d.editorId===editorId
    ?safe&&!busy&&observed.current&&draft?.editorId!==editorId
    :!m.drafts.some(other=>sameDraft(other,d)))
  const canEdit=!readonly&&!stale&&(!state?.trashed||dirty)
  const pending=m.queue.filter(o=>o.entity===d?.noteId)
  const noteId=current?.noteId??draft?.noteId
  const [retry,refresh]=useState(0)
  useEffect(()=>{
    if(dirty||!current||latest.current?.base===base)return
    const n=current.state
    let stopped=false
    fail('')
    setD(undefined);latest.current=undefined
    Promise.all([client.text(n.body),db.savedGeneration(editorId,current.noteId)]).then(([text,saved])=>{
      if(stopped)return
      // A clock adjustment must never put a new draft behind its saved revision.
      const value={editorId,noteId:current.noteId,title:n.title,tagIds:n.tagIds,assets:n.assets,text,base,generation:Math.max(saved,Date.now()),updated:current.updatedAt}
      setD(value);latest.current=value
    }).catch(e=>{if(!stopped)fail(reason(e))})
    return ()=>{stopped=true}
  },[base,editorId,client,db,dirty,retry]) // only reload when the saved content changes
  useEffect(()=>{
    if(safe)return
    const unload=(e:BeforeUnloadEvent)=>{e.preventDefault();e.returnValue=true}
    window.addEventListener('beforeunload',unload)
    return ()=>window.removeEventListener('beforeunload',unload)
  },[safe])
  function durable(){
    setSafe(true);protect('');writeFailed('')
  }
  function latestDraft(){
    latest.current=draft
    setD(draft);setDirty(!!draft);refresh(v=>v+1)
  }
  function modify(patch:Partial<Draft>) {
    const old=latest.current
    if(!old||!canEdit)return
    const next={...old,...patch,editorId,generation:Math.max(old.generation+1,Date.now()),updated:Date.now()}
    latest.current=next
    setD(next);setDirty(true);setSafe(false);protect(next.noteId);writeFailed('')
    // The first edit may be claiming a closed tab's draft under a Web Lock.
    // Keep later keystrokes and Save behind that hand-off.
    if(old.editorId!==editorId)source.current=old
    draftWrite.current=draftWrite.current.then(()=>db.draft(next,source.current)).then(()=>{
      source.current=undefined
      if(latest.current?.generation===next.generation)durable()
    }).catch(e=>{
      if(latest.current?.generation===next.generation)writeFailed(reason(e))
    })
  }
  async function save(){
    const captured=latest.current
    if(!captured||busy||!dirty||!canEdit||outdated)return
    setBusy(true)
    try{
      await draftWrite.current
      if(source.current)throw Error('请先重试写入本机草稿，再保存')
      const next=await db.save(captured,editorId)
      if(!latest.current)return
      const same=latest.current.generation===captured.generation
      const newer={...latest.current,base:next}
      latest.current=newer;setD(newer)
      if(same){setDirty(false);durable()}
    }finally{setBusy(false)}
  }
  async function duplicate(){
    if(!d)return
    const copy={...d,editorId,noteId:id(),title:copyTitle(d.title||'无标题笔记'),base:'',generation:Date.now(),updated:Date.now(),tagIds:d.tagIds.filter(t=>names.has(t))}
    await db.save(copy,editorId)
    open(copy.noteId)
  }
  async function discard(){
    if(!d||!confirm('放弃这份本机草稿？已保存的版本保持不变。'))return
    await db.transaction('rw',[db.drafts,db.meta],async()=>{
      const key:[string,string]=[d.editorId,d.noteId]
      const old=await db.drafts.get(key)
      const changed=d.editorId!==editorId ? !sameDraft(old,d) :
        old&&old.generation!==d.generation&&(!writeError||old.generation>d.generation)
      if(changed)throw Error('另一窗口已更新草稿，请先重新核对')
      await db.finishDraft(d)
      await db.drafts.delete(key)
    })
    show(null);setDirty(false);durable();latest.current=undefined;setD(undefined)
    refresh(retry+1)
    if(!current){open('');back()}
  }
  async function insert(files:File[]){
    if(!d||!files.length||!canEdit)return
    if(files.some(item=>item.size>client.info.maxAttachmentBytes))
      throw Error('附件过大，当前上限 '+Math.floor(client.info.maxAttachmentBytes/1048576)+' MB')
    const added:Asset[]=[],links:string[]=[]
    for(const item of files){
      const sha256=await digest(item)
      const ext=/\.[A-Za-z0-9]{1,24}$/.exec(item.name)?.[0]??''
      const path='assets/'+d.noteId+'/'+sha256+ext
      await db.blobs.put(new Blob([item]),sha256)
      added.push({path,sha256,bytes:item.size})
      links.push((imageType(path)?'!':'')+'['+item.name.replace(/[[\]\\\n\r]/g,'_')+'](./'+path+')')
    }
    const view=editor.current?.view
    const old=latest.current
    if(!old||!view)throw Error('编辑器已切换，请重新插入附件')
    const assets=new Map([...old.assets,...added].map(a=>[a.path,a]))
    modify({assets:[...assets.values()]})
    view.dispatch(view.state.replaceSelection(links.join('\n')))
    view.focus()
  }
  const find=useCallback(()=>{
    read(false)
    requestAnimationFrame(()=>{if(editor.current?.view)openSearchPanel(editor.current.view)})
  },[])
  useEffect(()=>{
    const key=(e:KeyboardEvent)=>{
      if(!(e.ctrlKey||e.metaKey)||document.querySelector('dialog[open]'))return
      if(e.key.toLowerCase()==='s'){e.preventDefault();void save().catch(warn)}
      if(e.key.toLowerCase()==='f'){e.preventDefault();find()}
    }
    window.addEventListener('keydown',key)
    return ()=>window.removeEventListener('keydown',key)
  })
  const stateText=stale?'草稿已变化':writeError?'草稿写入失败':!safe?'草稿写入中…':dirty?'草稿仅在本机':pending.some(o=>o.issue)?'同步需处理':pending.length?'已保存到本机 · '+pending.length+' 版待发送':'已同步至第 '+current?.rev+' 版'
  function compare(){
    if(!state)return
    client.text(state.body).then(text=>{setSavedText(text);show('compare')}).catch(warn)
  }
  return <>
    <header className="tools">
      <button className="icon onlyMobile" aria-label="返回笔记列表" onClick={back}><ArrowLeft/></button>
      <span className="muted">{d?stateText:''}</span>
      <button className="icon" title="文内查找 (Ctrl+F)" onClick={find} disabled={!d}><Search/></button>
      <button className="icon" title={preview?'编辑 Markdown':'预览 Markdown'} aria-pressed={preview} onClick={()=>read(!preview)} disabled={!d}>{preview?<FilePenLine/>:<Eye/>}</button>
      <button className="icon" title="插入附件" disabled={!canEdit||preview||!d} onClick={()=>file.current?.click()}><Paperclip/></button>
      <input type="file" multiple hidden ref={file} onChange={e=>{void insert(Array.from(e.target.files??[])).catch(warn);e.target.value=''}}/>
      <button className="icon" title="版本历史" onClick={history} disabled={!current?.rev}><History/></button>
      <button className="icon" title="更多操作" onClick={()=>show('more')} disabled={!d}><MoreHorizontal/></button>
      {state?.trashed&&!dirty?<button className="primary" disabled={readonly} onClick={trash}><ArchiveRestore/>恢复</button>:
      <button className="primary" title="保存 (Ctrl+S)" disabled={!dirty||!canEdit||busy||outdated} onClick={()=>save().catch(warn)}><Save/>保存</button>}
    </header>
    {!d?<div className="empty">{error||'正在加载正文…'}{error&&<button onClick={()=>refresh(retry+1)}>重试</button>}</div>:<>
      {writeError&&<div className="notice" role="alert" title={writeError}>草稿未写入本机，已暂停切换。请先导出或重试。
        <button onClick={()=>modify({})}>重试</button>
        <button onClick={()=>download(new Blob([d.text]),(d.title||'笔记')+'.md')}>导出 Markdown</button>
      </div>}
      {stale&&<div className="notice">其他窗口已修改或放弃这份草稿。
        <button disabled={busy} onClick={latestDraft}>查看最新内容</button>
        <button onClick={()=>duplicate().catch(warn)}>另存副本</button></div>}
      {!stale&&outdated&&<div className="notice">已保存的版本已变化，草稿仍在本机。
        {state&&<button onClick={compare}>比较</button>}<button onClick={()=>duplicate().catch(warn)}>另存副本</button></div>}
      {!stale&&dirty&&d.editorId!==editorId&&<div className="notice">这是另一个窗口的草稿。如果原窗口仍打开，继续编辑会保留独立草稿。</div>}
      <div className="sheet">
        <input className="title" aria-label="笔记标题" placeholder="无标题笔记" autoFocus={!current&&!d.title} value={d.title} readOnly={!canEdit} onChange={e=>modify({title:e.target.value})}
          onKeyDown={e=>{if(!e.nativeEvent.isComposing&&e.key==='Enter')editor.current?.view?.focus()}}/>
        <div className="labels">
          {d.tagIds.map(key=><button key={key} disabled={!canEdit} onClick={()=>modify({tagIds:d.tagIds.filter(t=>t!==key)})}>{names.get(key)||'已移除的标签'}<X/></button>)}
          <button disabled={!canEdit} onClick={()=>show('tags')}><Tag/>添加标签<ChevronDown/></button>
        </div>
        <div hidden={preview} className="editor" onPasteCapture={e=>{
          if(e.clipboardData.getData('text/plain'))return
          const files=Array.from(e.clipboardData.files)
          if(files.length&&canEdit){e.preventDefault();e.stopPropagation();void insert(files).catch(warn)}
        }}>
          <CodeMirror ref={editor} height="100%" value={d.text.replace(/\r\n?/g,'\n')} editable={canEdit} readOnly={!canEdit} basicSetup={setup}
            placeholder="开始写作，支持 Markdown…" extensions={extensions}
            onChange={text=>{
              const old=latest.current?.text??''
              if(text!==old.replace(/\r\n?/g,'\n'))modify({text:old.includes('\r\n')?text.replace(/\n/g,'\r\n'):text})
            }}/>
        </div>
        {preview&&<Preview d={d} client={client} warn={warn}/>}
      </div>
      <div className="row foot">
        <small>{preview?'预览':'Markdown'}　{d.text.length.toLocaleString()} 字符</small>
        <small>{new Date(d.updated).toLocaleString('zh-CN',{hour12:false})}</small>
      </div>
      {panel==='tags'&&<Dialog title="选择标签" close={()=>show(null)}>
        <div className="stack">{[...names].map(([key,path])=><button key={key} onClick={()=>modify({tagIds:d.tagIds.includes(key)?d.tagIds.filter(t=>t!==key):[...d.tagIds,key]})}>
          <Tag/>{path}{d.tagIds.includes(key)&&<Check/>}</button>)}</div>
        <div className="actions"><button onClick={()=>show('newTag')}>新建标签</button><button className="primary" onClick={()=>show(null)}>完成</button></div>
      </Dialog>}
      {panel==='newTag'&&<Tags client={client} m={m} warn={warn} close={()=>show('tags')} initial="all" after={key=>key&&modify({tagIds:[...d.tagIds,key]})}/>}
      {panel==='more'&&<Dialog title="笔记操作" close={()=>show(null)}>
        <div className="stack">
          <button onClick={()=>duplicate().catch(warn)}><Copy/>另存副本</button>
          <button onClick={()=>download(new Blob([d.text]),(d.title||'笔记')+'.md')}><Download/>导出 Markdown</button>
          {dirty&&current&&<button onClick={compare}><History/>与保存版比较</button>}
          {dirty?<button className="danger" disabled={stale||busy||(!safe&&!writeError)} onClick={()=>discard().catch(warn)}><Trash2/>放弃草稿</button>:
            !state?.trashed&&<button className="danger" disabled={!canEdit} onClick={()=>{show(null);trash()}}><Trash2/>移至回收站</button>}
          {d.assets.map(a=><Attachment key={a.path} asset={a} client={client} warn={warn}/>)}
        </div>
      </Dialog>}
      {panel==='compare'&&<Dialog wide title="草稿与当前保存版" close={()=>show(null)}>
        <div className="columns"><section><h3>草稿 · {d.title}</h3><pre>{d.text}</pre></section>
          <section><h3>已保存 · {state?.title}</h3><pre>{savedText}</pre></section></div>
      </Dialog>}
    </>}
  </>
}
