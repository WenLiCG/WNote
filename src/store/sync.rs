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
pub(super) fn identity(file: &File) -> Option<Vec<u8>> {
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
pub(super) fn identity(_: &File) -> Option<Vec<u8>> {
    None
}

struct Tracked {
    id: String,
    name: String,
    digest: [u8; 32],
    unavailable: bool,
    identity: Option<Vec<u8>>,
}

// Older v2 libraries have no identity index until their first background scan.
// Reading or merging a library must never initialize the index as a side effect.
fn has_index(db: &Connection) -> Result<bool> {
    db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='file_identity')",
    )
    .map_err(db_error)?
    .query_row([], |r| r.get(0))
    .map_err(db_error)
}

const RECHECK: &str = "文件归属已变化，请按 F5 核对笔记库后重试。";

// The first 12 bytes are volume + file index. NTFS can transfer a recently
// vacated name's creation time to the incoming file. Accept that timestamp
// only if it is the one previously recorded at this exact destination.
const FILE_KEY: usize = 12;

// A successful publish may change the file index before the next watcher
// notification. A transient lock must not turn a completed save into a failure.
pub(super) fn remember_published(db: &Connection, id: &str, path: &Path) -> Result<()> {
    if !has_index(db)? {
        return Ok(());
    }
    if let Some(key) = files::open_managed(path)
        .ok()
        .and_then(|file| identity(&file))
    {
        db.execute(
            "INSERT INTO file_identity(note_id,identity) VALUES(?1,?2)
             ON CONFLICT(note_id) DO UPDATE SET identity=excluded.identity",
            params![id, key],
        )
        .map_err(db_error)?;
    } else {
        db.execute("DELETE FROM file_identity WHERE note_id=?1", [id])
            .map_err(db_error)?;
    }
    Ok(())
}

// Opening a page, saving or backing up can race the watcher. Check the same
// handle that supplies the bytes, before accepting them under the old ID.
pub(super) fn check_owner(db: &Connection, id: &str, file: &File) -> Result<()> {
    if let Some(key) = identity(file)
        && has_index(db)?
        && db
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM file_identity f
             LEFT JOIN file_identity dst ON dst.note_id=?2
             WHERE f.note_id<>?2 AND substr(f.identity,1,12)=substr(?1,1,12)
             AND (f.identity=?1 OR substr(dst.identity,13)=substr(?1,13)))",
            )
            .map_err(db_error)?
            .query_row(params![key, id], |r| r.get::<_, bool>(0))
            .map_err(db_error)?
    {
        return Err(RECHECK.into());
    }
    Ok(())
}

fn mappings(db: &Connection) -> Result<HashMap<String, Tracked>> {
    let sql = if has_index(db)? {
        "SELECT m.name,m.note_id,m.digest,m.unavailable,f.identity
        FROM markdown m LEFT JOIN file_identity f ON f.note_id=m.note_id"
    } else {
        "SELECT name,note_id,digest,unavailable,NULL FROM markdown"
    };
    db.prepare(sql)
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

fn identities(records: &HashMap<String, Tracked>) -> HashMap<&[u8], Option<&Tracked>> {
    let mut index = HashMap::new();
    for row in records.values() {
        if let Some(key) = row.identity.as_ref().and_then(|v| v.get(..FILE_KEY)) {
            index
                .entry(key)
                .and_modify(|v| *v = None)
                .or_insert(Some(row));
        }
    }
    index
}

fn physical_owner<'a>(
    index: &HashMap<&[u8], Option<&'a Tracked>>,
    dest: Option<&Tracked>,
    physical: Option<&[u8]>,
) -> Result<Option<&'a Tracked>> {
    let Some(key) = physical else { return Ok(None) };
    let Some(owner) = index.get(&key[..FILE_KEY]) else {
        return Ok(None);
    };
    let owner = owner.ok_or(RECHECK)?;
    let old_time = dest.and_then(|r| r.identity.as_ref()?.get(FILE_KEY..));
    Ok(
        (owner.identity.as_deref() == Some(key) || old_time == Some(&key[FILE_KEY..]))
            .then_some(owner),
    )
}

