import {useCallback, useEffect, useMemo, useRef, useState, type MouseEvent} from 'react'
import {createRoot} from 'react-dom/client'
import {createPortal} from 'react-dom'
import {liveQuery} from 'dexie'
import {AlertCircle, ArchiveRestore, ArrowLeft, ArrowRight, Check, ChevronRight, CircleCheck, CloudOff, CloudUpload, FilePenLine, Files, FolderOpen, Hash, ListChecks, Loader, LogOut, Menu, MonitorSmartphone, MoreHorizontal, PanelLeft, Plus, RefreshCw, Search, Square, SquareCheck, Tag, Trash2, X} from 'lucide-react'
import {blank,editorLock,excerptOf,id,paths,stamp,type Draft,type Info,type Mirror,type Note,type Tag as TagNode} from './model'
import {ApiError,canRead,Client,connect,reason,request,unavailable} from './sync'
import {isHash,isId} from '../../worker/protocol'
import {Editor} from './editor'
import {Devices,Dialog,History,Queue,Tags} from './panels'
import './style.css'

const pointer='wnote:local-library'
const logoutSignal='wnote:logout'
const tab='wnote:editor'
// A duplicated tab inherits sessionStorage. Only a reload should keep the editor identity.
const reload=(performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming|undefined)?.type==='reload'
const editorId=reload?sessionStorage.getItem(tab)??id():id()
sessionStorage.setItem(tab,editorId)
// The browser releases this lock when the document goes away. Background tabs
// remain owners even when their timers are throttled.
void navigator.locks?.request(editorLock(editorId),()=>new Promise<void>(()=>{}))

function readCache(raw:string|null):Info|undefined{
  if(!raw)return
  try{
    const info=JSON.parse(raw) as Info
    if(canRead(info)&&isId(info.libraryId)&&isHash(info.epoch)&&
      info.maxBodyBytes>0&&info.maxAttachmentBytes>0)return info
  }catch{ /* A damaged pointer is not an offline login. */ }
}

function Login({start,initial}:{start:(c:Client)=>void;initial:string}) {
  const [message,setMessage]=useState(initial)
  const [busy,setBusy]=useState(false)
  const [remember,setRemember]=useState(true)
  async function enter(data:FormData){
    if(busy)return
    const username=String(data.get('username')).trim()
    if(!username){setMessage('请输入账号。');return}
    setBusy(true);setMessage('')
    try{
      const {info,session}=await connect({username,password:String(data.get('password'))})
      if(remember){
        localStorage.setItem(pointer,JSON.stringify(info))
        void navigator.storage?.persist?.().catch(()=>false)
      }
      else localStorage.removeItem(pointer)
      start(new Client(info,session))
    }catch(e){
      setMessage(e instanceof ApiError&&e.status===401?'账号或密码不正确，请重新输入。':reason(e))
    }finally{setBusy(false)}
  }
  return <main className="login">
    <form method="post" autoComplete="on" onSubmit={e=>{e.preventDefault();void enter(new FormData(e.currentTarget))}}>
      <div className="brand"><img src="/icon-192.png" alt=""/> WNote</div>
      <h1>打开我的笔记库</h1>
      <p className="muted">使用与 Windows 版相同的账号和密码登录。</p>
      <label>账号<input id="username" name="username" type="text" autoComplete="username" autoCapitalize="none"
        spellCheck={false} required autoFocus placeholder="首次登录使用 admin"/></label>
      <label>密码<input id="password" name="password" type="password" autoComplete="current-password" required placeholder="输入密码"/></label>
      {message&&<p role="alert">{message}</p>}
      <label className="row"><input type="checkbox" checked={remember} onChange={e=>setRemember(e.target.checked)}/>允许在本机离线打开</label>
      <button className="primary" disabled={busy}>{busy?'正在连接…':'登录'}<ArrowRight/></button>
      <p className="muted">仅在可信设备上使用。退出时会清除此浏览器的笔记缓存。</p>
      <details><summary>首次登录</summary><p>初始账号为 <b>admin</b>，密码为部署时设置的完整 OWNER_KEY。登录后可在「账户与设备」修改。</p></details>
    </form>
  </main>
}

