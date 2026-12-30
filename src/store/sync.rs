//! Reconcile only Markdown files in the library root. File I/O and hashing
//! happen on the scanner thread, outside SQLite write transactions. A scan
//! never writes to a Markdown file, removes a note or modifies a draft body.

use super::*;
use crate::files;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const MAX_NEW: u64 = 32 << 20;

#[derive(Default, Debug)]
pub struct Report {
    pub changed: Vec<String>,
    pub added: usize,
    pub missing: usize,
    pub skipped: usize,
}

#[derive(Default)]
pub struct Scanner {
    previous: HashMap<String, Stamp>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq)]
struct Stamp {
    bytes: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

impl From<&fs::Metadata> for Stamp {
    fn from(m: &fs::Metadata) -> Self {
        Self {
            bytes: m.len(),
            modified: m.modified().ok(),
            created: m.created().ok(),
        }
    }
}

// A file index may be reused. Include volume and creation time, and never
// infer a rename solely from two documents having the same contents.
#[cfg(windows)]
fn identity(file: &File) -> Option<Vec<u8>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle and info is a valid writable output buffer.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.nNumberOfLinks != 1
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0)
    {
        return None;
    }
    Some(
        [
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect(),
    )
}

#[cfg(not(windows))]
fn identity(_: &File) -> Option<Vec<u8>> {
    None
}

struct Tracked {
    id: String,
    name: String,
    digest: [u8; 32],
    unavailable: bool,
    identity: Option<Vec<u8>>,
}

fn mappings(db: &Connection) -> Result<HashMap<String, Tracked>> {
    // Ancillary index, rebuilt on the first background pass of older v2 libraries.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS file_identity (
        note_id TEXT PRIMARY KEY NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        identity BLOB NOT NULL
    )",
    )
    .map_err(db_error)?;
    db.prepare(
        "SELECT m.name,m.note_id,m.digest,m.unavailable,f.identity
        FROM markdown m LEFT JOIN file_identity f ON f.note_id=m.note_id",
    )
    .map_err(db_error)?
    .query_map([], |r| {
        let name: String = r.get(0)?;
        Ok((
            name.to_ascii_lowercase(),
            Tracked {
                name,
                id: r.get(1)?,
                digest: r.get(2)?,
                unavailable: r.get(3)?,
                identity: r.get(4)?,
            },
        ))
    })
    .map_err(db_error)?
    .collect::<rusqlite::Result<_>>()
    .map_err(db_error)
}

struct Snapshot {
    body: String,
    hash: [u8; 32],
    stamp: Stamp,
    identity: Option<Vec<u8>>,
}

fn read_body(path: &Path, known: impl FnOnce(Option<&Vec<u8>>) -> bool) -> io::Result<Snapshot> {
    files::regular(path, false).map_err(io::Error::other)?;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
        };
        // Let a concurrent editor safely replace the file while this reader
        // still holds the old handle. The mapping and new handle are checked
        // again at publication before any cached text can change.
        opts.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let mut file = opts.open(path)?;
    let meta = file.metadata()?;
    let identity = identity(&file);
    let new = !known(identity.as_ref());
    if !meta.is_file() || (new && meta.len() > MAX_NEW) {
        return Err(io::Error::other(
            "仅支持不超过 32 MiB 的普通 Markdown 新文件",
        ));
    }
    let mut body = String::new();
    file.read_to_string(&mut body)?;
    if body.contains('\0') {
        return Err(io::Error::other("无法收录二进制内容"));
    }
    Ok(Snapshot {
        hash: Sha256::digest(body.as_bytes()).into(),
        body,
        stamp: Stamp::from(&meta),
        identity,
    })
}

fn still_current(tx: &Connection, tracked: &Tracked) -> Result<bool> {
    tx.query_row("SELECT EXISTS(SELECT 1 FROM markdown WHERE note_id=?1 AND name=?2 COLLATE BINARY AND digest=?3 AND unavailable=?4)",
        params![tracked.id,tracked.name,tracked.digest.as_slice(),tracked.unavailable], |r|r.get(0)).map_err(db_error)
}

fn mark_missing(store: &Store, row: &Tracked, report: &mut Report, absent: bool) -> Result<()> {
    if row.unavailable {
        return Ok(());
    }
    write(&store.library, |tx| {
        if !still_current(tx, row)? || (absent && files::present(&store.document_path(&row.id)?)?) {
            return Ok(());
        }
        tx.execute(
            "UPDATE markdown SET unavailable=1 WHERE note_id=?1",
            [&row.id],
        )
        .map_err(db_error)?;
        report.changed.push(row.id.clone());
        report.missing += 1;
        Ok(())
    })
}

