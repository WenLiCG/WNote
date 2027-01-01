import { type Call, type Env, type Reply, sessionSeconds } from "./library";
import { type Operation, randomSecret } from "./store";
import { assetPaths } from "./markdown";
import {
  check, encoder, fail, Failure, fields, hex, isHash, isId, maxAsset, maxBody, MiB, passwordRange,
  size, strictJson, validName, validNewPassword,
} from "./protocol";

export {Library} from "./library";

async function hash(value: string | Uint8Array) {
  const bytes = typeof value === "string" ? encoder.encode(value) : value;
  return hex(await crypto.subtle.digest("SHA-256",bytes));
}
function same(a: string,b: string) {
  const x = encoder.encode(a), y = encoder.encode(b);
  return x.length===y.length && crypto.subtle.timingSafeEqual(x,y);
}
// Keep plaintext passwords on the HTTPS request boundary. Only a keyed
// pre-hash crosses the internal RPC. The DO salts and stretches it on change.
async function credentials(env:Env, body:unknown, change:boolean, device:boolean) {
  fields(body,["username","password",...(change?["currentPassword"]:device?["name"]:[])]);
  const username=typeof body.username==="string" ? body.username.trim() : "";
  check(validName(username,64) && !/[\u2028\u2029]/u.test(username),
    "invalid_username","请输入 1 到 64 个字符的单行账户名");
  if (device) check(validName(body.name,80));
  const key=await crypto.subtle.importKey("raw",encoder.encode(env.OWNER_KEY),{name:"HMAC",hash:"SHA-256"},false,["sign"]);
  const proof=async(value:unknown)=>{
    check(typeof value==="string" && !/[\p{Cs}\r\n\0]/u.test(value));
    return hex(await crypto.subtle.sign("HMAC",key,encoder.encode("wnote-password-v1:"+value)));
  };
  const current=change ? body.currentPassword : body.password;
  const attempt=await proof(current);
  const initial=same(attempt,await proof(env.OWNER_KEY));
  if (!change) return {username,attempt,initial,...(device?{name:body.name}:{})};
  const next=body.password;
  check(validNewPassword(next),"invalid_password","新密码须为 "+passwordRange+"，请避免重复字符或常见弱密码");
  return {username,attempt,initial,replacement:await proof(next),reused:next===current || next===env.OWNER_KEY};
}
function respond(reply: Reply, cookies: string[] = []) {
  const headers = new Headers({
    "Cache-Control":"private, no-store",
    "X-Content-Type-Options":"nosniff",
    "Cross-Origin-Resource-Policy":"same-origin",
    "Content-Security-Policy":"default-src 'none'; frame-ancestors 'none'; sandbox",
    "Referrer-Policy":"no-referrer",
  });
  for (const cookie of cookies) headers.append("Set-Cookie",cookie);
  if (reply.status===429) headers.set("Retry-After","5");
  const init = {status:reply.status,headers};
  if (reply.data === undefined) return new Response(null,init);
  if (reply.data instanceof ReadableStream) {
    headers.set("Content-Type","application/octet-stream");
    headers.set("Content-Disposition","attachment");
    return new Response(reply.data,init);
  }
  return Response.json(reply.data,init);
}
function decode(bytes: Uint8Array, preserveBOM=false) {
  try { return new TextDecoder("utf-8",{fatal:true,ignoreBOM:preserveBOM}).decode(bytes); }
  catch { fail(422,"invalid_utf8","正文或 JSON 必须使用 UTF-8"); }
}
async function readJson(req: Request, limit = 16384) {
  if (!/^application\/json(?:\s*;|$)/i.test(req.headers.get("content-type") ?? ""))
    fail(415,"invalid_type","需要 application/json");
  const capacity = Number(req.headers.get("content-length") ?? limit);
  size(Number.isSafeInteger(capacity) && capacity>=0 && capacity<=limit);
  check(req.body);
  const buffer = new Uint8Array(capacity);
  let offset = 0;
  for await (const chunk of req.body) {
    size(offset+chunk.byteLength<=capacity);
    buffer.set(chunk,offset);
    offset += chunk.byteLength;
  }
  check(!req.headers.has("content-length") || offset===capacity);
  return strictJson(decode(buffer.subarray(0,offset)));
}
async function batch(req:Request):Promise<Operation[]> {
  const body = await readJson(req,MiB);
  fields(body,["ops"]);
  check(Array.isArray(body.ops) && body.ops.length >= 1 && body.ops.length <= 50);
  const wires = body.ops;
  return Promise.all(wires.map(async (wire):Promise<Operation>=>{
    check(typeof wire==="string");
    const bytes=encoder.encode(wire);
    const data = strictJson(wire);
    // Without an unambiguous opId we cannot form a Rejected entry. Refuse
    // malformed envelopes before any sibling writes reach durable storage.
    check(data && typeof data==="object" && "opId" in data && isId(data.opId));
    check(wires.length===1 || !("kind" in data) || data.kind!=="tags","tree_alone","树操作必须单独提交");
    const item: Operation = {opId:data.opId,hash:await hash(bytes),data};
    if (bytes.length>256*1024) {
      item.error={code:"too_large",message:"单个操作超过 256 KiB"};
      item.data=null;
    }
    return item;
  }));
}
function checkStored(object:R2Object|null, sha:string, bytes:number):asserts object is R2Object {
  if (!object || object.size!==bytes || !object.checksums.sha256 || hex(object.checksums.sha256)!==sha)
    fail(409,"missing_object","云端对象缺失或校验失败，请保留原件");
}
type Stub = {execute(c:Call):Promise<Reply>};

