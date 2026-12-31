use super::*;

const LIB: &str = "00000000000000000000000001";
fn round() -> online::Round {
    online::Round {
        library: LIB.to_owned(),
        epoch: "test".to_owned(),
        sent: 0,
        warning: None,
    }
}
fn enabled_store() -> Result<Store> {
    let store = Store::open(Path::new(":memory:"))?;
    store.enable_sync(LIB)?;
    store
        .library
        .execute("UPDATE cloud_binding SET epoch='test'", [])
        .sql()?;
    Ok(store)
}
fn inbox(store: &Store, id: &str, rev: i64, text: &str, trashed: bool) -> Result<()> {
    let s = Saved {
        title: "云端标题".to_owned(),
        body: text.to_owned(),
        tag_ids: vec![],
        trashed,
    };
    store
        .library
        .execute(
            "INSERT OR REPLACE INTO cloud_inbox VALUES(?1,?2,?2,?3,1234)",
            params![id, rev, encode(&s)?],
        )
        .sql()?;
    Ok(())
}
fn queue(store: &Store) -> Result<Vec<(String, String)>> {
    store
        .library
        .prepare("SELECT entity,state FROM cloud_queue ORDER BY generation")
        .sql()?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .sql()?
        .collect::<rusqlite::Result<_>>()
        .sql()
}

#[test]
fn starts_with_saved_only_and_excludes_sample_and_draft_tags() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    store.create(
        "从这里开始",
        include_str!("../../welcome.md"),
        &["WNote/入门".to_owned()],
    )?;
    let id = store.create("saved", "saved content", &["A/B".to_owned()])?;
    let mut note = store.load(&id)?;
    note.tags = vec!["private/path".to_owned()];
    note.body = "private".to_owned();
    store.draft(&note)?;
    store.enable_sync(LIB)?;
    store.enable_sync(LIB)?;
    assert!(store.enable_sync(&new_id()).is_err());
    let items = queue(&store)?;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].0, TREE);
    assert!(!items[0].1.contains("private") && !items[0].1.contains("WNote"));
    assert_eq!(items[1].0, id);
    assert_eq!(parse::<Saved>(&items[1].1)?.body, "saved content");
    Ok(())
}

#[test]
fn offline_tree_dependencies_and_recycle_preserve_order() -> Result<()> {
    let store = enabled_store()?;
    let tag = store.create_tags(&["工作".into()])?.remove(0);
    let id = store.create("项目", "B", &["工作".into()])?;
    store.delete_tag(&tag)?;
    store.trash(&id)?;
    store.restore(&id)?;
    let items = queue(&store)?;
    assert_eq!(
        items.iter().map(|(e, _)| e.as_str()).collect::<Vec<_>>(),
        vec![TREE, &id, TREE, &id, &id]
    );
    assert_eq!(parse::<Saved>(&items[1].1)?.tag_ids, vec![tag]);
    assert!(parse::<Saved>(&items[3].1)?.trashed);
    assert!(parse::<Saved>(&items[4].1)?.tag_ids.is_empty());
    assert!(!parse::<Saved>(&items[4].1)?.trashed);
    Ok(())
}

#[test]
fn pull_preserves_private_input_and_applies_other_notes() -> Result<()> {
    let store = enabled_store()?;
    let id = new_id();
    let other = new_id();
    inbox(&store, &id, 1, "A", false)?;
    store.apply_sync(round())?;
    let mut note = store.load(&id)?;
    note.body = "unfinished".into();
    store.draft(&note)?;
    inbox(&store, &id, 2, "B", true)?;
    inbox(&store, &other, 1, "other", false)?;
    assert!(store.apply_sync(round()).is_err());
    assert!(store.sync_changed());
    assert_eq!(store.load(&id)?.body, "unfinished");
    assert_eq!(store.load_saved(&id)?.body, "A");
    assert_eq!(store.load(&other)?.body, "other");
    assert_eq!(store.sync_pending()?, 1);
    store.discard(&id)?;
    store.apply_sync(round())?;
    assert_eq!(store.load(&id)?.body, "B");
    assert!(store.load(&id)?.deleted);
    assert_eq!(store.sync_pending()?, 0);
    inbox(&store, &id, 3, "A", false)?;
    store.apply_sync(round())?;
    assert_eq!(store.load(&id)?.body, "A");
    assert!(!store.load(&id)?.deleted);
    store.apply_sync(round())?;
    assert!(!store.sync_changed());
    Ok(())
}