// Do not increment notes.rev here. The UI may have input that hasn't been
// checkpointed yet. The editor's original content hash guards the next save.
fn publish(
    store: &Store,
    path: &Path,
    name: &str,
    row: Option<&Tracked>,
    snap: &Snapshot,
) -> Result<Option<String>> {
    write(&store.library, |tx| {
        if let Some(old) = row {
            if !still_current(tx, old)? {
                return Ok(None);
            }
            if !name.eq_ignore_ascii_case(&old.name)
                && files::present(&store.document_path(&old.id)?)?
            {
                return Ok(None);
            }
        }
        if store
            .document_id(path)?
            .is_some_and(|id| row.is_none_or(|old| id != old.id))
        {
            return Ok(None);
        }
        let Ok(handle) = files::open_managed(path) else {
            return Ok(None);
        };
        let meta = handle.metadata().map_err(|e| e.to_string())?;
        if Stamp::from(&meta) != snap.stamp || identity(&handle) != snap.identity {
            return Ok(None);
        }
        let title = name[..name.len() - 3].trim();
        let id = match row {
            Some(old) => {
                if name != old.name {
                    // A manually edited draft title has priority over the new stem.
                    tx.execute(
                        "UPDATE documents SET title=?2 WHERE note_id=?1 AND draft=1
                        AND title=(SELECT title FROM documents WHERE note_id=?1 AND draft=0)",
                        params![old.id, title],
                    )
                    .map_err(db_error)?;
                    tx.execute(
                        "UPDATE documents SET title=?2,updated=?3 WHERE note_id=?1 AND draft=0",
                        params![old.id, title, now()],
                    )
                    .map_err(db_error)?;
                }
                if snap.hash != old.digest {
                    tx.execute(
                        "UPDATE documents SET body=?2,updated=?3 WHERE note_id=?1 AND draft=0",
                        params![old.id, snap.body, now()],
                    )
                    .map_err(db_error)?;
                }
                tx.execute(
                    "UPDATE markdown SET name=?2,digest=?3,unavailable=0 WHERE note_id=?1",
                    params![old.id, name, snap.hash.as_slice()],
                )
                .map_err(db_error)?;
                old.id.clone()
            }
            None => {
                let id = new_id();
                tx.execute("INSERT INTO notes(id) VALUES (?1)", [&id])
                    .map_err(db_error)?;
                put_document(tx, &id, false, title, &snap.body, &[])?;
                tx.execute(
                    "INSERT INTO markdown(note_id,name,digest) VALUES(?1,?2,?3)",
                    params![id, name, snap.hash.as_slice()],
                )
                .map_err(db_error)?;
                id
            }
        };
        Ok(Some(id))
    })
}

impl Scanner {
    pub fn with_cancel(cancel: Arc<AtomicBool>) -> Self {
        Self {
            cancel,
            ..Self::default()
        }
    }

