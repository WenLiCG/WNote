import {useCallback,useEffect,useMemo,useRef,useState,type ReactNode} from 'react'
import {Check, Copy, Download, Monitor, RefreshCw, RotateCcw, Trash2, X} from 'lucide-react'
import {diffLines} from 'diff'
import {copyTitle,download,id,paths,stamp,type Entry,type Mirror,type Pending,type Restore,type Tag,type Version} from './model'
import {ApiError,reason,request,type Client} from './sync'
import {passwordRange,validName,validNewPassword} from '../../worker/protocol'

type Base={client:Client;m:Mirror;close:()=>void;warn:(e:unknown)=>void}
const date=(n:number)=>new Date(n).toLocaleString('zh-CN',{hour12:false})
export function Dialog({title,close,children,wide=false,locked=false}:{title:string;close:()=>void;children:ReactNode;wide?:boolean;locked?:boolean}){
  const ref=useRef<HTMLDialogElement>(null)
  useEffect(()=>{
    const d=ref.current!
    d.showModal()
    return ()=>d.close()
  },[])
  return <dialog ref={ref} aria-label={title} onCancel={e=>locked?e.preventDefault():close()} className={wide?'wide':''}>
    <header><h2>{title}</h2><button className="icon" aria-label="关闭" disabled={locked} onClick={close}><X/></button></header>
    <div className="inner">{children}</div>
  </dialog>
}
export function Tags({client,m,close,warn,tag,initial,after}:Base&{tag?:Tag;initial:string;after:(key?:string)=>void}){
  // This form edits the tree the user saw when the dialog opened.
  const [tree]=useState(m.tree)
  const all=useMemo(()=>paths(tree.nodes),[tree])
  const [name,setName]=useState(tag?.name??'')
  const [parent,choose]=useState(tag?tag.parentId??'':all.has(initial)?initial:'')
  async function update(remove=false){
    const key=tag?.id??id()
    if(remove&&!confirm('删除这个标签？子标签会移到上一级，笔记内容保留。'))return
    if(JSON.stringify(tree.nodes)!==JSON.stringify(m.tree.nodes))throw Error('标签树已变更，请关闭后重新编辑')
    await client.db.tagEdit(remove?{upsert:[],removeIds:[key]}:{upsert:[{id:key,parentId:parent||null,name:name.trim()}],removeIds:[]},m.tree)
    after(remove?undefined:key);close()
  }
  return <Dialog title={tag?'编辑标签':'新建标签'} close={close}>
    <form onSubmit={e=>{e.preventDefault();void update().catch(warn)}}>
      <label>标签名<input autoFocus required maxLength={256} value={name} onChange={e=>setName(e.target.value)}/></label>
      <label>上级标签<select value={parent} onChange={e=>choose(e.target.value)}>
        <option value="">无</option>{[...all].map(([key,path])=>key!==tag?.id&&<option key={key} value={key}>{path}</option>)}
      </select></label>
      <div className="actions">{tag&&<button type="button" className="danger" onClick={()=>update(true).catch(warn)}><Trash2/>删除标签</button>}
        <button className="primary"><Check/>{tag?'保存':'创建'}</button></div>
    </form>
  </Dialog>
}