#[test]
fn stale_branch_becomes_a_copy_including_intermediate_saves() -> Result<()> {
    let store = enabled_store()?;
    let id = new_id();
    inbox(&store, &id, 1, "A", false)?;
    store.apply_sync(round())?;
    let mut note = store.load(&id)?;
    note.title = "🔖".repeat(1023) + "终";
    for text in ["B", "A"] {
        note.body = text.to_owned();
        store.save_current(&mut note)?;
    }
    inbox(&store, &id, 2, "cloud", false)?;
    assert!(store.apply_sync(round()).is_err());
    assert!(store.keep_sync_copies().is_err());
    store
        .library
        .execute(
            "UPDATE cloud_queue SET rejected='stale_rev',wire='old' WHERE generation=1",
            [],
        )
        .sql()?;
    let db = &store.library;
    db.execute(
        "UPDATE cloud_queue SET wire='pending' WHERE generation=2",
        [],
    )
    .sql()?;
    assert!(store.keep_sync_copies().is_err());
    assert!(queue(&store)?.iter().all(|(entity, _)| *entity == id));
    db.execute("UPDATE cloud_queue SET wire=NULL WHERE generation=2", [])
        .sql()?;
    assert_eq!(store.keep_sync_copies()?, 1);
    let items = queue(&store)?;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].0, items[1].0);
    assert_ne!(items[0].0, id);
    assert_eq!(parse::<Saved>(&items[0].1)?.body, "B");
    assert_eq!(parse::<Saved>(&items[1].1)?.body, "A");
    let title = store.load(&items[0].0)?.title;
    assert_eq!(title, note.title);
    for (_, state) in &items {
        assert_eq!(parse::<Saved>(state)?.title, title);
    }
    store.apply_sync(round())?;
    assert_eq!(store.load(&id)?.body, "cloud");
    assert_eq!(store.load(&items[0].0)?.body, "A");
    assert_eq!(store.sync_pending()?, 2);
    Ok(())
}

