//! Disk-backed libraries use one UTF-8 Markdown file per saved revision. The
//! digest is also the optimistic save token. A draft keeps its own base token
//! across reindexing, restarts and backups.

use super::*;
use crate::files;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};

pub(super) const SCHEMA: &str = "
    CREATE TABLE markdown (
        note_id TEXT PRIMARY KEY NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        digest BLOB NOT NULL CHECK (length(digest)=32),
        draft_base BLOB CHECK (length(draft_base)=32),
        unavailable INTEGER NOT NULL DEFAULT 0
    );
";

const CONFLICT: &str = "磁盘上的 Markdown 已被其他程序修改，未覆盖。请先另存草稿，再比较两版。";

pub(super) fn root(path: &Path) -> Result<Option<PathBuf>> {
    if path == Path::new(":memory:") {
        return Ok(None);
    }
    let abs = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let plain = antheia_io::plain_path(&abs);
    files::local(&plain)?;
    Ok(Some(plain.parent().ok_or("缺少库目录")?.to_owned()))
}

fn reserved(name: &str) -> bool {
    let head = name.split('.').next().unwrap_or_default().trim_end();
    let key = head.nfkc().collect::<String>().to_ascii_uppercase();
    matches!(
        key.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) || ["COM", "LPT"].iter().any(|&prefix| {
        key.strip_prefix(prefix)
            .is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    })
}

fn invalid(c: char) -> bool {
    c.is_control() || r#"<>:"/\|?*"#.contains(c)
}

fn stem(title: &str) -> String {
    let mut s: String = title
        .trim()
        .nfc()
        .take(80)
        .map(|c| if invalid(c) { '_' } else { c })
        .collect();
    s = s.trim_matches([' ', '.']).to_owned();
    if s.is_empty() {
        return "未命名".into();
    }
    if reserved(&s) {
        s.insert(0, '_');
    }
    s
}

pub(super) fn checked(root: &Path, name: &str) -> Result<PathBuf> {
    if !name.to_ascii_lowercase().ends_with(".md")
        || name.len() <= 3
        || name.chars().any(invalid)
        || reserved(name)
    {
        return Err("笔记文件名无效，请检查库索引".into());
    }
    Ok(root.join(name))
}

fn sha(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn read(path: &Path) -> Result<String> {
    read_body(files::open_managed(path)?, path)
}

fn read_body(mut file: File, path: &Path) -> Result<String> {
    let mut body = String::new();
    file.read_to_string(&mut body)
        .map_err(|e| format!("无法读取 UTF-8 笔记 {}（{e}）", path.display()))?;
    if body.contains('\0') {
        return Err("正文包含空字符，请确认 Markdown 使用 UTF-8 编码".into());
    }
    Ok(body)
}

fn flush(mut f: File, bytes: &[u8]) -> Result<()> {
    f.write_all(bytes)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("写入文件失败（{e}）"))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    flush(
        File::create_new(path).map_err(|e| format!("无法新建 {}（{e}）", path.display()))?,
        bytes,
    )
}

// Publish only fully flushed, verified UTF-8 text. The same directory keeps
// the eventual move or replacement on one volume.
pub(super) fn staged<T>(
    root: &Path,
    body: &str,
    finish: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let tmp = root.join(format!(".{}.tmp", new_id()));
    let output = File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = flush(output, body.as_bytes()).and_then(|()| {
        if read(&tmp)? != body {
            return Err("笔记写入后校验失败".into());
        }
        finish(&tmp)
    });
    if result.is_err() || cfg!(not(windows)) {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// Name allocation uses a no-replace move, never a check-then-truncate.
// Also reserve names of unavailable documents, including trashed ones.
fn publish(db: &Connection, root: &Path, title: &str, body: &str) -> Result<String> {
    staged(root, body, |tmp| publish_new(db, root, title, tmp, None))
}

fn publish_new(
    db: &Connection,
    root: &Path,
    title: &str,
    tmp: &Path,
    migration: Option<(&Path, [u8; 32])>,
) -> Result<String> {
    let stem = stem(title);
    let mut used = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM markdown WHERE name=?1)")
        .map_err(db_error)?;
    for i in 1..=10000 {
        let name = if i == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} ({i}).md")
        };
        if used
            .query_row([&name], |r| r.get::<_, bool>(0))
            .map_err(db_error)?
        {
            continue;
        }
        let path = checked(root, &name)?;
        if files::present(&path)? {
            continue;
        }
        if let Some((journal, digest)) = migration {
            let entry = PendingMigration {
                name: name.clone(),
                digest,
                identity: sync::identity(&files::open_managed(tmp)?),
            };
            let text = serde_json::to_string(&entry).map_err(|e| e.to_string())?;
            staged(root, &text, |record| {
                files::move_new(record, journal).map_err(|e| format!("无法记录升级进度（{e}）"))
            })?;
        }
        match files::move_new(tmp, &path) {
            Ok(()) => return Ok(name),
            Err(e) if migration.is_none() && e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建笔记 {name}（{e}）")),
        }
    }
    Err("重名笔记过多，请更换标题".into())
}

