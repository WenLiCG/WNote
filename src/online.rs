//! Background half of synchronization. The network thread touches only the
//! outbox, receipts, staged inbound states and immutable content-addressed files.
use crate::{files, remote::Client, store::cloud::*};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

mod objects;
mod pull;

type Result<T> = std::result::Result<T, String>;

pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub struct Round {
    pub(crate) library: String,
    pub(crate) epoch: String,
    pub(crate) sent: usize,
    pub(crate) warning: Option<String>,
}

fn number(v: &Value) -> Result<u64> {
    v.as_u64()
        .filter(|n| *n <= 9_007_199_254_740_991)
        .ok_or_else(|| "同步版本号不正确".to_owned())
}

fn component(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 2048
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
        .ok_or_else(|| "同步凭据或翻页标记格式不正确".to_owned())
}

struct Sync<'a> {
    db: &'a Connection,
    root: &'a Path,
    client: &'a Client,
    epoch: &'a str,
}

pub fn run(db_path: &Path, client: &Client) -> Result<Round> {
    let db = open_worker(db_path)?;
    let root = db_path.parent().ok_or("找不到本地库目录")?;
    files::local(root)?;
    files::regular(root, true)?;
    let info = client.json("GET", "/info", None)?;
    if info["protocol"] != 2
        || info["readSchema"] != 2
        || info["libraryId"] != client.library
        || info["historyPolicy"] != "append_only"
    {
        return Err("服务端协议或库不兼容，已暂停同步，请核对后更新客户端".into());
    }
    let epoch = component(&info["epoch"])?;
    let head = number(&info["head"])?;
    let cursor = transaction(&db, |tx| {
        if tx
            .execute(
                "UPDATE cloud_binding SET epoch=?1,origin=?2 WHERE library=?3
            AND (epoch IS NULL OR epoch=?1) AND (origin IS NULL OR origin=?2)",
                params![epoch, client.origin, client.library],
            )
            .sql()?
            != 1
        {
            return Err("服务地址或笔记库世代已变化，已保留本地修改，请重新核对".into());
        }
        let (cursor, high): (u64, u64) = tx
            .query_row(
                "SELECT cursor,coalesce((SELECT max(seq) FROM cloud_base),0) FROM cloud_binding",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .sql()?;
        if high.max(cursor) > head || cursor < number(&info["minCursor"])? {
            return Err("本地与云端版本水位不一致，已保留本地修改，请重新核对".into());
        }
        Ok(cursor)
    })?;
    let mut result = Round {
        library: client.library.clone(),
        epoch: epoch.to_owned(),
        sent: 0,
        warning: None,
    };
    let sync = Sync {
        db: &db,
        root,
        client,
        epoch,
    };
    if info["writable"] == true && number(&info["minWriterSchema"])? <= 2 {
        sync.push(&mut result)?;
    } else {
        result.warning = Some("云端暂停写入或需要更新客户端".into());
    }
    if cursor < head || result.sent > 0 {
        sync.pull(cursor, &mut result)?;
    }
    Ok(result)
}

struct Intent {
    generation: i64,
    entity: String,
    op: String,
    state: String,
    wire: Option<String>,
}

impl Sync<'_> {
    fn push(&self, result: &mut Round) -> Result<()> {
        // Freeze the upper bound, never hold a SQLite statement over HTTP.
        let jobs = self
            .db
            .prepare("SELECT generation,entity FROM cloud_queue ORDER BY generation")
            .sql()?
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .sql()?
            .collect::<rusqlite::Result<Vec<_>>>()
            .sql()?;
        let mut blocked = BTreeSet::new();
        let mut referenced = BTreeSet::<String>::new();
        for (generation, entity) in jobs {
            if entity == TREE && blocked.contains(TREE) {
                continue;
            }
            let Some(intent) = self
                .db
                .query_row(
                    "SELECT op,state,wire FROM cloud_queue WHERE generation=?1",
                    [generation],
                    |r| {
                        Ok(Intent {
                            generation,
                            entity: entity.clone(),
                            op: r.get(0)?,
                            state: r.get(1)?,
                            wire: r.get(2)?,
                        })
                    },
                )
                .optional()
                .sql()?
            else {
                continue;
            };
            if entity == TREE {
                let delta: Value = parse(&intent.state)?;
                if delta["removeIds"]
                    .as_array()
                    .ok_or("标签操作无效")?
                    .iter()
                    .any(|id| id.as_str().is_some_and(|id| referenced.contains(id)))
                {
                    blocked.insert(entity);
                    continue;
                }
            } else if blocked.contains(&entity) {
                referenced.extend(parse::<Saved>(&intent.state)?.tag_ids);
                continue;
            }
            let response = self.send(&intent, blocked.contains(TREE));
            match response {
                Ok(()) => result.sent += 1,
                Err(reason) => {
                    if entity != TREE {
                        referenced.extend(parse::<Saved>(&intent.state)?.tag_ids);
                    }
                    blocked.insert(entity);
                    result.warning.get_or_insert(reason);
                }
            }
        }
        Ok(())
    }

    fn send(&self, intent: &Intent, tree_blocked: bool) -> Result<()> {
        let id = &intent.entity;
        let rev = revision(self.db, id)?;
        let wire = if let Some(wire) = intent.wire.as_ref() {
            // Replay the exact operation before touching any original files.
            wire.clone()
        } else {
            let mut op = json!({"baseRev":rev,"epoch":self.epoch,"writeSchema":2,"opId":intent.op});
            if id == TREE {
                op["kind"] = json!("tags");
                op["state"] = parse(&intent.state)?;
            } else {
                files::validate_id(id)?;
                let note: Saved = parse(&intent.state)?;
                if tree_blocked && !note.tag_ids.is_empty() {
                    let tree = remote_tree(self.db)?;
                    if note.tag_ids.iter().any(|id| !tree.contains_key(id)) {
                        return Err("等待标签同步".into());
                    }
                }
                op["kind"] = json!("note");
                op["noteId"] = json!(id);
                op["state"] = self.upload(note)?;
            }
            let bytes = op.to_string();
            if self
                .db
                .execute(
                    "UPDATE cloud_queue SET wire=?1 WHERE generation=?2 AND op=?3 AND wire IS NULL",
                    params![bytes, intent.generation, intent.op],
                )
                .sql()?
                != 1
            {
                return Err("同步队列已变更，请重试".into());
            }
            bytes
        };
        let response = self
            .client
            .json("POST", "/commit", Some(&json!({"ops":[wire]})))?;
        let result = &response["results"][0];
        if result["ok"] == false && result["opId"] == intent.op {
            let reason = result["problem"]["code"]
                .as_str()
                .unwrap_or("invalid_response");
            if reason == "missing_object" && id != TREE {
                self.upload(parse(&intent.state)?)?;
                return Err("对象已补传，等待下次同步确认".into());
            }
            if reason == "stale_rev" {
                self.db
                    .execute(
                        "UPDATE cloud_queue SET rejected='stale_rev' WHERE generation=?1 AND op=?2",
                        params![intent.generation, intent.op],
                    )
                    .sql()?;
                return Err(if id == TREE {
                    "已收到标签变更，等待下一轮同步核对"
                } else {
                    "版本冲突，云端与本地修改均已保留，可选择保留两份"
                }
                .into());
            }
            return Err(match reason {
                "duplicate_tag" => "标签同名，请核对两端的标签",
                "stale_tag" => "标签已移动或删除，请核对标签",
                "too_large" => "内容超出同步大小限制",
                _ => "云端未接受保存，版本保留在本地",
            }
            .into());
        }
        validate_receipt(result, self.epoch, intent, rev, &wire)?;
        acknowledge(self.db, intent, &result["receipt"])
    }
}

