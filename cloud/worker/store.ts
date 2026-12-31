import {
  type NoteRead, type Tree, type Problem, type NoteWrite, type FileRef,
  Failure, check, encoder, fail, fields, file, integer, isId, maxAsset, maxBody, notFound,
  pathFor, size, updateTree, validateRestore, validateWrite,
} from "./protocol";

export function randomSecret() {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), x => x.toString(16).padStart(2,"0")).join("");
}
export function id() {
  const alphabet = "0123456789abcdefghjkmnpqrstvwxyz";
  let time = Date.now(), value = "";
  for (let i = 0; i < 10; i++) { value = alphabet[time % 32] + value; time = Math.floor(time / 32); }
  for (const x of crypto.getRandomValues(new Uint8Array(16))) value += alphabet[x & 31];
  return value;
}

export interface Actor { id: string; label: string; owner: boolean; expires: number }
export interface Operation { opId: string; hash: string; data: unknown; error?: Problem; recheckedPaths?: string[] }
export class ManifestMismatch extends Failure {
  constructor(readonly body:FileRef) {
    super(422,{code:"invalid_manifest",message:"附件清单与正文链接不一致"});
  }
}
export interface Registration {
  lease: string; bytes: number; paths?: string[]; excerpt?: string;
}
type Entry = { event: string; seq: number; entity: string };
type Page = { through: number; last_key: string; expires: number };

