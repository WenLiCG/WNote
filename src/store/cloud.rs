//! Optional v3 library extension. Triggers collect only affected saved entities.
//! Before the same transaction commits, freeze one state per changed entity.
//! No networking, attachment reads or private drafts enter this path.
use super::*;
use crate::online;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

mod apply;
#[cfg(test)]
mod tests;

pub(super) const VERSION: u32 = 3;
pub(crate) const TREE: &str = "tags";

const SETUP: &str = "
    CREATE TABLE cloud_binding(
      slot INTEGER PRIMARY KEY CHECK(slot=1), library TEXT NOT NULL,
      epoch TEXT, origin TEXT, cursor INTEGER NOT NULL DEFAULT 0, welcome TEXT);
    CREATE TABLE cloud_dirty(id TEXT PRIMARY KEY, reproject INTEGER DEFAULT 0);
    CREATE TABLE cloud_publish(id TEXT PRIMARY KEY);
    CREATE TABLE cloud_local(id TEXT PRIMARY KEY, signature TEXT NOT NULL);
    CREATE TABLE cloud_queue(
      generation INTEGER PRIMARY KEY AUTOINCREMENT, entity TEXT NOT NULL, saved INTEGER NOT NULL,
      state TEXT NOT NULL, op TEXT UNIQUE NOT NULL, wire TEXT, rejected TEXT);
    CREATE INDEX cloud_by_entity ON cloud_queue(entity,generation);
    CREATE TABLE cloud_receipts(
      generation INTEGER PRIMARY KEY, entity TEXT NOT NULL, op TEXT NOT NULL, receipt TEXT NOT NULL);
    CREATE TABLE cloud_base(id TEXT PRIMARY KEY, rev INTEGER NOT NULL, seq INTEGER NOT NULL, tree TEXT);
    CREATE TABLE cloud_inbox(id TEXT PRIMARY KEY, rev INTEGER NOT NULL, seq INTEGER NOT NULL,
        payload TEXT NOT NULL, updated INTEGER NOT NULL);
    CREATE TRIGGER cloud_created AFTER INSERT ON documents WHEN NEW.draft=0 BEGIN
      INSERT INTO cloud_dirty(id) SELECT NEW.note_id WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id=NEW.note_id);
    END;
    CREATE TRIGGER cloud_saved AFTER UPDATE OF body,title ON documents WHEN NEW.draft=0 BEGIN
      INSERT INTO cloud_dirty(id) SELECT NEW.note_id WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id=NEW.note_id);
    END;
    CREATE TRIGGER cloud_recycle AFTER UPDATE OF deleted_at ON notes BEGIN
      INSERT INTO cloud_dirty(id) SELECT NEW.id WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id=NEW.id);
    END;
    CREATE TRIGGER cloud_linked AFTER INSERT ON links WHEN NEW.draft=0 BEGIN
      INSERT INTO cloud_dirty(id) SELECT NEW.note_id WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id=NEW.note_id);
    END;
    CREATE TRIGGER cloud_unlinked AFTER DELETE ON links WHEN OLD.draft=0 BEGIN
      INSERT INTO cloud_dirty(id,reproject)
         SELECT OLD.note_id,NOT EXISTS(SELECT 1 FROM tags WHERE id=OLD.tag_id)
         WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id=OLD.note_id);
    END;
    CREATE TRIGGER cloud_moved AFTER UPDATE ON tags BEGIN
      INSERT INTO cloud_dirty(id) SELECT 'tags' WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id='tags');
    END;
    CREATE TRIGGER cloud_retired AFTER DELETE ON tags BEGIN
      INSERT INTO cloud_dirty(id) SELECT 'tags' WHERE NOT EXISTS(SELECT 1 FROM cloud_dirty WHERE id='tags');
    END;";