// Replay notifications in order. A -> B -> C followed by D -> B must leave
// C owned by A and B by D. A file identity is stronger than a stale event.
fn rename_hints<'a>(
    records: &'a HashMap<String, Tracked>,
    events: &[(String, String)],
) -> HashMap<String, &'a Tracked> {
    if events.is_empty() {
        return HashMap::new();
    }
    let mut positions: HashMap<_, _> = records.iter().map(|(k, row)| (k.clone(), row)).collect();
    for (old, new) in events {
        let target = new.to_ascii_lowercase();
        if let Some(origin) = positions.remove(&old.to_ascii_lowercase()) {
            positions.insert(target, origin);
        } else {
            positions.remove(&target);
        }
    }
    positions.retain(|key, row| !row.name.eq_ignore_ascii_case(key));
    positions
}

struct Rename<'a> {
    from: &'a Tracked,
    name: String,
    // Deny replacement until the mapping transaction commits.
    _guard: File,
}

fn resolve_renames<'a>(
    records: &'a HashMap<String, Tracked>,
    paths: impl Iterator<Item = PathBuf>,
    events: &[(String, String)],
) -> Result<Vec<Rename<'a>>> {
    let by_id = identities(records);
    let hints = rename_hints(records, events);
    let mut moves = Vec::new();
    let mut claimed = HashSet::new();
    if by_id.is_empty() && hints.is_empty() {
        return Ok(moves);
    }
    for path in paths {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let key = name.to_ascii_lowercase();
        let Ok(file) = files::open_managed(&path) else {
            // Locked or invalid files are reported by the regular read pass.
            continue;
        };
        let physical = identity(&file);
        let matched = physical_owner(&by_id, records.get(&key), physical.as_deref())?
            .or_else(|| hints.get(&key).copied());
        let Some(from) = matched else { continue };
        if !claimed.insert(&from.id) {
            return Err(RECHECK.into());
        }
        if from.name.eq_ignore_ascii_case(name) {
            continue;
        }
        moves.push(Rename {
            from,
            name: name.to_owned(),
            _guard: file,
        });
    }
    Ok(moves)
}

// Merge reads the saved classification without changing the source database.
// Unregistered files are safe to import only if they cannot be an unresolved
// rename of a missing record (which may have been in the trash).
pub(crate) fn source_owners(store: &Store, paths: &[PathBuf]) -> Result<HashMap<String, String>> {
    let records = mappings(&store.library)?;
    let moves = resolve_renames(&records, paths.iter().cloned(), &[])?;
    let mut owners: HashMap<_, _> = records
        .iter()
        .map(|(key, row)| (key.clone(), row.id.clone()))
        .collect();
    for mv in &moves {
        owners.remove(&mv.from.name.to_ascii_lowercase());
    }
    for mv in moves {
        owners.insert(mv.name.to_ascii_lowercase(), mv.from.id.clone());
    }
    let mut seen = HashSet::new();
    let mut unknown = false;
    for path in paths {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if let Some(id) = owners.get(&name) {
            seen.insert(id);
        } else {
            unknown = true;
        }
    }
    if unknown && seen.len() != records.len() {
        return Err(
            "源库中同时存在未登记和缺失的文件，无法确认归属。请先打开源库按 F5 核对。".into(),
        );
    }
    Ok(owners)
}

impl Store {
    // A large merge can outlive the preflight. Verify the open source, not
    // just its name, before reading any bytes under the saved classification.
    pub(crate) fn merge_source(&self, id: Option<&str>, path: &Path) -> Result<File> {
        let file = files::open_managed(path)?;
        check_owner(&self.library, id.unwrap_or_default(), &file)?;
        Ok(file)
    }
}

struct Snapshot {
    body: String,
    hash: [u8; 32],
    stamp: Stamp,
    identity: Option<Vec<u8>>,
}

