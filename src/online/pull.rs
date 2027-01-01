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
    fn note(&mut self, event: &mut Value, snapshot: bool) -> Result<()> {
        let id = event["noteId"].as_str().ok_or("云端缺少笔记编号")?;
        files::validate_id(id)?;
        let rev = number(&event["rev"])?;
        if event["kind"] != "note" || rev == 0 || number(&event["seq"])? == 0 {
            return Err("云端笔记版本无效".into());
        }
        if let Some(prev) = self.notes.get(id)
            && (snapshot || number(&prev["rev"])? + 1 != rev)
        {
            return Err("快照笔记重复或增量版本不连续".into());
        }
        self.notes.insert(id.to_owned(), event.take());
        Ok(())
    }
}

// The append-only feed contains every event in (after, cursor]. Accepting a
// hole would permanently skip a saved version when we persist the cursor.
fn check_page(page: &Value, after: u64, through: Option<u64>) -> Result<(u64, u64)> {
    let high = number(&page["through"])?;
    let cursor = number(&page["cursor"])?;
    let events = page["events"].as_array().ok_or("增量缺少事件")?;
    if cursor > high
        || through.is_some_and(|bound| bound != high)
        || page["more"].as_bool() != Some(cursor < high)
        || (cursor < high && events.is_empty())
        || cursor.checked_sub(after) != Some(events.len() as u64)
        || events
            .iter()
            .enumerate()
            .any(|(i, event)| event["seq"].as_u64() != Some(after + i as u64 + 1))
    {
        return Err("增量分页水位无效或事件不连续".into());
    }
    Ok((cursor, high))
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
            if exists(
                self.db,
                "SELECT 1 FROM cloud_base WHERE id=?1 AND rev>=?2
                 UNION ALL SELECT 1 FROM cloud_inbox WHERE id=?1 AND rev>=?2",
                params![id, rev],
            )? {
                continue;
            }
            if number(&event["tagRev"])? > feed.rev {
                return Err("笔记引用了尚未收到的标签版本".into());
            }
            let note = match self.receive(&event["state"]) {
                Ok(note) => note,
                Err(Issue::Stop(reason)) => return Err(reason),
                Err(Issue::Retry(reason) | Issue::Refused(reason)) => {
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
            let mut page = self.page(&path)?;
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
            for event in page["notes"].as_array_mut().ok_or("快照缺少笔记列表")? {
                if number(&event["seq"])? > high {
                    return Err("快照笔记超出水位".into());
                }
                feed.note(event, true)?;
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
            let mut page = self.page(&path)?;
            let (cursor, high) = check_page(&page, after, through)?;
            for event in page["events"].as_array_mut().ok_or("增量缺少事件")? {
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
                    feed.tree_seq = number(&event["seq"])?;
                } else {
                    feed.note(event, false)?;
                }
            }
            if cursor == high {
                return Ok(high);
            }
            after = cursor;
            through = Some(high);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_are_unique_and_only_consecutive_changes_can_replace_a_note() {
        let mut feed = Feed {
            tree: Tree::new(),
            rev: 0,
            tree_seq: 0,
            notes: BTreeMap::new(),
        };
        let id = "00000000000000000000000001";
        let event = |rev| json!({"kind":"note","noteId":id,"seq":rev,"rev":rev});
        feed.note(&mut event(3), true).unwrap();
        assert!(feed.note(&mut event(4), true).is_err());
        assert!(feed.note(&mut event(5), false).is_err());
        feed.note(&mut event(4), false).unwrap();
        assert_eq!(feed.notes[id]["rev"], 4);
    }

    #[test]
    fn incremental_pages_cannot_skip_events_or_change_the_bound() {
        let page = json!({"through":15,"cursor":14,"more":true,"events":[{"seq":13},{"seq":14}]});
        assert_eq!(check_page(&page, 12, None), Ok((14, 15)));
        assert!(check_page(&page, 12, Some(16)).is_err());
        assert!(check_page(&page, 11, None).is_err());
        let mut bad = page.clone();
        bad["events"][1]["seq"] = json!(13);
        assert!(check_page(&bad, 12, None).is_err());
        let mut last = page;
        last["more"] = json!(false);
        assert!(check_page(&last, 12, None).is_err());
        last["cursor"] = json!(15);
        assert!(check_page(&last, 12, None).is_err());
        last["events"]
            .as_array_mut()
            .unwrap()
            .push(json!({"seq":15}));
        assert_eq!(check_page(&last, 12, Some(15)), Ok((15, 15)));
    }
}