fn validate_receipt(
    result: &Value,
    epoch: &str,
    intent: &Intent,
    rev: u64,
    wire: &str,
) -> Result<()> {
    let receipt = &result["receipt"];
    if result["ok"] != true
        || receipt["epoch"] != epoch
        || receipt["entityId"] != intent.entity
        || receipt["opId"] != intent.op
        || receipt["requestHash"] != digest(wire.as_bytes())
        || number(&receipt["rev"])? != rev + 1
        || number(&receipt["seq"])? == 0
    {
        return Err("同步回执校验失败，已保留待发版本".into());
    }
    Ok(())
}

fn acknowledge(db: &Connection, intent: &Intent, receipt: &Value) -> Result<()> {
    transaction(db, |tx| {
        let rev = number(&receipt["rev"])?;
        let seq = number(&receipt["seq"])?;
        if rev != revision(tx, &intent.entity)? + 1
            || tx
                .execute(
                    "DELETE FROM cloud_queue WHERE generation=?1 AND op=?2",
                    params![intent.generation, intent.op],
                )
                .sql()?
                != 1
        {
            return Err("本机保存序列已变更".into());
        }
        let tree = if intent.entity == TREE {
            let mut tree = remote_tree(tx)?;
            patch_tree(&mut tree, &parse(&intent.state)?)?;
            Some(encode(&tree)?)
        } else {
            None
        };
        tx.execute(
            "INSERT OR REPLACE INTO cloud_base VALUES(?1,?2,?3,?4)",
            params![intent.entity, rev, seq, tree],
        )
        .sql()?;
        tx.execute(
            "INSERT INTO cloud_receipts VALUES(?1,?2,?3,?4)",
            params![
                intent.generation,
                intent.entity,
                intent.op,
                receipt.to_string()
            ],
        )
        .sql()?;
        tx.execute(
            "DELETE FROM cloud_inbox WHERE id=?1 AND rev<=?2",
            params![intent.entity, rev],
        )
        .sql()?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receipt_matches_the_exact_frozen_write_and_entity() {
        let intent = Intent {
            generation: 3,
            op: "operation".into(),
            entity: "note".into(),
            wire: None,
            state: String::new(),
        };
        let wire = r#"{"保存":"中文原文"}"#;
        let valid = json!({"ok":true,"receipt":{"epoch":"current","opId":intent.op,
            "entityId":intent.entity,"rev":8,"seq":23,"requestHash":digest(wire.as_bytes())}});
        assert!(validate_receipt(&valid, "current", &intent, 7, wire).is_ok());
        for key in ["epoch", "opId", "entityId", "rev", "seq", "requestHash"] {
            let mut changed = valid.clone();
            changed["receipt"][key] = json!(0);
            assert!(
                validate_receipt(&changed, "current", &intent, 7, wire).is_err(),
                "{key}"
            );
        }
        assert!(validate_receipt(&valid, "current", &intent, 7, &format!("{wire} ")).is_err());
    }
    #[test]
    fn late_ack_does_not_change_pull_cursor_or_erase_a_later_save() -> Result<()> {
        use crate::store::Store;
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Temp(std::env::temp_dir().join(format!("wnote-receipt-{}", ulid::Ulid::new())));
        std::fs::create_dir(&dir.0).unwrap();
        let path = dir.0.join("library.sqlite");
        let store = Store::open(&path)?;
        store.enable_sync("00000000000000000000000001")?;
        let id = store.create("note", "A", &[])?;
        let db = open_worker(&path)?;
        let mut n = store.load(&id)?;
        n.body = "B".into();
        store.save_current(&mut n)?;
        let op: String = db
            .query_row("SELECT op FROM cloud_queue WHERE generation=1", [], |r| {
                r.get(0)
            })
            .sql()?;
        let intent = Intent {
            generation: 1,
            entity: id.clone(),
            op,
            state: String::new(),
            wire: None,
        };
        acknowledge(&db, &intent, &json!({"rev":1,"seq":50}))?;
        assert_eq!(revision(&db, &id)?, 1);
        assert_eq!(
            db.query_row("SELECT cursor FROM cloud_binding", [], |r| r
                .get::<_, u64>(0))
                .sql()?,
            0
        );
        assert_eq!(store.sync_pending()?, 1);
        let data: String = db
            .query_row("SELECT state FROM cloud_queue", [], |r| r.get(0))
            .sql()?;
        assert_eq!(parse::<Saved>(&data)?.body, "B");
        Ok(())
    }
}
