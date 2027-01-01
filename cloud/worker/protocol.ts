import { assetHash } from "./markdown";

export const MiB = 1024 * 1024;
export const maxBody = 32 * MiB, maxAsset = 64 * MiB;
export const encoder = new TextEncoder();

export function hex(data: ArrayBuffer) {
  return Array.from(new Uint8Array(data),byte=>byte.toString(16).padStart(2,"0")).join("");
}
export function id() {
  const alphabet = "0123456789abcdefghjkmnpqrstvwxyz";
  let time = Date.now(), value = "";
  for (let i = 0; i < 10; i++) { value = alphabet[time % 32] + value; time = Math.floor(time / 32); }
  for (const x of crypto.getRandomValues(new Uint8Array(16))) value += alphabet[x & 31];
  return value;
}

export interface FileRef { sha256: string; bytes: number }
export interface Asset extends FileRef { path: string }
export interface Note {
  title: string;
  tagIds: string[];
  body: FileRef;
  assets: Asset[];
  trashed: boolean;
}
export interface Tag { id: string; parentId: string | null; name: string }
export interface Tree { rev: number; nodes: Tag[] }
export interface Change { upsert: Tag[]; removeIds: string[] }
export interface Restore {
  noteId: string;
  rev: number;
  mode: "content" | "contentAndMetadata" | "copy";
  expectedTagRev?: number;
}
interface Base { opId: string; baseRev: number; epoch: string; writeSchema: number }
export interface NoteWrite extends Base {
  kind: "note"; noteId: string; state: Note; restoreFrom?: Restore;
}
export interface TreeWrite extends Base { kind: "tags"; state: Change }
export type Write = NoteWrite | TreeWrite;
export interface NoteRead {
  kind: "note"; noteId: string; rev: number; seq: number; tagRev: number;
  action: "create" | "save" | "metadata" | "trash" | "untrash" | "restore" | "copy";
  state: Note; createdAt: number; updatedAt: number; acceptedAt: number;
  excerpt: string; deviceLabel: string; restoreFrom?: Restore;
}
export interface Problem {
  code: string; message: string; retryable?: boolean; currentRev?: number;
  invalidTags?: string[]; missing?: string[]; serverHead?: NoteRead;
}
export class Failure extends Error {
  constructor(readonly status: number, readonly problem: Problem) { super(problem.code); }
}
export function fail(status: number, code: string, message: string, details: Partial<Problem> = {}): never {
  throw new Failure(status, {code, message, ...details});
}
export function check(valid: unknown, code = "invalid_request", message = "请求格式或字段无效"): asserts valid {
  if (!valid) fail(422, code, message);
}
export function notFound(): never { return fail(404, "not_found", "记录不存在或不可用"); }
export function size(ok: boolean) { if (!ok) fail(413, "too_large", "超出大小限制，请保留本地原件"); }
export function isId(value: unknown): value is string {
  return typeof value === "string" && /^[0-7][0-9a-hjkmnp-tv-z]{25}$/.test(value);
}
export function isHash(value: unknown): value is string {
  return typeof value === "string" && /^[0-9a-f]{64}$/.test(value);
}
export function integer(x: unknown, min = 0, max = Number.MAX_SAFE_INTEGER): x is number {
  return typeof x === "number" && Number.isSafeInteger(x) && x >= min && x <= max;
}
export function fields(value: unknown, required: string[], optional: string[] = []): asserts value is Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value)
    && required.every(key => Object.hasOwn(value, key))
    && Object.keys(value).every(key => required.includes(key) || optional.includes(key)));
}
const minPassword = 11, maxPassword = 256;
export const passwordRange = `${minPassword} 至 ${maxPassword} 个字符`;
export function validNewPassword(value: unknown): value is string {
  if (typeof value !== "string" || !value.trim() || /[\p{Cs}\0\r\n]/u.test(value)) return false;
  const length = [...value].length;
  if (length < minPassword || length > maxPassword) return false;
  const token = value.trim().toLowerCase();
  return !/^(.)\1*$/u.test(token) && !/^(?:1234567890|0987654321)\d{1,2}$/.test(token)
    && !["password123","qwertyuiop1","12345678910","abcdefghijk","abcdefghijkl"].includes(token);
}