pub(super) fn create(
    db: &Connection,
    root: &Path,
    id: &str,
    title: &str,
    body: &str,
) -> Result<()> {
    let name = publish(db, root, title, body)?;
    record(db, id, &name, body)?;
    sync::remember_published(db, id, &root.join(name))
}

fn record(db: &Connection, id: &str, name: &str, body: &str) -> Result<()> {
    db.execute(
        "INSERT INTO markdown(note_id,name,digest) VALUES(?1,?2,?3)",
        params![id, name, sha(body).as_slice()],
    )
    .map_err(db_error)?;
    Ok(())
}

// The old handle prohibits other writers and renames on Windows. Only delete
// this exact file after the transaction pointing at the new path has committed.
// If interrupted earlier, an extra file may remain, but no old file is lost.
pub(super) struct OldFile {
    #[cfg(windows)]
    file: File,
    #[cfg(not(windows))]
    path: PathBuf,
}

impl OldFile {
    pub(super) fn remove(self) {
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
            };
            let info = FILE_DISPOSITION_INFO { DeleteFile: true };
            // SAFETY: the owned handle has DELETE access and the sized input lives through the call.
            // Failure only leaves a redundant copy, never remove a different file by name.
            unsafe {
                SetFileInformationByHandle(
                    self.file.as_raw_handle(),
                    FileDispositionInfo,
                    std::ptr::from_ref(&info).cast(),
                    std::mem::size_of_val(&info) as u32,
                );
            }
        }
        #[cfg(not(windows))]
        let _ = fs::remove_file(self.path);
    }
}

fn guard(path: &Path, rename: bool, expected: &[u8; 32]) -> Result<File> {
    files::regular(path, false)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_DELETE,
            FILE_SHARE_READ,
        };
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        if rename {
            opts.access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(FILE_SHARE_READ);
        } else {
            opts.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
        }
    }
    #[cfg(not(windows))]
    let _ = rename;
    let mut original = opts
        .open(path)
        .map_err(|e| format!("笔记正在使用或无法访问，未覆盖（{e}）"))?;
    let meta = original.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err("笔记只读或类型异常，未覆盖".into());
    }
    let mut hash = Sha256::new();
    io::copy(&mut original, &mut hash).map_err(|e| e.to_string())?;
    if <[u8; 32]>::from(hash.finalize()) != *expected {
        return Err(CONFLICT.into());
    }
    Ok(original)
}

