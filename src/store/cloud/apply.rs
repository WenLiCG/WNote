//! Main-thread publication. Recheck drafts, generations, disk identity and
//! digest *after* the round trip. Unknown outcomes and conflicts stay durable.
use super::*;

fn tag_conflict() -> String {
    "标签树有冲突或标签仍被草稿引用，请核对两端标签。未覆盖本地修改".into()
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Delta {
    upsert: Vec<Node>,
    remove_ids: Vec<String>,
}

// Rebase only disjoint changes. Never rewrite an unacknowledged request.
// Equal display paths from unrelated libraries must retain both identities.
fn rebase_tags(
    tx: &Connection,
    previous: &Tree,
    incoming: &Tree,
    changed: &BTreeSet<String>,
) -> Result<()> {
    let mut pending = tx
        .prepare(
            "SELECT generation,state,wire IS NOT NULL,rejected IS 'stale_rev'
         FROM cloud_queue WHERE entity='tags' AND generation>?1 ORDER BY generation LIMIT 1",
        )
        .sql()?;
    let mut last = 0;
    let mut names = BTreeSet::new();
    while let Some((generation, state, sent, rejected)) = pending
        .query_row([last], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })
        .optional()
        .sql()?
    {
        last = generation;
        let mut delta: Delta = parse(&state)?;
        if sent && !rejected
            || delta.upsert.iter().any(|tag| changed.contains(&tag.id))
            || delta.remove_ids.iter().any(|id| changed.contains(id))
        {
            return Err(tag_conflict());
        }
        if names.is_empty() {
            for node in incoming.values() {
                names.insert((node.parent_id.clone(), segment_key(&node.name)?));
            }
        }
        let mut modified = sent;
        for node in &mut delta.upsert {
            let key = segment_key(&node.name)?;
            if previous.contains_key(&node.id)
                || !names.contains(&(node.parent_id.clone(), key.clone()))
            {
                continue;
            }
            node.name = format!(
                "{}（本机 {}）",
                node.name.chars().take(240).collect::<String>(),
                node.id.chars().rev().take(6).collect::<String>()
            );
            let new_key = segment_key(&node.name)?;
            if names.contains(&(node.parent_id.clone(), new_key.clone())) {
                return Err(tag_conflict());
            }
            tx.execute(
                "UPDATE tags SET name=?1,name_key=?2 WHERE id=?3 AND parent IS ?4 AND name_key=?5",
                params![node.name, new_key, node.id, node.parent_id, key],
            )
            .map_err(|_| tag_conflict())?;
            modified = true;
        }
        if modified {
            tx.execute(
                "UPDATE cloud_queue SET state=?1,op=?2,wire=NULL,rejected=NULL WHERE generation=?3",
                params![encode(&delta)?, new_id(), generation],
            )
            .sql()?;
        }
    }
    Ok(())
}