type Device={id:string;name:string;status:'active'|'revoked'}
export function Devices({client,close,warn}:Base){
  const latest=useRef(0)
  const [devices,setDevices]=useState<Device[]>()
  const [message,hint]=useState('')
  const [error,fail]=useState('')
  const [editing,edit]=useState(false)
  const [formError,invalid]=useState('')
  const [busy,setBusy]=useState(false)
  const refresh=useCallback(async()=>{
    const current=++latest.current
    try{
      const known=await client.api<{username:string;devices:Device[]}>('/devices')
      if(current!==latest.current)return
      if(client.session&&known.username&&client.session.username!==known.username){
        client.session.username=known.username
        edit(false)
        hint('账号已在其他标签页更新。')
      }
      setDevices(known.devices);fail('')
    }catch(e){if(current===latest.current)fail(reason(e))}
  },[client])
  useEffect(()=>{
    void refresh()
    const timer=setInterval(()=>{if(!document.hidden)void refresh()},6000)
    return ()=>clearInterval(timer)
  },[refresh])
  async function update(data:FormData){
    if(busy)return
    const session=client.session
    if(!session)return invalid('请联网并重新登录后再修改账号。')
    const username=String(data.get('username')).trim()
    const currentPassword=String(data.get('currentPassword'))
    const password=String(data.get('password'))
    if(!validName(username,64)||/[\u2028\u2029]/u.test(username))
      return invalid('账号须为 1 至 64 个字符，不能换行或含控制字符。')
    if(!validNewPassword(password))return invalid('新密码须为 '+passwordRange+'，请避开纯空白、重复字符和常见弱密码。')
    if(password!==data.get('confirmPassword'))return invalid('两次输入的新密码不一致。')
    if(password===currentPassword)return invalid('新密码不能与原密码相同。')
    invalid('')
    setBusy(true)
    try{
      const account=await request<{username:string}>('/account','PUT',{currentPassword,username,password},session.csrf)
      session.username=account.username
      edit(false)
      hint('账号和密码已更新。当前浏览器可继续使用，其他浏览器和所有 Windows 设备需重新登录。')
      setDevices(undefined)
      void refresh()
    }catch(e){
      if(e instanceof ApiError&&e.status===403&&e.problem.code==='invalid_password')invalid('原密码不正确，请重新输入。')
      else invalid(e instanceof ApiError?reason(e):'未收到修改结果，请联网后核对当前账号。')
    }finally{setBusy(false)}
  }
  async function revoke(d:Device){
    if(!confirm('撤销 '+d.name+' 的访问权限？已经下载的内容会保留在该设备。'))return
    await client.api('/devices/'+d.id,'DELETE')
    hint('已撤销 '+d.name+' 的访问权限。');await refresh()
  }
  return <Dialog title="账户与设备" close={close} locked={busy}>
    <section className="account">
      <div className="row">
        <div><small>当前账号</small><strong>{client.session?.username??'尚未连接'}</strong></div>
        {!editing&&<button className="modify" disabled={!client.session} onClick={()=>{hint('');invalid('');edit(true)}}>修改账号和密码</button>}
      </div>
      {editing?<form method="post" autoComplete="on" onSubmit={e=>{e.preventDefault();void update(new FormData(e.currentTarget))}}>
        <label>原密码<input type="password" name="currentPassword" autoComplete="current-password" readOnly={busy} autoFocus required/></label>
        <label>新用户名<input name="username" autoComplete="username" autoCapitalize="none" spellCheck={false} readOnly={busy}
          defaultValue={client.session?.username} required/></label>
        <label>新密码<input type="password" name="password" autoComplete="new-password" placeholder={passwordRange} readOnly={busy} required/></label>
        <label>确认新密码<input type="password" name="confirmPassword" autoComplete="new-password" readOnly={busy} required/></label>
        <p className="muted">保存后，此浏览器可继续使用。其他浏览器和所有 Windows 设备都需要重新登录。</p>
        {formError&&<p role="alert">{formError}</p>}
        <div className="actions">
          <button type="button" disabled={busy} onClick={()=>edit(false)}>取消</button>
          <button className="primary" disabled={busy}>{busy?'正在保存…':'保存修改'}</button>
        </div>
      </form>:<>
        {message&&<p role="status">{message}</p>}
        <label>服务地址<input readOnly value={location.origin} onFocus={e=>e.target.select()}/></label>
        <p className="muted">在 Windows 版中填写此地址，用同一账号和密码登录。</p>
        <div className="row devices"><h3>Windows 设备</h3><button title="刷新" className="icon" onClick={()=>void refresh()}><RefreshCw/></button></div>
        {error?<p role="alert">{error}</p>:!devices?<p className="muted">正在读取设备…</p>:!devices.length&&<p className="muted">还没有登录过的设备。</p>}
        {devices?.map(d=><div key={d.id} className="device row"><Monitor/><span>{d.name}<br/><small>{d.id.slice(-8)}</small></span>
          {d.status==='active'?<button className="danger" onClick={()=>revoke(d).catch(warn)}>撤销</button>:<small>已失效</small>}</div>)}
      </>}
    </section>
  </Dialog>
}
type Page={epoch:string;events:Entry[];next:string|null}
const verbs={save:'编辑',metadata:'调整标签',create:'创建',untrash:'移出回收站',trash:'移至回收站',restore:'恢复',copy:'副本'}
function Compare({left,right}:{left:string;right:string}){
  const diff=useMemo(()=>left.length+right.length>250000?null:diffLines(left,right,{timeout:120,maxEditLength:4000}),[left,right])
  if(left===right)return <p className="muted">两版正文相同</p>
  if(!diff)return <div className="columns"><pre>{left}</pre><pre>{right}</pre></div>
  return <pre className="diff">{diff.map((part,i)=><span key={i} className={part.added?'added':part.removed?'removed':''}>{part.value}</span>)}</pre>
}
type Full={data:Version;text:string}
export function History({client,m,noteId,open,close,warn}:Base&{noteId:string;open:(key:string)=>void}){
  const [events,update]=useState<Entry[]>([])
  const [page,setPage]=useState<string|null>()
  const [source,select]=useState(0)
  const [target,compare]=useState(0)
  const [pair,setPair]=useState<[Full,Full]>()
  const [error,fail]=useState('')
  const [busy,setBusy]=useState(false)
  const [meta,withMeta]=useState(false)
  const [treeRev,capture]=useState(-1)
  const [reload,retry]=useState(0)
  const names=useMemo(()=>paths(m.tree.nodes),[m.tree])
  const current=m.notes.get(noteId)
  const draft=m.drafts.some(d=>d.noteId===noteId),waiting=m.queue.some(o=>o.entity===noteId)
  const head=events[0]
  const db=client.db
  const load=useCallback(async(next?:string)=>{
    fail('')
    const cacheKey='history:'+noteId+':'+(next||'')
    try{
      const value=navigator.onLine?await client.api<Page>('/history/'+noteId+client.query+(next?'&page='+encodeURIComponent(next):'')):await db.meta.get(cacheKey) as Page|undefined
      if(!value||value.epoch!==client.info.epoch)throw Error('历史记录尚未缓存，请联网重试')
      if(navigator.onLine)await db.meta.put(value,cacheKey)
      update(prev=>next?[...prev,...value.events]:value.events)
      setPage(value.next)
      if(!next){
        select((value.events[1]??value.events[0])?.rev??0)
        compare(value.events[0]?.rev??0)
      }
    }catch(e){fail(reason(e))}
  },[client,noteId,db])
  useEffect(()=>{void load()},[load,reload])
  useEffect(()=>{
    if(!source||!target)return
    let stop=false
    setPair(undefined);fail('');capture(m.tree.rev)
    const read=async(rev:number)=>{
      const data=await client.version(noteId,rev)
      return {data,text:await client.text(data.version.state.body)}
    }
    const from=read(source)
    Promise.all([from,source===target?from:read(target)]).then(p=>{if(!stop)setPair(p)}).catch(e=>{if(!stop)fail(reason(e))})
    return ()=>{stop=true}
  },[source,target,noteId,client,reload])
  const changed=head&&head.rev!==current?.rev
  const disabled=draft||waiting||changed||!navigator.onLine||!pair?.[0].data.restorable||target!==head?.rev||source===target||
    meta&&(treeRev!==m.tree.rev||m.queue.some(o=>o.kind==='tags'))
  async function restore(copy:boolean){
    if(!pair||!head)return
    const from=pair[0].data.version
    const lost=from.state.tagIds.filter(t=>!names.has(t))
    if(!confirm((copy?'将第 '+source+' 版另存为新笔记？':'以第 '+source+' 版恢复'+(meta?'正文、附件、标题和标签':'正文和附件')+'？当前版本会保留在历史中。')+
      (lost.length&&(meta||copy)?'\n已失效的 '+lost.length+' 个标签将略去。':'')))return
    const key=copy?id():noteId
    const mode=copy?'copy':meta?'contentAndMetadata':'content'
    const src:Restore={noteId,rev:source,mode,...mode==='contentAndMetadata'?{expectedTagRev:treeRev}:{}}
    setBusy(true)
    try{
      if(!copy){
        const latest=await client.api<Page>('/history/'+noteId+client.query+'&limit=1')
        if(latest.events[0]?.rev!==head.rev||disabled)throw Error('当前版本或标签已变化，请刷新历史')
      }
      for(const a of from.state.assets)await client.object(a)
      await db.write((fresh,enqueue)=>{
        const now=fresh.notes.get(noteId)
        if(!copy&&(!now||now.rev!==head.rev||fresh.drafts.some(d=>d.noteId===key)||fresh.queue.some(o=>o.entity===key)))throw Error('本地已有变动，请重新核对')
        if((copy||meta)&&(fresh.tree.rev!==treeRev||JSON.stringify(fresh.tree)!==JSON.stringify(m.tree)))throw Error('标签树已变化，请刷新历史')
        const other=copy||meta?from.state:now!.state
        const state={...from.state,title:copy?copyTitle(other.title):other.title,tagIds:other.tagIds.filter(t=>names.has(t)),trashed:copy?false:now!.state.trashed}
        if(!copy&&stamp(state)===stamp(now!.state))throw Error('恢复后内容相同，无需新增版本')
        enqueue(key,state,from.excerpt,src)
      })
      open(key);close()
    }finally{setBusy(false)}
  }
  return <Dialog wide title="版本历史" close={close}>
    <div className="row">
      <small>{draft?'含本机草稿 · ':''}{waiting?'含待发送版本 · ':''}{changed?'云端或本地发生变化 · ':''}这里只比较云端保存版</small>
      <button onClick={()=>retry(reload+1)}><RefreshCw/>刷新</button>
    </div>
    {error&&<p role="alert">{error}</p>}
    {!events.length&&!error&&<p>{page===undefined?'正在读取…':'还没有云端保存版'}</p>}
    {!!events.length&&<div className="history">
      <div className="versions">
        {events.map(e=><button className={source===e.rev?'active':''} key={e.rev} onClick={()=>select(e.rev)}>
          <strong>第 {e.rev} 版 · {verbs[e.action]}</strong>
          <span>{e.state.title||'无标题笔记'}</span>
          <small>{date(e.acceptedAt)} · {e.deviceLabel}</small>
        </button>)}
        {page&&<button onClick={()=>void load(page)}>更早版本</button>}
      </div>
      <div className="comparison">
        <label>与之比较的版本<select value={target} onChange={e=>compare(Number(e.target.value))}>
          {events.map(e=><option value={e.rev} key={e.rev}>第 {e.rev} 版{e===head?'（当前）':''} · {date(e.acceptedAt)}</option>)}
        </select></label>
        {pair?<><div className="columns">{pair.map(({data:{version:n,atRevision}},i)=>
          <div key={i}>
            <strong>第 {n.rev} 版 · {n.state.title||'无标题笔记'}</strong>
            <p>{n.state.trashed?'回收站':'笔记库'} · {atRevision.map(t=>t.path+(names.get(t.id)===t.path?'':' → '+(names.get(t.id)||'已移除'))).join('、')||'无标签'}</p>
            <small>{n.state.assets.length} 个附件</small>
            {n.state.assets.map(a=><small key={a.path} title={a.path}>{a.path.split('/').pop()?.slice(0,8)} · {a.bytes} B</small>)}
          </div>)}</div>
          <Compare left={pair[0].text} right={pair[1].text}/>
          <label className="row"><input type="checkbox" checked={meta} onChange={e=>withMeta(e.target.checked)}/>同时恢复标题和标签</label>
          {disabled&&<small>原位恢复需联网，选择旧版与当前版比较，并先处理草稿及待同步内容。</small>}
          <div className="actions">
            <button title="导出此版本" onClick={()=>download(new Blob([pair[0].text]),'第'+source+'版.md')}><Download/></button>
            <button disabled={busy} onClick={()=>restore(true).catch(warn)}><Copy/>另存副本</button>
            <button className="primary" disabled={busy||disabled} onClick={()=>restore(false).catch(warn)}><RotateCcw/>恢复第 {source} 版</button>
          </div>
        </>:!error&&<p>正在比较…</p>}
      </div>
    </div>}
  </Dialog>
}