function App(){
  const [client,setClient]=useState<Client>()
  const [ready,setReady]=useState(false)
  const [error,setError]=useState('')
  const [logoutWarning,notify]=useState('')
  const expired=useCallback((warning?:string)=>{
    localStorage.removeItem(pointer)
    setClient(undefined)
    notify(warning??'')
    setError(warning?'':'登录已失效。尚未发送的保存版和草稿已保留，请重新登录。')
  },[])
  useEffect(()=>{
    const raw=localStorage.getItem(pointer)
    const cached=readCache(raw)
    connect(undefined,cached).then(({session,info})=>{
      if(cached&&localStorage.getItem(pointer)===raw)localStorage.setItem(pointer,JSON.stringify(info))
      setClient(new Client(info,session))
    }).catch(e=>{
      if(cached&&localStorage.getItem(pointer)===raw&&unavailable(e))setClient(new Client(cached))
      else if(cached&&e instanceof ApiError&&(e.status===401||e.status===403))expired()
      else if(!(e instanceof ApiError&&e.status===401))setError(reason(e))
    }).finally(()=>setReady(true))
  },[expired])
  if(!ready)return <div className="empty">正在打开笔记库…</div>
  if(logoutWarning)return <Dialog title="已退出登录" close={()=>notify('')}>
    <p role="alert">{logoutWarning}</p>
    <div className="actions"><button className="primary" onClick={()=>notify('')}>重新登录</button></div>
  </Dialog>
  return client?<Workspace client={client} expired={expired}/>:<Login initial={error} start={setClient}/>
}
type View='edit'|'list'|'nav'
type Panel='queue'|'devices'|'history'|'tag'|'batch'|'tags'|'logout'|null
type Row={noteId:string;title:string;excerpt:string;time:number;tags:string[];trash:boolean;draft?:Draft}
type Selection=Map<string,Note|undefined>
const shortDate=new Intl.DateTimeFormat('zh-CN',{month:'numeric',day:'numeric'})
const order=new Intl.Collator('zh')
function Results({list,names,chosen,multi,click,empty}:{
  list:Row[];names:Map<string,string>;chosen:Selection;multi:boolean;click:(e:MouseEvent,id:string)=>void;empty:string
}){
  const viewport=useRef<HTMLDivElement>(null)
  const [top,scroll]=useState(0), [height,resize]=useState(innerHeight)
  // Three non-wrapping lines and a 2px gap. Re-measure if fonts or zoom change.
  const [stride,measure]=useState(101)
  const [focus,pin]=useState('')
  const size=Math.ceil(height/stride)+12
  const start=Math.max(0,Math.min(Math.floor(top/stride)-6,list.length-size))
  const end=Math.min(list.length,start+size)
  const indices=Array.from({length:end-start},(_,i)=>i+start)
  // Keep keyboard focus and adjacent Tab stops mounted during wheel scrolling.
  const at=focus?list.findIndex(r=>r.noteId===focus):-1
  if(at>=0){
    for(let i=Math.max(0,at-1);i<=Math.min(list.length-1,at+1);i++)if(i<start||i>=end)indices.push(i)
    indices.sort((a,b)=>a-b)
  }
  useEffect(()=>{
    const el=viewport.current!
    const row=el.querySelector('.item')
    const observer=new ResizeObserver(()=>{
      resize(el.clientHeight)
      const h=row?.getBoundingClientRect().height
      if(h)measure(h+2)
    })
    observer.observe(el)
    if(row)observer.observe(row)
    return ()=>observer.disconnect()
  },[list,start,at])
  return <div className="results" ref={viewport} onScroll={e=>scroll(e.currentTarget.scrollTop)}>
    {!list.length?<div className="empty"><FolderOpen/>{empty}</div>:
      <div role="list" style={{height:list.length*stride,position:'relative'}}>
        {indices.map(i=>{
          const r=list[i], selected=chosen.has(r.noteId)
          return <div role="listitem" aria-posinset={i+1} aria-setsize={list.length} key={r.noteId} style={{position:'absolute',top:i*stride,width:'100%'}}>
            <button className={'item '+(selected?'active':'')} aria-pressed={selected}
              onFocus={()=>pin(r.noteId)} onBlur={e=>{if(!viewport.current?.contains(e.relatedTarget))pin('')}} onClick={e=>click(e,r.noteId)}>
              {multi&&(selected?<SquareCheck/>:<Square/>)}
              <div><strong>{r.title||'无标题笔记'}</strong>
                <span>{r.excerpt.replace(/[#>*_\n]+/g,' ').trim()||'暂无正文'}</span>
                <small>{r.draft?'草稿 · ':''}{shortDate.format(r.time)}{r.tags.length?'　'+r.tags.map(t=>names.get(t)).join(' · '):''}</small>
              </div>
            </button>
          </div>
        })}
      </div>}
  </div>
}
const historyLink=()=>/^#history=([0-9a-z]{26})$/i.exec(location.hash)?.[1]
function Workspace({client,expired}:{client:Client;expired:(warning?:string)=>void}) {
  const {db}=client
  const [m,setM]=useState<Mirror>(blank)
  const [selected,select]=useState<string>(historyLink()??'')
  const [panel,setPanel]=useState<Panel>(historyLink()?'history':location.hash==='#devices'?'devices':null)
  const [filter,setFilter]=useState('all')
  const [keyword,search]=useState('')
  const [match,setMatch]=useState<{term:string;notes:Mirror['notes'];hits:Set<string>}>()
  const [view,show]=useState<View>('list')
  const [multi,setMulti]=useState(false)
  const [checked,check]=useState<Selection>(new Map())
  const [tag,setTag]=useState<TagNode>()
  const [collapsed,collapse]=useState(false)
  const [busy,working]=useState(false)
  const [writing,protect]=useState('')
  const [denied,deny]=useState(false)
  useEffect(()=>{if(denied&&!writing)expired()},[denied,writing,expired])
  const [loggingOut,setLoggingOut]=useState(false)
  const signedOut=useRef(false)
  const [problem,fail]=useState('')
  const [error,report]=useState('')
  const [online,setOnline]=useState(navigator.onLine)
  const input=useRef<HTMLInputElement>(null)
  const anchor=useRef('')
  const syncing=useRef(false),again=useRef(false)
  const close=useCallback(()=>{setPanel(null);if(historyLink()||location.hash==='#devices')history.replaceState(null,'',location.pathname)},[])
  const warn=useCallback((e:unknown)=>report(reason(e)),[])
  useEffect(()=>{
    const loggedOut=(e:StorageEvent)=>{
      if(e.key!==logoutSignal||e.newValue!==db.name)return
      if(writing){
        client.session=undefined
        fail('其他窗口已退出。请保留当前编辑，重新登录后再同步')
      }else location.reload()
    }
    window.addEventListener('storage',loggedOut)
    return ()=>window.removeEventListener('storage',loggedOut)
  },[db,client,writing])
  const sync=useCallback(async()=>{
    if(syncing.current){again.current=true;return}
    syncing.current=true;working(true)
    // A peer's save can schedule a sync behind this tab's logout lock.
    const run=()=>signedOut.current?undefined:client.sync()
    try{
      do{
        again.current=false
        if(navigator.locks)await navigator.locks.request(db.name,run)
        else await run()
        if(signedOut.current)return
        fail('')
      }while(again.current)
    }catch(e){
      if(signedOut.current)return
      if(e instanceof ApiError&&(e.status===401||e.status===403)){
        if(e.status===401||e.problem.code!=='csrf')deny(true)
        client.session=undefined
      }
      fail(reason(e))
    }finally{syncing.current=false;working(false)}
  },[db,client])
  useEffect(()=>{
    // Typing into a draft must not rescan the entire saved library on every key.
    let data:Mirror|undefined, drafts:Draft[]|undefined
    function render(){if(data&&drafts)setM({...data,drafts})}
    const sub=liveQuery(()=>db.state(false)).subscribe({next:s=>{data=s;render()},error:warn})
    const local=liveQuery(()=>db.drafts.toArray()).subscribe({next:s=>{drafts=s;render()},error:warn})
    const tick=()=>{setOnline(navigator.onLine);if(!document.hidden&&navigator.onLine)void sync()}
    const deep=()=>{const noteId=historyLink();if(noteId){select(noteId);setPanel('history')}else if(location.hash==='#devices')setPanel('devices')}
    const timer=setInterval(tick,60000)
    document.addEventListener('visibilitychange',tick)
    window.addEventListener('online',tick);window.addEventListener('offline',tick)
    window.addEventListener('hashchange',deep)
    tick()
    return ()=>{
      sub.unsubscribe();local.unsubscribe();clearInterval(timer)
      document.removeEventListener('visibilitychange',tick)
      window.removeEventListener('online',tick);window.removeEventListener('offline',tick)
      window.removeEventListener('hashchange',deep)
    }
  },[db,warn,sync])
  const last=m.queue.at(-1)?.key
  useEffect(()=>{if(last&&navigator.onLine)void sync()},[last,sync])
  const names=useMemo(()=>paths(m.tree.nodes),[m.tree])
  const tags=useMemo(()=>[...names].sort((a,b)=>order.compare(a[1],b[1])).map(([key,path])=>{
    const parts=path.split('/')
    return <div className={'node '+(filter===key?'active':'')} key={key} style={{paddingLeft:Math.min((parts.length-1)*13,78)}}>
      <button title={path} onClick={()=>navigate(key)}><Hash/><span>{parts.at(-1)}</span></button>
      <button title={'编辑标签 '+path} className="icon" onClick={()=>{setTag(m.tree.nodes.find(x=>x.id===key));setPanel('tag')}}><MoreHorizontal/></button>
    </div>
  }),[names,filter,m.tree])
  const rows=useMemo(()=>{
    const map=new Map<string,Row>()
    for(const n of m.notes.values())map.set(n.noteId,{noteId:n.noteId,time:n.updatedAt,title:n.state.title,excerpt:n.excerpt,tags:n.state.tagIds,trash:n.state.trashed})
    for(const d of m.drafts){
      const item=map.get(d.noteId)
      if(d.editorId!==editorId&&(item?.draft?.editorId===editorId||(item?.draft?.updated??0)>d.updated))continue
      map.set(d.noteId,{noteId:d.noteId,time:d.updated,title:d.title,excerpt:excerptOf(d.text),tags:d.tagIds,trash:item?.trash??false,draft:d})
    }
    return [...map.values()].sort((a,b)=>b.time-a.time)
  },[m])
  const term=keyword.trim().toLowerCase()
  useEffect(()=>{
    if(!term){setMatch(undefined);return}
    let stopped=false
    async function scan(){
      const keys=[...new Set(Array.from(m.notes.values(),n=>n.state.body.sha256))]
      const hits=new Set<string>()
      // Batch the IndexedDB lookups, but decode only one large body at a time.
      for(let i=0;i<keys.length&&!stopped;i+=128){
        const batch=await db.blobs.bulkGet(keys.slice(i,i+128))
        for(const [j,b] of batch.entries()){
          if(stopped)return
          if(b&&(await b.text()).toLowerCase().includes(term))hits.add(keys[i+j])
        }
      }
      if(!stopped)setMatch({term,notes:m.notes,hits})
    }
    const timer=setTimeout(()=>void scan().catch(e=>{if(!stopped)warn(e)}),180)
    return ()=>{stopped=true;clearTimeout(timer)}
  },[term,m.notes,db,warn])
  const list=useMemo(()=>rows.filter(r=>(filter==='draft'?r.draft:filter==='trash'?r.trash:
    !r.trash&&(filter==='all'||r.tags.some(t=>t===filter||names.get(t)?.startsWith(names.get(filter)+'/'))))&&
    (!term||[r.title,r.draft?.text??r.excerpt,...r.tags.map(t=>names.get(t))].some(x=>x?.toLowerCase().includes(term))||
      match?.term===term&&match.notes===m.notes&&match.hits.has(m.notes.get(r.noteId)?.state.body.sha256??''))),
    [rows,filter,names,term,match,m.notes])
  // Keep the editor mounted even if a live query or another tab changes the list.
  const active=writing||selected||list[0]?.noteId||''
  const row=rows.find(r=>r.noteId===active)
  const current=m.notes.get(active)
  const chosen=multi?checked:new Map([[active,current?.state]])
  const allChecked=checked.size>0&&checked.size===list.length&&list.every(r=>checked.has(r.noteId))
  const issues=m.queue.filter(op=>op.issue)
  const base={client,m,close,warn}
  const count=rows.filter(r=>!r.trash).length
  function cancel(){check(new Map());setMulti(false);anchor.current=''}
  function navigate(key:string){
    setFilter(key);select('');search('');show('list');cancel()
  }
  function open(noteId:string){
    cancel();anchor.current=noteId;select(noteId);show('edit')
  }
  async function create() {
    const noteId=id()
    await db.draft({editorId,noteId,base:'',text:'',title:'',tagIds:names.has(filter)?[filter]:[],assets:[],generation:Date.now(),updated:Date.now()})
    if(filter==='trash')navigate('all')
    search('');open(noteId)
  }
  function selection(items:Row[]){
    return new Map(items.map(r=>[r.noteId,m.notes.get(r.noteId)?.state]))
  }
  function click(e:MouseEvent,noteId:string){
    if(!multi&&!e.ctrlKey&&!e.metaKey&&!e.shiftKey){open(noteId);return}
    let next:Selection
    if(e.shiftKey){
      const end=list.findIndex(r=>r.noteId===noteId)
      const at=list.findIndex(r=>r.noteId===(anchor.current||active))
      const start=at<0?end:at
      next=selection(list.slice(Math.min(start,end),Math.max(start,end)+1))
    }else{
      next=new Map(multi||active!==noteId&&list.some(r=>r.noteId===active)?chosen:[])
      if(!next.delete(noteId))next.set(noteId,m.notes.get(noteId)?.state)
      anchor.current=noteId
    }
    setMulti(true);check(next)
  }
  async function change(transform:(n:Note)=>Note) {
    if(multi&&list.filter(r=>chosen.has(r.noteId)).length!==chosen.size)throw Error('列表已变更，请重新选择')
    await db.write((state,enqueue)=>{
      if(state.drafts.some(d=>chosen.has(d.noteId)))throw Error('选中的笔记有草稿，请先保存或放弃草稿')
      for(const [key,expected] of chosen){
        const n=state.notes.get(key)
        if(!n||stamp(n.state)!==stamp(expected))throw Error('笔记已变更，请重新选择')
        const next=transform(n.state)
        if(stamp(next)!==stamp(n.state))enqueue(key,next,n.excerpt)
      }
    })
    cancel();close()
  }
  function trash(restore:boolean){
    if(!restore&&!confirm('将 '+chosen.size+' 篇笔记移到回收站？'))return
    change(n=>({...n,trashed:!restore})).then(()=>{select('');show('list')}).catch(warn)
  }
  useEffect(()=>{
    const key=(e:KeyboardEvent)=>{
      if(panel)return
      if(e.key==='Escape'){cancel();return}
      if(!e.metaKey&&!e.ctrlKey)return
      if(e.key.toLowerCase()==='k'){e.preventDefault();if(writing)return;show('list');requestAnimationFrame(()=>input.current?.focus())}
      if(e.key.toLowerCase()==='a'&&multi&&e.target!==input.current){e.preventDefault();check(selection(list))}
    }
    window.addEventListener('keydown',key)
    return ()=>window.removeEventListener('keydown',key)
  })
  async function logout(){
    if(loggingOut)return
    if(writing||m.queue.length||m.drafts.length)throw Error('请先处理未发送的保存版和草稿')
    const clear=async()=>{
      await request('/session','DELETE',undefined,client.session?.csrf)
      signedOut.current=true
      client.session=undefined
      localStorage.removeItem(pointer)
      try{await db.clearCache()}
      finally{
        localStorage.setItem(logoutSignal,db.name)
        localStorage.removeItem(logoutSignal)
      }
      location.reload()
    }
    setLoggingOut(true)
    try{
      if(navigator.locks)await navigator.locks.request(db.name,clear)
      else await clear()
    }catch(e){
      if(!signedOut.current)throw e
      expired(reason(e))
    }finally{setLoggingOut(false)}
  }
  function holdEditor(e:MouseEvent){
    if(writing||loggingOut){e.preventDefault();e.stopPropagation()}
  }
  const title=filter==='all'?'全部笔记':filter==='trash'?'回收站':filter==='draft'?'草稿':names.get(filter)
  const status=!online?'离线':busy?'同步中':problem?'同步暂停':issues.length?'需处理':m.queue.length?'待发送':m.cursor<0?'正在打开':'已同步'
  const nav=[['all','全部笔记',Files,count],['draft','草稿',FilePenLine,rows.filter(r=>r.draft).length],['trash','回收站',Trash2,rows.length-count]] as const
  return <main className={'workspace '+(collapsed?'compact ':'')+'view-'+view}>
    <aside className="side" onClickCapture={holdEditor}>
      <header><div className="brand"><img src="/icon-192.png" alt=""/>WNote</div>
        <button className="icon onlyMobile" onClick={()=>show('list')} aria-label="关闭导航"><X/></button></header>
      <button className="primary create" onClick={()=>create().catch(warn)}><Plus/>新建笔记</button>
      <nav>
        {nav.map(([key,text,Icon,n])=><button key={key} className={filter===key?'active':''} onClick={()=>navigate(key)}><Icon/>{text}<small>{n}</small></button>)}
      </nav>
      <div className="tagheading"><span>标签</span><button className="icon" title="新建标签" onClick={()=>{setTag(undefined);setPanel('tag')}}><Plus/></button></div>
      <div className="tree">
        {tags}
        {!names.size&&<button className="muted" onClick={()=>{setTag(undefined);setPanel('tag')}}><Tag/>创建第一个标签</button>}
      </div>
      <footer>
        <button onClick={()=>setPanel('devices')}><MonitorSmartphone/>账户与设备</button>
        <div className="row">
          <button onClick={()=>setPanel('queue')} className={problem||issues.length?'warning':''}>{!online?<CloudOff/>:busy?<Loader className="spin"/>:problem||issues.length?<AlertCircle/>:m.queue.length?<CloudUpload/>:<CircleCheck/>}{status}{m.queue.length?' · '+m.queue.length:''}</button>
          <button className="icon" title="立即同步" disabled={busy} onClick={()=>void sync()}><RefreshCw/></button>
          <button className="icon" title="退出登录" onClick={()=>setPanel('logout')}><LogOut/></button>
        </div>
      </footer>
    </aside>
    <section className="list" onClickCapture={holdEditor}>
      <header>
        <button className="icon desktop" title="切换侧栏" onClick={()=>collapse(!collapsed)}><PanelLeft/></button>
        <button className="icon onlyMobile" aria-label="打开导航" onClick={()=>show('nav')}><Menu/></button>
        <h2>{title}</h2>
        <button className="icon" title={multi?'取消选择':'多选'} onClick={()=>multi?cancel():setMulti(true)}>{multi?<X/>:<ListChecks/>}</button>
        <button className="icon" title="新建笔记" onClick={()=>create().catch(warn)}><Plus/></button>
      </header>
      <div className="search"><Search/><input ref={input} type="search" placeholder="搜索笔记" value={keyword} onChange={e=>{search(e.target.value);select('');cancel()}}/>{!keyword&&<kbd>Ctrl K</kbd>}</div>
      {term&&<small className="hint">搜索标题、标签、摘要和已缓存的正文</small>}
      {multi&&<div className="batch row">
        <button title="全选" onClick={()=>check(allChecked?new Map():selection(list))}>{allChecked?<SquareCheck/>:<Square/>}{checked.size} 篇</button>
        <button disabled={!checked.size} title="批量修改标签" onClick={()=>setPanel('batch')}><Tag/>标签</button>
        <button title={filter==='trash'?'恢复':'移至回收站'} disabled={!checked.size} onClick={()=>trash(filter==='trash')}>{filter==='trash'?<ArchiveRestore/>:<Trash2/>}</button>
      </div>}
      <Results list={list} chosen={chosen} names={names} multi={multi} click={click}
        empty={m.cursor<0&&busy?'正在加载…':term?'未找到匹配笔记':'这里还没有笔记'}/>
      <div className="row foot"><small>{list.length} 篇</small><button onClick={()=>setPanel('queue')}>{status}<ChevronRight/></button></div>
    </section>
    <section className="document">
      {(problem||issues.length>0)&&<div className="notice"><button onClick={()=>setPanel('queue')}><AlertCircle/>{problem||'有 '+issues.length+' 项需要处理'}<ChevronRight/></button></div>}
      {row||writing?<Editor key={active} {...base} current={current} draft={row?.draft} editorId={editorId} open={open}
        protect={noteId=>{if(noteId)select(noteId);protect(old=>noteId||old===active?noteId:old)}}
        back={()=>{if(!writing)show('list')}} trash={()=>trash(!!row?.trash)} history={()=>{select(active);setPanel('history')}} readonly={multi}/>
        :<div className="empty">
          <button className="onlyMobile" onClick={()=>show('list')}><ArrowLeft/>返回列表</button>
          <FilePenLine/><h2>{term?'选择一篇笔记':'从一篇笔记开始'}</h2>
          <button className="primary" onClick={()=>create().catch(warn)}><Plus/>新建笔记</button>
        </div>}
    </section>
    {panel==='history'&&<History key={active} {...base} noteId={active} open={open}/>}
    {panel==='devices'&&<Devices {...base}/>}
    {panel==='queue'&&<Queue {...base} problem={problem} sync={sync} busy={busy} open={open}/>}
    {panel==='tag'&&<Tags {...base} tag={tag} initial={filter} after={()=>navigate('all')}/>}
    {panel==='batch'&&<Dialog title={'修改 '+chosen.size+' 篇笔记的标签'} close={close}>
      <div className="stack">{[...names].map(([key,path])=><div key={key} className="row"><span>{path}</span>
        <button onClick={()=>change(n=>({...n,tagIds:[...new Set([...n.tagIds,key])]})).catch(warn)}><Plus/>添加</button>
        <button onClick={()=>change(n=>({...n,tagIds:n.tagIds.filter(t=>t!==key)})).catch(warn)}><X/>移除</button>
      </div>)}</div>
      {!names.size&&<p>请先在侧栏创建标签</p>}
    </Dialog>}
    {panel==='logout'&&<Dialog title="退出登录" close={close} locked={loggingOut}>
      <p>{m.queue.length||m.drafts.length?'本机还有草稿或待同步内容，请先保存并完成同步。':'将清除此笔记库在本机的缓存。'}</p>
      <div className="actions"><button onClick={close} disabled={loggingOut}>取消</button><button className="primary" disabled={loggingOut||busy||!!writing||!!m.queue.length||!!m.drafts.length} onClick={()=>logout().catch(warn)}><Check/>确认退出</button></div>
    </Dialog>}
    {error&&createPortal(<div className="toast" role="alert">{error}<button className="icon" aria-label="关闭提示" onClick={()=>report('')}><X/></button></div>,document.querySelector('dialog[open]')??document.body)}
  </main>
}
createRoot(document.getElementById('root')!).render(<App/>)