fn apply_tree(tx: &Connection) -> Result<bool> {
    let Some((rev, seq, data)): Option<(u64, u64, String)> = tx
        .query_row(
            "SELECT rev,seq,payload FROM cloud_inbox WHERE id='tags'",
            [],
            |r| r.try_into(),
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
    if !changed.is_empty() {
        let drafts = query_ids(
            tx,
            "WITH RECURSIVE protected(id) AS (
               SELECT tag_id FROM links WHERE draft=1
               UNION SELECT parent FROM tags JOIN protected USING(id) WHERE parent IS NOT NULL)
             SELECT id FROM protected",
        )?;
        if drafts.iter().any(|id| changed.contains(id)) {
            return Err(tag_conflict());
        }
    }
    rebase_tags(tx, &previous, &incoming, &changed)?;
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
            if !previous.contains_key(id) && exists(tx, "SELECT 1 FROM tags WHERE id=?1", [id])? {
                return Err(tag_conflict());
            }
            tx.execute("INSERT INTO tags(id,parent,name,name_key) VALUES(?1,?2,?3,?4)
               ON CONFLICT(id) DO UPDATE SET parent=excluded.parent,name=excluded.name,name_key=excluded.name_key",
               params![id,node.parent_id,node.name,key]).map_err(|_|tag_conflict())?;
            tx.execute("INSERT OR IGNORE INTO cloud_publish VALUES(?1)", [id])
                .sql()?;
        } else {
            tx.execute("DELETE FROM tags WHERE id=?1", [id]).sql()?;
            tx.execute("DELETE FROM cloud_publish WHERE id=?1", [id])
                .sql()?;
        }
    }
    let valid: bool = scalar(
        tx,
        "SELECT (SELECT count(*) FROM tags)=(SELECT count(*) FROM paths)",
        [],
    )
    .sql()?;
    if !valid {
        return Err(tag_conflict());
    }
    remember(tx, TREE, &encode(&published(tx)?)?)?;
    // Missing files can carry unrelated local edits in cloud_dirty. They
    // must not be signed off merely because a remote tree was applied.
    for id in query_ids(tx, "SELECT id FROM cloud_dirty WHERE reproject=1")? {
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
    // Legacy inbox rows predate validation on download.
    crate::files::validate_body(&state.body)?;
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

fn name_copy(state: &mut Saved) -> Result<()> {
    if state.title.chars().count() > 1024 {
        return Err("本机标题超过同步上限，已保留原保存版本".into());
    }
    state.title = copy_title(&state.title, "（本机冲突副本）");
    Ok(())
}

fn apply_note(
    tx: &Connection,
    root: Option<&Path>,
    id: &str,
    tree: Option<&Tree>,
) -> Result<Option<markdown::OldFile>> {
    crate::files::validate_id(id)?;
    if exists(
        tx,
        "SELECT 1 FROM cloud_queue WHERE entity=?1 UNION ALL SELECT 1 FROM cloud_dirty WHERE id=?1",
        [id],
    )? {
        return Err("保存版本有冲突，两端内容均已保留，可选择保留两份".into());
    }
    if exists(
        tx,
        "SELECT 1 FROM documents WHERE note_id=?1 AND draft=1",
        [id],
    )? {
        return Err("云端已有新版，未覆盖草稿。请先保存或放弃本机草稿".into());
    }
    let (rev, seq, data, updated): (u64, u64, String, i64) = tx
        .query_row(
            "SELECT rev,seq,payload,updated FROM cloud_inbox WHERE id=?1",
            [id],
            |r| r.try_into(),
        )
        .sql()?;
    let mut incoming: Saved = parse(&data)?;
    // A later tag retirement projects the earlier note onto the active tree.
    if let Some(tree) = tree {
        incoming.tag_ids.retain(|tag| tree.contains_key(tag));
    } else if !incoming.tag_ids.is_empty() {
        return Err(tag_conflict());
    }
    let prior: Option<String> = scalar(
        tx,
        "SELECT title FROM documents WHERE note_id=?1 AND draft=0",
        [id],
    )
    .optional()
    .sql()?;
    if prior.is_some()
        && revision(tx, id)? == 0
        && !exists(tx, "SELECT 1 FROM cloud_local WHERE id=?1", [id])?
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
        if !exists(
            db,
            "SELECT 1 FROM cloud_binding WHERE library=?1 AND epoch=?2",
            params![round.library, round.epoch],
        )? {
            return Err("同步目标已变化，本次未应用".into());
        }
        let mut count = 0;
        let mut warning = round.warning;
        if exists(db, "SELECT 1 FROM cloud_inbox", [])? {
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
            for id in query_ids(
                db,
                "SELECT id FROM cloud_inbox WHERE id<>'tags' ORDER BY seq",
            )? {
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
        let ids = query_ids(
            db,
            "SELECT i.id FROM cloud_inbox i JOIN cloud_queue q ON i.id=q.entity
             WHERE i.id<>'tags' AND q.rejected='stale_rev' ORDER BY q.generation",
        )?;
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
                name_copy(&mut state)?;
                put_saved(tx, &copy, &state, now())?;
                // Moving the head removes it from the old branch's index.
                // Keep only one saved body at a time, in generation order.
                let mut head = tx.prepare(
                    "SELECT generation,state FROM cloud_queue WHERE entity=?1 ORDER BY generation LIMIT 1",
                ).sql()?;
                let mut fork = tx
                    .prepare(
                        "UPDATE cloud_queue SET entity=?1,op=?2,wire=NULL,rejected=NULL,state=?3
                     WHERE generation=?4 AND (wire IS NULL OR rejected='stale_rev')",
                    )
                    .sql()?;
                while let Some((generation, data)) = head
                    .query_row([id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
                    .optional()
                    .sql()?
                {
                    let mut version: Saved = parse(&data)?;
                    name_copy(&mut version)?;
                    if fork
                        .execute(params![copy, new_id(), encode(&version)?, generation])
                        .sql()?
                        != 1
                    {
                        return Err("尚有同步结果未知的保存版本，请先重试同步".into());
                    }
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
