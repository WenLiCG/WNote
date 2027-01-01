import assert from 'node:assert/strict'
import {randomBytes} from 'node:crypto'
import test from 'node:test'
import {service} from '../test/service.mjs'

async function setup(t){
  const {origin,key,close}=await service()
  t.after(close)
  const credentials={username:'admin',password:key}
  const send=(path,method,body,headers={})=>fetch(origin+'/v2/'+path,{
    method,headers:{'Content-Type':'application/json',...headers},body:JSON.stringify(body)
  })
  const device=(login=credentials,headers)=>send('device/login','POST',{...login,name:'Windows'},headers)
  const web=(login=credentials)=>send('session','POST',login,{Origin:origin})
  async function session(login){
    const response=await web(login)
    assert.equal(response.status,200)
    const {libraryId,csrf,username}=await response.json()
    const Cookie=response.headers.getSetCookie().map(s=>s.split(';')[0]).join('; ')
    return {libraryId,username,headers:{Origin:origin,Cookie,'X-WNote-CSRF':csrf}}
  }
  return {credentials,send,device,web,session,origin}
}

test('A single owner can rotate credentials without replacing the library',async t=>{
  const {credentials,send,device,web,session,origin}=await setup(t)
  const owner=await session(),other=await session()
  assert.equal(owner.username,'admin')
  const response=await device()
  assert.equal(response.status,200)
  assert.equal(response.headers.get('Set-Cookie'),null)
  const grant=await response.json()
  const bearer={Authorization:'Bearer '+grant.token}
  const info='libraries/'+owner.libraryId+'/info'
  assert.equal(grant.libraryId,owner.libraryId)
  assert.equal((await send(info,'GET',undefined,bearer)).status,200)
  assert.equal((await device(credentials,{Origin:origin})).status,403)
  assert.equal((await device(credentials,owner.headers)).status,403)
  assert.equal((await send('pair/request','POST',{name:'Windows'})).status,410)
  assert.equal((await web({key:credentials.password})).status,422)
  const update=(data,headers=owner.headers)=>send('account','PUT',data,headers)
  const check=headers=>send('account/check','POST',{},headers)
  assert.equal((await check(bearer)).status,403)
  assert.equal((await check({...owner.headers,'X-WNote-CSRF':''})).status,403)
  assert.deepEqual(await (await check(owner.headers)).json(),{scrypt:'ok',pbkdf2:'ok'})
  const next={username:'新账户',password:' '+randomBytes(20).toString('hex')+'  '}
  const change={...next,currentPassword:credentials.password}
  assert.equal((await update(change,bearer)).status,403)
  assert.equal((await update(change,{...owner.headers,'X-WNote-CSRF':''})).status,403)
  assert.equal((await update({...change,currentPassword:'wrong'})).status,403)
  for(const password of ['📝'.repeat(10),' '.repeat(11),'x'.repeat(257)]){
    assert.equal((await update({...change,password})).status,422)
  }
  assert.equal((await update({...change,password:credentials.password})).status,422)
  assert.equal((await send(info,'GET',undefined,bearer)).status,200)
  assert.equal((await update(change)).status,200)
  const active=await send('session','GET',undefined,owner.headers)
  assert.equal((await active.json()).username,next.username)
  const devices=await send('libraries/'+owner.libraryId+'/devices','GET',undefined,owner.headers)
  assert.equal((await devices.json()).username,next.username)
  assert.equal((await send(info,'GET',undefined,other.headers)).status,401)
  assert.equal((await send(info,'GET',undefined,bearer)).status,401)
  assert.equal((await web()).status,401)
  assert.equal((await device()).status,401)
  assert.equal((await web({...next,password:next.password.trim()})).status,401)
  assert.equal((await device({...next,username:'admin'})).status,401)
  assert.equal((await session(next)).libraryId,owner.libraryId)
  const client=await (await device(next)).json()
  assert.equal(client.libraryId,owner.libraryId)
  const token={Authorization:'Bearer '+client.token}
  assert.equal((await send('device/session','DELETE',undefined,token)).status,204)
  assert.equal((await send(info,'GET',undefined,token)).status,401)
  assert.equal((await send(info,'GET',undefined,owner.headers)).status,200)
})

test('New passwords accept 11 and 256 Unicode characters on both clients',async t=>{
  const {session,send,credentials,device}=await setup(t)
  const owner=await session()
  let currentPassword=credentials.password
  for(const length of [11,256]){
    const login={username:owner.username,password:randomBytes(5).toString('hex')+'📝'.repeat(length-10)}
    const response=await send('account','PUT',{...login,currentPassword},owner.headers)
    assert.equal(response.status,200)
    assert.equal((await session(login)).libraryId,owner.libraryId)
    assert.equal((await device(login)).status,200)
    currentPassword=login.password
  }
})

test('Web and desktop share a failed login budget',async t=>{
  const {web,credentials,device}=await setup(t)
  assert.equal((await web({...credentials,username:'bad\u2028name'})).status,422)
  for(let i=0;i<8;i++){
    const login=i%2?web:device
    assert.equal((await login({...credentials,password:'incorrect'})).status,401)
  }
  assert.equal((await web()).status,429)
  assert.equal((await device()).status,429)
})

test('Two simultaneous account changes cannot both succeed',async t=>{
  const {session,send,credentials}=await setup(t)
  const {headers,libraryId}=await session()
  const candidates=['first','second'].map(username=>({username,password:randomBytes(24).toString('hex')}))
  const results=await Promise.all(candidates.map(login=>send('account','PUT',
    {...login,currentPassword:credentials.password},headers)))
  assert.equal(results.filter(r=>r.ok).length,1)
  const winner=candidates[results.findIndex(r=>r.ok)]
  assert.equal((await session(winner)).libraryId,libraryId)
})
