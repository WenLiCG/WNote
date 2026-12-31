import { DurableObject } from "cloudflare:workers";
import { Failure, check, fail, fields, isHash, isId, notFound, validName } from "./protocol";
import { Store, ManifestMismatch, numberParam, id, randomSecret, type Actor, type Operation, type Registration } from "./store";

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
type Pairing = {id:string;name:string;approved:number;last_poll:number};
function ownerOnly(actor:Actor) {
  if (!actor.owner) fail(403,"owner_only","仅限网页所有者操作");
}
function slow() { fail(429,"rate_limited","请求太频繁，请稍后重试",{retryable:true}); }

export class Library extends DurableObject<Env> {
  private readonly store: Store;
  constructor(ctx: DurableObjectState, env:Env) {
    super(ctx,env);
    this.store = new Store(ctx.storage);
  }
  private authenticate(c: Call): Actor {
    const actor = this.store.one<Device>(c.web ?
      "SELECT actor id,'Web' label,expires FROM sessions WHERE token=? AND owner=? AND expires>?" :
      "SELECT id,name label,expires FROM devices WHERE token=? AND owner=? AND expires>?",
      c.token,c.owner,Date.now());
    if (!actor) fail(401,"unauthorized","请重新登录或配对");
    return {...actor,owner:c.web};
  }
  private rate(c:Call, max:number) {
    const key = c.ip + c.path;
    const window = Math.floor(Date.now()/minute);
    const row = this.store.sql.exec<{hits:number}>(
      "INSERT INTO rates VALUES(?,?,1) ON CONFLICT(ip) DO UPDATE SET " +
      "window=excluded.window,hits=CASE WHEN window=excluded.window THEN hits+1 ELSE 1 END RETURNING hits",
      key,window).one();
    if (row.hits>max) slow();
    if (row.hits===1) this.store.sql.exec("DELETE FROM rates WHERE window<?",window-2);
  }
  private login(c:Call):Reply {
    const body = c.body;
    fields(body,["verified","actor","session"]);
    if (!body.verified) {
      this.rate(c,8);
      fail(401,"unauthorized","登录密钥无效");
    }
    check(isHash(body.actor) && isHash(body.session));
    const now=Date.now(), expiresAt = now + sessionSeconds*1000;
    this.store.sql.exec("DELETE FROM sessions WHERE expires<=? OR actor=? OR owner!=?",now,body.actor,c.owner);
    this.store.sql.exec("UPDATE devices SET token=NULL,expires=0 WHERE owner!=? AND token IS NOT NULL",c.owner);
    this.store.sql.exec("DELETE FROM pairing WHERE owner!=? OR expires<=?",c.owner,now);
    this.store.sql.exec("INSERT INTO sessions VALUES(?,?,?,?)",body.session,body.actor,expiresAt,c.owner);
    return ok({libraryId:this.store.meta.library,expiresAt});
  }
  private pair(c:Call):Reply {
    const {sql,meta} = this.store;
    const now = Date.now(), body = c.body;
    if (c.path === "/v2/pair/request") {
      this.rate(c,6);
      fields(body,["name","secret"]);
      check(validName(body.name,80) && isHash(body.secret));
      sql.exec("DELETE FROM pairing WHERE expires<=? OR owner!=?",now,c.owner);
      if (sql.exec<{n:number}>("SELECT count(*) n FROM pairing").one().n >= 100) slow();
      const pairId=id(), userCode=randomSecret().slice(0,10).toUpperCase(), expiresAt=now+5*minute;
      sql.exec("INSERT INTO pairing(id,code,name,secret,expires,owner) VALUES (?,?,?,?,?,?)",
        pairId,userCode,body.name,body.secret,expiresAt,c.owner);
      return ok({pairId,userCode,expiresAt,intervalSec:2});
    }
    this.rate(c,60);
    fields(body,["secret","token"]);
    check(isHash(body.secret) && isHash(body.token));
    const secret = body.secret, token = body.token;
    return this.ctx.storage.transactionSync(()=>{
      const pair = this.store.one<Pairing>("SELECT * FROM pairing WHERE secret=? AND owner=? AND expires>?",secret,c.owner,now);
      if (!pair) fail(410,"pair_expired","配对申请已失效，请重新申请");
      if (pair.last_poll+2000 > now) slow();
      if (!pair.approved) {
        sql.exec("UPDATE pairing SET last_poll=? WHERE id=?",now,pair.id);
        return {status:202};
      }
      const deviceId = id(), expiresAt = now + 180*24*3600_000;
      sql.exec("DELETE FROM pairing WHERE id=?",pair.id);
      sql.exec("INSERT INTO devices VALUES (?,?,?,?,?)",deviceId,pair.name,token,expiresAt,c.owner);
      return ok({libraryId:meta.library,deviceId,expiresAt});
    });
  }
  private dispatch(c: Call): Reply {
    const {store} = this, {meta,sql} = store;
    const {verb,path,query:q} = c;
    const now = Date.now(), writable = this.env.READ_ONLY !== "true";
    if (verb==="POST" && path==="/v2/session") return this.login(c);
    if (verb==="POST" && (path==="/v2/pair/request" || path==="/v2/pair/poll")) return this.pair(c);
    const actor=this.authenticate(c);
    if (path==="/v2/session") {
      ownerOnly(actor);
      if (verb==="GET") return ok({libraryId:meta.library,expiresAt:actor.expires});
      if (verb==="DELETE") {
        sql.exec("DELETE FROM sessions WHERE token=?",c.token);
        return empty;
      }
    }
    if (verb==="GET" && path==="/v2/pair/pending") {
      ownerOnly(actor);
      return ok({pending:sql.exec("SELECT id pairId,code userCode,name,expires expiresAt FROM pairing " +
        "WHERE owner=? AND approved=0 AND expires>? ORDER BY expires",c.owner,now).toArray()});
    }
    if (verb==="POST" && path==="/v2/pair/approve") {
      ownerOnly(actor);
      const body=c.body;
      fields(body,["userCode","libraryId"]);
      check(typeof body.userCode==="string" && body.libraryId===meta.library);
      const code=body.userCode.replace(/[ -]/g,"").toUpperCase();
      const approved=sql.exec("UPDATE pairing SET approved=1 WHERE code=? AND owner=? AND expires>? AND approved=0",code,c.owner,now);
      if (!approved.rowsWritten) fail(410,"pair_expired","未找到有效的配对申请");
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
        return ok({devices:sql.exec("SELECT id,name,CASE WHEN expires>? AND token IS NOT NULL AND owner=? THEN 'active' ELSE 'revoked' END status " +
          "FROM devices ORDER BY id DESC LIMIT 2000",now,c.owner).toArray()});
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
  execute(c: Call): string {
    try { return JSON.stringify(this.dispatch(c)); }
    catch (error) {
      if (error instanceof Failure) return JSON.stringify({status:error.status,data:error.problem});
      throw error;
    }
  }
}
