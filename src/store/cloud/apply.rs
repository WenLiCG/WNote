//! Main-thread publication. Recheck drafts, generations, disk identity and
//! digest *after* the round trip. Unknown outcomes and conflicts stay durable.
use super::*;

fn tag_conflict() -> String {
    "标签树有冲突或标签仍被草稿引用，请核对两端标签。未覆盖本地修改".into()
}

// Two libraries can have unrelated tags with the same path. Never identify
// them by display text. Preserve both IDs and the local branch's children,
// adjusting only unpublished names after a confirmed base-revision rejection.
fn reserve_names(tx: &Connection, previous: &Tree, incoming: &Tree) -> Result<()> {
    let names = incoming
        .values()
        .map(|node| {
            Ok((
                (node.parent_id.clone(), segment_key(&node.name)?),
                node.id.clone(),
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let queued = tx
        .prepare("SELECT generation,state FROM cloud_queue WHERE entity='tags' AND wire IS NULL")
        .sql()?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .sql()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .sql()?;
    for (generation, state) in queued {
        let mut delta: Value = parse(&state)?;
        let mut modified = false;
        for value in delta["upsert"].as_array_mut().ok_or("无效标签操作")? {
            let node: Node = serde_json::from_value(value.clone()).map_err(|_| tag_conflict())?;
            let key = segment_key(&node.name)?;
            if previous.contains_key(&node.id)
                || !names.contains_key(&(node.parent_id.clone(), key.clone()))
            {
                continue;
            }
            let label = format!(
                "{}（本机 {}）",
                node.name.chars().take(240).collect::<String>(),
                node.id.chars().rev().take(6).collect::<String>()
            );
            let new_key = segment_key(&label)?;
            if names.contains_key(&(node.parent_id.clone(), new_key.clone())) {
                return Err(tag_conflict());
            }
            tx.execute(
                "UPDATE tags SET name=?1,name_key=?2 WHERE id=?3 AND parent IS ?4 AND name_key=?5",
                params![label, new_key, node.id, node.parent_id, key],
            )
            .map_err(|_| tag_conflict())?;
            value["name"] = json!(label);
            modified = true;
        }
        if modified {
            tx.execute(
                "UPDATE cloud_queue SET state=?1,op=?2 WHERE generation=?3 AND wire IS NULL",
                params![delta.to_string(), new_id(), generation],
            )
            .sql()?;
        }
    }
    Ok(())
}

fn apply_tree(tx: &Connection) -> Result<bool> {
    let Some((rev, seq, data)) = tx
        .query_row(
            "SELECT rev,seq,payload FROM cloud_inbox WHERE id='tags'",
            [],
            |row| {
                Ok((
                    row.get::<_, u64>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()
        .sql()?
    else {
        return Ok(false);
    };
    let previous = remote_tree(tx)?;
    let incoming: Tree = parse(&data)?;
    let changed: BTreeSet<_> = incoming
        .keys()
        .chain(previous.keys())
        .filter(|id| incoming.get(*id) != previous.get(*id))
        .cloned()
        .collect();
    // A confirmed rejection is safe to reissue only for disjoint changes.
    // Unknown-outcome messages keep their original request bytes.
    let mut rows=tx.prepare("SELECT generation,state,wire,rejected FROM cloud_queue WHERE entity='tags' ORDER BY generation").sql()?;
    let jobs = rows
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .sql()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .sql()?;
    for (generation, state, wire, rejected) in jobs {
        let delta: Value = parse(&state)?;
        if delta["upsert"]
            .as_array()
            .ok_or("标签操作无效")?
            .iter()
            .any(|node| node["id"].as_str().is_some_and(|id| changed.contains(id)))
            || delta["removeIds"]
                .as_array()
                .ok_or("标签操作无效")?
                .iter()
                .any(|k| k.as_str().is_some_and(|id| changed.contains(id)))
        {
            return Err(tag_conflict());
        }
        if wire.is_some() {
            if rejected.as_deref() != Some("stale_rev") {
                return Err(tag_conflict());
            }
            tx.execute(
                "UPDATE cloud_queue SET wire=NULL,rejected=NULL,op=?1 WHERE generation=?2",
                params![new_id(), generation],
            )
            .sql()?;
        }
    }
    if !changed.is_empty() {
        let drafts=tx.prepare("WITH RECURSIVE protected(id) AS (
            SELECT tag_id FROM links WHERE draft=1 UNION SELECT parent FROM tags JOIN protected USING(id) WHERE parent IS NOT NULL)
            SELECT id FROM protected").sql()?.query_map([],|r|r.get::<_,String>(0)).sql()?
            .collect::<rusqlite::Result<BTreeSet<_>>>().sql()?;
        if !drafts.is_disjoint(&changed) {
            return Err(tag_conflict());
        }
    }
    reserve_names(tx, &previous, &incoming)?;
    // Temporarily release sibling keys so a legal rename/swap is atomic.
    for id in &changed {
        if previous.contains_key(id) {
            tx.execute("UPDATE tags SET name_key=char(1)||id WHERE id=?1", [id])
                .sql()?;
        }
    }
    for id in &changed {
        if let Some(node) = incoming.get(id) {
            crate::files::validate_id(id)?;
            if node.id != *id {
                return Err(tag_conflict());
            }
            let key = segment_key(&node.name)?;
            // A pristine welcome page is intentionally absent from the
            // published tree. Keep its sample folder private on first pull.
            if node.parent_id.is_none() && key == "wnote" {
                tx.execute(
                    "UPDATE tags SET name='WNote（示例）',name_key=?1
                   WHERE parent IS NULL AND name_key=?2 AND id NOT IN (SELECT id FROM cloud_publish)
                     AND id IN (SELECT t.parent FROM tags t JOIN links l ON l.tag_id=t.id
                         JOIN cloud_binding b ON b.welcome=l.note_id WHERE l.draft=0)",
                    params![segment_key("WNote（示例）")?, key],
                )
                .map_err(|_| tag_conflict())?;
            }
            if !previous.contains_key(id)
                && tx
                    .prepare("SELECT 1 FROM tags WHERE id=?1")
                    .sql()?
                    .exists([id])
                    .sql()?
            {
                return Err(tag_conflict());
            }
            tx.execute("INSERT INTO tags(id,parent,name,name_key) VALUES(?1,?2,?3,?4)
               ON CONFLICT(id) DO UPDATE SET parent=excluded.parent,name=excluded.name,name_key=excluded.name_key",
               params![id,node.parent_id,node.name,key]).map_err(|_|tag_conflict())?;
            tx.execute("INSERT OR IGNORE INTO cloud_publish VALUES(?1)", [id])
                .sql()?;
        } else {
            if tx
                .prepare("SELECT 1 FROM links WHERE tag_id=?1 AND draft=1")
                .sql()?
                .exists([id])
                .sql()?
            {
                return Err(tag_conflict());
            }
            tx.execute("DELETE FROM tags WHERE id=?1", [id]).sql()?;
            tx.execute("DELETE FROM cloud_publish WHERE id=?1", [id])
                .sql()?;
        }
    }
    let valid: bool = tx
        .query_row(
            "SELECT (SELECT count(*) FROM tags)=(SELECT count(*) FROM paths)",
            [],
            |r| r.get(0),
        )
        .sql()?;
    if !valid {
        return Err(tag_conflict());
    }
    remember(tx, TREE, &encode(&published(tx)?)?)?;
    // Missing files can carry unrelated local edits in cloud_dirty. They
    // must not be signed off merely because a remote tree was applied.
    let projected = tx
        .prepare("SELECT id FROM cloud_dirty WHERE reproject=1")
        .sql()?
        .query_map([], |r| r.get::<_, String>(0))
        .sql()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .sql()?;
    for id in projected {
        remember(
            tx,
            &id,
            &online::digest(encode(&saved(tx, &id)?)?.as_bytes()),
        )?;
    }
    tx.execute(
        "INSERT OR REPLACE INTO cloud_base VALUES('tags',?1,?2,?3)",
        params![rev, seq, data],
    )
    .sql()?;
    tx.execute("DELETE FROM cloud_inbox WHERE id='tags'", [])
        .sql()?;
    tx.execute("DELETE FROM cloud_dirty WHERE id='tags' OR reproject=1", [])
        .sql()?;
    Ok(!changed.is_empty())
}

fn put_saved(tx: &Connection, id: &str, state: &Saved, updated: i64) -> Result<()> {
    tx.execute(
        "INSERT INTO notes(id,deleted_at) VALUES(?1,?2)
                ON CONFLICT(id) DO UPDATE SET rev=rev+1,deleted_at=excluded.deleted_at",
        params![id, state.trashed.then(now)],
    )
    .sql()?;
    tx.execute("INSERT INTO documents(note_id,draft,title,body,updated) VALUES(?1,0,?2,?3,?4)
       ON CONFLICT(note_id,draft) DO UPDATE SET title=excluded.title,body=excluded.body,updated=excluded.updated",
       params![id,state.title,state.body,updated]).sql()?;
    tx.execute("DELETE FROM links WHERE note_id=?1 AND draft=0", [id])
        .sql()?;
    for (position, tag) in state.tag_ids.iter().enumerate() {
        tx.execute(
            "INSERT INTO links(note_id,draft,tag_id,position) VALUES(?1,0,?2,?3)",
            params![id, tag, position],
        )
        .sql()?;
    }
    remember(tx, id, &online::digest(encode(state)?.as_bytes()))?;
    tx.execute("DELETE FROM cloud_dirty WHERE id=?1", [id])
        .sql()?;
    Ok(())
}

fn apply_note(
    tx: &Connection,
    root: Option<&Path>,
    id: &str,
    tree: Option<&Tree>,
) -> Result<Option<markdown::OldFile>> {
    crate::files::validate_id(id)?;
    if tx
        .prepare_cached("SELECT 1 FROM cloud_queue WHERE entity=?1 UNION ALL SELECT 1 FROM cloud_dirty WHERE id=?1")
        .sql()?
        .exists([id])
        .sql()?
    {
        return Err("保存版本有冲突，两端内容均已保留，可选择保留两份".into());
    }
    if tx
        .prepare_cached("SELECT 1 FROM documents WHERE note_id=?1 AND draft=1")
        .sql()?
        .exists([id])
        .sql()?
    {
        return Err("云端已有新版，未覆盖草稿。请先保存或放弃本机草稿".into());
    }
    let (rev, seq, data, updated): (u64, u64, String, i64) = tx
        .query_row(
            "SELECT rev,seq,payload,updated FROM cloud_inbox WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .sql()?;
    let mut incoming: Saved = parse(&data)?;
    // A later tag retirement projects the earlier note onto the active tree.
    if let Some(tree) = tree {
        incoming.tag_ids.retain(|tag| tree.contains_key(tag));
    } else if !incoming.tag_ids.is_empty() {
        return Err(tag_conflict());
    }
    let prior: Option<String> = tx
        .query_row(
            "SELECT title FROM documents WHERE note_id=?1 AND draft=0",
            [id],
            |r| r.get(0),
        )
        .optional()
        .sql()?;
    if prior.is_some()
        && revision(tx, id)? == 0
        && !tx
            .prepare("SELECT 1 FROM cloud_local WHERE id=?1")
            .sql()?
            .exists([id])
            .sql()?
    {
        return Err("发现未建立基线的同编号笔记，未覆盖".into());
    }
    put_saved(tx, id, &incoming, updated)?;
    tx.execute(
        "INSERT OR REPLACE INTO cloud_base VALUES(?1,?2,?3,NULL)",
        params![id, rev, seq],
    )
    .sql()?;
    tx.execute("DELETE FROM cloud_inbox WHERE id=?1", [id])
        .sql()?;
    if let Some(root) = root {
        if let Some(previous) = prior {
            let note = Note {
                id: id.to_owned(),
                body: incoming.body,
                title: incoming.title,
                saved_title: previous,
                dirty: false,
                deleted: incoming.trashed,
                tags: vec![],
                rev: 0,
                base: None,
            };
            return markdown::save(tx, root, &note, &note.saved_title, &note.title);
        }
        markdown::create(tx, root, id, &incoming.title, &incoming.body)?;
    }
    Ok(None)
}

impl Store {
    pub fn apply_sync(&self, round: online::Round) -> Result<String> {
        self.sync_changed.set(false);
        let db = &self.library;
        if !db
            .prepare("SELECT 1 FROM cloud_binding WHERE library=?1 AND epoch=?2")
            .sql()?
            .exists(params![round.library, round.epoch])
            .sql()?
        {
            return Err("同步目标已变化，本次未应用".into());
        }
        let mut count = 0;
        let mut warning = round.warning;
        if db
            .prepare("SELECT 1 FROM cloud_inbox")
            .sql()?
            .exists([])
            .sql()?
        {
            let tree = match transaction(db, apply_tree) {
                Ok(changed) => {
                    self.sync_changed.set(changed);
                    Some(remote_tree(db)?)
                }
                Err(reason) => {
                    warning = Some(reason);
                    None
                }
            };
            let ids = db
                .prepare("SELECT id FROM cloud_inbox WHERE id<>'tags' ORDER BY seq")
                .sql()?
                .query_map([], |r| r.get::<_, String>(0))
                .sql()?
                .collect::<rusqlite::Result<Vec<_>>>()
                .sql()?;
            for id in ids {
                match transaction(db, |tx| {
                    apply_note(tx, self.root.as_deref(), &id, tree.as_ref())
                }) {
                    Ok(old) => {
                        if let Some(old) = old {
                            old.remove()
                        }
                        self.sync_changed.set(true);
                        count += 1;
                    }
                    Err(e) => {
                        warning.get_or_insert(e);
                    }
                }
            }
        }
        let pending = self.sync_pending()?;
        if let Some(message) = warning {
            return Err(format!("{message}（{pending} 项待同步）"));
        }
        if pending > 0 {
            return Ok(format!(
                "已上传 {} 版，已接收 {count} 篇，另有 {pending} 项待同步",
                round.sent
            ));
        }
        if count == 0 && round.sent == 0 {
            return Ok("已同步，草稿仅保存在本机".into());
        }
        Ok(format!("已同步，上传 {} 版，接收 {count} 篇", round.sent))
    }

    pub fn keep_sync_copies(&self) -> Result<usize> {
        let db = &self.library;
        if !enabled(db)? {
            return Err("未启用同步".into());
        }
        let ids = db
            .prepare(
                "SELECT i.id FROM cloud_inbox i JOIN cloud_queue q ON i.id=q.entity
                   WHERE i.id<>'tags' AND q.rejected='stale_rev' ORDER BY q.generation",
            )
            .sql()?
            .query_map([], |r| r.get::<_, String>(0))
            .sql()?
            .collect::<rusqlite::Result<Vec<_>>>()
            .sql()?;
        if ids.is_empty() {
            return Err("暂无需要保留两份的笔记冲突".into());
        }
        for id in &ids {
            if self.load(id)?.dirty {
                return Err("请先保存或放弃冲突笔记的草稿".into());
            }
        }
        for id in &ids {
            transaction(db, |tx| {
                let copy = new_id();
                let mut state = saved(tx, id)?;
                state.title.push_str("（本机冲突副本）");
                put_saved(tx, &copy, &state, now())?;
                // Fork the complete unsent branch, preserving generation order,
                // even when the user saved B and then A again offline.
                let journals=tx.prepare("SELECT generation,state FROM cloud_queue WHERE entity=?1 ORDER BY generation").sql()?
                    .query_map([id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).sql()?.collect::<rusqlite::Result<Vec<_>>>().sql()?;
                for (generation, data) in journals {
                    let mut version: Saved = parse(&data)?;
                    version.title.push_str("（本机冲突副本）");
                    tx.execute("UPDATE cloud_queue SET entity=?1,op=?2,wire=NULL,rejected=NULL,state=?3 WHERE generation=?4",
                        params![copy,new_id(),encode(&version)?,generation]).sql()?;
                }
                if let Some(root) = &self.root {
                    markdown::create(tx, root, &copy, &state.title, &state.body)?;
                }
                Ok(())
            })?;
        }
        Ok(ids.len())
    }
}
