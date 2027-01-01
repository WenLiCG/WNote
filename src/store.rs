//! The tag tree is independent of the filesystem. Only direct links are stored.
//! Markdown files own saved content. SQLite keeps a search cache, tags and private drafts.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use memchr::memmem::Finder;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, backup::Backup,
    params,
};
use ulid::Ulid;
use unicode_normalization::UnicodeNormalization;

mod batch;
pub(crate) mod cloud;
mod markdown;
pub mod sync;
#[cfg(test)]
mod tests;

type Result<T> = std::result::Result<T, String>;

const LIBRARY_ID: u32 = u32::from_be_bytes(*b"TN01");
const SESSION_ID: u32 = u32::from_be_bytes(*b"TS01");
const VERSION: u32 = 2;

const SCHEMA: &str = "
    CREATE TABLE notes (
        id TEXT PRIMARY KEY NOT NULL,
        rev INTEGER NOT NULL DEFAULT 1,
        deleted_at INTEGER
    );
    CREATE TABLE documents (
        note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
        draft INTEGER NOT NULL CHECK (draft IN (0, 1)),
        title TEXT NOT NULL,
        updated INTEGER NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (note_id, draft)
    );
    CREATE TABLE tags (
        id TEXT PRIMARY KEY NOT NULL,
        parent TEXT REFERENCES tags(id) DEFERRABLE INITIALLY DEFERRED,
        name TEXT NOT NULL,
        name_key TEXT NOT NULL
    );
    CREATE UNIQUE INDEX siblings ON tags(ifnull(parent,''), name_key);
    CREATE INDEX tag_children ON tags(parent);
    CREATE TABLE links (
        note_id TEXT NOT NULL,
        draft INTEGER NOT NULL,
        tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        PRIMARY KEY (note_id, draft, tag_id),
        FOREIGN KEY (note_id, draft) REFERENCES documents(note_id, draft) ON DELETE CASCADE
    );
    CREATE INDEX tag_links ON links(tag_id);

    CREATE VIEW effective AS
        SELECT n.id, n.rev, n.deleted_at, d.draft, d.title, d.updated, d.body
        FROM notes n JOIN documents d
        ON d.note_id = n.id AND d.draft = EXISTS (
            SELECT 1 FROM documents WHERE note_id = n.id AND draft = 1
        );
    CREATE VIEW paths AS
        WITH RECURSIVE tree(id, name, path, sort_key, depth) AS (
            SELECT id, name, name, name_key, 0 FROM tags WHERE parent IS NULL
            UNION ALL
            SELECT t.id, t.name, p.path || '/' || t.name, p.sort_key || char(31) || t.name_key,
                   p.depth + 1 FROM tags t JOIN tree p ON t.parent = p.id
        )
        SELECT * FROM tree;
";

const SESSION_SCHEMA: &str = "
    CREATE TABLE session (slot INTEGER PRIMARY KEY CHECK(slot=1), state TEXT NOT NULL);
";

#[derive(Clone, Debug)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub saved_title: String,
    pub body: String,
    pub tags: Vec<String>,
    pub dirty: bool,
    pub deleted: bool,
    pub rev: i64,
    pub base: Option<[u8; 32]>,
}

impl Note {
    // A directory scan can rename the saved file while the close dialog is open.
    fn title_for<'a>(&'a self, current: &'a str) -> &'a str {
        if self.title == self.saved_title {
            current
        } else {
            &self.title
        }
    }
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub id: String,
    pub rev: i64,
    pub title: String,
    pub tags: Vec<String>,
    pub dirty: bool,
    pub deleted: bool,
    pub updated: i64,
    pub unavailable: bool,
    pub conflict: bool,
}

