//! Main-thread publication. Recheck drafts, generations, disk identity and
//! digest *after* the round trip. Unknown outcomes and conflicts stay durable.
use super::*;

fn tag_conflict() -> String {
    "标签有冲突，请核对两端变更。未覆盖本地修改".into()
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
    prefer_local: Option<bool>,
) -> Result<BTreeSet<String>> {
    let mut pending = tx
        .prepare(
            "SELECT generation,state,wire IS NOT NULL,rejected IS 'stale_rev'
         FROM cloud_queue WHERE entity='tags' AND generation>?1 AND rejected IS NOT 'history' ORDER BY generation LIMIT 1",
        )
        .sql()?;
    let mut last = 0;
    let mut names = BTreeSet::new();
    let mut local = BTreeSet::new();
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
        if sent && !rejected {
            return Err("标签同步结果尚未确认，请先重试，未覆盖本地修改。".into());
        }
        let overlap: BTreeSet<_> = delta
            .upsert
            .iter()
            .map(|n| &n.id)
            .chain(&delta.remove_ids)
            .filter(|id| changed.contains(*id))
            .cloned()
            .collect();
        if !overlap.is_empty() {
            match prefer_local {
                None => return Err(tag_conflict()),
                Some(true) => {
                    if overlap.iter().any(|id| !incoming.contains_key(id)) {
                        return Err(
                            "云端已删除这个标签。请先处理相关草稿，再选择采用云端标签。".into()
                        );
                    }
                    local.extend(overlap);
                }
                Some(false) => {
                    delta.upsert.retain(|tag| !changed.contains(&tag.id));
                    delta.remove_ids.retain(|id| !changed.contains(id));
                    if delta.upsert.is_empty() && delta.remove_ids.is_empty() {
                        tx.execute(
                            "UPDATE cloud_queue SET rejected='history' WHERE generation=?1",
                            [generation],
                        )
                        .sql()?;
                        continue;
                    }
                }
            }
        }
        if names.is_empty() {
            for node in incoming.values() {
                names.insert((node.parent_id.clone(), segment_key(&node.name)?));
            }
        }
        let mut modified = sent || prefer_local == Some(false);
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
    Ok(local)
}