export class Store {
  readonly sql: SqlStorage;
  readonly meta: { library: string; dataset: string; epoch: string };
  constructor(readonly storage: DurableObjectStorage) {
    this.sql = storage.sql;
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS settings(k INTEGER PRIMARY KEY CHECK(k=1),library TEXT,dataset TEXT,epoch TEXT);" +
      "CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY,actor TEXT,expires INTEGER,owner TEXT);" +
      "CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY,name TEXT,token TEXT UNIQUE,expires INTEGER,owner TEXT);" +
      "CREATE TABLE IF NOT EXISTS pairing(id TEXT PRIMARY KEY,code TEXT UNIQUE,name TEXT,secret TEXT UNIQUE,expires INTEGER,approved INTEGER DEFAULT 0,last_poll INTEGER DEFAULT 0,owner TEXT);" +
      "CREATE TABLE IF NOT EXISTS rates(ip TEXT PRIMARY KEY,window INTEGER,hits INTEGER);" +
      "CREATE TABLE IF NOT EXISTS versions(seq INTEGER PRIMARY KEY,entity TEXT,rev INTEGER,event TEXT NOT NULL,UNIQUE(entity,rev));" +
      "CREATE INDEX IF NOT EXISTS versions_by_entity ON versions(entity,seq);" +
      "CREATE TABLE IF NOT EXISTS heads(entity TEXT PRIMARY KEY,seq INTEGER REFERENCES versions(seq));" +
      "CREATE TABLE IF NOT EXISTS trees(rev INTEGER PRIMARY KEY,tree TEXT NOT NULL);" +
      "CREATE TABLE IF NOT EXISTS retired(id TEXT PRIMARY KEY);" +
      "CREATE TABLE IF NOT EXISTS receipts(op TEXT PRIMARY KEY,actor TEXT,hash TEXT,receipt TEXT NOT NULL);" +
      "CREATE TABLE IF NOT EXISTS objects(hash TEXT PRIMARY KEY,bytes INTEGER NOT NULL,paths TEXT,excerpt TEXT,published INTEGER DEFAULT 0);" +
      "CREATE TABLE IF NOT EXISTS staging(hash TEXT,actor TEXT,expires INTEGER,PRIMARY KEY(hash,actor));" +
      "CREATE TABLE IF NOT EXISTS leases(id TEXT PRIMARY KEY,hash TEXT,actor TEXT,bytes INTEGER,expires INTEGER);" +
      "CREATE TABLE IF NOT EXISTS pages(id TEXT PRIMARY KEY,scope TEXT,through INTEGER,last_key TEXT,expires INTEGER);" +
      "CREATE INDEX IF NOT EXISTS pages_expires ON pages(expires);" +
      "CREATE INDEX IF NOT EXISTS staging_expires ON staging(expires);"
    );
    this.sql.exec("INSERT OR IGNORE INTO settings SELECT 1,?,?,? WHERE NOT EXISTS (SELECT 1 FROM settings)", id(), randomSecret(), randomSecret());
    this.meta = this.sql.exec<typeof this.meta>("SELECT library,dataset,epoch FROM settings").one();
  }
  one<T extends Record<string, SqlStorageValue>>(sql: string, ...args: SqlStorageValue[]): T | undefined {
    return this.sql.exec<T>(sql, ...args).toArray()[0];
  }
  head() {
    return this.sql.exec<{n:number}>("SELECT coalesce(max(seq),0) n FROM versions").one().n;
  }
  tree(rev?: number): Tree {
    if (rev === 0) return {rev:0,nodes:[]};
    const row = rev === undefined
      ? this.one<{tree:string}>("SELECT tree FROM trees ORDER BY rev DESC LIMIT 1")
      : this.one<{tree:string}>("SELECT tree FROM trees WHERE rev=?", rev);
    if (rev && !row) fail(500,"missing_tree","无法还原该版标签树");
    return row ? JSON.parse(row.tree) : {rev:0,nodes:[]};
  }
  info(writable: boolean) {
    return {
      libraryId: this.meta.library, epoch:this.meta.epoch, head:this.head(), treeRev:this.tree().rev,
      protocol:2, minCursor:0, writable, maxBodyBytes:maxBody, maxAttachmentBytes:maxAsset,
      minWriterSchema:2, readSchema:2, historyPolicy:"append_only",
      features:["history","restore","devices","objects","tags","snapshot","changes"],
    };
  }
  checkEpoch(value: unknown) {
    if (value !== this.meta.epoch) fail(409,"old_epoch","库世代已变化，请保留本地修改并重新核对");
  }
  version(entity: string, rev?: number): NoteRead | undefined {
    const row = rev === undefined
      ? this.one<Entry>("SELECT v.event FROM heads h JOIN versions v ON v.seq=h.seq WHERE h.entity=?",entity)
      : this.one<Entry>("SELECT event FROM versions WHERE entity=? AND rev=?",entity,rev);
    return row ? JSON.parse(row.event) : undefined;
  }
  detail(noteId: string, rev: number, writable: boolean) {
    const version = this.version(noteId, rev) ?? notFound();
    const map = new Map(this.tree(version.tagRev).nodes.map(tag => [tag.id,tag]));
    const atRevision = version.state.tagIds.map(id => ({id,path:pathFor(map,id)}));
    const refs = [version.state.body,...version.state.assets];
    const restorable = writable && refs.every(({sha256,bytes}) =>
      this.one("SELECT 1 FROM objects WHERE hash=? AND bytes=? AND published=1",sha256,bytes));
    return {epoch:this.meta.epoch,version,atRevision,restorable};
  }
  // Each page is bound to this DO's dataset and its epoch. A random, immutable
  // handle can be replayed safely if a page response was lost in transit.
  page(resource: string, q: Record<string,string>, entity?: string) {
    const limit = q.limit === undefined ? 100 : numberParam(q.limit,1,100);
    const epoch = this.meta.epoch, now = Date.now();
    const scope = epoch + ":" + resource + ":" + (entity ?? "");
    let through = this.head(), last = "", expires = now + 30 * 60_000;
    if (q.page !== undefined) {
      check(resource !== "changes");
      const page = this.one<Page>("SELECT * FROM pages WHERE id=? AND scope=? AND expires>?", q.page, scope, now);
      if (!page) fail(410,"page_expired","分页已失效，请重新加载");
      through = page.through;
      last = page.last_key;
      expires = page.expires;
    }
    let rows: SqlStorageCursor<Entry>;
    let tree: Tree | undefined;
    if (resource === "changes") {
      const after = numberParam(q.after);
      if (after > through) fail(409,"cursor_ahead","游标超前，请核对库状态");
      if (q.through !== undefined) through = numberParam(q.through,after,through);
      rows = this.sql.exec<Entry>("SELECT seq,entity,event FROM versions WHERE seq>? AND seq<=? ORDER BY seq LIMIT ?",after,through,limit+1);
    } else if (resource === "history") {
      rows = this.sql.exec<Entry>("SELECT seq,entity,event FROM versions WHERE entity=? AND seq<=? ORDER BY seq DESC LIMIT ?",entity!,last ? Number(last)-1 : through,limit+1);
    } else {
      if (!q.page) tree = this.tree();
      rows = this.sql.exec<Entry>(
        "SELECT v.seq,v.entity,v.event FROM heads h JOIN versions v ON v.seq=" +
        "(SELECT max(seq) FROM versions WHERE entity=h.entity AND seq<=?) " +
        "WHERE h.entity>? AND h.entity!='tags' ORDER BY h.entity LIMIT ?",through,last,limit+1);
    }
    let budget = 512 * 1024 - 1024 - (tree ? encoder.encode(JSON.stringify(tree)).length : 0);
    const events: unknown[] = [];
    let more = false;
    for (const row of rows) {
      budget -= encoder.encode(row.event).length + 1;
      if (budget < 0 || events.length === limit) { more = true; break; }
      events.push(JSON.parse(row.event));
      last = resource === "snapshot" ? row.entity : String(row.seq);
    }
    if (resource === "changes") {
      return {epoch,through,cursor:more ? Number(last) : through,more,events};
    }
    const next = more ? randomSecret() : null;
    if (next) {
      this.sql.exec("DELETE FROM pages WHERE expires<=?",now);
      this.sql.exec("INSERT INTO pages VALUES (?,?,?,?,?)",next,scope,through,last,expires);
    }
    return resource === "history" ? {epoch,events,next} : {epoch,through,...(tree ? {tree} : {}),notes:events,next};
  }
  object(hash: string, actor: Actor) {
    return this.one<{bytes:number; paths:string|null; excerpt:string|null}>(
      "SELECT bytes,paths,excerpt FROM objects o WHERE hash=? AND (published=1 OR EXISTS " +
      "(SELECT 1 FROM staging WHERE hash=o.hash AND actor=? AND expires>?))",hash,actor.id,Date.now());
  }
  missing(input: unknown, actor: Actor, body: boolean) {
    fields(input,["objects"]);
    check(Array.isArray(input.objects) && input.objects.length <= 256);
    const missing = new Set<string>();
    for (const item of input.objects) {
      file(item,body ? maxBody : maxAsset);
      const row = this.object(item.sha256,actor);
      if (!row || row.bytes !== item.bytes || (body && row.paths === null)) missing.add(item.sha256);
    }
    return {missing:[...missing]};
  }
  beginUpload(hash: string, actor: Actor, bytes: number) {
    const lease = randomSecret(), now = Date.now();
    this.sql.exec("DELETE FROM leases WHERE expires<=?",now);
    this.sql.exec("DELETE FROM staging WHERE expires<=?",now);
    const count = this.sql.exec<{n:number}>("SELECT count(*) n FROM leases WHERE actor=?",actor.id).one().n;
    if (count >= 64) fail(429,"rate_limited","同时上传的对象过多");
    this.sql.exec("INSERT INTO leases VALUES (?,?,?,?,?)",lease,hash,actor.id,bytes,now+15*60_000);
    return {key:this.meta.dataset+"/"+hash,lease};
  }
  register(hash: string, actor: Actor, reg: Registration) {
    const now = Date.now();
    const removed = this.sql.exec("DELETE FROM leases WHERE id=? AND hash=? AND actor=? AND bytes=? AND expires>?",
      reg.lease,hash,actor.id,reg.bytes,now);
    if (!removed.rowsWritten) fail(409,"lease_expired","上传超时，请重新查缺");
    this.sql.exec("INSERT INTO objects(hash,bytes,paths,excerpt) VALUES (?,?,?,?) ON CONFLICT(hash) DO UPDATE SET " +
      "paths=coalesce(excluded.paths,paths),excerpt=coalesce(excluded.excerpt,excerpt) WHERE bytes=excluded.bytes",
      hash,reg.bytes,reg.paths ? JSON.stringify(reg.paths) : null,reg.excerpt ?? null);
    const row = this.one<{bytes:number}>("SELECT bytes FROM objects WHERE hash=?",hash);
    check(row?.bytes === reg.bytes,"invalid_manifest","对象长度不符");
    this.sql.exec("INSERT OR REPLACE INTO staging VALUES (?,?,?)",hash,actor.id,now+24*3600_000);
    return {sha256:hash,bytes:reg.bytes};
  }
  verifyObjects(op: NoteWrite, actor: Actor, current?: NoteRead, recheckedPaths?: string[]) {
    const {body,assets} = op.state;
    const missing = new Set<string>();
    const primary = this.object(body.sha256,actor);
    if (!primary || primary.paths === null || primary.bytes !== body.bytes) missing.add(body.sha256);
    for (const asset of assets) {
      if (this.object(asset.sha256,actor)?.bytes !== asset.bytes) missing.add(asset.sha256);
    }
    if (missing.size) fail(409,"missing_object","请补传正文或附件",{missing:[...missing]});
    const paths = JSON.stringify(assets.map(a=>a.path));
    // A verified restore keeps its historical manifest. A metadata-only
    // update may also reuse exactly the paths of the current immutable body.
    if (primary!.paths !== paths && !op.restoreFrom && JSON.stringify(recheckedPaths) !== paths &&
        !(current?.state.body.sha256 === body.sha256 && JSON.stringify(current.state.assets.map(a=>a.path)) === paths)) {
      throw new ManifestMismatch(body);
    }
    return primary!.excerpt ?? "";
  }
  receipt(opId:string, actor:Actor, hash?: string) {
    const row = this.one<{hash:string;actor:string;receipt:string}>("SELECT * FROM receipts WHERE op=?",opId);
    if (!row) return;
    if (row.actor !== actor.id || (hash && row.hash !== hash)) {
      if (!hash) notFound();
      fail(409,"op_reused","操作编号已绑定到另一设备或不同内容");
    }
    const receipt = JSON.parse(row.receipt);
    this.checkEpoch(receipt.epoch);
    return receipt;
  }
  commit(actor: Actor, item: Operation, writable: boolean) {
    const old = this.receipt(item.opId, actor, item.hash);
    if (old) return old;
    if (!writable) fail(409,"read_only","库已暂停写入");
    if (item.error) throw new Failure(422,item.error);
    const op = item.data;
    validateWrite(op);
    this.checkEpoch(op.epoch);
    const entityId = op.kind === "tags" ? "tags" : op.noteId;
    const tree = this.tree();
    const current = op.kind === "note" ? this.version(entityId) : undefined;
    const currentRev = op.kind === "tags" ? tree.rev : current?.rev ?? 0;
    if (op.baseRev !== currentRev) {
      const details: Partial<Problem> = {currentRev};
      if (current && encoder.encode(JSON.stringify(current)).length < 8 * 1024) details.serverHead = current;
      fail(409,"stale_rev","另一端已更新，请先对比版本",details);
    }
    const rev = currentRev + 1, seq = this.head()+1, acceptedAt = Date.now();
    const common = {seq,rev,acceptedAt,deviceLabel:actor.label};
    const tagRev = op.kind === "tags" ? rev : tree.rev;
    let event: unknown;
    if (op.kind === "tags") {
      for (const tag of op.state.upsert) {
        if (this.one("SELECT 1 FROM retired WHERE id=?",tag.id))
          fail(409,"stale_tag","已退役的标签不能再次使用",{invalidTags:[tag.id]});
      }
      const result = updateTree(tree,op.state);
      this.sql.exec("INSERT INTO trees VALUES (?,?)",rev,JSON.stringify(result.tree));
      for (const tag of result.delta.removeIds) this.sql.exec("INSERT INTO retired VALUES (?)",tag);
      event = {...common,kind:"tags",state:result.delta,action:"tree"};
    } else {
      const state = op.state;
      const active = new Set(tree.nodes.map(tag=>tag.id));
      const invalidTags = state.tagIds.filter(tag=>!active.has(tag));
      if (invalidTags.length) fail(409,"stale_tag","标签已退役或尚未同步",{invalidTags,currentRev:tree.rev});
      const src = op.restoreFrom;
      if (src) {
        const source = this.version(src.noteId,src.rev) ?? notFound();
        validateRestore(op,current,source,tree);
      }
      const excerpt = this.verifyObjects(op,actor,current,item.recheckedPaths);
      const edited = !current || current.state.body.sha256 !== state.body.sha256 || current.state.title !== state.title;
      const action = src ? (src.mode === "copy" ? "copy" : "restore") : !current ? "create" :
        state.trashed !== current.state.trashed ? (state.trashed ? "trash" : "untrash") : edited ? "save" : "metadata";
      event = {
        ...common,kind:"note",noteId:entityId,tagRev,state,excerpt,action,
        createdAt:current?.createdAt ?? acceptedAt,updatedAt:edited ? acceptedAt : current!.updatedAt,
        ...(src ? {restoreFrom:src} : {}),
      } satisfies NoteRead;
      // The immutable event contains the complete path -> hash map for this
      // version. As long as history is append-only, publication is permanent.
      for (const file of [state.body,...state.assets]) {
        this.sql.exec("UPDATE objects SET published=1 WHERE hash=? AND published=0",file.sha256);
      }
    }
    const receipt = {epoch:this.meta.epoch,opId:op.opId,entityId,rev,seq,tagRev,requestHash:item.hash,acceptedAt};
    this.sql.exec("INSERT INTO versions VALUES (?,?,?,?)",seq,entityId,rev,JSON.stringify(event));
    this.sql.exec("INSERT INTO heads VALUES (?,?) ON CONFLICT(entity) DO UPDATE SET seq=excluded.seq",entityId,seq);
    this.sql.exec("INSERT INTO receipts VALUES (?,?,?,?)",op.opId,actor.id,item.hash,JSON.stringify(receipt));
    return receipt;
  }
}
export function numberParam(value: string | undefined, min=0, max=Number.MAX_SAFE_INTEGER): number {
  check(value !== undefined && /^(0|[1-9]\d*)$/.test(value) && integer(Number(value),min,max));
  return Number(value);
}