async function transfer(req: Request, env: Env, stub: Stub, c: Call, sha: string): Promise<Response> {
  const body = c.query.purpose==="body";
  if (req.method==="PUT") {
    check(body || c.query.purpose==="asset");
    const length=req.headers.get("content-length");
    if (length===null && req.body) fail(411,"length_required","上传需要 Content-Length");
    const bytes=Number(length ?? 0);
    size(Number.isSafeInteger(bytes) && bytes>=0 && bytes<=(body ? maxBody : maxAsset));
    c.bytes=bytes;
  }
  const ticket = await stub.execute(c);
  if (ticket.status!==200) return respond(ticket);
  const {key,lease,bytes} = ticket.data as {key:string;lease:string;bytes:number};
  if (req.method==="GET") {
    const object=await env.BUCKET.get(key);
    checkStored(object,sha,bytes);
    return respond({status:200,data:object!.body});
  }
  let registered = false;
  try {
    const registration = await storeUpload(req,env,key,lease,sha,c.bytes!,body);
    const reply = await stub.execute({...c,registration});
    registered = reply.status===200;
    return respond(reply);
  } finally {
    // Failed transfers must not count as in-flight uploads for 15 minutes.
    // If the DO is unavailable, let the lease expire and keep the original error.
    if (!registered) await stub.execute({...c,abandonLease:lease}).catch(()=>{});
  }
}
async function storeUpload(req:Request, env:Env, key:string, lease:string, sha:string, length:number, body:boolean) {
  const registration:NonNullable<Call["registration"]> = {lease,bytes:length};
  let content: Uint8Array | ReadableStream = req.body ?? new Uint8Array(0);
  if (body) {
    const bytes = new Uint8Array(await req.arrayBuffer());
    check(bytes.length===length && await hash(bytes)===sha,"invalid_manifest","正文摘要或长度不符");
    const text = decode(bytes,true);
    check(!text.includes("\0"),"invalid_text","正文含空字符，无法作为文本打开");
    try { registration.paths=assetPaths(text,()=>{registration.ordinary=true;}); }
    catch { fail(422,"invalid_path","正文中含无效的本地附件链接"); }
    check(registration.paths.length<=512,"invalid_manifest","正文引用的附件数过多");
    const end = (text.codePointAt(511) ?? 0) > 0xffff ? 513 : 512;
    registration.excerpt=[...text.slice(0,end).replace(/\s+/g," ").trim()].slice(0,120).join("");
    content=bytes;
  }
  // Attachments stream directly to R2 with native checksum validation. On
  // retries the old object stays immutable and the submitted bytes are checked.
  const present=await env.BUCKET.head(key);
  if (present) {
    checkStored(present,sha,length);
    if (!body) {
      const digest = new crypto.DigestStream("SHA-256");
      if (req.body) await req.body.pipeTo(digest);
      else await digest.close();
      check(hex(await digest.digest)===sha,"invalid_manifest","附件摘要不符");
    }
  } else {
    let stored:R2Object|null;
    try {
      stored=await env.BUCKET.put(key,content,{onlyIf:{etagDoesNotMatch:"*"},sha256:sha});
    } catch (error) {
      if (error instanceof Error && /checksum|BadDigest|digest mismatch/i.test(error.message))
        fail(422,"invalid_manifest","对象摘要不符");
      throw error;
    }
    checkStored(stored ?? await env.BUCKET.head(key),sha,length);
  }
  return registration;
}
async function api(req:Request, env:Env, url:URL):Promise<Response> {
  const verb=req.method, path=url.pathname;
  const local=url.protocol==="http:" && ["localhost","127.0.0.1","[::1]"].includes(url.hostname);
  if (!local && url.protocol!=="https:") fail(403,"https_required","请使用 HTTPS");
  if (env.PUBLIC_ORIGIN && env.PUBLIC_ORIGIN.trim().replace(/\/$/,"")!==url.origin)
    fail(403,"invalid_origin","请使用此笔记库配置的服务地址");
  if (!env.OWNER_KEY || env.OWNER_KEY.length<32) fail(503,"not_configured","请先配置至少 32 个字符的 OWNER_KEY");
  const prefix=local ? "" : "__Host-";
  const attributes="; HttpOnly; SameSite=Strict; Path=/" + (local ? "" : "; Secure");
  const cookie=(name:string,value:string,seconds:number)=>prefix+name+"="+value+"; Max-Age="+seconds+attributes;
  const cookies=(req.headers.get("Cookie") ?? "").split(";").map(part=>part.trim());
  const getCookie=(name:string)=>cookies.find(c=>c.startsWith(prefix+name+"="))?.slice((prefix+name+"=").length);
  const session=getCookie("wnote"), browser=getCookie("wnote-browser");
  const auth=req.headers.get("Authorization");
  const hasOrigin=req.headers.has("Origin"), sameOrigin=req.headers.get("Origin")===url.origin;
  if (hasOrigin && !sameOrigin) fail(403,"invalid_origin","请求来源无效");
  if (auth && session) fail(403,"mixed_credentials","不能混用设备和网页凭据");
  const login=verb==="POST" && path==="/v2/session";
  const sessionScope="session:"+url.origin+":";
  const device=verb==="POST" && path==="/v2/device/login";
  const change=verb==="PUT" && path==="/v2/account";
  if (path.startsWith("/v2/pair/")) fail(410,"upgrade_required","请更新 WNote 后使用账户和密码登录");
  if (login || change || device) check(!url.search);
  let csrf="";
  if (login) {
    if (!sameOrigin || auth) fail(403,"invalid_origin","请从本站登录");
  } else if (device) {
    if (hasOrigin || auth || session || req.headers.has("Sec-Fetch-Site"))
      fail(403,"invalid_origin","请从桌面客户端登录");
  } else {
    if (auth) {
      if (!/^Bearer [a-f0-9]{64}$/.test(auth)) fail(401,"unauthorized","设备凭据无效");
    } else {
      if (!isHash(session)) fail(401,"unauthorized","请先登录");
      csrf=await hash("csrf:"+session);
      if (verb!=="GET" && (!sameOrigin || !same(csrf,req.headers.get("X-WNote-CSRF") ?? "")))
        fail(403,"csrf","请刷新网页会话");
    }
  }
  const query:Record<string,string>={};
  for (const [name,value] of url.searchParams) {
    check(!Object.hasOwn(query,name) && /^[a-z]+$/.test(name) && value.length<=2048);
    query[name]=value;
  }
  const c: Call = {
    verb,path,query,web:!auth,
    token:await hash(auth ? "device:"+auth.slice(7) : sessionScope+(session ?? "")),
    ip:await hash("source:"+loginSource(req.headers.get("CF-Connecting-IP"))),
    owner:await hash("owner:"+env.OWNER_KEY),
  };
  const library=env.LIBRARY.getByName("personal-v2");
  const stub: Stub={execute:async call=>JSON.parse(await library.execute(call))};
  if (login || device) {
    const attempt=await credentials(env,await readJson(req),false,device);
    const secret=randomSecret(), client=isHash(browser) ? browser : randomSecret();
    if (device) {
      c.body={...attempt,token:await hash("device:"+secret)};
      const reply=await stub.execute(c);
      return reply.status===200 ? respond({status:200,data:{...(reply.data as object),token:secret}}) : respond(reply);
    }
    c.body={
      ...attempt,
      actor:await hash("browser:"+url.origin+":"+client),
      session:await hash(sessionScope+secret),
    };
    const reply=await stub.execute(c);
    if (reply.status!==200) return respond(reply);
    return respond({status:200,data:{...(reply.data as object),csrf:await hash("csrf:"+secret)}},[
      cookie("wnote",secret,sessionSeconds),cookie("wnote-browser",client,365*24*3600),
    ]);
  }
  if (change) {
    if (auth) fail(403,"owner_only","请从网页登录后修改账户");
    c.body=await credentials(env,await readJson(req),true,false);
    return respond(await stub.execute(c));
  }
  const object=/^\/v2\/libraries\/[^/]+\/objects\/([a-f0-9]{64})$/.exec(path);
  if (object && (verb==="PUT" || verb==="GET")) return transfer(req,env,stub,c,object[1]!);
  if (verb==="POST") {
    if (path.endsWith("/commit")) c.batch=await batch(req);
    else c.body=await readJson(req,64*1024);
  }
  const reply=await stub.execute(c);
  // Old uploads can have paths calculated by a different Markdown parser.
  // Re-read at most one verified object, then retry the original transaction
  // once with server-calculated paths. Never change older versions in place.
  if (reply.recheck && c.batch?.length===1) {
    const {key,sha256,bytes}=reply.recheck;
    const object=await env.BUCKET.get(key);
    checkStored(object,sha256,bytes);
    const text=decode(new Uint8Array(await object.arrayBuffer()),true);
    let recheckedPaths:string[];
    let ordinary=false;
    try { recheckedPaths=assetPaths(text,()=>{ordinary=true;}); }
    catch { return respond(reply); }
    if (recheckedPaths.length<=512) {
      return respond(await stub.execute({...c,batch:[{...c.batch[0]!,recheckedPaths,ordinary}]}));
    }
  }
  if (path==="/v2/session") {
    if (verb==="GET" && reply.status===200) return respond({status:200,data:{...(reply.data as object),csrf}});
    if (verb==="DELETE" && reply.status===204) return respond(reply,[cookie("wnote","",0)]);
  }
  return respond(reply);
}