fn apply_tree(tx: &Connection, prefer_local: Option<bool>) -> Result<bool> {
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
    let mut changed: BTreeSet<_> = incoming
        .keys()
        .chain(previous.keys())
        .filter(|id| incoming.get(*id) != previous.get(*id))
        .cloned()
        .collect();
    // Drafts reference stable IDs, so renames and moves preserve their links.
    for id in changed.iter().filter(|id| !incoming.contains_key(*id)) {
        if exists(tx, "SELECT 1 FROM links WHERE tag_id=?1 AND draft=1", [id])? {
            let name = &previous[id].name;
            return Err(format!(
                "云端已删除标签「{name}」，本机草稿仍在使用。请先保存草稿或修改标签。"
            ));
        }
    }
    for id in rebase_tags(tx, &previous, &incoming, &changed, prefer_local)? {
        changed.remove(&id);
    }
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
    tree: &Tree,
    tree_ready: bool,
) -> Result<Option<markdown::OldFile>> {
    crate::files::validate_id(id)?;
    if exists(
        tx,
        "SELECT 1 FROM cloud_queue WHERE entity=?1 AND rejected IS NOT 'history' UNION ALL SELECT 1 FROM cloud_dirty WHERE id=?1",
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
    if tree_ready {
        incoming.tag_ids.retain(|tag| tree.contains_key(tag));
    } else if incoming.tag_ids.iter().any(|tag| !tree.contains_key(tag)) {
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

pub(crate) struct Applying {
    round: online::Round,
    tree: Tree,
    tree_ready: bool,
    ids: std::vec::IntoIter<String>,
    count: usize,
    refresh_now: bool,
}

impl Store {
    pub fn has_tag_conflict(&self) -> Result<bool> {
        Ok(self.sync_enabled()?
            && exists(
                &self.library,
                "SELECT 1 FROM cloud_inbox WHERE id='tags'
           AND EXISTS(SELECT 1 FROM cloud_queue WHERE entity='tags' AND rejected IS NOT 'history')",
                [],
            )?)
    }

    pub fn resolve_sync_tags(&self, prefer_local: bool) -> Result<()> {
        transaction(&self.library, |tx| apply_tree(tx, Some(prefer_local))).map(|_| ())
    }

    pub(crate) fn start_apply(&self, mut round: online::Round) -> Result<Applying> {
        self.sync_changed.set(false);
        let db = &self.library;
        if !exists(
            db,
            "SELECT 1 FROM cloud_binding WHERE library=?1 AND epoch=?2",
            params![round.library, round.epoch],
        )? {
            return Err("同步目标已变化，本次未应用".into());
        }
        let mut tree = Tree::new();
        let mut tree_ready = true;
        let mut ids = Vec::new();
        if exists(db, "SELECT 1 FROM cloud_inbox", [])? {
            match transaction(db, |tx| apply_tree(tx, None)) {
                Ok(changed) => {
                    self.sync_changed.set(changed);
                    tree = remote_tree(db)?;
                }
                Err(reason) => {
                    round.warning = Some(reason);
                    // A conflict elsewhere in the tree needn't delay a note
                    // whose labels all survive in both verified trees.
                    tree_ready = false;
                    let staged: Tree = parse(
                        &scalar::<String>(
                            db,
                            "SELECT payload FROM cloud_inbox WHERE id='tags'",
                            [],
                        )
                        .sql()?,
                    )?;
                    tree = remote_tree(db)?;
                    tree.retain(|id, _| staged.contains_key(id));
                }
            };
            ids = query_ids(
                db,
                "SELECT id FROM cloud_inbox WHERE id<>'tags' ORDER BY seq",
            )?;
        }
        Ok(Applying {
            round,
            tree,
            tree_ready,
            ids: ids.into_iter(),
            count: 0,
            refresh_now: self.sync_changed(),
        })
    }

    // Never retain a SQLite statement or transaction across a frame. Individual
    // notes recheck their local drafts and identities immediately before publish.
    pub(crate) fn apply_slice(
        &self,
        state: &mut Applying,
        active: Option<&str>,
    ) -> Result<(bool, bool)> {
        if !exists(
            &self.library,
            "SELECT 1 FROM cloud_binding WHERE library=?1 AND epoch=?2",
            params![state.round.library, state.round.epoch],
        )? {
            return Err("同步目标已变化，本次未应用".into());
        }
        let start = std::time::Instant::now();
        let mut refresh = std::mem::take(&mut state.refresh_now);
        for id in state.ids.by_ref().take(32) {
            match transaction(&self.library, |tx| {
                apply_note(tx, self.root.as_deref(), &id, &state.tree, state.tree_ready)
            }) {
                Ok(old) => {
                    if let Some(old) = old {
                        old.remove()
                    }
                    self.sync_changed.set(true);
                    state.count += 1;
                    refresh |= active == Some(&id);
                }
                Err(e) => {
                    state.round.warning.get_or_insert(e);
                }
            }
            if start.elapsed() >= std::time::Duration::from_millis(8) {
                break;
            }
        }
        Ok((state.ids.len() == 0, refresh))
    }

    pub(crate) fn finish_apply(&self, state: Applying) -> Result<String> {
        let Applying { round, count, .. } = state;
        let pending = self.sync_pending()?;
        if let Some(message) = round.warning {
            return Err(format!("{message}（{pending} 项待同步）"));
        }
        if pending > 0 {
            if let Some((_, _, reason)) = self.refused_save()? {
                return Err(format!("{reason}。请修正后保存，另有 {pending} 项待同步。"));
            }
            return Ok(format!(
                "已上传 {} 版，已接收 {count} 篇，另有 {pending} 项待同步",
                round.sent
            ));
        }
        if exists(
            &self.library,
            "SELECT 1 FROM cloud_queue WHERE rejected='local'",
            [],
        )? {
            return Ok("已同步其余内容。跳过的版本仅在本机，修改并保存后继续上传。".into());
        }
        if count == 0 && round.sent == 0 {
            return Ok("已同步，草稿仅保存在本机".into());
        }
        Ok(format!("已同步，上传 {} 版，接收 {count} 篇", round.sent))
    }

    #[cfg(test)]
    pub fn apply_sync(&self, round: online::Round) -> Result<String> {
        let mut state = self.start_apply(round)?;
        while !self.apply_slice(&mut state, None)?.0 {}
        self.finish_apply(state)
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
                    "SELECT generation,state FROM cloud_queue WHERE entity=?1 AND rejected IS NOT 'history' ORDER BY generation LIMIT 1",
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
