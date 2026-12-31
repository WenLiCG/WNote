//! Collect metadata at a fixed server watermark. Download only the latest
//! state per note. The cursor advances after every required object has been
//! checked and the inbox is durable; a crash simply replays the page.
use super::*;

struct Feed {
    tree: Tree,
    rev: u64,
    tree_seq: u64,
    notes: BTreeMap<String, Value>,
}

impl Feed {
    fn note(&mut self, event: &Value) -> Result<()> {
        let id = event["noteId"].as_str().ok_or("云端缺少笔记编号")?;
        files::validate_id(id)?;
        if event["kind"] != "note" || number(&event["rev"])? == 0 || number(&event["seq"])? == 0 {
            return Err("云端笔记版本无效".into());
        }
        self.notes.insert(id.to_owned(), event.clone());
        Ok(())
    }
}

impl Sync<'_> {
    pub(super) fn pull(&self, cursor: u64, result: &mut Round) -> Result<()> {
        let mut feed = Feed {
            tree: remote_tree(self.db)?,
            rev: revision(self.db, TREE)?,
            tree_seq: 0,
            notes: BTreeMap::new(),
        };
        if let Some((rev, tree)) = self
            .db
            .query_row(
                "SELECT rev,payload FROM cloud_inbox WHERE id='tags'",
                [],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .sql()?
            && rev > feed.rev
        {
            feed.tree = parse(&tree)?;
            feed.rev = rev;
        }
        let through = if cursor == 0 {
            self.snapshot(&mut feed)?
        } else {
            self.changes(&mut feed, cursor)?
        };
        let mut complete = true;
        for (id, event) in feed.notes {
            let rev = number(&event["rev"])?;
            if rev <= revision(self.db, &id)?
                || self
                    .db
                    .prepare_cached("SELECT 1 FROM cloud_inbox WHERE id=?1 AND rev>=?2")
                    .sql()?
                    .exists(params![id, rev])
                    .sql()?
            {
                continue;
            }
            if number(&event["tagRev"])? > feed.rev {
                return Err("笔记引用了尚未收到的标签版本".into());
            }
            let note = match self.receive(&event["state"]) {
                Ok(note) => note,
                Err(reason) => {
                    // Keep the cursor behind this object and retry later.
                    // Already verified siblings can still be applied.
                    complete = false;
                    result.warning.get_or_insert(reason);
                    continue;
                }
            };
            self.db
                .execute(
                    "INSERT OR REPLACE INTO cloud_inbox VALUES(?1,?2,?3,?4,?5)",
                    params![
                        id,
                        rev,
                        number(&event["seq"])?,
                        encode(&note)?,
                        number(&event["updatedAt"])?
                    ],
                )
                .sql()?;
        }
        transaction(self.db, |tx| {
            if feed.tree_seq > 0 {
                tx.execute(
                    "INSERT OR REPLACE INTO cloud_inbox VALUES('tags',?1,?2,?3,0)",
                    params![feed.rev, feed.tree_seq, encode(&feed.tree)?],
                )
                .sql()?;
            }
            if complete
                && tx
                    .execute(
                        "UPDATE cloud_binding SET cursor=?1 WHERE cursor=?2 AND epoch=?3",
                        params![through, cursor, self.epoch],
                    )
                    .sql()?
                    != 1
            {
                return Err("同步水位已变化，请重新同步".into());
            }
            Ok(())
        })
    }

    fn page(&self, path: &str) -> Result<Value> {
        let page = self.client.json("GET", path, None)?;
        if page["epoch"] != self.epoch {
            return Err("同步中笔记库世代发生变化".into());
        }
        Ok(page)
    }

    fn snapshot(&self, feed: &mut Feed) -> Result<u64> {
        let mut path = format!("/snapshot?epoch={}", self.epoch);
        let mut through = None;
        let mut visited = BTreeSet::new();
        loop {
            let page = self.page(&path)?;
            let high = number(&page["through"])?;
            if let Some(previous) = through {
                if previous != high {
                    return Err("快照分页水位发生变化".into());
                }
            } else {
                through = Some(high);
                let rev = number(&page["tree"]["rev"])?;
                if rev < feed.rev {
                    return Err("标签快照版本倒退".into());
                }
                if rev > feed.rev {
                    feed.tree.clear();
                    patch_tree(
                        &mut feed.tree,
                        &json!({"upsert":page["tree"]["nodes"],"removeIds":[]}),
                    )?;
                    feed.tree_seq = high;
                    feed.rev = rev;
                }
            }
            for event in page["notes"].as_array().ok_or("快照缺少笔记列表")? {
                if number(&event["seq"])? > high {
                    return Err("快照笔记超出水位".into());
                }
                feed.note(event)?;
            }
            if page.get("next") == Some(&Value::Null) {
                return Ok(high);
            }
            let next = component(&page["next"])?;
            if !visited.insert(next.to_string()) {
                return Err("快照翻页标记重复".into());
            }
            path = format!("/snapshot?epoch={}&page={next}", self.epoch);
        }
    }

    fn changes(&self, feed: &mut Feed, mut after: u64) -> Result<u64> {
        let mut through = None;
        loop {
            let mut path = format!("/changes?epoch={}&after={after}", self.epoch);
            if let Some(bound) = through {
                path.push_str(&format!("&through={bound}"));
            }
            let page = self.page(&path)?;
            let high = number(&page["through"])?;
            let cursor = number(&page["cursor"])?;
            if cursor > high || cursor < after || through.is_some_and(|prev| prev != high) {
                return Err("增量分页水位无效".into());
            }
            through = Some(high);
            let mut last = after;
            for event in page["events"].as_array().ok_or("增量缺少事件")? {
                let seq = number(&event["seq"])?;
                if seq <= last || seq > cursor {
                    return Err("增量事件次序无效".into());
                }
                last = seq;
                if event["kind"] == "tags" {
                    let rev = number(&event["rev"])?;
                    if rev <= feed.rev {
                        continue;
                    }
                    if rev != feed.rev + 1 {
                        return Err("标签变化不连续，已暂停应用".into());
                    }
                    patch_tree(&mut feed.tree, &event["state"])?;
                    feed.rev = rev;
                    feed.tree_seq = seq;
                } else {
                    feed.note(event)?;
                }
            }
            match page["more"].as_bool() {
                Some(true) if after < cursor => after = cursor,
                Some(false) if cursor == high => return Ok(high),
                _ => return Err("未收到完整的增量分页".into()),
            }
        }
    }
}