impl Summary {
    pub fn in_branch(&self, path: &str) -> bool {
        self.tags.iter().any(|tag| {
            tag == path
                || tag
                    .strip_prefix(path)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    }
}

#[derive(Clone, Debug)]
pub struct Tag {
    pub id: String,
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub count: usize,
}

pub struct Store {
    library: Connection,
    search_cache: std::cell::RefCell<Option<SearchResult>>,
    root: Option<PathBuf>,
    sync_changed: std::cell::Cell<bool>,
    // External file drafts belong to the device, not to a portable library backup.
    local: Option<Connection>,
}

type SearchRecord = (String, Vec<u8>, Vec<u8>);

struct SearchResult {
    version: (i64, u64),
    query: String,
    ids: Vec<String>,
    // Only retain a small library. Large ones are streamed from SQLite.
    records: Option<Vec<SearchRecord>>,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub(crate) fn new_id() -> String {
    Ulid::new().to_string().to_ascii_lowercase()
}

pub(crate) fn copy_title(title: &str, suffix: &str) -> String {
    // The copy can become the only surviving record of a local title.
    if title.chars().count() + suffix.chars().count() <= 1024 {
        format!("{title}{suffix}")
    } else {
        title.to_owned()
    }
}

pub(crate) trait Sql<T> {
    fn sql(self) -> Result<T>;
}

impl<T> Sql<T> for rusqlite::Result<T> {
    fn sql(self) -> Result<T> {
        self.map_err(|error| format!("笔记库操作失败（{error}）"))
    }
}

pub(crate) fn transaction<T>(
    db: &Connection,
    f: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate).sql()?;
    let result = f(&tx)?;
    tx.commit().sql()?;
    Ok(result)
}

pub(crate) fn exists(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<bool> {
    db.prepare_cached(sql).sql()?.exists(args).sql()
}

pub(crate) fn scalar<T: rusqlite::types::FromSql>(
    db: &Connection,
    sql: &str,
    args: impl rusqlite::Params,
) -> rusqlite::Result<T> {
    db.prepare_cached(sql)?.query_row(args, |row| row.get(0))
}

fn strings(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<String>> {
    db.prepare_cached(sql)
        .sql()?
        .query_map(args, |r| r.get(0))
        .sql()?
        .collect::<rusqlite::Result<_>>()
        .sql()
}

fn query_ids(db: &Connection, sql: &str) -> Result<Vec<String>> {
    strings(db, sql, [])
}

fn write<T>(db: &Connection, action: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    transaction(db, |tx| {
        let result = action(tx)?;
        cloud::capture(tx)?;
        Ok(result)
    })
}

fn connect(path: &Path, app_id: u32, schema: &str, readonly: bool) -> Result<Connection> {
    let expected = if app_id == LIBRARY_ID { VERSION } else { 1 };
    let flags = if readonly {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    };
    let db = Connection::open_with_flags(path, flags).sql()?;
    db.busy_timeout(Duration::from_secs(2)).sql()?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")
        .sql()?;
    let kind: u32 = scalar(&db, "PRAGMA application_id", []).sql()?;
    let version: u32 = scalar(&db, "PRAGMA user_version", []).sql()?;
    if !readonly && kind == 0 && version == 0 {
        write(&db, |tx| {
            let occupied: bool = scalar(
                tx,
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%')",
                [],
            )
            .sql()?;
            if occupied {
                return Err("目标文件已有其他数据，未初始化笔记库".into());
            }
            tx.execute_batch(schema).sql()?;
            if app_id == LIBRARY_ID {
                tx.execute_batch(markdown::SCHEMA).sql()?;
            }
            tx.pragma_update(None, "application_id", app_id).sql()?;
            tx.pragma_update(None, "user_version", expected).sql()?;
            Ok(())
        })?;
    } else if !readonly && app_id == LIBRARY_ID && kind == LIBRARY_ID && version == 1 {
        markdown::migrate(&db, path)?;
    } else if kind != app_id
        || (version != expected && !(app_id == LIBRARY_ID && version == cloud::VERSION))
    {
        return Err("文件类型或笔记库版本不兼容，未修改原文件".into());
    }
    // Only change a validated, writable local database. Keep FULL durability.
    // The backup path uses SQLite's snapshot API, never a live file copy.
    if !readonly && path != Path::new(":memory:") {
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
            .sql()?;
    }
    Ok(db)
}

impl Store {
    #[cfg(test)]
    pub fn open(path: &Path) -> Result<Self> {
        let store = Self::open_deferred(path)?;
        store.index_files(false)?;
        Ok(store)
    }

    /// Load mappings now. File enumeration belongs to the background worker.
    pub fn open_deferred(path: &Path) -> Result<Self> {
        if path != Path::new(":memory:")
            && let Some(dir) = path.parent()
        {
            crate::backup::check_library(dir)?;
        }
        let library = connect(path, LIBRARY_ID, SCHEMA, false)?;
        let mut session = path.as_os_str().to_owned();
        if path != Path::new(":memory:") {
            session.push(".session");
        }
        let local = connect(Path::new(&session), SESSION_ID, SESSION_SCHEMA, false)?;
        let store = Self {
            library,
            search_cache: Default::default(),
            sync_changed: Default::default(),
            root: markdown::root(path)?,
            local: Some(local),
        };
        Ok(store)
    }

    pub fn open_reader(path: &Path) -> Result<Self> {
        let library = connect(path, LIBRARY_ID, SCHEMA, true)?;
        Ok(Self {
            library,
            search_cache: Default::default(),
            sync_changed: Default::default(),
            root: markdown::root(path)?,
            local: None,
        })
    }

    pub fn create(&self, title: &str, body: &str, paths: &[String]) -> Result<String> {
        self.create_with_id(&new_id(), title, body, paths)
    }

    pub fn create_with_id(
        &self,
        id: &str,
        title: &str,
        body: &str,
        paths: &[String],
    ) -> Result<String> {
        crate::files::validate_id(id)?;
        write(&self.library, |tx| {
            tx.execute("INSERT INTO notes (id) VALUES (?1)", [id])
                .sql()?;
            put_document(tx, id, false, title, body, paths)?;
            if let Some(root) = &self.root {
                markdown::create(tx, root, id, title, body)?;
            }
            Ok(id.to_owned())
        })
    }

    pub fn load(&self, id: &str) -> Result<Note> {
        self.load_version(id, false)
    }

    /// Read the indexed saved revision for export without publishing a draft
    /// or refreshing the index behind the open editor.
    pub(crate) fn load_saved(&self, id: &str) -> Result<Note> {
        self.load_version(id, true)
    }

    fn load_version(&self, id: &str, saved_only: bool) -> Result<Note> {
        // Query the text once. Joining it to each tag would duplicate large bodies when sorted.
        // Refreshing a mapped file may write its digest. Reserve the writer
        // before reading to avoid upgrading a snapshot after a concurrent scan.
        let tx = Transaction::new_unchecked(
            &self.library,
            if self.local.is_some() && !saved_only {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            },
        )
        .sql()?;
        let mut note = tx
            .query_row(
                &format!(
                    "SELECT title, CASE WHEN draft OR ?2 THEN body ELSE '' END, draft,
                    deleted_at IS NOT NULL, rev,
                    (SELECT title FROM documents WHERE note_id=?1 AND draft=0)
                 FROM {} WHERE id=?1",
                    document_source(saved_only)
                ),
                params![id, self.root.is_none()],
                |r| {
                    Ok(Note {
                        id: id.to_owned(),
                        title: r.get(0)?,
                        saved_title: r.get(5)?,
                        body: r.get(1)?,
                        dirty: r.get(2)?,
                        deleted: r.get(3)?,
                        rev: r.get(4)?,
                        base: None,
                        tags: Vec::new(),
                    })
                },
            )
            .optional()
            .sql()?
            .ok_or("未找到这篇笔记")?;
        note.tags = note_paths(&tx, id, note.dirty)?;
        if self.root.is_some() {
            self.load_markdown(&mut note, saved_only)?;
            if self.local.is_some() && !saved_only {
                cloud::capture(&tx)?;
            }
        }
        tx.commit().sql()?;
        Ok(note)
    }

    /// Keep the saved body and its links intact until an explicit save.
    pub fn draft(&self, note: &Note) -> Result<()> {
        write(&self.library, |tx| {
            let current: Option<String> = scalar(
                tx,
                "SELECT d.title FROM notes n JOIN documents d ON d.note_id=n.id AND d.draft=0
                 WHERE n.id=?1 AND n.rev=?2 AND n.deleted_at IS NULL",
                params![note.id, note.rev],
            )
            .optional()
            .sql()?;
            let current = current.ok_or("笔记已被修改或移入回收站，草稿未覆盖")?;
            put_document(
                tx,
                &note.id,
                true,
                note.title_for(&current),
                &note.body,
                &note.tags,
            )?;
            tx.execute(
                "UPDATE markdown SET draft_base=coalesce(draft_base,?2,digest) WHERE note_id=?1",
                params![note.id, note.base.as_ref().map(|b| &b[..])],
            )
            .sql()?;
            Ok(())
        })
    }

    pub fn save_current(&self, note: &mut Note) -> Result<()> {
        use sha2::{Digest, Sha256};
        note.title = self.commit_note(note)?;
        note.saved_title.clone_from(&note.title);
        note.rev += 1;
        if self.root.is_some() {
            note.base = Some(Sha256::digest(note.body.as_bytes()).into());
        }
        Ok(())
    }

    #[cfg(test)]
    fn save(&self, note: &Note) -> Result<i64> {
        self.commit_note(note).map(|_| note.rev + 1)
    }

    fn commit_note(&self, note: &Note) -> Result<String> {
        let (old, title) = write(&self.library, |tx| {
            let changed = tx
                .execute(
                    "UPDATE notes SET rev=rev+1 WHERE id=?1 AND rev=?2 AND deleted_at IS NULL",
                    params![note.id, note.rev],
                )
                .sql()?;
            if changed != 1 {
                return Err("笔记已被修改或移入回收站，未覆盖原文".into());
            }
            let previous_title: String = scalar(
                tx,
                "SELECT title FROM documents WHERE note_id=?1 AND draft=0",
                [&note.id],
            )
            .sql()?;
            let title = note.title_for(&previous_title);
            // Imported notes and recovered draft copies must retain the entire
            // title. Validate ordinary edits here and old versions on upload.
            if title.chars().count() > 1024 && self.sync_enabled()? {
                return Err("同步笔记标题最多 1024 个字符，请修改后保存。".into());
            }
            if previous_title != note.saved_title && title != previous_title {
                return Err(
                    "文件名与笔记标题均有改动，已保留草稿。请重新打开笔记核对标题后保存。".into(),
                );
            }
            put_document(tx, &note.id, false, title, &note.body, &note.tags)?;
            delete_draft(tx, &note.id)?;
            let old = match &self.root {
                Some(root) => markdown::save(tx, root, note, &previous_title, title)?,
                None => None,
            };
            Ok((old, title.to_owned()))
        })?;
        if let Some(old) = old {
            old.remove();
        }
        Ok(title)
    }

    pub fn discard(&self, id: &str) -> Result<()> {
        write(&self.library, |tx| {
            if self.root.is_some() {
                self.refresh_saved(id, true)?;
                tx.execute(
                    "UPDATE notes SET rev=rev+1 WHERE id=?1 AND EXISTS(
                     SELECT 1 FROM markdown WHERE note_id=?1 AND draft_base<>digest)",
                    [id],
                )
                .sql()?;
                tx.execute("UPDATE markdown SET draft_base=NULL WHERE note_id=?1", [id])
                    .sql()?;
            }
            delete_draft(tx, id)
        })
    }

    pub fn trash(&self, id: &str) -> Result<()> {
        write(&self.library, |tx| set_deleted(tx, id, Some(now())))
    }

    pub fn restore(&self, id: &str) -> Result<()> {
        write(&self.library, |tx| set_deleted(tx, id, None))
    }

    pub fn notes(&self) -> Result<Vec<Summary>> {
        self.summaries(false)
    }

    // The scanner can commit between two reads. The visible list and its
    // tag counts must describe the same snapshot.
    pub fn catalog(&self) -> Result<(Vec<Summary>, Vec<Tag>)> {
        let tx = self.library.unchecked_transaction().sql()?;
        let catalog = (self.notes()?, self.tags()?);
        tx.commit().sql()?;
        Ok(catalog)
    }

    pub(crate) fn saved_notes(&self) -> Result<Vec<Summary>> {
        self.summaries(true)
    }

    fn summaries(&self, saved_only: bool) -> Result<Vec<Summary>> {
        let source = document_source(saved_only);
        let mut stmt = self
            .library
            .prepare(&format!(
                "SELECT e.id, e.title, e.draft, e.deleted_at IS NOT NULL, e.updated, p.path,
                        coalesce(m.unavailable,0), coalesce(m.draft_base<>m.digest,0), e.rev
             FROM {source} e
             LEFT JOIN markdown m ON m.note_id=e.id
             LEFT JOIN links l ON l.note_id=e.id AND l.draft=e.draft
             LEFT JOIN paths p ON p.id=l.tag_id
             ORDER BY e.updated DESC, e.id, l.position"
            ))
            .sql()?;
        let mut rows = stmt.query([]).sql()?;
        let mut notes: Vec<Summary> = Vec::new();
        while let Some(row) = rows.next().sql()? {
            let id: String = row.get(0).sql()?;
            if notes.last().is_none_or(|n| n.id != id) {
                notes.push(Summary {
                    id,
                    rev: row.get(8).sql()?,
                    title: row.get(1).sql()?,
                    dirty: row.get(2).sql()?,
                    deleted: row.get(3).sql()?,
                    updated: row.get(4).sql()?,
                    unavailable: row.get(6).sql()?,
                    conflict: row.get(7).sql()?,
                    tags: Vec::new(),
                });
            }
            if let (Some(note), Some(path)) =
                (notes.last_mut(), row.get::<_, Option<String>>(5).sql()?)
            {
                note.tags.push(path);
            }
        }
        Ok(notes)
    }

    pub fn search(&self, query: &str) -> Result<Vec<String>> {
        // data_version covers other connections, total_changes covers this one.
        // Do not reuse or publish a result inside a transaction that may roll back.
        let db = &self.library;
        let mut cache = self.search_cache.borrow_mut();
        let version = (
            scalar(db, "PRAGMA data_version", []).sql()?,
            db.total_changes(),
        );
        let folded = query.to_lowercase();
        let query = folded.as_str();
        let finder = Finder::new(query);
        let hit =
            |title: &[u8], body: &[u8]| finder.find(title).is_some() || finder.find(body).is_some();
        let reusable = |count| count <= 50_000 && query.len() <= 4096;
        if db.is_autocommit()
            && let Some(last) = cache.as_mut()
            && version == last.version
        {
            if query == last.query {
                return Ok(last.ids.clone());
            }
            if let Some(records) = &last.records {
                let ids: Vec<_> = records
                    .iter()
                    .filter(|(_, title, body)| hit(title, body))
                    .map(|(id, _, _)| id.clone())
                    .collect();
                if reusable(ids.len()) {
                    query.clone_into(&mut last.query);
                    last.ids.clone_from(&ids);
                }
                return Ok(ids);
            }
        }
        *cache = None;
        let mut records = Some(Vec::new());
        let mut bytes = 0;
        let mut matches = Vec::new();
        let mut stmt = db
            .prepare_cached(
                "SELECT id, title, body FROM effective WHERE deleted_at IS NULL
                 AND (draft=1 OR id NOT IN (SELECT note_id FROM markdown WHERE unavailable=1))",
            )
            .sql()?;
        let mut rows = stmt.query([]).sql()?;
        while let Some(row) = rows.next().sql()? {
            let text = |col: usize| match row.get_ref(col).sql()? {
                rusqlite::types::ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                    .map(|s| s.to_lowercase().into_bytes())
                    .map_err(|_| "笔记不是有效的 UTF-8 文本".to_owned()),
                _ => Err("笔记文本格式有误，请检查笔记库".to_owned()),
            };
            let id = row.get_ref(0).sql()?.as_str().map_err(|_| "笔记编号无效")?;
            let (title, body) = (text(1)?, text(2)?);
            if hit(&title, &body) {
                matches.push(id.to_owned());
            }
            bytes += id.len() + title.len() + body.len() + 128;
            if bytes > 16 << 20 {
                records = None;
            } else if let Some(items) = &mut records {
                items.push((id.to_owned(), title, body));
            }
        }
        if db.is_autocommit() {
            *cache = reusable(matches.len()).then(|| SearchResult {
                version,
                query: query.into(),
                ids: matches.clone(),
                records,
            });
        }
        Ok(matches)
    }

    /// Backups need references from the saved version underneath each draft, including trash.
    pub(crate) fn visit_bodies(
        &self,
        mut visit: impl FnMut(&str, &str, &str, &'static str) -> Result<()>,
    ) -> Result<()> {
        let mut stmt = self
            .library
            .prepare("SELECT note_id,title,body,draft FROM documents")
            .sql()?;
        let mut rows = stmt.query([]).sql()?;
        while let Some(row) = rows.next().sql()? {
            let text = |i: usize| {
                row.get_ref(i)
                    .sql()?
                    .as_str()
                    .map_err(|e| format!("正文编码有误（{e}）"))
            };
            let draft: bool = row.get(3).sql()?;
            visit(
                text(0)?,
                text(1)?,
                text(2)?,
                if draft { "draft" } else { "saved" },
            )?;
        }
        Ok(())
    }

    pub fn tags(&self) -> Result<Vec<Tag>> {
        // UNION deduplicates (tag, note) pairs, including direct + indirect membership.
        let mut stmt = self
            .library
            .prepare(
                "WITH RECURSIVE members(tag, note) AS (
                SELECT l.tag_id, e.id FROM effective e
                JOIN links l ON l.note_id=e.id AND l.draft=e.draft WHERE e.deleted_at IS NULL
                AND e.id NOT IN (SELECT note_id FROM markdown WHERE unavailable=1)
                UNION
                SELECT t.parent, m.note FROM members m JOIN tags t ON m.tag=t.id
                WHERE t.parent IS NOT NULL
             )
             SELECT p.id, p.path, p.name, p.depth, ifnull(c.total,0) FROM paths p
             LEFT JOIN (SELECT tag, count(*) total FROM members GROUP BY tag) c ON c.tag=p.id
             ORDER BY p.sort_key",
            )
            .sql()?;
        stmt.query_map([], |r| {
            Ok(Tag {
                id: r.get(0)?,
                path: r.get(1)?,
                name: r.get(2)?,
                depth: r.get(3)?,
                count: r.get(4)?,
            })
        })
        .sql()?
        .collect::<rusqlite::Result<_>>()
        .sql()
    }

    // Resolve every requested path in one transaction, including shared parents.
    pub fn create_tags(&self, paths: &[String]) -> Result<Vec<String>> {
        write(&self.library, |tx| {
            let ids = ensure_paths(tx, paths)?;
            cloud::publish_tags(tx, &ids)?;
            Ok(ids)
        })
    }

    #[cfg(test)]
    fn create_tag(&self, path: &str) -> Result<String> {
        self.create_tags(&[path.to_owned()])
            .map(|mut ids| ids.remove(0))
    }

    pub fn move_tag(&self, id: &str, new_full_path: &str) -> Result<()> {
        write(&self.library, |tx| {
            let (parent, name) = match new_full_path.rsplit_once('/') {
                Some((path, name)) => (Some(ensure_path(tx, path)?), name),
                None => (None, new_full_path),
            };
            let key = segment_key(name)?;
            validate_new_tag(name)?;
            if let Some(target) = &parent {
                let cycle: bool = scalar(
                    tx,
                    "WITH RECURSIVE ancestors(id, parent) AS (
                        SELECT id, parent FROM tags WHERE id=?1
                        UNION SELECT t.id, t.parent FROM tags t JOIN ancestors a ON t.id=a.parent
                     ) SELECT EXISTS(SELECT 1 FROM ancestors WHERE id=?2)",
                    params![target, id],
                )
                .sql()?;
                if cycle {
                    return Err("不能将标签移入自身或其子标签".into());
                }
            }
            if sibling(tx, parent.as_deref(), &key)?.is_some_and(|other| other != id) {
                return Err("目标位置已有同名标签".into());
            }
            let changed = tx
                .execute(
                    "UPDATE tags SET parent=?2, name=?3, name_key=?4 WHERE id=?1",
                    params![id, parent, name, key],
                )
                .sql()?;
            if changed != 1 {
                return Err("标签不存在".into());
            }
            Ok(())
        })
    }

    /// Remove only the selected node. Children move up, including the case A/A → A.
    pub fn delete_tag(&self, id: &str) -> Result<()> {
        write(&self.library, |tx| {
            let parent: Option<String> = scalar(tx, "SELECT parent FROM tags WHERE id=?1", [id])
                .optional()
                .sql()?
                .ok_or("标签不存在")?;
            let clash: bool = scalar(
                tx,
                "SELECT EXISTS(SELECT 1 FROM tags child JOIN tags peer
                 ON peer.parent IS ?2 AND peer.name_key=child.name_key
                 WHERE child.parent=?1 AND peer.id<>?1)",
                params![id, parent],
            )
            .sql()?;
            if clash {
                return Err("子标签上移后会重名，请先重命名或移动子标签".into());
            }
            // The self-referential FK is deferred until the two statements have both succeeded.
            tx.execute("DELETE FROM tags WHERE id=?1", [id]).sql()?;
            tx.execute(
                "UPDATE tags SET parent=?2 WHERE parent=?1",
                params![id, parent],
            )
            .sql()?;
            Ok(())
        })
    }

    fn local(&self) -> Result<&Connection> {
        self.local
            .as_ref()
            .ok_or_else(|| "只读连接不访问会话状态".to_owned())
    }

    pub fn session(&self) -> Result<Option<String>> {
        scalar(self.local()?, "SELECT state FROM session WHERE slot=1", [])
            .optional()
            .sql()
    }

    pub fn set_session(&self, state: &str) -> Result<()> {
        self.local()?
            .execute(
                "INSERT INTO session(slot,state) VALUES(1,?1)
             ON CONFLICT(slot) DO UPDATE SET state=excluded.state WHERE state<>excluded.state",
                [state],
            )
            .sql()?;
        Ok(())
    }

    /// Save only the library. The caller must also preserve the corresponding asset directory.
    pub fn backup(&self, dst: &Path) -> Result<()> {
        self.index_files(true)?;
        backup_sqlite(&self.library, dst)
    }
}

fn backup_sqlite(library: &Connection, dst: &Path) -> Result<()> {
    // Reserve a new filename first: a mistaken destination must never truncate existing data.
    fs::File::create_new(dst).map_err(|e| format!("无法新建备份文件（{e}）"))?;
    let result = (|| {
        let mut out = Connection::open_with_flags(dst, OpenFlags::SQLITE_OPEN_READ_WRITE).sql()?;
        Backup::new(library, &mut out)
            .sql()?
            .run_to_completion(128, Duration::from_millis(5), None)
            .sql()?;
        let integrity: String = scalar(&out, "PRAGMA integrity_check", []).sql()?;
        let invalid: bool = scalar(
            &out,
            "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [],
        )
        .sql()?;
        if integrity != "ok" || invalid {
            return Err("备份未通过数据库完整性检查".into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(dst);
    }
    result
}

fn document_source(saved_only: bool) -> &'static str {
    if saved_only {
        "(SELECT n.id,n.rev,n.deleted_at,d.title,d.updated,d.draft,d.body
          FROM notes n JOIN documents d ON d.note_id=n.id AND d.draft=0)"
    } else {
        "effective"
    }
}

// Walk only the selected note's direct tags and ancestors. The paths view is
// appropriate for the full sidebar, but builds the entire tree per single load.
fn note_paths(db: &Connection, id: &str, draft: bool) -> Result<Vec<String>> {
    strings(
        db,
        "WITH RECURSIVE branch(parent,path,position,seen) AS (
           SELECT t.parent,t.name,l.position,','||hex(t.id)||','
           FROM links l LEFT JOIN tags t ON t.id=l.tag_id
           WHERE l.note_id=?1 AND l.draft=?2
           UNION ALL
           SELECT t.parent,CASE WHEN instr(b.seen,','||hex(t.id)||',')=0
                                THEN t.name||'/'||b.path END,b.position,b.seen||hex(t.id)||','
           FROM branch b LEFT JOIN tags t ON t.id=b.parent
           WHERE b.parent IS NOT NULL AND b.path IS NOT NULL
         ) SELECT path FROM branch WHERE parent IS NULL OR path IS NULL ORDER BY position",
        params![id, draft],
    )
}

fn segment_key(name: &str) -> Result<String> {
    let key = name.nfkc().collect::<String>().to_lowercase();
    if key.is_empty() || key.trim() != key || key.contains('/') || key.chars().any(char::is_control)
    {
        return Err("标签名不能为空，不能有首尾空白、控制字符或全角斜杠".into());
    }
    Ok(key)
}

// Existing overlong names must remain usable until explicitly renamed.
fn validate_new_tag(name: &str) -> Result<()> {
    if name.chars().count() > 256
        || name.trim_matches('\u{feff}') != name
        || name
            .chars()
            .any(|ch| matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err("每级标签最多 256 个字符，不能含方向控制符或首尾空白".into());
    }
    Ok(())
}

fn sibling(db: &Connection, parent: Option<&str>, key: &str) -> Result<Option<String>> {
    scalar(
        db,
        "SELECT id FROM tags WHERE ifnull(parent,'')=ifnull(?1,'') AND name_key=?2",
        params![parent, key],
    )
    .optional()
    .sql()
}

fn ensure_paths(db: &Connection, paths: &[String]) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Err("请输入标签路径".into());
    }
    let mut ids = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let id = ensure_path(db, path)?;
        if seen.insert(id.clone()) {
            ids.push(id);
        }
    }
    Ok(ids)
}

