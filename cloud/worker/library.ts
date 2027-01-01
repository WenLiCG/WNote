import { DurableObject } from "cloudflare:workers";
import { scrypt } from "node:crypto";
import { Failure, check, encoder, fail, fields, hex, id, isHash, isId, notFound, validName } from "./protocol";
import { Store, ManifestMismatch, numberParam, randomSecret, type Actor, type Operation, type Registration } from "./store";

export interface Env {
  LIBRARY: DurableObjectNamespace<Library>;
  ASSETS: Fetcher;
  BUCKET: R2Bucket;
  OWNER_KEY: string;
  PUBLIC_ORIGIN?: string;
  READ_ONLY?: string;
}
export interface Call {
  verb: string;
  path: string;
  query: Record<string,string>;
  ip: string;
  owner: string;
  token: string;
  web: boolean;
  body?: unknown;
  batch?: Operation[];
  registration?: Registration;
  abandonLease?: string;
  bytes?: number;
}
export type Reply = {status:number; data?:unknown; recheck?:{key:string;sha256:string;bytes:number}};
const ok = (data:unknown):Reply => ({status:200,data});
const empty: Reply = {status:204};
const minute = 60_000;
export const sessionSeconds = 12 * 3600;
type Device = {id:string;label:string;expires:number};
// Unprefixed salts belong to existing PBKDF2 accounts. Never reinterpret them.
const saltPrefix="scrypt-v1:";
async function derive(attempt:string,salt:string):Promise<string> {
  if (salt.startsWith(saltPrefix)) {
    return new Promise((resolve,reject)=>scrypt(attempt,salt,32,{N:16384,r:8,p:5},(error,bytes)=>{
      if (error) reject(error);
      else resolve(bytes.toString("hex"));
    }));
  }
  const key=await crypto.subtle.importKey("raw",encoder.encode(attempt),"PBKDF2",false,["deriveBits"]);
  return hex(await crypto.subtle.deriveBits({name:"PBKDF2",hash:"SHA-256",iterations:600_000,
    salt:encoder.encode(salt)},key,256));
}
function ownerOnly(actor:Actor) {
  if (!actor.owner) fail(403,"owner_only","仅限网页所有者操作");
}