fn read_body(path: &Path, known: bool) -> io::Result<Snapshot> {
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
    if !meta.is_file() || (!known && meta.len() > MAX_NEW) {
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

fn retitle(tx: &Connection, id: &str, title: &str) -> Result<()> {
    // A manually edited draft title has priority over the new stem.
    tx.execute(
        "UPDATE documents SET title=?2 WHERE note_id=?1 AND draft=1
         AND title=(SELECT title FROM documents WHERE note_id=?1 AND draft=0)",
        params![id, title],
    )
    .map_err(db_error)?;
    tx.execute(
        "UPDATE documents SET title=?2,updated=?3 WHERE note_id=?1 AND draft=0",
        params![id, title, now()],
    )
    .map_err(db_error)?;
    Ok(())
}

// Move only the mappings, never files or saved bodies. Free all moving names
// together so cycles cannot depend on the directory enumeration order.
fn apply_renames(
    store: &Store,
    records: &HashMap<String, Tracked>,
    moves: &[Rename<'_>],
    report: &mut Report,
) -> Result<()> {
    let moving: HashSet<_> = moves.iter().map(|mv| &mv.from.id).collect();
    let root = store.root.as_deref().ok_or("没有本地笔记目录")?;
    write(&store.library, |tx| {
        for mv in moves {
            if !still_current(tx, mv.from)? {
                return Err(RECHECK.into());
            }
            tx.execute(
                "UPDATE markdown SET name=?2 WHERE note_id=?1",
                params![mv.from.id, new_id()],
            )
            .map_err(db_error)?;
            tx.execute("DELETE FROM displaced_name WHERE note_id=?1", [&mv.from.id])
                .map_err(db_error)?;
        }
        for mv in moves {
            let name = &mv.name;
            if let Some(old) = records.get(&name.to_ascii_lowercase())
                && !moving.contains(&old.id)
            {
                // The old name is occupied by another known document. Give
                // the displaced cache an independent, non-overwriting recovery
                // path, and remember its first claim on the original name.
                if !still_current(tx, old)? {
                    return Err(RECHECK.into());
                }
                let stem: String = old.name[..old.name.len() - 3].chars().take(80).collect();
                let recovery = format!("{stem}（待找回-{}）.md", new_id());
                if files::present(&markdown::checked(root, &recovery)?)? {
                    return Err(RECHECK.into());
                }
                tx.execute(
                    "INSERT INTO displaced_name(note_id,name) VALUES(?1,?2)
                    ON CONFLICT(note_id) DO NOTHING",
                    params![old.id, old.name],
                )
                .map_err(db_error)?;
                tx.execute(
                    "UPDATE markdown SET name=?2,unavailable=1 WHERE note_id=?1",
                    params![old.id, recovery],
                )
                .map_err(db_error)?;
                report.changed.push(old.id.clone());
                report.missing += 1;
            }
            retitle(tx, &mv.from.id, name[..name.len() - 3].trim())?;
            tx.execute(
                "UPDATE markdown SET name=?2 WHERE note_id=?1",
                params![mv.from.id, name],
            )
            .map_err(db_error)?;
            report.changed.push(mv.from.id.clone());
        }
        Ok(())
    })
}

// When the colliding file leaves, give the missing note its original path
// back. If both notes are missing, exchange only their vacant reservations.
fn reclaim_displaced(store: &Store, report: &mut Report) -> Result<()> {
    let root = store.root.as_deref().ok_or("没有本地笔记目录")?;
    let db = &store.library;
    let displaced = db.prepare(
        "SELECT d.note_id,d.name,m.unavailable FROM displaced_name d JOIN markdown m USING(note_id)"
    ).map_err(db_error)?.query_map([], |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?,r.get::<_,bool>(2)?)))
        .map_err(db_error)?.collect::<rusqlite::Result<Vec<_>>>().map_err(db_error)?;
    for (id, name, missing) in displaced {
        if !missing {
            // A manual recovery already accepted the alternate filename.
            db.execute("DELETE FROM displaced_name WHERE note_id=?1", [&id])
                .map_err(db_error)?;
            continue;
        }
        let original = markdown::checked(root, &name)?;
        if files::present(&original)? {
            continue;
        }
        write(db, |tx| {
            let alternate = store.document_path(&id)?;
            if files::present(&alternate)? || files::present(&original)? {
                return Ok(());
            }
            let other = store.document_id(&original)?;
            if let Some(other) = &other {
                let freed = tx
                    .execute(
                        "UPDATE markdown SET name=?2 WHERE note_id=?1 AND unavailable=1",
                        params![other, new_id()],
                    )
                    .map_err(db_error)?;
                if freed == 0 {
                    return Ok(());
                }
            }
            tx.execute(
                "UPDATE markdown SET name=?2 WHERE note_id=?1",
                params![id, name],
            )
            .map_err(db_error)?;
            if let Some(other) = other {
                let file = alternate
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or(RECHECK)?;
                tx.execute(
                    "UPDATE markdown SET name=?2 WHERE note_id=?1",
                    params![other, file],
                )
                .map_err(db_error)?;
                report.changed.push(other);
            }
            tx.execute("DELETE FROM displaced_name WHERE note_id=?1", [&id])
                .map_err(db_error)?;
            report.changed.push(id);
            Ok(())
        })?;
    }
    Ok(())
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
                    retitle(tx, &old.id, title)?;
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
        store
            .library
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS file_identity (
                note_id TEXT PRIMARY KEY NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                identity BLOB NOT NULL
             );
             CREATE INDEX IF NOT EXISTS file_identity_key ON file_identity(substr(identity,1,12));
             CREATE TABLE IF NOT EXISTS displaced_name (
                note_id TEXT PRIMARY KEY NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                name TEXT NOT NULL
             );",
            )
            .map_err(db_error)?;
        let mut records = mappings(&store.library)?;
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
            .chain(
                renames
                    .iter()
                    .flat_map(|(a, b)| [a.to_ascii_lowercase(), b.to_ascii_lowercase()]),
            )
            .collect();
        let mut stamps = HashMap::new();
        listed.retain(|key, (name, stamp)| {
            if !full
                && records
                    .get(key)
                    .is_some_and(|r| !r.unavailable && r.name == *name)
                && !hints.contains(key)
                && let Some(stamp) = stamp
                && self.previous.get(name) == Some(stamp)
            {
                stamps.insert(name.clone(), *stamp);
                return false;
            }
            true
        });
        let moves = resolve_renames(
            &records,
            listed
                .values()
                .take_while(|_| !self.cancel.load(Ordering::Relaxed))
                .map(|(name, _)| root.join(name)),
            renames,
        )?;
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(report);
        }
        if !moves.is_empty() {
            apply_renames(store, &records, &moves, &mut report)?;
            drop(moves);
            records = mappings(&store.library)?;
        }
        let by_identity = identities(&records);
        let mut remember = Vec::new();
        for (key, (name, _)) in &listed {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(report);
            }
            let direct = records.get(key);
            let path = root.join(name);
            let snap = match read_body(&path, direct.is_some()) {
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
            // The file may have moved between preflight and reading. A later
            // notification can retry, but this pass must not cross two IDs.
            if let Some(owner) = physical_owner(&by_identity, direct, snap.identity.as_deref())?
                && direct.is_none_or(|row| owner.id != row.id)
            {
                report.skipped += 1;
                continue;
            }
            let id = if let Some(row) = direct
                && !row.unavailable
                && row.digest == snap.hash
                && *name == row.name
            {
                row.id.clone()
            } else {
                let Some(id) = publish(store, &path, name, direct, &snap)? else {
                    // Another writer just replaced or registered the path; try it
                    // again on the next notification rather than caching this read.
                    continue;
                };
                if direct.is_none() {
                    report.added += 1;
                }
                report.changed.push(id.clone());
                id
            };
            if direct.and_then(|r| r.identity.as_ref()) != snap.identity.as_ref() {
                remember.push((id, name, snap.hash, snap.identity));
            }
            stamps.insert(name.clone(), snap.stamp);
        }
        for (key, row) in &records {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(report);
            }
            if !listed.contains_key(key) && !stamps.contains_key(&row.name) {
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
                        tx.execute("DELETE FROM file_identity WHERE note_id=?1
                            AND EXISTS(SELECT 1 FROM markdown WHERE note_id=?1 AND name=?2 AND digest=?3)",
                            params![id, name, digest.as_slice()])
                            .map_err(db_error)?;
                    }
                }
                Ok(())
            })?;
        }
        reclaim_displaced(store, &mut report)?;
        // One scan can both rename and update or mark missing the same ID.
        let mut seen = HashSet::new();
        report.changed.retain(|id| seen.insert(id.clone()));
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
                files::move_new(tmp, &path).map_err(|e| format!("无法在原位置恢复正文，{e}"))?;
                remember_published(tx, id, &path)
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
    fn chained_notifications_work_before_the_first_identity_scan() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let a = db.create("A", "first", &[])?;
        let d = db.create("D", "second", &[])?;
        let events = [
            ("A.md".to_owned(), "B.md".to_owned()),
            ("B.md".to_owned(), "C.md".to_owned()),
            ("D.md".to_owned(), "B.md".to_owned()),
        ];
        for (from, to) in &events {
            fs::rename(temp.0.join(from), temp.0.join(to)).unwrap();
        }
        let report = Scanner::default().scan(&db, &[], &events, false)?;
        assert_eq!((report.added, report.missing), (0, 0));
        assert_eq!(db.document_path(&a)?, temp.0.join("C.md"));
        assert_eq!(db.document_path(&d)?, temp.0.join("B.md"));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn swapped_files_cannot_change_owners_before_the_scan() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let a = db.create("A", "first", &["one".into()])?;
        let b = db.create("B", "second", &["two".into()])?;
        let mut scanner = Scanner::default();
        scanner.scan(&db, &[], &[], true)?;
        let (x, y) = (db.document_path(&a)?, db.document_path(&b)?);
        let tmp = temp.0.join("swap");
        fs::rename(&x, &tmp).unwrap();
        fs::rename(&y, &x).unwrap();
        fs::rename(&tmp, &y).unwrap();
        assert!(db.load(&a).is_err());
        assert!(db.backup(&temp.0.join("bad.sqlite")).is_err());
        assert_eq!(db.search("first")?, [a.as_str()]);
        let report = scanner.scan(&db, &[], &[], true)?;
        assert_eq!((report.added, report.missing), (0, 0));
        assert_eq!(db.document_path(&a)?, y);
        assert_eq!(db.document_path(&b)?, x);
        assert_eq!(db.load(&a)?.tags, ["one"]);
        assert_eq!(db.load(&b)?.body, "second");

        // A replacement at the same path has no competing known owner.
        fs::rename(&x, &tmp).unwrap();
        fs::write(&x, "editor replacement").unwrap();
        scanner.scan(&db, &[], &[], true)?;
        assert_eq!(db.load(&b)?.body, "editor replacement");
        assert_eq!(db.load(&b)?.tags, ["two"]);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn replacing_a_note_then_immediately_renaming_it_protects_the_other_cache() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let a = db.create("A", "first", &["one".into()])?;
        let mut scanner = Scanner::default();
        scanner.scan(&db, &[], &[], true)?;
        let b = db.create("B", "second", &["two".into()])?;
        let mut edited = db.load(&a)?;
        edited.body = "replaced".into();
        db.save_current(&mut edited)?;

        // Neither the create nor the replace has been seen by the worker.
        let occupied = db.document_path(&b)?;
        fs::rename(&occupied, temp.0.join("away")).unwrap();
        fs::rename(db.document_path(&a)?, &occupied).unwrap();
        assert!(db.load(&b).is_err());
        assert_eq!(db.search("second")?, [b.as_str()]);
        scanner.scan(&db, &[], &[], true)?;
        assert_eq!(db.document_path(&a)?, occupied);
        assert_eq!(db.load(&a)?.body, "replaced");
        db.restore_cached(&b)?;
        assert_eq!(db.load(&b)?.body, "second");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn occupied_name_can_recover_both_notes_without_touching_the_incoming_file() -> Result<()> {
        let temp = Sandbox::new();
        let db = temp.open();
        let a = db.create("A", "first", &["one".into()])?;
        let b = db.create("B", "second", &["two".into()])?;
        let mut scanner = Scanner::default();
        scanner.scan(&db, &[], &[], true)?;
        let occupied = db.document_path(&b)?;
        fs::rename(&occupied, temp.0.join("away")).unwrap();
        fs::rename(db.document_path(&a)?, &occupied).unwrap();
        assert!(db.load(&b).is_err());
        scanner.scan(&db, &[], &[], true)?;
        assert_eq!(db.document_path(&a)?, occupied);
        assert_ne!(db.document_path(&b)?, occupied);
        db.restore_cached(&b)?;
        scanner.scan(&db, &[], &[], true)?;
        assert_eq!(db.load(&a)?.body, "first");
        assert_eq!(db.load(&b)?.body, "second");
        assert_eq!(db.load(&b)?.tags, ["two"]);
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
        let snapshot = read_body(&path, true).unwrap();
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