pub(crate) trait Sql<T> {
    fn sql(self) -> Result<T>;
}
impl<T> Sql<T> for rusqlite::Result<T> {
    fn sql(self) -> Result<T> {
        self.map_err(db_error)
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Node {
    pub id: String,
    pub parent_id: Option<String>,
    pub name: String,
}
pub(crate) type Tree = BTreeMap<String, Node>;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Saved {
    pub title: String,
    pub body: String,
    pub tag_ids: Vec<String>,
    pub trashed: bool,
}

pub(crate) fn parse<T: serde::de::DeserializeOwned>(data: &str) -> Result<T> {
    serde_json::from_str(data).map_err(|_| "同步记录格式不兼容，已停止处理".to_owned())
}

pub(crate) fn encode(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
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

fn enabled(db: &Connection) -> Result<bool> {
    db.prepare_cached("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='cloud_binding'")
        .sql()?
        .exists([])
        .sql()
}

impl Store {
    pub fn enable_sync(&self, library: &str) -> Result<()> {
        crate::files::validate_id(library)?;
        if enabled(&self.library)? {
            let same = self
                .library
                .query_row("SELECT library=?1 FROM cloud_binding", [library], |r| {
                    r.get::<_, bool>(0)
                })
                .sql()?;
            return if same {
                Ok(())
            } else {
                Err("该本地库已绑定另一云端笔记库，未上传任何内容".into())
            };
        }
        self.index_files(false)?;
        write(&self.library, |tx| {
            tx.execute_batch(SETUP).sql()?;
            tx.pragma_update(None, "user_version", VERSION).sql()?;
            tx.execute(
                "INSERT INTO cloud_binding(slot,library,welcome) SELECT 1,?1,
              (SELECT note_id FROM documents d JOIN notes n ON d.note_id=n.id
               WHERE d.draft=0 AND n.rev=1 AND title='从这里开始' AND body=?2
               AND EXISTS(SELECT 1 FROM links l JOIN paths p ON p.id=l.tag_id
                      WHERE l.note_id=d.note_id AND l.draft=0 AND p.path='WNote/入门') LIMIT 1)",
                params![library, include_str!("../welcome.md")],
            )
            .sql()?;
            tx.execute("INSERT INTO cloud_dirty(id) SELECT id FROM notes WHERE id IS NOT (SELECT welcome FROM cloud_binding)", [])
                .sql()?;
            Ok(())
        })
    }

    pub fn sync_changed(&self) -> bool {
        self.sync_changed.get()
    }

    pub fn sync_pending(&self) -> Result<usize> {
        if !enabled(&self.library)? {
            return Ok(0);
        }
        self.library
            .query_row(
                "SELECT (SELECT count(*) FROM cloud_queue)+(SELECT count(*) FROM cloud_inbox)+(SELECT count(*) FROM cloud_dirty)",
                [],
                |r| r.get(0),
            )
            .sql()
    }

    // A snapshot can contain offline saves and verified downloads whose
    // attachments are no longer referenced in either current document.
    pub(crate) fn pending_assets(&self, references: &mut BTreeSet<String>) -> Result<()> {
        if !enabled(&self.library)? {
            return Ok(());
        }
        let mut stmt = self
            .library
            .prepare(
                "SELECT state FROM cloud_queue WHERE entity<>'tags'
             UNION ALL SELECT payload FROM cloud_inbox WHERE id<>'tags'",
            )
            .sql()?;
        let mut rows = stmt.query([]).sql()?;
        while let Some(row) = rows.next().sql()? {
            let note: Saved = parse(
                row.get_ref(0)
                    .sql()?
                    .as_str()
                    .map_err(|_| "待同步正文编码无效")?,
            )?;
            for url in crate::files::assets::destinations(&note.body) {
                if crate::files::assets::managed_link(&url) {
                    references.insert(url.strip_prefix("./").unwrap_or(&url).to_owned());
                }
            }
        }
        Ok(())
    }
}

pub(super) fn publish_tags(tx: &Connection, ids: &[String]) -> Result<()> {
    if enabled(tx)? {
        for id in ids {
            tx.execute("INSERT OR IGNORE INTO cloud_publish VALUES(?1)", [id])
                .sql()?;
        }
        tx.execute("INSERT OR IGNORE INTO cloud_dirty(id) VALUES('tags')", [])
            .sql()?;
    }
    Ok(())
}

fn saved(tx: &Connection, id: &str) -> Result<Saved> {
    let mut state=tx.query_row("SELECT d.title,d.body,n.deleted_at IS NOT NULL FROM documents d JOIN notes n ON n.id=d.note_id
       WHERE d.note_id=?1 AND d.draft=0",[id],|r| Ok(Saved{title:r.get(0)?,body:r.get(1)?,trashed:r.get(2)?,tag_ids:Vec::new()})).sql()?;
    state.tag_ids = tx
        .prepare_cached("SELECT tag_id FROM links WHERE note_id=?1 AND draft=0 ORDER BY position")
        .sql()?
        .query_map([id], |r| r.get(0))
        .sql()?
        .collect::<rusqlite::Result<_>>()
        .sql()?;
    Ok(state)
}

fn published(tx: &Connection) -> Result<Tree> {
    tx.prepare(
        "WITH RECURSIVE refs(id) AS (
          SELECT id FROM cloud_publish UNION
          SELECT t.parent FROM tags t JOIN refs ON t.id=refs.id WHERE t.parent IS NOT NULL)
        SELECT id,parent,name FROM tags JOIN refs USING(id)",
    )
    .sql()?
    .query_map([], |row| {
        let node = Node {
            id: row.get(0)?,
            parent_id: row.get(1)?,
            name: row.get(2)?,
        };
        Ok((node.id.clone(), node))
    })
    .sql()?
    .collect::<rusqlite::Result<_>>()
    .sql()
}

fn remember(tx: &Connection, id: &str, sig: &str) -> Result<bool> {
    Ok(tx.execute("INSERT INTO cloud_local VALUES(?1,?2)
            ON CONFLICT(id) DO UPDATE SET signature=excluded.signature WHERE signature<>excluded.signature",params![id,sig]).sql()?!=0)
}

fn enqueue(tx: &Connection, id: &str, state: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO cloud_queue(entity,saved,state,op) VALUES(?1,?2,?3,?4)",
        params![id, now(), state, new_id()],
    )
    .sql()?;
    Ok(())
}

fn record_tree(tx: &Connection) -> Result<()> {
    let prev: Tree = parse(
        &tx.query_row(
            "SELECT signature FROM cloud_local WHERE id='tags'",
            [],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .sql()?
        .unwrap_or_else(|| "{}".to_owned()),
    )?;
    let next = published(tx)?;
    if prev == next {
        return Ok(());
    }
    let upsert: Vec<_> = next
        .values()
        .filter(|n| prev.get(&n.id) != Some(*n))
        .collect();
    let remove: Vec<_> = prev.keys().filter(|k| !next.contains_key(*k)).collect();
    enqueue(
        tx,
        TREE,
        &json!({"upsert":upsert,"removeIds":remove}).to_string(),
    )?;
    remember(tx, TREE, &encode(&next)?)?;
    for id in next.keys().filter(|k| !prev.contains_key(*k)) {
        tx.execute("INSERT OR IGNORE INTO cloud_publish VALUES(?1)", [id])
            .sql()?;
    }
    Ok(())
}

pub(super) fn capture(tx: &Connection) -> Result<()> {
    if !enabled(tx)? {
        return Ok(());
    }
    let rows = tx
        .prepare_cached(
            "SELECT d.id,d.reproject FROM cloud_dirty d
        LEFT JOIN markdown m ON m.note_id=d.id
        WHERE coalesce(m.unavailable,0)=0 OR d.reproject=1
        ORDER BY d.rowid",
        )
        .sql()?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))
        .sql()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .sql()?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut tree = false;
    for (id, _) in &rows {
        if id == TREE {
            tree = true;
            continue;
        }
        tree |= tx.execute("INSERT OR IGNORE INTO cloud_publish SELECT tag_id FROM links WHERE note_id=?1 AND draft=0",[id]).sql()? != 0;
    }
    if tree {
        record_tree(tx)?;
    }
    for (id, reproject) in rows {
        if id == TREE {
            continue;
        }
        let value = encode(&saved(tx, &id)?)?;
        if remember(tx, &id, &online::digest(value.as_bytes()))? && !reproject {
            enqueue(tx, &id, &value)?;
        }
    }
    // A tag retirement changes the local projection only. Finish that bookkeeping
    // even for missing files, so a later trash/restore gets its own dirty flag.
    tx.execute("DELETE FROM cloud_dirty WHERE reproject=1 OR id NOT IN (SELECT note_id FROM markdown WHERE unavailable=1)",[]).sql()?;
    Ok(())
}

// Only the server's explicit refusal of this exact operation permits a new
// request. Preserve the saved journal and all generations in their original order.
pub(crate) fn retry_stale_tag(
    db: &Connection,
    generation: i64,
    op: &str,
    wire: &str,
) -> Result<()> {
    if db
        .execute(
            "UPDATE cloud_queue SET wire=NULL, op=?1 WHERE generation=?2 AND op=?3
        AND wire=?4 AND entity<>'tags' AND rejected IS NULL",
            params![new_id(), generation, op, wire],
        )
        .sql()?
        != 1
    {
        return Err("同步队列已变更，请重试".into());
    }
    Ok(())
}

pub(crate) fn project_tags(db: &Connection, note: &mut Saved, tree_blocked: bool) -> Result<()> {
    if note.tag_ids.is_empty() {
        return Ok(());
    }
    // A locally removed tag can still be live in an earlier offline save.
    // Keep it until its retirement has also reached the server. Conversely,
    // never strip a new tag waiting behind a blocked tree operation.
    let mut absent = BTreeSet::new();
    let mut local = db.prepare_cached("SELECT 1 FROM tags WHERE id=?1").sql()?;
    for id in &note.tag_ids {
        if !local.exists([id]).sql()? {
            absent.insert(id.clone());
        }
    }
    if tree_blocked || !absent.is_empty() {
        let tree = remote_tree(db)?;
        if tree_blocked && note.tag_ids.iter().any(|id| !tree.contains_key(id)) {
            return Err("等待标签同步".into());
        }
        note.tag_ids
            .retain(|id| !absent.contains(id) || tree.contains_key(id));
    }
    Ok(())
}

pub(crate) fn open_worker(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err("本地笔记库不可用".into());
    }
    let db = connect(path, LIBRARY_ID, SCHEMA, false)?;
    if !enabled(&db)? {
        return Err("尚未启用同步".into());
    }
    Ok(db)
}

pub(crate) fn revision(db: &Connection, id: &str) -> Result<u64> {
    Ok(db
        .query_row("SELECT rev FROM cloud_base WHERE id=?1", [id], |r| r.get(0))
        .optional()
        .sql()?
        .unwrap_or(0))
}

pub(crate) fn remote_tree(db: &Connection) -> Result<Tree> {
    let nodes: Option<String> = db
        .query_row("SELECT tree FROM cloud_base WHERE id='tags'", [], |r| {
            r.get(0)
        })
        .optional()
        .sql()?;
    nodes.map(|s| parse(&s)).unwrap_or(Ok(Tree::new()))
}

pub(crate) fn patch_tree(nodes: &mut Tree, state: &Value) -> Result<()> {
    let patch: Vec<Node> =
        serde_json::from_value(state["upsert"].clone()).map_err(|_| "标签数据格式不正确")?;
    for node in patch {
        crate::files::validate_id(&node.id)?;
        nodes.insert(node.id.clone(), node);
    }
    for id in state["removeIds"].as_array().ok_or("标签删除格式不正确")? {
        nodes.remove(id.as_str().ok_or("无效标签编号")?);
    }
    Ok(())
}