export function validName(name: unknown, max: number): name is string {
  return typeof name === "string" && !!name.trim() && name.trim() === name
    && [...name].length <= max && !/[\p{Cc}\p{Cs}\u202A-\u202E\u2066-\u2069]/u.test(name);
}

// JSON.parse validates grammar but silently collapses duplicate properties.
// Match only whole string tokens so escaped keys and nested objects count too.
export function strictJson(source: string): unknown {
  let value: unknown;
  try { value = JSON.parse(source); }
  catch { fail(400, "invalid_json", "无法读取 JSON"); }
  const keys: Set<string>[] = [];
  for (const match of source.matchAll(/"(?:[^"\\]|\\.)*"|[{}\[\]]|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g)) {
    const token = match[0];
    if (token === "{" || token === "[") {
      size(keys.length < 24);
      keys.push(new Set());
    } else if (token === "}" || token === "]") {
      keys.pop();
    } else if (token.startsWith('"')) {
      const text: string = JSON.parse(token);
      check(!/[\uD800-\uDFFF]/u.test(text), "invalid_json", "非法 Unicode");
      let pos = match.index! + token.length;
      while (pos < source.length && /\s/.test(source[pos]!)) pos++;
      if (source[pos] === ":") {
        const scope = keys[keys.length - 1]!;
        check(!scope.has(text), "invalid_json", "JSON 字段重复");
        scope.add(text);
      }
    } else check(/^-?\d+$/.test(token) && Number.isSafeInteger(Number(token)), "invalid_json", "仅支持安全整数");
  }
  return value;
}

export function file(value: unknown, max: number, asset = false): asserts value is FileRef {
  fields(value, asset ? ["sha256", "bytes", "path"] : ["sha256", "bytes"]);
  check(isHash(value.sha256) && integer(value.bytes, 0, max));
}
function ids(value: unknown, max: number): asserts value is string[] {
  check(Array.isArray(value) && value.length <= max && value.every(isId) && new Set(value).size === value.length);
}

export function validateWrite(input: unknown): asserts input is Write {
  const base = ["kind", "epoch", "writeSchema", "opId", "baseRev", "state"];
  fields(input, base, ["noteId", "restoreFrom"]);
  check(isId(input.opId) && typeof input.epoch === "string" && integer(input.baseRev));
  if (input.writeSchema !== 2) fail(409, "upgrade_required", "请更新客户端后再写入");
  const state = input.state;
  if (input.kind === "tags") {
    fields(input, base);
    fields(state, ["upsert", "removeIds"]);
    ids(state.removeIds, 2000);
    check(Array.isArray(state.upsert) && state.upsert.length <= 2000);
    const changed = new Set(state.removeIds);
    for (const tag of state.upsert) {
      fields(tag, ["id","parentId","name"]);
      check(isId(tag.id) && !changed.has(tag.id) && (tag.parentId === null || isId(tag.parentId)));
      const key = typeof tag.name === "string" ? tag.name.normalize("NFKC") : "";
      check(validName(tag.name, 256) && validName(key, Infinity) && !key.includes("/"), "invalid_tag", "标签名称无效");
      changed.add(tag.id);
    }
    return;
  }
  check(input.kind === "note" && isId(input.noteId));
  fields(state, ["title", "body", "tagIds", "assets", "trashed"]);
  check(typeof state.title === "string" && [...state.title].length <= 1024
    && !/[\0\p{Cs}]/u.test(state.title) && typeof state.trashed === "boolean");
  file(state.body, maxBody);
  ids(state.tagIds, 256);
  check(Array.isArray(state.assets) && state.assets.length <= 512);
  let previous = "";
  const folded = new Set<string>();
  for (const asset of state.assets) {
    file(asset, maxAsset, true);
    const path = (asset as Asset).path;
    check(typeof path === "string" && path.length <= 160 && previous < path && !folded.has(path.toLowerCase()),
      "invalid_manifest", "附件须按路径排序且无重名");
    try { check(assetHash(path) === asset.sha256); }
    catch { fail(422, "invalid_path", "附件路径或摘要无效"); }
    previous = path;
    folded.add(path.toLowerCase());
  }
  if (input.restoreFrom !== undefined) {
    const src = input.restoreFrom;
    fields(src, ["noteId", "rev", "mode"], ["expectedTagRev"]);
    check(isId(src.noteId) && integer(src.rev, 1));
    check(src.mode === "content" || src.mode === "contentAndMetadata" || src.mode === "copy");
    check(src.mode === "contentAndMetadata" ? integer(src.expectedTagRev) : !("expectedTagRev" in src));
  }
}

