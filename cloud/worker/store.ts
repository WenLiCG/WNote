import {
  type NoteRead, type Tag, type Tree, type Problem, type NoteWrite, type FileRef,
  Failure, check, encoder, fail, fields, file, hex, id, integer, maxAsset, maxBody, notFound,
  pathFor, updateTree, validateRestore, validateWrite,
} from "./protocol";

export function randomSecret() {
  return hex(crypto.getRandomValues(new Uint8Array(32)).buffer);
}

export interface Actor { id: string; label: string; owner: boolean; expires: number }
export interface Operation { opId: string; hash: string; data: unknown; error?: Problem; recheckedPaths?: string[]; ordinary?: boolean }
export class ManifestMismatch extends Failure {
  constructor(readonly body:FileRef) {
    super(422,{code:"invalid_manifest",message:"附件清单与正文链接不一致"});
  }
}
export interface Registration {
  lease: string; bytes: number; paths?: string[]; excerpt?: string; ordinary?: boolean;
}
type Entry = { event: string; seq: number; entity: string };
type Page = { through: number; last_key: string; expires: number };
const visible = "(published=1 OR EXISTS (SELECT 1 FROM staging WHERE hash=o.hash AND actor=? AND expires>?))";

export class Store {
  readonly sql: SqlStorage;
  readonly meta: { library: string; dataset: string; epoch: string };
  constructor(readonly storage: DurableObjectStorage) {
    this.sql = storage.sql;
    this.sql.exec(
      "CREATE TABLE IF NOT EXISTS settings(k INTEGER PRIMARY KEY CHECK(k=1),library TEXT,dataset TEXT,epoch TEXT);" +
      "CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY,actor TEXT,expires INTEGER,owner TEXT);" +
      "CREATE TABLE IF NOT EXISTS devices(id TEXT PRIMARY KEY,name TEXT,token TEXT UNIQUE,expires INTEGER,owner TEXT);" +
      "CREATE TABLE IF NOT EXISTS account(k INTEGER PRIMARY KEY CHECK(k=1),owner TEXT NOT NULL,username TEXT NOT NULL,salt TEXT NOT NULL,digest TEXT NOT NULL);" +
      "CREATE TABLE IF NOT EXISTS rates(ip TEXT PRIMARY KEY,window INTEGER,hits INTEGER);" +
      "CREATE TABLE IF NOT EXISTS versions(seq INTEGER PRIMARY KEY,entity TEXT,rev INTEGER,event TEXT NOT NULL,UNIQUE(entity,rev));" +
      "CREATE INDEX IF NOT EXISTS versions_by_entity ON versions(entity,seq);" +
      "CREATE TABLE IF NOT EXISTS heads(entity TEXT PRIMARY KEY,seq INTEGER REFERENCES versions(seq));" +
      "CREATE TABLE IF NOT EXISTS trees(rev INTEGER PRIMARY KEY,tree TEXT NOT NULL);" +
      "CREATE TABLE IF NOT EXISTS retired(id TEXT PRIMARY KEY);" +
      "CREATE TABLE IF NOT EXISTS receipts(op TEXT PRIMARY KEY,actor TEXT,hash TEXT,receipt TEXT NOT NULL);" +
      "CREATE TABLE IF NOT EXISTS objects(hash TEXT PRIMARY KEY,bytes INTEGER NOT NULL,paths TEXT,excerpt TEXT,published INTEGER DEFAULT 0);" +
      "CREATE TABLE IF NOT EXISTS ordinary_links(hash TEXT PRIMARY KEY,committed INTEGER NOT NULL DEFAULT 0);" +
      "CREATE INDEX IF NOT EXISTS ordinary_committed ON ordinary_links(committed);" +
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
  private treeRev() {
    return this.sql.exec<{n:number}>("SELECT coalesce(max(rev),0) n FROM trees").one().n;
  }
  // Only cache a revision read from SQLite. A tag transaction can still
  // roll back after validating its prospective tree. Never cache that tree.
  private cached?: {tree:Tree; index:Map<string,Tag>};
  private indexedTree(rev=this.treeRev()) {
    if (this.cached?.tree.rev === rev) return this.cached;
    const row = rev && this.one<{tree:string}>("SELECT tree FROM trees WHERE rev=?", rev);
    if (rev && !row) fail(500,"missing_tree","无法还原该版标签树");
    const tree:Tree = row ? JSON.parse(row.tree) : {rev:0,nodes:[]};
    return this.cached = {tree,index:new Map(tree.nodes.map(tag => [tag.id,tag]))};
  }
  info(writable: boolean) {
    return {
      libraryId: this.meta.library, epoch:this.meta.epoch, head:this.head(), treeRev:this.treeRev(),
      protocol:2, minCursor:0, writable, maxBodyBytes:maxBody, maxAttachmentBytes:maxAsset,
      minWriterSchema:2, readSchema:this.one("SELECT 1 FROM ordinary_links WHERE committed=1 LIMIT 1") ? 3 : 2, historyPolicy:"append_only",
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
    const {index} = this.indexedTree(version.tagRev);
    const atRevision = version.state.tagIds.map(id => ({id,path:pathFor(index,id)}));
    const refs = [version.state.body,...version.state.assets];
    const restorable = writable && !this.unavailable(refs).length;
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
      if (!q.page) tree = this.indexedTree().tree;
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
      "SELECT bytes,paths,excerpt FROM objects o WHERE hash=? AND "+visible,hash,actor.id,Date.now());
  }
  // Bind a single array for up to 513 references. Keep the byte check per
  // entry, even when two paths name the same hash with different lengths.
  private unavailable(refs:FileRef[], actor?:Actor, body=false) {
    if (!refs.length) return [];
    const rows = this.sql.exec<{hash:string;bytes:number}>(
      "SELECT hash,bytes FROM objects o WHERE hash IN (SELECT value FROM json_each(?)) " +
      "AND (?=0 OR paths IS NOT NULL) AND "+visible,
      JSON.stringify(refs.map(r=>r.sha256)),Number(body),actor?.id ?? null,Date.now());
    const sizes = new Map(rows.toArray().map(r=>[r.hash,r.bytes]));
    return [...new Set(refs.filter(r=>sizes.get(r.sha256)!==r.bytes).map(r=>r.sha256))];
  }
  missing(input: unknown, actor: Actor, body: boolean) {
    fields(input,["objects"]);
    check(Array.isArray(input.objects) && input.objects.length <= 256);
    for (const item of input.objects) file(item,body ? maxBody : maxAsset);
    return {missing:this.unavailable(input.objects,actor,body)};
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
    if (reg.ordinary) this.sql.exec("INSERT OR IGNORE INTO ordinary_links(hash) VALUES(?)",hash);
    this.sql.exec("INSERT OR REPLACE INTO staging VALUES (?,?,?)",hash,actor.id,now+24*3600_000);
    return {sha256:hash,bytes:reg.bytes};
  }
  verifyObjects(op: NoteWrite, actor: Actor, current?: NoteRead, recheckedPaths?: string[]) {
    const {body,assets} = op.state;
    const missing = new Set<string>();
    const primary = this.object(body.sha256,actor);
    if (!primary || primary.paths === null || primary.bytes !== body.bytes) missing.add(body.sha256);
    for (const hash of this.unavailable(assets,actor)) missing.add(hash);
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
    // A new session of this single-owner library may replay the identical
    // operation. A lookup by ID alone remains private to the original actor.
    if (hash === undefined && row.actor !== actor.id) notFound();
    if (hash !== undefined && row.hash !== hash) fail(409,"op_reused","操作编号已绑定到不同内容");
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
    const {tree,index} = this.indexedTree();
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
      const retired = this.one<{id:string}>(
        "SELECT value id FROM json_each(?) WHERE value IN (SELECT id FROM retired) ORDER BY key LIMIT 1",
        JSON.stringify(op.state.upsert.map(tag=>tag.id)));
      if (retired) fail(409,"stale_tag","已退役的标签不能再次使用",{invalidTags:[retired.id]});
      const result = updateTree(tree,op.state);
      this.sql.exec("INSERT INTO trees VALUES (?,?)",rev,JSON.stringify(result.tree));
      this.sql.exec("INSERT INTO retired SELECT value FROM json_each(?)",JSON.stringify(result.delta.removeIds));
      event = {...common,kind:"tags",state:result.delta,action:"tree"};
    } else {
      const state = op.state;
      const invalidTags = state.tagIds.filter(tag=>!index.has(tag));
      if (invalidTags.length) fail(409,"stale_tag","标签已退役或尚未同步",{invalidTags,currentRev:tree.rev});
      const src = op.restoreFrom;
      if (src) {
        const source = this.version(src.noteId,src.rev) ?? notFound();
        validateRestore(op,current,source,tree,index);
      }
      const excerpt = this.verifyObjects(op,actor,current,item.recheckedPaths);
      // Older readers count ordinary assets/ links as managed. Raise the read
      // floor atomically with the first such event, never on a staged upload.
      if (item.ordinary) this.sql.exec("INSERT OR IGNORE INTO ordinary_links(hash) VALUES(?)",state.body.sha256);
      this.sql.exec("UPDATE ordinary_links SET committed=1 WHERE hash=? AND committed=0",state.body.sha256);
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
      this.sql.exec("UPDATE objects SET published=1 WHERE hash IN (SELECT value FROM json_each(?)) AND published=0",
        JSON.stringify([state.body.sha256,...state.assets.map(a=>a.sha256)]));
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