fn ensure_path(db: &Connection, path: &str) -> Result<String> {
    let mut parent = None;
    for name in path.split('/') {
        let key = segment_key(name)?;
        let id = match sibling(db, parent.as_deref(), &key)? {
            Some(id) => id,
            None => {
                validate_new_tag(name)?;
                let id = new_id();
                db.execute(
                    "INSERT INTO tags(id,parent,name,name_key) VALUES(?1,?2,?3,?4)",
                    params![id, parent, name, key],
                )
                .sql()?;
                id
            }
        };
        parent = Some(id);
    }
    parent.ok_or_else(|| "标签路径为空".into())
}

fn set_deleted(db: &Connection, id: &str, deleted_at: Option<i64>) -> Result<()> {
    let changed = db
        .prepare_cached(
            "UPDATE notes SET deleted_at=?2, rev=rev+1
             WHERE id=?1 AND (deleted_at IS NULL)=?3",
        )
        .sql()?
        .execute(params![id, deleted_at, deleted_at.is_some()])
        .sql()?;
    if changed == 1 {
        Ok(())
    } else if deleted_at.is_some() {
        Err("笔记不存在或已在回收站".into())
    } else {
        Err("回收站中未找到这篇笔记".into())
    }
}

fn delete_draft(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM documents WHERE note_id=?1 AND draft=1", [id])
        .sql()?;
    Ok(())
}

fn put_document(
    db: &Connection,
    id: &str,
    draft: bool,
    title: &str,
    body: &str,
    paths: &[String],
) -> Result<()> {
    if !draft {
        crate::files::validate_body(body)?;
        if title.contains('\0') {
            return Err("笔记标题不能含空字符，请修改后保存。".into());
        }
    }
    db.execute(
        "INSERT INTO documents(note_id,draft,title,updated,body) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(note_id,draft) DO UPDATE SET title=excluded.title, updated=excluded.updated,
         body=excluded.body",
        params![id, draft, title, now(), body],
    )
    .sql()?;
    db.execute(
        "DELETE FROM links WHERE note_id=?1 AND draft=?2",
        params![id, draft],
    )
    .sql()?;
    for (index, path) in paths.iter().enumerate() {
        let tag = ensure_path(db, path)?;
        db.execute(
            "INSERT INTO links(note_id,draft,tag_id,position) VALUES(?1,?2,?3,?4)
             ON CONFLICT(note_id,draft,tag_id) DO NOTHING",
            params![id, draft, tag, index],
        )
        .sql()?;
    }
    Ok(())
}
