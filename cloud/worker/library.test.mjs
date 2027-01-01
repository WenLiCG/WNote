import assert from "node:assert/strict";
import {createHash,randomBytes} from "node:crypto";
import {createRequire} from "node:module";
import {fileURLToPath} from "node:url";
import test from "node:test";

const fromWrangler = createRequire(createRequire(import.meta.url).resolve("wrangler"));
// Use a short temp path on Windows. A sandbox TEMP with '#' and a long
// package name breaks workerd's local R2 adapter. Miniflare removes it on dispose.
if (process.platform==="win32" && process.env.TEMP?.includes("#"))
  process.env.TMP=process.env.TEMP=fileURLToPath(new URL(".",import.meta.url));
const {build} = fromWrangler("esbuild");
const {Miniflare,convertV4MiniflareOptions} = fromWrangler("miniflare");

const id = n=>String(n).padStart(26,"0");
const digest = value=>createHash("sha256").update(value).digest("hex");
const file = value=>({sha256:digest(value),bytes:Buffer.byteLength(value)});
const origin="https://wnote.test";

test("WNote v2 — isolated SQLite Durable Object and R2", async t=>{
  const key=randomBytes(32).toString("hex");
  const bundle=await build({
    entryPoints:["cloud/worker/index.ts"],format:"esm",bundle:true,external:["cloudflare:*","node:*"],write:false,
  });
  const mf=new Miniflare(convertV4MiniflareOptions({cf:false,workers:[{
    modules:true,script:bundle.outputFiles[0].text,compatibilityDate:"2026-12-31",compatibilityFlags:["nodejs_compat"],
    bindings:{OWNER_KEY:key},r2Buckets:["BUCKET"],durableObjects:{LIBRARY:{className:"Library",useSQLite:true}},
  }]}));
  t.after(()=>mf.dispose());
  let cookie="", csrf="", root="", epoch="", seq=0;
  async function api(path,method="GET",data=undefined,status=200,more={}) {
    const binary=Buffer.isBuffer(data);
    const response=await mf.dispatchFetch(origin+"/v2"+(path.startsWith("!")?path.slice(1):root+path),{
      method,headers:{
        Origin:origin,"Content-Type":binary?"application/octet-stream":"application/json",
        Cookie:cookie,"X-WNote-CSRF":csrf,...more,
      },
      body:binary ? data : JSON.stringify(data),
    });
    if (response.status!==status)
      assert.fail(method+" "+path+" returned "+response.status+" expected "+status+" "+await response.text());
    if (response.headers.has("Set-Cookie"))
      cookie=response.headers.getSetCookie().map(s=>s.split(";")[0]).join("; ");
    if (status===204 || status===202) return;
    if (response.headers.get("content-type")==="application/octet-stream") return Buffer.from(await response.arrayBuffer());
    return response.json();
  }
  const credentials={username:"admin",password:key};
  await api("!/session","POST",{...credentials,password:"bad"},401);
  await api("!/session","POST",credentials,403,{Origin:"https://invalid.test"});
  const session=await api("!/session","POST",credentials);
  csrf=session.csrf;
  assert.equal((await api("!/session")).csrf,csrf);
  assert.match(cookie,/__Host-wnote=/);
  const other="https://other-origin.test";
  const replay=await mf.dispatchFetch(other+"/v2/session",{headers:{Origin:other,Cookie:cookie}});
  assert.equal(replay.status,401);
  assert.equal((await replay.json()).code,"unauthorized");
  const local="http://127.0.0.1:8787";
  const dev=await mf.dispatchFetch(local+"/v2/session",{
    method:"POST",headers:{Origin:local,"Content-Type":"application/json"},body:JSON.stringify(credentials),
  });
  assert.equal(dev.status,200);
  assert.match(dev.headers.getSetCookie()[0],/^wnote=.+HttpOnly; SameSite=Strict/);
  assert.equal((await dev.json()).libraryId,session.libraryId);
  root="/libraries/"+session.libraryId;
  const info=await api("/info");
  epoch=info.epoch;
  const q="?epoch="+epoch;
  await api("/changes?epoch=old&after=0","GET",undefined,409);
  await api("/objects/check"+q,"POST",{objects:[]},403,{"X-WNote-CSRF":"invalid"});
  const base = ()=>({writeSchema:2,epoch,opId:id(++seq)});
  const save = (noteId,baseRev,state)=>({...base(),kind:"note",baseRev,noteId,state});
  const tags = (baseRev,upsert,removeIds=[])=>({...base(),kind:"tags",baseRev,state:{upsert,removeIds}});
  const commit = async (...ops)=>(await api("/commit","POST",{ops:ops.map(op=>JSON.stringify(op))})).results;
  const push = async op=>{
    const [result]=await commit(op);
    assert.equal(result.ok,true,JSON.stringify(result));
    assert.equal(result.receipt.requestHash,digest(JSON.stringify(op)));
    return result.receipt;
  };
  const upload=async (value,purpose="body")=>{
    const ref=file(value);
    const result=await api("/objects/"+ref.sha256+q+"&purpose="+purpose,"PUT",Buffer.from(value));
    assert.deepEqual(result,ref);
    return result;
  };
  const empty=await upload("");
  await upload("");
  await api("/objects/"+digest("other")+q+"&purpose=asset","PUT",Buffer.from("wrong"),422);
  const malformed=Buffer.from([0xf0,0xad]);
  await api("/objects/"+digest(malformed)+q+"&purpose=body","PUT",malformed,422);
  const invalid="![image](assets/../image)";
  await api("/objects/"+digest(invalid)+q+"&purpose=body","PUT",Buffer.from(invalid),422);
  const asset=await upload("sample","asset");
  await upload("sample","asset");
  assert.deepEqual((await api("/objects/check"+q+"&purpose=body","POST",{objects:[asset]})).missing,[asset.sha256]);
  await upload("sample");
  assert.deepEqual((await api("/objects/check"+q+"&purpose=body","POST",{objects:[asset]})).missing,[]);
  const path="assets/"+asset.sha256+".png";
  const markdown="中文\n![img][x]\n\n[x]: ./"+path+"\n\n"+'<!-- ignored -->';
  const body=await upload(markdown);
  assert.equal((await api("/objects/"+body.sha256+q)).toString(),markdown);
  const tag={id:id(401),parentId:null,name:"目录"};
  const noteId=id(100);
  const first={title:"first",body,assets:[{...asset,path}],tagIds:[tag.id],trashed:false};
  const second={title:"second",body:empty,assets:[],tagIds:[],trashed:false};
  const firstOp=save(noteId,0,first);
  await api("/commit","POST",{ops:[JSON.stringify(firstOp).replace('{"writeSchema":2','{"writeSchema":2,"writeSchema":2')]},422);
  assert.equal((await commit(firstOp))[0].problem.code,"stale_tag");
  await push(tags(0,[tag]));
  assert.equal((await commit(save(noteId,0,{...first,assets:[]})))[0].problem.code,"invalid_manifest");
  const receipt=await push(firstOp);
  assert.deepEqual(await push(firstOp),receipt);
  assert.deepEqual(await api("/receipts/"+firstOp.opId+q),receipt);
  assert.equal((await commit({...firstOp,baseRev:1}))[0].problem.code,"op_reused");
  const results=await commit(save(noteId,0,first),save(noteId,1,second),save(id(101),0,second));
  assert.deepEqual(results.map(r=>r.ok),[false,true,true]);
  assert.equal(results[0].problem.code,"stale_rev");
  const snap=await api("/snapshot"+q+"&limit=1");
  assert.equal(snap.through,4);
  assert.equal(snap.notes[0].rev,2);
  await push(save(id(101),1,first));
  const page=await api("/snapshot"+q+"&page="+snap.next);
  assert.equal(page.through,snap.through);
  assert.equal(page.notes[0].rev,1);
  await api("/snapshot"+q+"&page=invalid","GET",undefined,410);
  const restored={...save(noteId,2,{...first,title:"second",tagIds:[]}),restoreFrom:{noteId,rev:1,mode:"content"}};
  await push(restored);
  const src={noteId,rev:1,mode:"contentAndMetadata",expectedTagRev:1};
  const full={...save(noteId,3,first),restoreFrom:src};
  const forged={...save(noteId,3,second),restoreFrom:src};
  assert.equal((await commit(forged))[0].problem.code,"invalid_restore");
  await push(tags(1,[{...tag,name:"新目录"}]));
  assert.equal((await commit(full))[0].problem.code,"stale_tag");
  await push({...full,opId:id(++seq),restoreFrom:{...src,expectedTagRev:2}});
  const detail=await api("/notes/"+noteId+"/versions/1"+q);
  assert.deepEqual(detail.atRevision,[{id:tag.id,path:tag.name}]);
  assert.equal(detail.restorable,true);
  const history=await api("/history/"+noteId+q+"&limit=2");
  assert.deepEqual(history.events.map(e=>e.rev),[4,3]);
  assert.deepEqual((await api("/history/"+noteId+q+"&page="+history.next)).events.map(e=>e.rev),[2,1]);
  const changes=await api("/changes"+q+"&after=4&limit=2");
  assert.equal(changes.more,true);
  assert.equal(changes.cursor,6);
  await push(tags(2,[],[tag.id]));
  assert.equal((await commit(tags(3,[tag])))[0].problem.code,"stale_tag");
  const tail=await api("/changes"+q+"&after=6&through="+changes.through);
  assert.equal(tail.cursor,8);
  assert.equal(tail.more,false);
  await api("/changes"+q+"&after=99","GET",undefined,409);
  const desktop=await mf.dispatchFetch(origin+"/v2/device/login",{
    method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify({...credentials,name:"Windows"}),
  });
  assert.equal(desktop.status,200);
  const device=await desktop.json();
  assert.equal(device.libraryId,session.libraryId);
  const auth={Cookie:"",Authorization:"Bearer "+device.token};
  assert.equal((await api("/info","GET",undefined,200,auth)).head,9);
  const pending=await upload("private uncommitted object");
  await api("/objects/"+pending.sha256+q,"GET",undefined,404,auth);
  await api("/info","GET",undefined,403,{Authorization:auth.Authorization});
  const copied={...save(id(102),0,{...first,tagIds:[]}),restoreFrom:{noteId,rev:1,mode:"copy"}};
  const pairedResult=await api("/commit","POST",{ops:[JSON.stringify(copied)]},200,auth);
  assert.equal(pairedResult.results[0].receipt.rev,1);
  assert.equal((await api("/notes/"+id(102)+"/versions/1"+q)).version.action,"copy");
  await api("/devices","GET",undefined,403,auth);
  await api("/receipts/"+firstOp.opId+q,"GET",undefined,404,auth);
  await api("/devices/"+device.deviceId,"DELETE",undefined,204);
  await api("/info","GET",undefined,401,auth);
  await api("/history/"+noteId+q,"GET",undefined,401,auth);
  await api("/objects/"+body.sha256+q,"GET",undefined,401,auth);
  await api("/commit","POST",{ops:[JSON.stringify(copied)]},401,auth);
  await api("!/session","DELETE",undefined,204);
  await api("/info","GET",undefined,401);
});