#[test]
fn nonempty_libraries_rebase_distinct_ids_and_keep_same_named_branches() -> Result<()> {
    let store = enabled_store()?;
    let local = store.create("local", "body", &["工作/客户".into()])?;
    let remote = new_id();
    let mut tree = Tree::new();
    tree.insert(
        remote.clone(),
        Node {
            id: remote.clone(),
            name: "工作".into(),
            parent_id: None,
        },
    );
    store
        .library
        .execute(
            "INSERT INTO cloud_inbox VALUES('tags',2,2,?1,0)",
            [encode(&tree)?],
        )
        .sql()?;
    store
        .library
        .execute("UPDATE cloud_queue SET wire='old' WHERE entity='tags'", [])
        .sql()?;
    // An unknown outcome must not be rewritten.
    assert!(store.apply_sync(round()).is_err());
    store
        .library
        .execute(
            "UPDATE cloud_queue SET rejected='stale_rev' WHERE entity='tags'",
            [],
        )
        .sql()?;
    store.apply_sync(round())?;
    assert_eq!(revision(&store.library, TREE)?, 2);
    let local = store.load(&local)?;
    assert!(local.tags[0].contains("本机"));
    assert!(local.tags[0].ends_with("/客户"));
    assert!(queue(&store)?[0].1.contains("本机"));
    assert_eq!(store.tags()?.len(), 3);
    assert_eq!(store.sync_pending()?, 2);
    Ok(())
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn on_disk() -> Result<(Temp, Store)> {
    let dir = Temp(std::env::temp_dir().join(format!("wnote-sync-{}", new_id())));
    fs::create_dir(&dir.0).unwrap();
    let db = dir.0.join("library.sqlite");
    let store = Store::open(&db)?;
    store.enable_sync(LIB)?;
    store
        .library
        .execute("UPDATE cloud_binding SET epoch='test'", [])
        .sql()?;
    Ok((dir, store))
}

#[test]
fn on_disk_reopen_remote_restore_and_external_edit() -> Result<()> {
    let (dir, store) = on_disk()?;
    let db = dir.0.join("library.sqlite");
    let id = new_id();
    inbox(&store, &id, 1, "A", false)?;
    store.apply_sync(round())?;
    inbox(&store, &id, 2, "hello", false)?;
    store.apply_sync(round())?;
    let path = store.document_path(&id)?;
    assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
    fs::write(&path, "changed on disk").unwrap();
    inbox(&store, &id, 3, "new remote content", false)?;
    assert!(store.apply_sync(round()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed on disk");
    assert_eq!(store.load(&id)?.body, "changed on disk");
    drop(store);
    let store = Store::open(&db)?;
    assert_eq!(store.sync_pending()?, 2);
    assert_eq!(
        parse::<Saved>(&queue(&store)?[0].1)?.body,
        "changed on disk"
    );
    Ok(())
}

#[test]
fn invalid_legacy_inbox_body_never_replaces_a_markdown_file() -> Result<()> {
    let (_dir, store) = on_disk()?;
    let id = new_id();
    inbox(&store, &id, 1, "原文", false)?;
    store.apply_sync(round())?;
    let path = store.document_path(&id)?;
    inbox(&store, &id, 2, "旧\0版", false)?;
    assert!(store.apply_sync(round()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "原文");
    assert_eq!(revision(&store.library, &id)?, 1);
    assert_eq!(store.sync_pending()?, 1);
    inbox(&store, &id, 3, "已修复", false)?;
    store.apply_sync(round())?;
    assert_eq!(fs::read_to_string(path).unwrap(), "已修复");
    assert_eq!(store.sync_pending()?, 0);
    Ok(())
}

#[test]
fn incoming_tree_does_not_discard_unsent_trash_while_a_file_is_missing() -> Result<()> {
    let (_dir, store) = on_disk()?;
    let id = new_id();
    inbox(&store, &id, 1, "正文", false)?;
    store.apply_sync(round())?;
    fs::remove_file(store.document_path(&id)?).unwrap();
    store.index_files(false)?;
    store.trash(&id)?;
    assert_eq!(store.sync_pending()?, 1);
    let tag = new_id();
    let tree = Tree::from([(
        tag.clone(),
        Node {
            id: tag,
            name: "其他分类".into(),
            parent_id: None,
        },
    )]);
    store
        .library
        .execute(
            "INSERT INTO cloud_inbox VALUES('tags',1,2,?1,0)",
            [encode(&tree)?],
        )
        .sql()?;
    store.apply_sync(round())?;
    store.restore_cached(&id)?;
    assert_eq!(queue(&store)?.len(), 1);
    assert!(parse::<Saved>(&queue(&store)?[0].1)?.trashed);
    Ok(())
}

#[test]
fn a_reappearing_file_keeps_its_pending_local_recycle_before_reindex() -> Result<()> {
    let (_dir, store) = on_disk()?;
    let id = new_id();
    inbox(&store, &id, 1, "待恢复", false)?;
    store.apply_sync(round())?;
    let file = store.document_path(&id)?;
    let away = file.with_extension("away");
    fs::rename(&file, &away).unwrap();
    store.index_files(false)?;
    store.trash(&id)?;
    fs::rename(away, file).unwrap();
    inbox(&store, &id, 2, "远端编辑", false)?;
    assert!(store.apply_sync(round()).is_err());
    store.index_files(false)?;
    let local = store.load(&id)?;
    assert!(local.deleted);
    assert_eq!(local.body, "待恢复");
    assert_eq!(store.sync_pending()?, 2);
    Ok(())
}

#[test]
fn backup_also_requires_the_assets_of_verified_incoming_versions() -> Result<()> {
    let (dir, store) = on_disk()?;
    let id = new_id();
    let hash = online::digest(b"inbox");
    inbox(
        &store,
        &id,
        1,
        &format!("[文件](./assets/{hash}.bin)"),
        false,
    )?;
    let dest = dir.0.join("backup");
    assert!(crate::backup::backup(&store, &dir.0, &dest).is_err());
    assert!(!dest.exists());
    fs::create_dir(dir.0.join("assets")).unwrap();
    fs::write(dir.0.join(format!("assets/{hash}.bin")), b"inbox").unwrap();
    crate::backup::backup(&store, &dir.0, &dest)?;
    let copy = Store::open(&dest.join("library.sqlite"))?;
    copy.apply_sync(round())?;
    assert_eq!(copy.sync_pending()?, 0);
    assert_eq!(
        fs::read(dest.join(format!("assets/{hash}.bin"))).unwrap(),
        b"inbox"
    );
    Ok(())
}

#[test]
fn tag_projection_keeps_local_dependencies_and_never_rewrites_unknown_wire() -> Result<()> {
    let store = enabled_store()?;
    let db = &store.library;
    let id = store.create("本地", "未发送", &["工作".into()])?;
    let mut state = saved(db, &id)?;
    let tag = state.tag_ids[0].clone();
    assert!(project_tags(db, &mut state, true).is_err());
    assert_eq!(state.tag_ids, [tag.as_str()]);
    let tree = published(db)?;
    db.execute(
        "INSERT INTO cloud_base VALUES('tags',1,1,?1)",
        [encode(&tree)?],
    )
    .sql()?;
    store.delete_tag(&tag)?;
    project_tags(db, &mut state, false)?;
    assert_eq!(state.tag_ids, [tag.as_str()]);
    db.execute(
        "UPDATE cloud_queue SET wire='original' WHERE entity=?1",
        [&id],
    )
    .sql()?;
    let (generation, op): (i64, String) = db
        .query_row(
            "SELECT generation, op FROM cloud_queue WHERE entity=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .sql()?;
    assert!(retry_stale_tag(db, generation, &op, "another").is_err());
    assert!(retry_stale_tag(db, generation, "another", "original").is_err());
    db.execute("UPDATE cloud_base SET rev=2,tree='{}' WHERE id='tags'", [])
        .sql()?;
    project_tags(db, &mut state, false)?;
    assert!(state.tag_ids.is_empty());
    assert!(
        db.prepare("SELECT 1 FROM cloud_queue WHERE op=?1 AND wire='original'")
            .sql()?
            .exists([&op])
            .sql()?
    );
    retry_stale_tag(db, generation, &op, "original")?;
    assert!(
        db.prepare("SELECT 1 FROM cloud_queue WHERE generation=?1 AND wire IS NULL AND op<>?2")
            .sql()?
            .exists(params![generation, op])
            .sql()?
    );
    assert_eq!(parse::<Saved>(&queue(&store)?[1].1)?.tag_ids, [tag]);
    Ok(())
}

#[test]
fn capture_only_distinct_saved_states() -> Result<()> {
    let store = Store::open(Path::new(":memory:"))?;
    let id = store.create("A", "aaa", &[])?;
    store.enable_sync(&new_id())?;
    assert_eq!(store.sync_pending()?, 1);
    let mut n = store.load(&id)?;
    n.body = "private".into();
    n.tags = vec!["private".into()];
    store.draft(&n)?;
    assert_eq!(store.sync_pending()?, 1);
    n.tags.clear();
    n.body = "bbb".into();
    store.save_current(&mut n)?;
    store.save_current(&mut n)?;
    n.body = "aaa".into();
    store.save_current(&mut n)?;
    assert_eq!(store.sync_pending()?, 3);
    Ok(())
}

#[test]
#[ignore = "large in-memory SQLite journal benchmark"]
fn one_save_in_large_synced_library() -> Result<()> {
    use std::time::Instant;
    let store = enabled_store()?;
    let db = &store.library;
    db.execute_batch(
        "BEGIN;
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<100000)
         INSERT INTO notes(id) SELECT printf('%026d',i) FROM n;
         INSERT INTO documents SELECT id,0,id,0,'body' FROM notes;
         INSERT INTO markdown(note_id,name,digest) SELECT id,id||'.md',zeroblob(32) FROM notes;
         DELETE FROM cloud_dirty;
         COMMIT;",
    )
    .sql()?;
    let id = "00000000000000000000050000";
    let mut samples = Vec::new();
    for i in 0..55 {
        let started = Instant::now();
        write(db, |tx| {
            tx.execute(
                "UPDATE documents SET body=?2 WHERE note_id=?1 AND draft=0",
                params![id, format!("正文 {i}")],
            )
            .sql()?;
            Ok(())
        })?;
        if i >= 5 {
            samples.push(started.elapsed());
        }
    }
    samples.sort_unstable();
    println!(
        "100k saved-state transaction p50={:?} p95={:?}",
        samples[24], samples[47]
    );
    assert_eq!(queue(&store)?.len(), 55);
    assert_eq!(store.sync_pending()?, 55);
    Ok(())
}
