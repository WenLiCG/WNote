// Pass the path of the Windows test executable from cargo test --no-run.
import { spawn } from 'node:child_process'
import { service } from './service.mjs'
import assert from 'node:assert/strict'
import { once } from 'node:events'

if (!process.argv[2]) throw new Error('Pass the path of the WNote test executable')
const server = await service()
const { origin, key } = server
try {
  const login = await fetch(origin+'/v2/session', {method:'POST',headers:{Origin:origin,'Content-Type':'application/json'},body:JSON.stringify({key})})
  assert.equal(login.status,200)
  const { csrf, libraryId } = await login.json()
  const cookie = login.headers.getSetCookie().map(v=>v.split(';')[0]).join('; ')
  const child = spawn(process.argv[2], ['--ignored','--nocapture','desktop_worker_roundtrip'], {
    env:{...process.env,WNOTE_LOCAL_TEST:origin},stdio:['ignore','pipe','inherit'],windowsHide:true
  })
  let ack
  let output=''
  child.stdout.on('data',chunk=>{
    output+=chunk.toString()
    const match=output.match(/approval ([A-Z0-9]+)\r?\n/)
    if (!match || ack) return
    ack=fetch(origin+'/v2/pair/approve',{method:'POST',
      headers:{Cookie:cookie,Origin:origin,'Content-Type':'application/json','X-WNote-CSRF':csrf},
      body:JSON.stringify({libraryId,userCode:match[1]})})
  })
  const [status]=await once(child,'exit')
  console.log(output.replace(/approval .+/g,'approval [test code]'))
  assert.equal((await ack)?.status,204)
  assert.equal(status,0)
  assert.match(output,/1 passed/)
} finally { await server.close() }