    pub fn scan(
        &mut self,
        store: &Store,
        names: &[String],
        renames: &[(String, String)],
        full: bool,
    ) -> Result<Report> {
        let root = store.root.as_deref().ok_or("没有本地笔记目录")?;
        files::regular(root, true)?;
        let mut report = Report::default();
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(report);
        }
        let records = mappings(&store.library)?;
        let mut listed = HashMap::new();
        for entry in fs::read_dir(root).map_err(|e| format!("无法读取笔记库目录，{e}"))? {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(report);
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let key = name.to_ascii_lowercase();
            if !key.ends_with(".md")
                || (!records.contains_key(&key)
                    && (name.starts_with(['.', '~']) || name.trim().eq_ignore_ascii_case(".md")))
                || markdown::checked(root, &name).is_err()
            {
                continue;
            }
            let stamp = entry
                .metadata()
                .ok()
                .filter(|m| m.is_file())
                .map(|m| Stamp::from(&m));
            listed.insert(key, (name, stamp));
        }
        let hints: HashSet<_> = names
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .chain(renames.iter().map(|(_, s)| s.to_ascii_lowercase()))
            .collect();
        let mut by_identity = HashMap::new();
        for old in records.values() {
            if let Some(key) = old.identity.as_ref() {
                by_identity
                    .entry(key)
                    .and_modify(|r| *r = None)
                    .or_insert(Some(old));
            }
        }
        let mut paired = HashSet::new();
        let mut stamps = HashMap::new();
        let mut remember = Vec::new();
        for (key, (name, stamp)) in &listed {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(report);
            }
            let direct = records.get(key);
            if !full
                && direct.is_some_and(|r| !r.unavailable && r.name == *name)
                && !hints.contains(key)
                && let Some(stamp) = stamp
                && self.previous.get(name) == Some(stamp)
            {
                stamps.insert(name.clone(), *stamp);
                continue;
            }
            let path = root.join(name);
            let precise = renames
                .iter()
                .find(|(_, new)| name.eq_ignore_ascii_case(new))
                .and_then(|(old, _)| records.get(&old.to_ascii_lowercase()))
                .filter(|r| !listed.contains_key(&r.name.to_ascii_lowercase()));
            let snap = match read_body(&path, |identity| {
                direct.is_some()
                    || precise.is_some()
                    || identity.is_some_and(|key| by_identity.get(key).is_some_and(Option::is_some))
            }) {
                Ok(snapshot) => snapshot,
                Err(e) => {
                    report.skipped += 1;
                    // An editor can hold an exclusive lock while saving. Retry
                    // on its next notification without reporting the note lost.
                    if matches!(e.raw_os_error(), Some(32 | 33)) {
                        continue;
                    }
                    if let Some(row) = direct {
                        mark_missing(store, row, &mut report, false)?;
                    }
                    continue;
                }
            };
            let candidate = precise.or_else(|| {
                snap.identity
                    .as_ref()
                    .and_then(|ident| by_identity.get(ident).copied().flatten())
            });
            let old = direct.or_else(|| {
                candidate.filter(|r| {
                    !paired.contains(&r.id) && !listed.contains_key(&r.name.to_ascii_lowercase())
                })
            });
            let id = if let Some(row) = old
                && !row.unavailable
                && row.digest == snap.hash
                && *name == row.name
            {
                row.id.clone()
            } else {
                let Some(id) = publish(store, &path, name, old, &snap)? else {
                    // Another writer just replaced or registered the path; try it
                    // again on the next notification rather than caching this read.
                    continue;
                };
                if old.is_none() {
                    report.added += 1;
                }
                report.changed.push(id.clone());
                id
            };
            paired.insert(id.clone());
            if old.and_then(|r| r.identity.as_ref()) != snap.identity.as_ref() {
                remember.push((id, name, snap.hash, snap.identity));
            }
            stamps.insert(name.clone(), snap.stamp);
        }
        for (key, row) in &records {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(report);
            }
            if !listed.contains_key(key) && !paired.contains(&row.id) {
                mark_missing(store, row, &mut report, true)?;
            }
        }
        // Existing libraries may need hundreds of identities on first use.
        // Persist only lightweight identity information together, never bodies.
        if !remember.is_empty() {
            write(&store.library, |tx| {
                let mut add = tx
                    .prepare(
                        "INSERT INTO file_identity(note_id,identity)
                    SELECT note_id,?4 FROM markdown WHERE note_id=?1 AND name=?2 AND digest=?3
                    ON CONFLICT(note_id) DO UPDATE SET identity=excluded.identity",
                    )
                    .map_err(db_error)?;
                for (id, name, digest, ident) in remember {
                    if let Some(identity) = ident {
                        add.execute(params![id, name, digest.as_slice(), identity])
                            .map_err(db_error)?;
                    } else {
                        tx.execute("DELETE FROM file_identity WHERE note_id=?1", [id])
                            .map_err(db_error)?;
                    }
                }
                Ok(())
            })?;
        }
        self.previous = stamps;
        Ok(report)
    }
}

impl Store {
    pub fn restore_cached(&self, id: &str) -> Result<()> {
        let (body, hash): (String, [u8; 32]) = self
            .library
            .query_row(
                "SELECT d.body,m.digest FROM documents d JOIN markdown m USING(note_id)
             WHERE d.note_id=?1 AND d.draft=0",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db_error)?;
        if <[u8; 32]>::from(Sha256::digest(body.as_bytes())) != hash {
            return Err("已保存的正文缓存和摘要不一致，请选择备份恢复。".into());
        }
        self.restore_copy(id, &body, Some(hash))
    }

    pub fn relink(&self, id: &str, path: &Path) -> Result<()> {
        files::local(path)?;
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            return Err("请选择 .md 文件".into());
        }
        let mut body = String::new();
        files::open_managed(path)?
            .read_to_string(&mut body)
            .map_err(|e| format!("无法读取 UTF-8 Markdown，{e}"))?;
        if body.contains('\0') {
            return Err("请选择 UTF-8 Markdown 正文。".into());
        }
        self.restore_copy(id, &body, None)
    }