export function Queue({client,m,problem,sync,busy,open,close,warn}:Base&{problem:string;sync:()=>Promise<void>;busy:boolean;open:(key:string)=>void}){
  const {db}=client
  const [comparison,show]=useState<{opId:string;remote:Entry;cloud:string;local:string}>()
  async function retry(op:Pending){
    await db.transaction('rw',db.queue,async()=>{
      const current=await db.queue.get(op.key!)
      if(!current?.issue||current.opId!==op.opId||current.wire!==op.wire)throw Error('队列已变化，请重试')
      await db.queue.update(op.key!,{issue:undefined})
    })
    await sync()
  }
  async function compare(op:Pending){
    if(op.kind!=='note')return
    const remote=await db.mirror.get(op.entity)??op.issue?.serverHead
    if(!remote)throw Error('没有可供比较的云端保存版')
    const [cloud,local]=await Promise.all([client.text(remote.state.body),client.text(op.state.body)])
    show({opId:op.opId,remote,cloud,local})
  }
  async function resolve(op:Pending,copy:boolean){
    const chain=m.queue.filter(x=>x.entity===op.entity)
    const dependent=op.kind==='tags'&&m.queue.some(o=>o.kind==='note')
    if(dependent&&!confirm('部分待发送笔记可能使用了本机的新标签。放弃标签调整后，正文会保留，标签失效的笔记需要重新确认。'))return
    if(!confirm(copy?'将本机未发送的版本依次保存到新副本，原笔记保留云端版本。继续？':'放弃此项及其后续 '+(chain.length-1)+' 个未发送版本，保留云端状态？'))return
    const key=id()
    await db.write(async (fresh,enqueue)=>{
      if(JSON.stringify(chain)!==JSON.stringify(fresh.queue.filter(x=>x.entity===op.entity)))throw Error('队列已变化，请重试')
      if(!chain[0]?.issue||fresh.drafts.some(d=>d.noteId===op.entity))throw Error('请先处理该笔记的草稿')
      await db.queue.bulkDelete(chain.map(o=>o.key!))
      if(!copy)return
      const tags=new Set(fresh.tree.nodes.map(t=>t.id))
      for(const p of chain)if(p.kind==='note')
        enqueue(key,{...p.state,title:copyTitle(p.state.title,true),trashed:false,tagIds:p.state.tagIds.filter(t=>tags.has(t))},p.excerpt)
    })
    if(copy)open(key)
    close();void sync()
  }
  return <Dialog title="同步状态" close={close}>
    {problem&&<p role="alert">{problem}</p>}
    {!client.session&&navigator.onLine&&<button onClick={()=>location.reload()}>重新登录</button>}
    <div className="row">
      <strong>{m.queue.length?'本机待发送 '+m.queue.length+' 版':m.cursor<0?'等待首次同步':'无待发送版本'}</strong>
      <button disabled={busy} onClick={()=>void sync()}><RefreshCw/>{busy?'正在同步…':'立即同步'}</button>
    </div>
    {m.queue.map(o=><div key={o.opId} className="operation">
      <strong>{o.kind==='tags'?'标签调整':o.state.title||'无标题笔记'}</strong><small>{date(o.time)}</small>
      {o.issue&&<p role="alert">{o.issue.message}，本机版本仍保留。</p>}
      {o.kind==='tags'&&<p>{o.state.upsert.map(t=>t.name).join('、')}{o.state.removeIds.length?'移除 '+o.state.removeIds.length+' 个标签':''}</p>}
      {comparison?.opId===o.opId&&<div>
        <strong>云端第 {comparison.remote.rev} 版 · {comparison.remote.state.title||'无标题笔记'}</strong>
        <p>以下按云端到本机的顺序标出差异。</p>
        <Compare left={comparison.cloud} right={comparison.local}/>
      </div>}
      <div className="actions">
        <button title="导出本机版本" onClick={()=>{
          if(o.kind==='note')client.object(o.state.body).then(b=>download(b,(o.state.title||'待发送')+'.md')).catch(warn)
          else download(new Blob([JSON.stringify(o.state)]),'标签.json')
        }}><Download/></button>
        {o.issue&&<>
          <button disabled={busy} onClick={()=>retry(o).catch(warn)}><RefreshCw/>重试</button>
          {o.kind==='note'&&<button onClick={()=>compare(o).catch(warn)}>对比云端</button>}
          {o.kind==='note'&&<button onClick={()=>resolve(o,true).catch(warn)}><Copy/>保留为副本</button>}
          <button className="danger" onClick={()=>resolve(o,false).catch(warn)}>放弃本机版本</button>
        </>}
      </div>
    </div>)}
  </Dialog>
}