export class Library extends DurableObject<Env> {
  private readonly store: Store;
  private activeLogins=0;
  constructor(ctx: DurableObjectState, env:Env) {
    super(ctx,env);
    this.store = new Store(ctx.storage);
  }
  private authenticate(c: Call): Actor {
    const actor = this.store.one<Device>(c.web ?
      "SELECT actor id,'Web' label,expires FROM sessions WHERE token=? AND owner=? AND expires>?" :
      "SELECT id,name label,expires FROM devices WHERE token=? AND owner=? AND expires>?",
      c.token,c.owner,Date.now());
    if (!actor) fail(401,"unauthorized","授权已失效，请重新登录");
    return {...actor,owner:c.web};
  }
  private account(owner:string) {
    // Keep the original library and device tokens. Rotating the deployment
    // secret starts a new owner scope with fresh bootstrap credentials.
    return this.store.one<{username:string;salt:string;digest:string}>(
      "SELECT username,salt,digest FROM account WHERE k=1 AND owner=?",owner);
  }
  private async access(c:Call):Promise<Reply> {
    if (this.activeLogins>=2) fail(429,"rate_limited","登录繁忙，请稍后重试",{retryable:true});
    this.activeLogins++;
    try { return await this.verifyLogin(c); }
    finally { this.activeLogins--; }
  }
  private async verifyLogin(c:Call):Promise<Reply> {
    const {sql,meta}=this.store;
    const device=c.path==="/v2/device/login", change=c.path==="/v2/account";
    const body=c.body;
    if (change) ownerOnly(this.authenticate(c));
    fields(body,["username","attempt","initial",...(change?["replacement","reused"]:device?["name","token"]:["session","actor"])]);
    check(validName(body.username,64) && isHash(body.attempt) && typeof body.initial==="boolean");
    const username=body.username;
    const account=this.account(c.owner);
    // Share the failure budget across both clients and count in-flight work.
    // Charge before the expensive derivation, outside any rollback on failure.
    const now=Date.now(), bucket=c.ip+":login";
    const limit=()=>fail(429,"rate_limited","登录尝试过多，请稍后重试",{retryable:true});
    const total=this.store.one<{hits:number}>("SELECT hits FROM rates WHERE ip='global' AND window>?",now-minute);
    if (total && total.hits>=32) limit();
    // Anchor each minute at its first attempt. An arbitrary wall-clock minute
    // boundary must not reset both budgets in the middle of a burst.
    const charge=(key:string)=>sql.exec<{hits:number;window:number}>(
      "INSERT INTO rates VALUES(?,?,1) ON CONFLICT(ip) DO UPDATE SET " +
      "window=CASE WHEN window<=? THEN excluded.window ELSE window END,"+
      "hits=CASE WHEN window<=? THEN 1 ELSE hits+1 END RETURNING hits,window",
      key,now,now-minute,now-minute).one();
    const {hits,window}=charge(bucket);
    if (hits>8) limit();
    if (charge("global").hits===1) sql.exec("DELETE FROM rates WHERE window<=?",now-minute);
    const verified=account ? crypto.subtle.timingSafeEqual(
      encoder.encode(account.digest),encoder.encode(await derive(body.attempt,account.salt))
    ) : body.initial;
    if (!verified || !change && username!==(account?.username ?? "admin")) {
      if (change) fail(403,"invalid_password","当前密码不正确");
      fail(401,"unauthorized","账户或密码不正确");
    }
    const salt=change?saltPrefix+randomSecret():"";
    let digest="";
    if (change) {
      check(isHash(body.replacement) && typeof body.reused==="boolean");
      check(!body.reused,"password_reused","请使用与当前密码和初始密码不同的新密码");
      digest=await derive(body.replacement,salt);
    }
    return this.ctx.storage.transactionSync(()=>{
      // A password change or logout may have finished during PBKDF2.
      if (this.account(c.owner)?.salt!==account?.salt) fail(401,"unauthorized","账户已修改，请重新登录");
      sql.exec("DELETE FROM rates WHERE ip=? AND window=?",bucket,window);
      if (change) {
        ownerOnly(this.authenticate(c));
        sql.exec("INSERT OR REPLACE INTO account VALUES(1,?,?,?,?)",c.owner,username,salt,digest);
        sql.exec("DELETE FROM sessions WHERE token<>?",c.token);
        sql.exec("UPDATE devices SET token=NULL,expires=0 WHERE token IS NOT NULL");
        return ok({username});
      }
      sql.exec("UPDATE devices SET token=NULL,expires=0 WHERE owner!=? AND token IS NOT NULL",c.owner);
      if (device) {
        check(validName(body.name,80) && isHash(body.token));
        const deviceId=id(), expiresAt=now+180*24*3600_000;
        sql.exec("INSERT INTO devices VALUES (?,?,?,?,?)",deviceId,body.name,body.token,expiresAt,c.owner);
        return ok({libraryId:meta.library,deviceId,expiresAt});
      }
      check(isHash(body.actor) && isHash(body.session));
      const expiresAt=now+sessionSeconds*1000;
      sql.exec("DELETE FROM sessions WHERE expires<=? OR actor=? OR owner!=?",now,body.actor,c.owner);
      sql.exec("INSERT INTO sessions VALUES(?,?,?,?)",body.session,body.actor,expiresAt,c.owner);
      return ok({libraryId:meta.library,expiresAt,username});
    });
  }
  private dispatch(c: Call): Reply {
    const {store} = this, {meta,sql} = store;
    const {verb,path,query:q} = c;
    const now = Date.now(), writable = this.env.READ_ONLY !== "true";
    const actor=this.authenticate(c);
    if (path==="/v2/session") {
      ownerOnly(actor);
      if (verb==="GET") return ok({libraryId:meta.library,expiresAt:actor.expires,username:this.account(c.owner)?.username ?? "admin"});
      if (verb==="DELETE") {
        sql.exec("DELETE FROM sessions WHERE token=?",c.token);
        return empty;
      }
    }
    if (verb==="DELETE" && path==="/v2/device/session" && !actor.owner) {
      sql.exec("UPDATE devices SET token=NULL,expires=0 WHERE token=?",c.token);
      return empty;
    }
    const prefix="/v2/libraries/"+meta.library+"/";
    if (!path.startsWith(prefix)) notFound();
    const route=path.slice(prefix.length);
    const [resource,arg,sub,rev] = route.split("/");
    if (route==="info" && verb==="GET") return ok(store.info(writable));
    if (resource==="devices") {
      ownerOnly(actor);
      if (verb==="GET" && route==="devices") {
        const devices=sql.exec("SELECT id,name,CASE WHEN expires>? AND token IS NOT NULL AND owner=? THEN 'active' ELSE 'revoked' END status " +
          "FROM devices ORDER BY status, id DESC LIMIT 2000",now,c.owner).toArray();
        return ok({username:this.account(c.owner)?.username ?? "admin",devices});
      }
      if (verb==="DELETE" && isId(arg) && route==="devices/"+arg) {
        if (!sql.exec("UPDATE devices SET token=NULL,expires=0 WHERE id=?",arg).rowsWritten) notFound();
        return empty;
      }
    }
    if (verb==="POST" && route==="commit") {
      check(c.batch && c.batch.length);
      let recheck: Reply["recheck"];
      const results = c.batch.map(item => {
        try {
          const receipt = this.ctx.storage.transactionSync(()=> store.commit(this.authenticate(c),item,writable));
          return {ok:true,receipt};
        } catch (error) {
          if (!(error instanceof Failure) || error.status===401) throw error;
          if (error instanceof ManifestMismatch && c.batch?.length===1 && !item.recheckedPaths) {
            recheck={key:meta.dataset+"/"+error.body.sha256,...error.body};
          }
          return {ok:false,opId:item.opId,problem:error.problem};
        }
      });
      return {status:200,data:{results},recheck};
    }
    store.checkEpoch(q.epoch);
    if (verb==="GET") {
      if (route==="snapshot" || route==="changes") return ok(store.page(route,q));
      if (route==="history/"+arg && (isId(arg) || arg==="tags")) return ok(store.page("history",q,arg));
      if (route==="receipts/"+arg && isId(arg)) return ok(store.receipt(arg,actor) ?? notFound());
      if (resource==="notes" && isId(arg) && sub==="versions" && route.split("/").length===4)
        return ok(store.detail(arg,numberParam(rev,1),writable));
    }
    if (verb==="POST" && route==="objects/check") {
      check(!q.purpose || q.purpose==="body" || q.purpose==="asset");
      return ok(store.missing(c.body,actor,q.purpose==="body"));
    }
    if (route==="objects/"+arg && isHash(arg)) {
      if (verb==="GET") {
        const row=store.object(arg,actor) ?? notFound();
        return ok({key:meta.dataset+"/"+arg,bytes:row.bytes});
      }
      if (verb==="PUT") {
        if (c.abandonLease) {
          sql.exec("DELETE FROM leases WHERE id=? AND hash=? AND actor=?",c.abandonLease,arg,actor.id);
          return empty;
        }
        if (!writable) fail(409,"read_only","库已暂停写入");
        if (!c.registration) return ok(store.beginUpload(arg,actor,c.bytes!));
        return ok(this.ctx.storage.transactionSync(()=>store.register(arg,this.authenticate(c),c.registration!)));
      }
    }
    return notFound();
  }
  async execute(c: Call): Promise<string> {
    try {
      if (c.path==="/v2/account/check" && c.verb==="POST") {
        ownerOnly(this.authenticate(c));
        // A local runtime may implement algorithms that the deployed plan limits.
        // Probe only random inputs. Never read or replace the stored credential.
        const probe=async(prefix:string)=>{
          try { return isHash(await derive(randomSecret(),prefix+randomSecret())) ? "ok" : "invalid"; }
          catch (e) {
            if (e instanceof Error && /iteration counts above/i.test(e.message)) return "iteration_limit";
            return e instanceof RangeError ? "parameter_limit" : "unavailable";
          }
        };
        return JSON.stringify(ok({scrypt:await probe(saltPrefix),pbkdf2:await probe("")}));
      }
      const access=c.verb==="POST" && (c.path==="/v2/session" || c.path==="/v2/device/login")
        || c.verb==="PUT" && c.path==="/v2/account";
      return JSON.stringify(access ? await this.access(c) : this.dispatch(c));
    }
    catch (error) {
      if (error instanceof Failure) return JSON.stringify({status:error.status,data:error.problem});
      throw error;
    }
  }
}