// CF supplies the client address. Normalize compressed and expanded IPv6
// before grouping privacy addresses, without retaining raw IPs in storage.
function loginSource(ip:string|null) {
  if (!ip?.includes(":")) return ip || "local";
  try {
    const host=new URL("http://["+ip+"]/").hostname.slice(1,-1);
    const [front,back]=host.split("::");
    const left=front ? front.split(":") : [], right=back ? back.split(":") : [];
    const words=[...left,...Array(8-left.length-right.length).fill("0"),...right];
    if (words.slice(0,6).join(":")==="0:0:0:0:0:ffff") {
      const n=parseInt(words[6]+words[7].padStart(4,"0"),16);
      return [n>>>24,n>>>16&255,n>>>8&255,n&255].join(".");
    }
    return words.slice(0,4).join(":")+"::/64";
  } catch { return "local"; }
}

export default {
  async fetch(req:Request,env:Env):Promise<Response> {
    const url=new URL(req.url);
    if (!url.pathname.startsWith("/v2/")) return env.ASSETS.fetch(req);
    try { return await api(req,env,url); }
    catch (error) {
      if (error instanceof Failure) return respond({status:error.status,data:error.problem});
      // Keep request bodies, credentials, paths and runtime exception details out of logs.
      const category=error instanceof TypeError ? "type" : error instanceof RangeError ? "range"
        : error instanceof SyntaxError ? "syntax" : error instanceof DOMException ? "runtime" : "internal";
      console.error(JSON.stringify({event:"sync_failed",method:req.method,category}));
      return respond({status:503,data:{code:"unavailable",message:"服务暂时不可用，请保留原操作后重试",retryable:true}});
    }
  },
} satisfies ExportedHandler<Env>;