pub(super) fn save(
    db: &Connection,
    root: &Path,
    note: &Note,
    previous_title: &str,
    title: &str,
) -> Result<Option<OldFile>> {
    let (name, expected): (String, [u8; 32]) = db
        .query_row(
            "SELECT name,coalesce(draft_base,digest) FROM markdown WHERE note_id=?1",
            [&note.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(db_error)?;
    if note.base.is_some_and(|base| base != expected) {
        return Err(CONFLICT.into());
    }
    let path = checked(root, &name)?;
    let rename = stem(previous_title) != stem(title);
    let original = guard(&path, rename, &expected)?;
    sync::check_owner(db, &note.id, &original)?;
    let digest = sha(&note.body);
    let next = if rename {
        publish(db, root, title, &note.body)?
    } else {
        name
    };
    db.execute(
        "UPDATE markdown SET name=?2, digest=?3, draft_base=NULL, unavailable=0 WHERE note_id=?1",
        params![note.id, next, digest.as_slice()],
    )
    .map_err(db_error)?;
    if rename {
        sync::remember_published(db, &note.id, &root.join(next))?;
        return Ok(Some(OldFile {
            #[cfg(windows)]
            file: original,
            #[cfg(not(windows))]
            path,
        }));
    }
    if expected != digest {
        staged(root, &note.body, |tmp| {
            files::replace_checked(&path, tmp, &expected)
        })?;
        sync::remember_published(db, &note.id, &path)?;
    }
    drop(original);
    Ok(None)
}

// SQLite rollback cannot undo a published Markdown file. Persist its intended
// owner before the no-replace move, even for a note in the recycle bin.
#[derive(serde::Serialize, serde::Deserialize)]
struct PendingMigration {
    name: String,
    digest: [u8; 32],
    identity: Option<Vec<u8>>,
}

fn migrate_document(
    db: &Connection,
    root: &Path,
    id: &str,
    title: &str,
    body: &str,
) -> Result<PathBuf> {
    let journal = root.join(format!(".qinote-v2-{id}.pending"));
    if files::present(&journal)? {
        let pending: PendingMigration = serde_json::from_str(&read(&journal)?)
            .map_err(|_| format!("升级记录损坏，请核对 {}", journal.display()))?;
        let path = checked(root, &pending.name)?;
        if files::present(&path)? {
            let file = files::open_managed(&path)?;
            if pending.identity != sync::identity(&file)
                || pending.digest != sha(body)
                || read_body(file, &path)? != body
            {
                return Err(format!(
                    "升级中断后 {} 发生变化，文件已保留。请将其移出库目录再重试。",
                    path.display()
                ));
            }
            record(db, id, &pending.name, body)?;
            return Ok(journal);
        }
        // Interrupted before the move. Only the journal needs replacing.
        fs::remove_file(&journal).map_err(|e| e.to_string())?;
    }
    let name = staged(root, body, |tmp| {
        publish_new(db, root, title, tmp, Some((&journal, sha(body))))
    })?;
    record(db, id, &name, body)?;
    Ok(journal)
}

pub(super) fn migrate(db: &Connection, path: &Path) -> Result<()> {
    let root = root(path)?.ok_or("找不到原笔记库目录")?;
    let snapshot = root.join(format!("library.v1-{}.sqlite", new_id()));
    backup_sqlite(db, &snapshot)?;
    // The v1 snapshot and original flat assets remain together. A failed
    // migration leaves v1 authoritative. Retry never overwrites an orphan.
    let mut journals = Vec::new();
    write(db, |tx| {
        let version: u32 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(db_error)?;
        if version != 1 {
            return Err("库版本在迁移期间发生变化".into());
        }
        tx.execute_batch(SCHEMA).map_err(db_error)?;
        for id in ids(tx)? {
            files::validate_id(&id)?;
            for draft in [false, true] {
                let content: Option<(String, String)> = tx
                    .query_row(
                        "SELECT title, body FROM documents WHERE note_id=?1 AND draft=?2",
                        params![id, draft],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(db_error)?;
                let Some((title, old)) = content else {
                    if draft {
                        break;
                    }
                    return Err(format!("笔记 {id} 缺少已保存版本"));
                };
                let body = files::migrate_assets(&root, &id, &old)?;
                if old != body {
                    tx.execute(
                        "UPDATE documents SET body=?3 WHERE note_id=?1 AND draft=?2",
                        params![id, draft, body],
                    )
                    .map_err(db_error)?;
                }
                if draft {
                    tx.execute(
                        "UPDATE markdown SET draft_base=digest WHERE note_id=?1",
                        [&id],
                    )
                    .map_err(db_error)?;
                } else {
                    journals.push(migrate_document(tx, &root, &id, &title, &body)?);
                }
            }
        }
        tx.pragma_update(None, "user_version", VERSION)
            .map_err(db_error)
    })
    .map_err(|reason| {
        format!(
            "旧版笔记库升级失败，原库快照位于 {}。{reason}",
            snapshot.display()
        )
    })?;
    for journal in journals {
        let _ = fs::remove_file(journal);
    }
    Ok(())
}

fn ids(db: &Connection) -> Result<Vec<String>> {
    db.prepare("SELECT id FROM notes ORDER BY id")
        .map_err(db_error)?
        .query_map([], |r| r.get(0))
        .map_err(db_error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(db_error)
}

impl Store {
    pub fn document_path(&self, id: &str) -> Result<PathBuf> {
        let root = self.root.as_ref().ok_or("内存库没有磁盘文件")?;
        let name: String = self
            .library
            .query_row("SELECT name FROM markdown WHERE note_id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(db_error)?
            .ok_or("未找到笔记文件记录")?;
        checked(root, &name)
    }

    pub fn document_id(&self, path: &Path) -> Result<Option<String>> {
        let Some(root) = &self.root else {
            return Ok(None);
        };
        if !path
            .parent()
            .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
        {
            return Ok(None);
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            return Ok(None);
        };
        self.library
            .query_row("SELECT note_id FROM markdown WHERE name=?1", [name], |r| {
                r.get(0)
            })
            .optional()
            .map_err(db_error)
    }

    /// A missing or invalid note should not prevent other notes from opening.
    /// Do not silently promote a stale cached body to an authoritative file.
    pub(super) fn index_files(&self, strict: bool) -> Result<()> {
        if self.root.is_none() || self.local.is_none() {
            return Ok(());
        }
        write(&self.library, |db| {
            for id in ids(db)? {
                if strict && !files::present(&self.document_path(&id)?)? {
                    // A missing file remains missing in a backup. The saved cache
                    // is verified and included in a separate recovery directory.
                    db.execute("UPDATE markdown SET unavailable=1 WHERE note_id=?1", [&id])
                        .map_err(db_error)?;
                } else {
                    self.refresh_saved(&id, strict)?;
                }
            }
            Ok(())
        })
    }

    fn read_owned(&self, id: &str) -> Result<String> {
        let path = self.document_path(id)?;
        let file = files::open_managed(&path)?;
        sync::check_owner(&self.library, id, &file)?;
        read_body(file, &path)
    }

    pub(super) fn refresh_saved(&self, id: &str, strict: bool) -> Result<Option<String>> {
        let body = match self.read_owned(id) {
            Ok(body) => body,
            Err(_) if !strict => {
                self.library
                    .execute(
                        "UPDATE markdown SET unavailable=1 WHERE note_id=?1 AND unavailable=0",
                        [id],
                    )
                    .map_err(db_error)?;
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let digest = sha(&body);
        let (changed, unavailable): (bool, bool) = self
            .library
            .query_row(
                "SELECT digest<>?2,unavailable FROM markdown WHERE note_id=?1",
                params![id, digest.as_slice()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db_error)?;
        if changed || unavailable {
            let update = |tx: &Connection| {
                tx.execute(
                    "UPDATE markdown SET digest=?2, unavailable=0 WHERE note_id=?1",
                    params![id, digest.as_slice()],
                )
                .map_err(db_error)?;
                if changed {
                    tx.execute(
                        "UPDATE documents SET body=?2,updated=?3 WHERE note_id=?1 AND draft=0",
                        params![id, body, now()],
                    )
                    .map_err(db_error)?;
                }
                Ok(())
            };
            if self.library.is_autocommit() {
                write(&self.library, update)?;
            } else {
                update(&self.library)?;
            }
            // As in sync::publish, indexing never invalidates an editor revision.
            // Its original base digest guards both pending and persisted drafts.
        }
        Ok(Some(body))
    }

    pub fn saved_changed(&self, n: &Note) -> Result<bool> {
        let Some(base) = n.base else { return Ok(false) };
        self.library
            .query_row(
                "SELECT digest<>?2 OR unavailable FROM markdown WHERE note_id=?1",
                params![n.id, base.as_slice()],
                |r| r.get(0),
            )
            .map_err(db_error)
    }

    pub(super) fn load_markdown(&self, note: &mut Note, saved_only: bool) -> Result<()> {
        if saved_only {
            // An export uses one saved revision. A pending watcher event must
            // not silently pair newer bytes with an older title or tag list.
            let digest: [u8; 32] = self
                .library
                .query_row(
                    "SELECT digest FROM markdown WHERE note_id=?1 AND unavailable=0
                     AND (draft_base IS NULL OR draft_base=digest)",
                    [&note.id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(db_error)?
                .ok_or("笔记文件缺失或草稿与磁盘版本冲突，请先处理后再导出。")?;
            note.body = self.read_owned(&note.id)?;
            if sha(&note.body) != digest {
                return Err("笔记文件已变化，请按 F5 核对后再导出。".into());
            }
            note.base = Some(digest);
            return Ok(());
        }
        if !note.dirty {
            note.body = if self.local.is_none() {
                self.read_owned(&note.id)?
            } else {
                self.refresh_saved(&note.id, true)?.ok_or("笔记不可用")?
            };
        }
        note.base = Some(
            self.library
                .query_row(
                    "SELECT coalesce(draft_base,digest) FROM markdown WHERE note_id=?1",
                    [&note.id],
                    |r| r.get(0),
                )
                .map_err(db_error)?,
        );
        Ok(())
    }

    /// Call after backup() into the same unpublished, empty staging directory.
    /// Never accept a file that no longer corresponds to the indexed body.
    pub fn backup_documents(&self, dest: &Path) -> Result<()> {
        // Use the frozen database's mappings and digests even when another
        // write took place between the SQLite backup and this copy.
        let sqlite = dest.join("library.sqlite");
        let snapshot = if files::present(&sqlite)? {
            files::regular(&sqlite, false)?;
            Some(Self::open_reader(&sqlite)?)
        } else {
            None
        };
        let index = snapshot.as_ref().unwrap_or(self);
        let mut notes = Vec::new();
        let mut paths = index
            .library
            .prepare(
                "SELECT p.path FROM links l JOIN paths p ON p.id=l.tag_id
             WHERE l.note_id=?1 AND l.draft=?2 ORDER BY l.position",
            )
            .map_err(db_error)?;
        for id in ids(&index.library)? {
            let (name, title, digest, deleted, draft): (
                String,
                String,
                [u8; 32],
                bool,
                Option<String>,
            ) = index
                .library
                .query_row(
                    "SELECT m.name, s.title, m.digest, n.deleted_at IS NOT NULL, d.title
                     FROM notes n JOIN markdown m ON m.note_id=n.id
                     JOIN documents s ON s.note_id=n.id AND s.draft=0
                     LEFT JOIN documents d ON d.note_id=n.id AND d.draft=1 WHERE n.id=?1",
                    [&id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .map_err(db_error)?;
            let original = self.document_path(&id)?;
            let missing = !files::present(&original)?;
            let copy = if missing {
                let recovery = dest.join("missing");
                if !files::present(&recovery)? {
                    fs::create_dir(&recovery).map_err(|e| e.to_string())?;
                }
                files::regular(&recovery, true)?;
                checked(&recovery, &name)?
            } else {
                files::regular(&original, false)?;
                checked(dest, &name)?
            };
            let mut out = File::create_new(&copy).map_err(|e| format!("无法备份 {name}（{e}）"))?;
            let hash = if missing {
                let cached: String = index.library.query_row(
                    "SELECT body FROM documents d JOIN markdown m ON d.note_id=m.note_id WHERE d.note_id=?1 AND draft=0 AND m.unavailable=1",
                    [&id], |r|r.get(0)).map_err(|_|format!("备份期间文件消失（{name}），请重试"))?;
                files::transfer(cached.as_bytes(), &mut out)
            } else {
                let input = files::open_managed(&original)?;
                sync::check_owner(&index.library, &id, &input)?;
                files::transfer(input, &mut out)
            }.map_err(|e| e.to_string())?;
            out.sync_all().map_err(|e| e.to_string())?;
            drop(out);
            if hash
                != files::transfer(files::open_managed(&copy)?, io::sink())
                    .map_err(|e| e.to_string())?
                || hash != format!("{:x}", sha2::digest::Output::<Sha256>::from(digest))
            {
                return Err(format!("备份期间文件发生变化或校验失败（{name}），请重试"));
            }
            let mut tags = |draft: bool| -> Result<Vec<String>> {
                paths
                    .query_map(params![id, draft], |r| r.get(0))
                    .map_err(db_error)?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(db_error)
            };
            let saved = tags(false)?;
            let working = match draft {
                Some(title) => Some(serde_json::json!({"title":title,"tags":tags(true)?})),
                None => None,
            };
            notes.push(serde_json::json!({
                "id":id,"file":name,"title":title,"tags":saved,
                "trashed":deleted,"sha256":hash,"draft":working,"missing":missing,
            }));
        }
        let tags = index
            .tags()?
            .into_iter()
            .map(|tag| {
                serde_json::json!({
                    "id":tag.id, "path":tag.path,
                })
            })
            .collect::<Vec<_>>();
        let doc =
            serde_json::json!({"format":"qinote-documents","version":1,"tags":tags,"notes":notes});
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        write_new(&dest.join("documents.json"), &bytes)
    }
}