    fn restore_copy(&self, id: &str, body: &str, expected: Option<[u8; 32]>) -> Result<()> {
        let root = self.root.as_deref().ok_or("没有本地笔记目录")?;
        files::regular(root, true)?;
        let path = self.document_path(id)?;
        let digest: [u8; 32] = Sha256::digest(body.as_bytes()).into();
        markdown::staged(root, body, |tmp| {
            write(&self.library, |tx| {
                if path != self.document_path(id)? || files::present(&path)? {
                    return Err("原文件已存在或位置已变化，请刷新后再试，未覆盖任何文件。".into());
                }
                let (missing, saved): (bool, [u8; 32]) = tx
                    .query_row(
                        "SELECT unavailable,digest FROM markdown WHERE note_id=?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(db_error)?;
                if !missing || expected.is_some_and(|hash| hash != saved) {
                    return Err("记录已变化，请刷新后再试。".into());
                }
                tx.execute(
                    "UPDATE markdown SET unavailable=0,digest=?2 WHERE note_id=?1",
                    params![id, digest.as_slice()],
                )
                .map_err(db_error)?;
                if digest != saved {
                    tx.execute(
                        "UPDATE documents SET body=?2,updated=?3 WHERE note_id=?1 AND draft=0",
                        params![id, body, now()],
                    )
                    .map_err(db_error)?;
                }
                files::move_new(tmp, &path).map_err(|e| format!("无法在原位置恢复正文，{e}"))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("qinote-index-{}", new_id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn open(&self) -> Store {
            Store::open_deferred(&self.0.join("library.sqlite")).unwrap()
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn scan_adopts_plain_root_markdown_once_and_leaves_bytes_in_place() -> Result<()> {
        let temp = Sandbox::new();
        let store = temp.open();
        let path = temp.0.join("英语学习.MD");
        let body = "你好\r\n![示例](图.png)\r\n";
        fs::write(&path, body).unwrap();
        fs::write(temp.0.join("不可读.md"), [0xff, 0xfe]).unwrap();
        fs::write(temp.0.join("~$临时.md"), "跳过").unwrap();
        fs::write(temp.0.join("文本.txt"), "跳过").unwrap();
        fs::create_dir(temp.0.join("assets")).unwrap();
        fs::write(temp.0.join("assets/附件.md"), "跳过").unwrap();
        let mut scanner = Scanner::default();
        let r = scanner.scan(&store, &[], &[], true)?;
        assert_eq!(r.added, 1);
        assert_eq!(r.skipped, 1);
        let id = store.document_id(&path)?.unwrap();
        let n = store.load(&id)?;
        assert_eq!(n.title, "英语学习");
        assert!(n.tags.is_empty());
        assert_eq!(n.body, body);
        assert_eq!(store.notes()?.len(), 1);
        assert_eq!(store.document_path(&id)?, path);
        assert!(scanner.scan(&store, &[], &[], false)?.changed.is_empty());
        assert_eq!(fs::read(path).unwrap(), body.as_bytes());
        Ok(())
    }

    #[test]
    fn externally_changed_text_never_becomes_the_base_of_pending_input() -> Result<()> {
        let temp = Sandbox::new();
        let ui = temp.open();
        let id = ui.create("日记", "旧版本", &[])?;
        let path = ui.document_path(&id)?;
        let worker = temp.open();
        let mut scanner = Scanner::default();
        scanner.scan(&worker, &[], &[], true)?;
        let mut active = ui.load(&id)?;
        active.body = "尚未自动保存".into();
        let stamp = fs::metadata(&path).unwrap().modified().unwrap();
        fs::write(&path, "新版本").unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        let r = scanner.scan(&worker, &["日记.md".into()], &[], false)?;
        assert_eq!(r.changed, [id.as_str()]);
        assert_eq!(ui.search("新版本")?, [id.as_str()]);
        assert!(ui.save(&active).is_err());
        ui.draft(&active)?;
        fs::write(&path, "再编辑").unwrap();
        scanner.scan(&worker, &[], &[], true)?;
        let current = ui.load(&id)?;
        assert_eq!(current.body, active.body);
        assert_eq!(current.base, active.base);
        assert!(ui.save(&current).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "再编辑");
        Ok(())
    }

    #[test]
    fn missing_and_invalid_files_keep_drafts_and_restore_without_clobbering() -> Result<()> {
        let temp = Sandbox::new();
        let store = temp.open();
        let id = store.create("遗失", "存盘内容", &["分类/子类".into()])?;
        let path = store.document_path(&id)?;
        let mut draft = store.load(&id)?;
        draft.body = "另有草稿".into();
        store.draft(&draft)?;
        let mut scanner = Scanner::default();
        fs::remove_file(&path).unwrap();
        assert_eq!(scanner.scan(&store, &[], &[], true)?.missing, 1);
        assert!(!path.exists());
        assert_eq!(store.load(&id)?.body, draft.body);
        store.restore_cached(&id)?;
        assert_eq!(fs::read_to_string(&path).unwrap(), "存盘内容");
        assert_eq!(store.load(&id)?.tags, ["分类/子类"]);
        fs::write(&path, b"A\0B\0").unwrap();
        assert_eq!(scanner.scan(&store, &[], &[], true)?.missing, 1);
        assert!(store.refresh_saved(&id, true).is_err());
        fs::remove_file(&path).unwrap();
        store.restore_cached(&id)?;
        assert_eq!(fs::read_to_string(&path).unwrap(), "存盘内容");
        fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(scanner.scan(&store, &[], &[], false)?.missing, 1);
        assert!(store.restore_cached(&id).is_err());
        assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe]);
        fs::remove_file(&path).unwrap();
        let source_id = store.create("他处", "恢复副本", &[])?;
        let source = store.document_path(&source_id)?;
        store.relink(&id, &source)?;
        assert_eq!(store.document_id(&source)?.unwrap(), source_id);
        assert_eq!(fs::read_to_string(&source).unwrap(), "恢复副本");
        assert_eq!(fs::read_to_string(&path).unwrap(), "恢复副本");
        assert_eq!(store.load(&id)?.body, draft.body);
        assert!(store.save(&draft).is_err());
        assert!(store.relink(&id, &source).is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn offline_rename_preserves_identity_and_a_copy_is_a_separate_note() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let id = db.create("原名", "可重复的正文", &["工作".into()])?;
        let old = db.document_path(&id)?;
        Scanner::default().scan(&db, &[], &[], true)?;
        drop(db);
        let renamed = temp.0.join("改名.md");
        let copy = temp.0.join("复制.md");
        fs::rename(&old, &renamed).unwrap();
        fs::copy(&renamed, &copy).unwrap();
        let db = temp.open();
        let mut scanner = Scanner::default();
        let report = scanner.scan(&db, &[], &[], true)?;
        assert_eq!(report.missing, 0);
        assert_eq!(report.added, 1);
        assert_eq!(db.document_path(&id)?, renamed);
        assert_eq!(db.load(&id)?.tags, ["工作"]);
        assert_eq!(db.load(&id)?.title, "改名");
        assert_ne!(db.document_id(&copy)?.unwrap(), id);
        assert_eq!(db.notes()?.len(), 2);
        let mut note = db.load(&id)?;
        note.title = "应用内改名".into();
        db.save_current(&mut note)?;
        let r = scanner.scan(
            &db,
            &[],
            &[("改名.md".into(), "应用内改名.md".into())],
            false,
        )?;
        assert_eq!((r.added, r.missing), (0, 0));
        assert_eq!(db.notes()?.len(), 2);
        Ok(())
    }

    #[test]
    fn paired_rename_keeps_explicit_draft_title_and_rejects_a_stale_read() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let id = db.create("旧", "内容", &[])?;
        let mut draft = db.load(&id)?;
        draft.title = "草稿标题".into();
        db.draft(&draft)?;
        let path = temp.0.join("新.md");
        fs::rename(db.document_path(&id)?, &path).unwrap();
        let mut scanner = Scanner::default();
        let r = scanner.scan(&db, &[], &[("旧.md".into(), "新.md".into())], false)?;
        assert_eq!(r.changed, [id.as_str()]);
        assert_eq!(db.load(&id)?.title, "草稿标题");
        db.discard(&id)?;
        let mut current = db.load(&id)?;
        assert_eq!(current.title, "新");
        let rows = mappings(&db.library)?;
        let snapshot = read_body(&path, |_| true).unwrap();
        current.body = "随后写入".into();
        db.save_current(&mut current)?;
        let applied = publish(&db, &path, "新.md", rows.get("新.md"), &snapshot)?;
        assert!(applied.is_none());
        assert_eq!(db.load(&id)?.body, "随后写入");
        let stop = Arc::new(AtomicBool::new(true));
        let mut cancelled = Scanner::with_cancel(stop);
        fs::write(temp.0.join("不能登记.md"), "待收录").unwrap();
        assert!(cancelled.scan(&db, &[], &[], true)?.changed.is_empty());
        assert_eq!(db.notes()?.len(), 1);
        Ok(())
    }
}