export function pathFor(nodes: Map<string, Tag>, id: string, strict=true): string {
  const parts: string[] = [];
  let current: string | null = id;
  while (current !== null) {
    const tag: Tag | undefined = nodes.get(current);
    if (!tag || parts.length >= 32) {
      check(!strict, "invalid_tag", "标签父级不存在、层级过深或存在循环");
      break;
    }
    parts.push(tag.name);
    current = tag.parentId;
  }
  return parts.reverse().join("/");
}
// The web preview may replay a pending patch over a newer remote tree.
// Only admission of a new edit requires all removed tags to still exist.
export function applyTagPatch(input: Tag[], change: Change, strict=false) {
  const nodes = new Map(input.map(tag => [tag.id, tag]));
  for (const tag of change.upsert) nodes.set(tag.id, tag);
  if (!change.removeIds.length) return nodes;
  const removed = new Set(change.removeIds);
  if (strict) for (const id of removed) check(nodes.has(id), "stale_tag", "待删除标签不存在");
  for (const tag of nodes.values()) {
    if (removed.has(tag.id)) continue;
    let parent = tag.parentId, depth = 0;
    while (parent && removed.has(parent)) {
      if (++depth > 32) {
        check(!strict, "invalid_tag", "父级循环");
        parent = null;
        break;
      }
      parent = nodes.get(parent)?.parentId ?? null;
    }
    if (parent !== tag.parentId) nodes.set(tag.id, {...tag, parentId:parent});
  }
  for (const id of removed) nodes.delete(id);
  return nodes;
}
export function updateTree(old: Tree, change: Change): {tree: Tree; delta: Change} {
  const nodes = applyTagPatch(old.nodes,change,true);
  size(nodes.size <= 2000);
  const prior = new Map(old.nodes.map(tag => [tag.id, tag]));
  const names = new Set<string>();
  const delta: Change = {upsert: [], removeIds: change.removeIds};
  for (const tag of nodes.values()) {
    pathFor(nodes, tag.id);
    const key = (tag.parentId ?? "") + "/" + tag.name.normalize("NFKC").toLowerCase();
    check(!names.has(key), "duplicate_tag", "同一级标签不能重名");
    names.add(key);
    const prev = prior.get(tag.id);
    if (!prev || prev.name !== tag.name || prev.parentId !== tag.parentId) delta.upsert.push(tag);
  }
  const tree = {rev: old.rev + 1, nodes:[...nodes.values()]};
  size(encoder.encode(JSON.stringify(tree)).length <= 256 * 1024);
  return {tree, delta};
}
export function validateRestore(op: NoteWrite, current: NoteRead | undefined, source: NoteRead, tree: Tree, live: Map<string,Tag>) {
  const src = op.restoreFrom!;
  const target = op.state;
  const saved = source.state;
  const valid = (ok: boolean) => check(ok, "invalid_restore", "恢复内容与来源版本不符");
  valid(target.body.sha256 === saved.body.sha256 && target.body.bytes === saved.body.bytes
    && target.assets.length === saved.assets.length && target.assets.every((a, i) => {
      const b = saved.assets[i]!;
      return a.path === b.path && a.sha256 === b.sha256 && a.bytes === b.bytes;
    }));
  if (src.mode === "copy") {
    valid(!current && op.noteId !== src.noteId && !target.trashed);
    return;
  }
  valid(!!current && op.noteId === src.noteId && target.trashed === current?.state.trashed);
  if (src.mode === "contentAndMetadata" && src.expectedTagRev !== tree.rev)
    fail(409, "stale_tag", "预览后标签树已变化，请重新确认", {currentRev: tree.rev});
  const meta = src.mode === "content" ? current!.state : saved;
  valid(target.title === meta.title && JSON.stringify(target.tagIds) === JSON.stringify(meta.tagIds.filter(id => live.has(id))));
}
