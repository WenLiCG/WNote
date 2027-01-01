use super::*;
use std::path::PathBuf;

fn memory() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}

#[test]
fn search_folds_title_and_body_before_and_after_caching() -> Result<()> {
    let db = memory();
    let id = db.create("WNote 测试", "Über GitHub %", &[])?;
    for q in ["wnOTE", "üBER", "GITHUB %", "WNote"] {
        assert_eq!(db.search(q)?, [id.as_str()]);
    }
    assert!(db.search("试über")?.is_empty());
    Ok(())
}

#[test]
fn search_streams_beyond_the_text_cache_and_never_crosses_field_boundaries() -> Result<()> {
    let store = memory();
    let id = store.create("标题", "正文", &[])?;
    assert_eq!(store.search("正文")?, [id.as_str()]);
    assert!(store.search("题正")?.is_empty());
    assert!(
        store
            .search_cache
            .borrow()
            .as_ref()
            .unwrap()
            .records
            .is_some()
    );
    let huge = store.create("长文", &("a".repeat(16 << 20) + "结尾"), &[])?;
    assert_eq!(store.search("结尾")?, [huge]);
    assert!(
        store
            .search_cache
            .borrow()
            .as_ref()
            .unwrap()
            .records
            .is_none()
    );
    assert_eq!(store.search("正文")?, [id]);
    Ok(())
}

#[test]
fn selected_ancestors_are_ordered_and_reject_cycles_and_stale_tags() -> Result<()> {
    let db = memory();
    let paths = ["甲/乙/丙".into(), "甲".into(), "丁".into(), "甲/乙".into()];
    let id = db.create("标题", "正文", &paths)?;
    assert_eq!(db.load(&id)?.tags, paths);
    let selection = db.notes()?;
    let root = db.create_tag("甲")?;
    let leaf = db.create_tag("甲/乙/丙")?;
    db.move_tag(&root, "新")?;
    assert!(db.batch_trash(&selection, false).is_err());
    assert!(!db.load(&id)?.deleted);
    db.library
        .execute("UPDATE tags SET parent=?1 WHERE id=?2", params![leaf, root])
        .sql()?;
    assert!(db.load(&id).is_err());
    Ok(())
}

#[test]
fn searches_follow_local_and_external_commits_but_not_rolled_back_reads() -> Result<()> {
    let d = Sandbox::new();
    let file = d.0.join("library.sqlite");
    let db = Store::open(&file)?;
    let id = db.create("标题", "待查", &[])?;
    let reader = Store::open_reader(&file)?;
    let check = |present: bool| -> Result<()> {
        for store in [&db, &reader] {
            for _ in 0..2 {
                assert_eq!(store.search("待查")?.contains(&id), present);
            }
        }
        Ok(())
    };
    check(true)?;
    let mut n = db.load(&id)?;
    n.body = "私有\0草稿".into();
    db.draft(&n)?;
    assert!(db.save(&n).is_err());
    assert_eq!(db.load(&id)?.body, n.body);
    assert_eq!(fs::read_to_string(db.document_path(&id)?).unwrap(), "待查");
    check(false)?;
    db.discard(&id)?;
    check(true)?;
    let tx = db.library.unchecked_transaction().sql()?;
    set_deleted(&tx, &id, Some(now()))?;
    assert!(db.search("待查")?.is_empty());
    assert_eq!(reader.search("待查")?, [id.as_str()]);
    tx.rollback().sql()?;
    check(true)?;
    db.trash(&id)?;
    check(false)?;
    db.restore(&id)?;
    check(true)
}

#[test]
#[ignore = "release measurements for note loading, attachment discovery and searches"]
fn benchmark_library() -> Result<()> {
    use std::{collections::BTreeSet, hint::black_box, time::Instant};
    fn sample(name: &str, mut work: impl FnMut(usize)) {
        let mut times = Vec::new();
        for i in 0..31 {
            let start = Instant::now();
            work(i);
            times.push(start.elapsed().as_secs_f64() * 1e6);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "QA {name} samples=31 median_us={:.2} p95_us={:.2}",
            times[15], times[29]
        );
    }
    let store = memory();
    let tags: Vec<_> = (0..2000).map(|i| format!("项目{i}")).collect();
    store.create_tags(&tags)?;
    let id = store.create("点检", "正文", &tags[100..101])?;
    sample("load_2000_tags", |_| {
        assert_eq!(store.load(&id).unwrap().tags, ["项目100"]);
    });
    let text = "## 设备点检 & 巡检\n\n检查开关，记录结果和 **温度**。\n\n".repeat(16384);
    sample("scan_plain_markdown", |_| {
        let mut assets = BTreeSet::new();
        crate::files::links(black_box(&text), &mut assets).unwrap();
        assert!(assets.is_empty());
    });
    let d = Sandbox::new();
    let file = d.0.join("library.sqlite");
    let writer = Store::open(&file)?;
    for i in 0..500 {
        writer.create(
            &format!("点检 {i}"),
            &format!("{}编号{i:03}。", &text[..text.floor_char_boundary(10000)]),
            &[],
        )?;
    }
    let reader = Store::open_reader(&file)?;
    sample("search_distinct", |i| {
        assert_eq!(reader.search(&format!("编号{i:03}。")).unwrap().len(), 1);
    });
    sample("search_repeated", |_| {
        assert_eq!(reader.search("温度").unwrap().len(), 500);
    });
    Ok(())
}

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("qinote-store-{}", new_id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn branch_membership_counts_each_note_once() {
    let db = memory();
    db.create("P", "", &["工作/项目甲".into()]).unwrap();
    let q = db
        .create("Q", "", &["工作/项目甲".into(), "工作/项目乙".into()])
        .unwrap();
    db.create("R", "", &["工作".into()]).unwrap();
    db.create("另一个分支", "", &["工作室".into()]).unwrap();
    let a = db.create_tag("工作/项目甲").unwrap();
    let tags = db.tags().unwrap();
    let count = |path: &str| tags.iter().find(|t| t.path == path).unwrap().count;
    assert_eq!(
        (count("工作"), count("工作/项目甲"), count("工作/项目乙")),
        (3, 2, 1)
    );
    assert_eq!(
        db.notes()
            .unwrap()
            .iter()
            .filter(|n| n.in_branch("工作"))
            .count(),
        3
    );
    db.move_tag(&a, "归档/项目甲").unwrap();
    assert_eq!(
        db.tags()
            .unwrap()
            .iter()
            .find(|t| t.path == "工作")
            .unwrap()
            .count,
        2
    );
    assert_eq!(db.load(&q).unwrap().tags, ["归档/项目甲", "工作/项目乙"]);
    db.delete_tag(&a).unwrap();
    assert_eq!(db.load(&q).unwrap().tags, ["工作/项目乙"]);
    assert_eq!(db.notes().unwrap().len(), 4);
}

#[test]
fn draft_and_committed_links_follow_the_same_renamed_node() {
    let db = memory();
    let id = db.create("原文", "正式正文", &["甲/已存".into()]).unwrap();
    let mut n = db.load(&id).unwrap();
    n.tags = vec!["甲/草稿".into()];
    n.title = "新标题".into();
    n.body = "新正文".into();
    db.draft(&n).unwrap();
    let root = db.create_tag("甲").unwrap();
    db.move_tag(&root, "乙/甲").unwrap();
    let n = db.load(&id).unwrap();
    assert!(n.dirty);
    assert_eq!(n.tags, ["乙/甲/草稿"]);
    assert_eq!(db.search("正式正文").unwrap().len(), 0);
    assert_eq!(db.search("新标题").unwrap().len(), 1);
    assert_eq!(
        db.tags()
            .unwrap()
            .iter()
            .find(|t| t.name == "已存")
            .unwrap()
            .count,
        0
    );
    db.discard(&id).unwrap();
    let mut old = db.load(&id).unwrap();
    assert!(!old.dirty);
    assert_eq!(old.title, "原文");
    assert_eq!(old.body, "正式正文");
    assert_eq!(old.tags, ["乙/甲/已存"]);
    old.tags.clear();
    db.draft(&old).unwrap();
    assert!(db.notes().unwrap()[0].tags.is_empty());
    assert_eq!(db.save(&old).unwrap(), 2);
    assert!(!db.load(&id).unwrap().dirty);
    assert!(db.load(&id).unwrap().tags.is_empty());
}

#[test]
fn reject_invalid_paths_and_reparenting_without_partial_changes() {
    let db = memory();
    let a = db.create_tag("甲").unwrap();
    let b = db.create_tag("甲/Ｂ").unwrap();
    assert_eq!(db.create_tag("甲/b").unwrap(), b);
    assert!(db.move_tag(&a, "甲/b/新建/循环").is_err());
    assert_eq!(db.tags().unwrap().len(), 2);
    for invalid in ["", "/a", "a/", "a//b", " a", "全／角", "控制\n字符"] {
        assert!(db.create_tag(invalid).is_err());
    }
    assert_eq!(db.tags().unwrap().len(), 2);
    let outside = db.create_tag("b").unwrap();
    assert!(db.move_tag(&b, "Ｂ").is_err());
    assert!(db.delete_tag(&a).is_err());
    assert_eq!(db.tags().unwrap().len(), 3);
    db.delete_tag(&outside).unwrap();
    db.delete_tag(&a).unwrap();
    let tags = db.tags().unwrap();
    assert_eq!(tags[0].id, b);
    assert_eq!(tags[0].depth, 0);
    let child = db.create_tag("Ｂ/Ｂ").unwrap();
    db.delete_tag(&b).unwrap();
    assert_eq!(db.tags().unwrap()[0].id, child);
}

#[test]
fn stale_revisions_or_failed_saves_cannot_overwrite_content() {
    let db = memory();
    let id = db.create("测试", "v1", &[]).unwrap();
    let stale = db.load(&id).unwrap();
    let mut n = stale.clone();
    n.body = "v2".into();
    db.save_current(&mut n).unwrap();
    assert!(db.save(&stale).is_err());
    assert!(db.draft(&stale).is_err());
    n.body = "v3".into();
    db.draft(&n).unwrap();
    n.tags = vec!["创建/后回滚".into(), "非法//标签".into()];
    assert!(db.save(&n).is_err());
    assert!(db.tags().unwrap().is_empty());
    assert_eq!(db.load(&id).unwrap().body, "v3");
    db.discard(&id).unwrap();
    let saved = db.load(&id).unwrap();
    assert_eq!(saved.body, "v2");
    assert_eq!(saved.rev, 2);
}

#[test]
fn literal_search_and_trash_keep_the_unsaved_copy() {
    let db = memory();
    let id = db
        .create("原文", "", &["工作".into(), "工作/项目".into()])
        .unwrap();
    let mut n = db.load(&id).unwrap();
    n.body = "高性能树状笔记软件 100% _ 😀".into();
    db.draft(&n).unwrap();
    for q in ["笔", "笔记", "树状笔记", "% _", "😀"] {
        assert_eq!(db.search(q).unwrap(), [id.as_str()]);
    }
    assert!(db.search("状记").unwrap().is_empty());
    assert_eq!(db.tags().unwrap()[0].count, 1);
    db.trash(&id).unwrap();
    assert!(db.search("笔").unwrap().is_empty());
    assert_eq!(db.tags().unwrap()[0].count, 0);
    assert!(db.notes().unwrap()[0].deleted);
    assert!(db.save(&n).is_err());
    db.restore(&id).unwrap();
    let restored = db.load(&id).unwrap();
    assert_eq!(restored.body, n.body);
    assert!(restored.dirty);
    assert!(!restored.deleted);
}

#[test]
fn batch_links_follow_the_visible_version_and_count_each_changed_note_once() -> Result<()> {
    let db = memory();
    let saved = db.create("笔记", "原文", &["旧".into()])?;
    let pending = db.create("保存标题", "保存正文", &["保存标签".into()])?;
    let unchanged = db.create("已有", "", &["项目/Ａ".into(), "归档".into()])?;
    let mut draft = db.load(&pending)?;
    draft.title = "草稿标题".into();
    draft.body = "草稿正文".into();
    draft.tags = vec!["待办".into()];
    db.draft(&draft)?;

    let mut selected = db.notes()?;
    selected.push(selected[0].clone());
    let other = db.create("未选择", "", &[])?;
    let tags = ["项目/a".into(), "项目/Ａ".into(), "归档".into()];
    assert_eq!(db.batch_add_tags(&selected, &tags)?, 2);
    let updated = db.notes()?;
    for before in &selected {
        let after = updated.iter().find(|n| n.id == before.id).unwrap();
        assert_eq!(after.updated, before.updated);
        assert_eq!(after.rev, before.rev + i64::from(after.id != unchanged));
    }
    assert_eq!(db.load(&saved)?.tags, ["旧", "项目/Ａ", "归档"]);
    assert!(db.load(&other)?.tags.is_empty());
    let active = db.load(&pending)?;
    assert!(active.dirty);
    assert_eq!(active.body, draft.body);
    assert_eq!(active.tags, ["待办", "项目/Ａ", "归档"]);
    assert!(db.draft(&draft).is_err());
    assert!(db.save(&draft).is_err());
    let selected: Vec<_> = updated.iter().filter(|n| n.id != other).cloned().collect();
    assert_eq!(db.batch_add_tags(&selected, &tags)?, 0);
    assert_eq!(db.load(&pending)?.rev, active.rev);
    db.discard(&pending)?;
    let original = db.load(&pending)?;
    assert_eq!(original.title, "保存标题");
    assert_eq!(original.body, "保存正文");
    assert_eq!(original.tags, ["保存标签"]);
    Ok(())
}

#[test]
fn batch_failure_rolls_back_prior_notes_and_new_tags() -> Result<()> {
    let db = memory();
    for i in 1..=8 {
        db.create(&i.to_string(), "", &[])?;
    }
    let mut selected = db.notes()?;
    selected.sort_by(|a, b| a.title.cmp(&b.title));
    let tags = ["新建/测试".into()];
    assert!(db.batch_add_tags(&[], &tags).is_err());
    assert!(db.batch_add_tags(&selected, &[]).is_err());
    assert!(
        db.batch_add_tags(&selected, &["甲".into(), "乙//丙".into()])
            .is_err()
    );
    db.library
        .execute_batch(
            "CREATE TEMP TRIGGER fail_eighth BEFORE INSERT ON links
             WHEN NEW.note_id=(SELECT note_id FROM documents WHERE title='8')
             BEGIN SELECT RAISE(ABORT,'eighth'); END;",
        )
        .sql()?;
    let err = db.batch_add_tags(&selected, &tags).unwrap_err();
    assert!(err.contains("eighth"), "{err}");
    assert!(db.tags()?.is_empty());
    assert!(db.notes()?.iter().all(|n| n.rev == 1 && n.tags.is_empty()));

    // The first seven would succeed, but the eighth has gained a draft
    // since confirmation without changing its revision.
    let mut draft = db.load(&selected[7].id)?;
    draft.body = "新草稿".into();
    db.draft(&draft)?;
    assert!(db.batch_trash(&selected, false).is_err());
    assert!(db.notes()?.iter().all(|n| !n.deleted && n.rev == 1));
    assert_eq!(db.load(&draft.id)?.body, draft.body);
    Ok(())
}

#[test]
fn batch_trash_and_restore_check_every_revision_and_range() -> Result<()> {
    let db = memory();
    db.create("甲", "原文", &[])?;
    db.create("乙", "", &[])?;
    let mut live = db.notes()?;
    live.push(live[0].clone());
    assert!(db.batch_trash(&[], false).is_err());
    assert!(db.batch_trash(&live, true).is_err());
    assert_eq!(db.batch_trash(&live, false)?, 2);
    let deleted = db.notes()?;
    assert!(deleted.iter().all(|n| n.deleted && n.rev == 2));
    assert!(db.batch_trash(&deleted, false).is_err());
    assert!(db.batch_add_tags(&deleted, &["甲".into()]).is_err());
    assert!(db.tags()?.is_empty());

    db.restore(&deleted[1].id)?;
    assert!(db.batch_trash(&db.notes()?, true).is_err());
    db.trash(&deleted[1].id)?;
    assert!(db.batch_trash(&deleted, true).is_err());
    assert!(db.notes()?.iter().all(|n| n.deleted));
    assert_eq!(db.batch_trash(&db.notes()?, true)?, 2);
    assert!(db.notes()?.iter().all(|n| !n.deleted));
    assert!(db.batch_add_tags(&live, &["已过期".into()]).is_err());
    assert!(db.tags()?.is_empty());
    Ok(())
}

#[test]
fn batch_tagging_leaves_unindexed_external_edits_for_the_watcher() -> Result<()> {
    let temp = Sandbox::new();
    let db = Store::open(&temp.0.join("library.sqlite"))?;
    let id = db.create("已保存", "原文", &[])?;
    let file = db.document_path(&id)?;
    let selected = db.notes()?;
    fs::write(&file, "外部刚写入\r\n").unwrap();
    assert_eq!(db.batch_add_tags(&selected, &["工作".into()])?, 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), "外部刚写入\r\n");
    assert_eq!(db.search("原文")?, [id.as_str()]);
    assert!(db.load_saved(&id).is_err());
    db.index_files(false)?;
    let saved = db.load_saved(&id)?;
    assert_eq!(saved.body, "外部刚写入\r\n");
    assert_eq!(saved.tags, ["工作"]);
    Ok(())
}

#[test]
fn batch_operations_protect_saved_text_drafts_missing_files_and_conflicts() -> Result<()> {
    let temp = Sandbox::new();
    let path = temp.0.join("library.sqlite");
    let db = Store::open(&path)?;
    let id = db.create("保存标题", "保存\r\n正文", &["原标签".into()])?;
    let missing = db.create("另一篇", "另一篇原文", &[])?;
    let file = db.document_path(&id)?;
    let missing_file = db.document_path(&missing)?;
    let mut draft = db.load(&id)?;
    draft.title = "未提交标题".into();
    draft.body = "未提交正文".into();
    draft.tags = vec!["草稿标签".into()];
    db.draft(&draft)?;
    let reader = Store::open_reader(&path)?;
    let saved = reader.load_saved(&id)?;
    assert!(!saved.dirty);
    assert_eq!(saved.base, draft.base);
    assert_eq!(saved.title, "保存标题");
    assert_eq!(saved.body, "保存\r\n正文");
    assert_eq!(saved.tags, ["原标签"]);

    let selected = db.notes()?;
    fs::write(&file, "外部改动").unwrap();
    fs::remove_file(&missing_file).unwrap();
    assert!(reader.load_saved(&id).is_err());
    assert!(db.load_saved(&id).is_err());
    assert!(db.notes()?.iter().all(|n| !n.conflict));
    db.index_files(false)?;
    assert!(reader.load_saved(&id).is_err());
    fs::write(&missing_file, "另一篇原文").unwrap();
    assert!(reader.load_saved(&missing).is_err());
    assert!(db.batch_trash(&selected, false).is_err());
    let current = db.notes()?;
    for n in &current {
        assert!(
            db.batch_add_tags(std::slice::from_ref(n), &["新增".into()])
                .is_err()
        );
    }
    assert_eq!(db.batch_trash(&current, false)?, 2);
    assert_eq!(db.batch_trash(&db.notes()?, true)?, 2);
    let restored = db.notes()?;
    assert!(restored.iter().any(|n| n.id == id && n.conflict && n.dirty));
    assert!(restored.iter().any(|n| n.id == missing && n.unavailable));
    let after = db.load(&id)?;
    assert_eq!(after.base, draft.base);
    assert_eq!(after.body, draft.body);
    assert_eq!(after.tags, draft.tags);
    assert_eq!(fs::read_to_string(&file).unwrap(), "外部改动");
    Ok(())
}

#[test]
fn session_survives_reopen_but_is_not_copied_to_the_backup() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("笔记.sqlite");
    let dst = sandbox.0.join("恢复.sqlite");
    let db = Store::open(&path).unwrap();
    let id = db.create("测试", "文档", &["标签".into()]).unwrap();
    let mut note = db.load(&id).unwrap();
    note.body = "恢复的草稿".into();
    db.draft(&note).unwrap();
    db.set_session("第一次").unwrap();
    db.set_session("第二次").unwrap();
    drop(db);
    let reopened = Store::open(&path).unwrap();
    assert_eq!(reopened.session().unwrap().as_deref(), Some("第二次"));
    let reader = Store::open_reader(&path).unwrap();
    assert_eq!(reader.search("草稿").unwrap(), [id.as_str()]);
    assert!(reader.create_tag("禁止写").is_err());
    reopened.backup(&dst).unwrap();
    assert!(reopened.backup(&dst).is_err());
    reopened.discard(&id).unwrap();
    let backup = Store::open(&dst).unwrap();
    assert_eq!(backup.session().unwrap(), None);
    assert_eq!(backup.load(&id).unwrap().body, "恢复的草稿");
    assert_eq!(backup.tags().unwrap()[0].path, "标签");
    assert_eq!(reopened.load(&id).unwrap().body, "文档");
}

#[test]
fn foreign_database_is_never_adopted() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("another.sqlite");
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE important(data TEXT); INSERT INTO important VALUES('原件');")
        .unwrap();
    drop(db);
    let before = fs::read(&path).unwrap();
    assert!(Store::open(&path).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn disk_create_checkpoint_save_and_retitle_never_replace_another_file() {
    let sandbox = Sandbox::new();
    let root = &sandbox.0;
    let db = Store::open(&root.join("library.sqlite")).unwrap();
    fs::write(root.join("文稿.md"), "用户已有文件").unwrap();
    let id = new_id();
    db.create_with_id(&id, "文稿", "# 内容\r\n", &["A".into()])
        .unwrap();
    assert!(db.create_with_id("../invalid", "文稿", "", &[]).is_err());
    assert!(db.create_with_id(&id, "文稿", "", &[]).is_err());
    let path = db.document_path(&id).unwrap();
    assert_eq!(path.file_name().unwrap(), "文稿 (2).md");
    assert_eq!(db.document_id(&path).unwrap().as_deref(), Some(id.as_str()));
    assert_eq!(db.document_id(&root.join("文稿.md")).unwrap(), None);
    assert_eq!(db.document_id(&root.join("sub/文稿 (2).md")).unwrap(), None);
    let mut n = db.load(&id).unwrap();
    n.body = "工作副本😀".into();
    db.draft(&n).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "# 内容\r\n");
    db.save_current(&mut n).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), n.body);
    n.title = "CON".into();
    n.body = "改名".into();
    db.save(&n).unwrap();
    let renamed = db.document_path(&id).unwrap();
    assert_eq!(renamed.file_name().unwrap(), "_CON.md");
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "改名");
    assert!(!path.exists());
    assert_eq!(
        fs::read_to_string(root.join("文稿.md")).unwrap(),
        "用户已有文件"
    );
    let other = db.create("../A:B*? ", "其他", &[]).unwrap();
    let safe = db.document_path(&other).unwrap();
    assert_eq!(safe.parent(), renamed.parent());
    assert_eq!(safe.file_name().unwrap(), "_A_B__.md");
}

#[test]
fn saved_file_is_authoritative_and_external_changes_cannot_displace_a_draft() {
    let sandbox = Sandbox::new();
    let db_path = sandbox.0.join("library.sqlite");
    let db = Store::open(&db_path).unwrap();
    let id = db.create("测试", "保存版本", &[]).unwrap();
    let file = db.document_path(&id).unwrap();
    let mut note = db.load(&id).unwrap();
    fs::write(&file, "外部版本").unwrap();
    assert!(db.save(&note).is_err());
    note.body = "本机草稿".into();
    db.draft(&note).unwrap();
    drop(db);
    let db = Store::open(&db_path).unwrap();
    let mut draft = db.load(&id).unwrap();
    assert!(draft.dirty);
    assert_eq!(draft.body, "本机草稿");
    draft.title = "试图改名".into();
    assert!(db.save(&draft).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "外部版本");
    assert!(!sandbox.0.join("试图改名.md").exists());
    db.discard(&id).unwrap();
    assert!(db.save(&draft).is_err());
    assert_eq!(db.load(&id).unwrap().body, "外部版本");
    assert_eq!(db.search("外部版本").unwrap(), [id.as_str()]);
    fs::write(&file, "新正文").unwrap();
    assert_eq!(db.load(&id).unwrap().body, "新正文");
    assert_eq!(db.search("新正文").unwrap(), [id.as_str()]);
    drop(db);
    fs::write(&file, "关闭后的改动").unwrap();
    let db = Store::open(&db_path).unwrap();
    assert_eq!(db.search("关闭后的改动").unwrap(), [id.as_str()]);
    assert!(db.search("新正文").unwrap().is_empty());
}

#[test]
fn missing_or_invalid_markdown_does_not_block_other_notes_or_recreate_the_original() {
    let sandbox = Sandbox::new();
    let db_path = sandbox.0.join("library.sqlite");
    let db = Store::open(&db_path).unwrap();
    let lost = db.create("丢失", "旧缓存", &[]).unwrap();
    let good = db.create("正常", "仍可阅读", &[]).unwrap();
    let path = db.document_path(&lost).unwrap();
    let mut n = db.load(&lost).unwrap();
    fs::remove_file(&path).unwrap();
    drop(db);
    let db = Store::open(&db_path).unwrap();
    assert!(db.load(&lost).is_err());
    assert!(db.search("旧缓存").unwrap().is_empty());
    assert_eq!(db.load(&good).unwrap().body, "仍可阅读");
    n.body = "恢复草稿".into();
    db.draft(&n).unwrap();
    assert!(db.discard(&lost).is_err());
    assert!(db.save(&n).is_err());
    assert!(!path.exists());
    fs::write(&path, [0xff, 0xfe]).unwrap();
    assert!(db.discard(&lost).is_err());
    assert!(db.backup(&sandbox.0.join("snapshot.sqlite")).is_err());
    assert_eq!(db.load(&lost).unwrap().body, "恢复草稿");
    assert_eq!(fs::read(&path).unwrap(), [0xff, 0xfe]);
}

fn legacy(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.pragma_update(None, "application_id", LIBRARY_ID)
        .unwrap();
    db.pragma_update(None, "user_version", 1).unwrap();
    db
}

#[test]
fn migration_keeps_flat_assets_v1_snapshot_tags_drafts_and_trash() {
    use sha2::{Digest, Sha256};
    let sandbox = Sandbox::new();
    let root = &sandbox.0;
    let db_path = root.join("library.sqlite");
    let old = legacy(&db_path);
    let id = new_id();
    let asset = format!("{:x}.txt", Sha256::digest(b"asset"));
    fs::create_dir(root.join("assets")).unwrap();
    let flat = root.join("assets").join(&asset);
    fs::write(&flat, "asset").unwrap();
    fs::write(root.join("存档.md"), "独立原件").unwrap();
    let body = format!("[附件](assets/{asset})");
    old.execute("INSERT INTO notes(id,deleted_at) VALUES(?1,5)", [&id])
        .unwrap();
    put_document(&old, &id, false, "存档", &body, &["工作/已存".into()]).unwrap();
    put_document(
        &old,
        &id,
        true,
        "草稿",
        &format!("草稿\n{body}"),
        &["工作/修改".into()],
    )
    .unwrap();
    drop(old);
    let db = Store::open(&db_path).unwrap();
    let doc = db.load(&id).unwrap();
    assert!(doc.deleted && doc.dirty);
    assert_eq!(doc.tags, ["工作/修改"]);
    let converted = format!("[附件](assets/{id}/{asset})");
    assert_eq!(doc.body, format!("草稿\n{converted}"));
    assert_eq!(
        fs::read_to_string(root.join("存档.md")).unwrap(),
        "独立原件"
    );
    assert_eq!(
        fs::read_to_string(db.document_path(&id).unwrap()).unwrap(),
        converted
    );
    assert_eq!(fs::read_to_string(&flat).unwrap(), "asset");
    assert_eq!(
        fs::read_to_string(root.join("assets").join(&id).join(&asset)).unwrap(),
        "asset"
    );
    db.restore(&id).unwrap();
    db.discard(&id).unwrap();
    assert_eq!(db.load(&id).unwrap().tags, ["工作/已存"]);
    drop(db);
    let again = Store::open(&db_path).unwrap();
    assert_eq!(again.load(&id).unwrap().body, converted);
    let copies: Vec<_> = fs::read_dir(root)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("library.v1-"))
        .collect();
    assert_eq!(copies.len(), 1);
    let snapshot = Connection::open(copies[0].path()).unwrap();
    let version: i32 = snapshot
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let original: String = snapshot
        .query_row("SELECT body FROM documents WHERE draft=0", [], |r| r.get(0))
        .unwrap();
    assert_eq!(original, body);
}

#[test]
fn failed_migration_leaves_the_original_schema_and_contents() {
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("library.sqlite");
    let old = legacy(&path);
    old.execute("INSERT INTO notes(id) VALUES('not-a-ulid')", [])
        .unwrap();
    put_document(&old, "not-a-ulid", false, "标题", "原文", &[]).unwrap();
    drop(old);
    assert!(Store::open(&path).is_err());
    let original = Connection::open(&path).unwrap();
    let version: i32 = original
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
    assert!(original.prepare("SELECT * FROM markdown").is_err());
    let body: String = original
        .query_row("SELECT body FROM documents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(body, "原文");
}

#[test]
fn backup_maps_files_to_saved_tags_independently_of_the_draft() {
    let sandbox = Sandbox::new();
    let db = Store::open(&sandbox.0.join("library.sqlite")).unwrap();
    let id = db.create("已存", "原文", &["分类/甲".into()]).unwrap();
    let mut n = db.load(&id).unwrap();
    n.tags = vec!["草稿/乙".into()];
    db.draft(&n).unwrap();
    db.trash(&id).unwrap();
    db.create_tag("空标签").unwrap();
    let dest = sandbox.0.join("备份");
    fs::create_dir(&dest).unwrap();
    db.backup(&dest.join("library.sqlite")).unwrap();
    db.backup_documents(&dest).unwrap();
    assert!(db.backup_documents(&dest).is_err());
    let map: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join("documents.json")).unwrap()).unwrap();
    let item = &map["notes"][0];
    assert_eq!(item["id"], id);
    assert_eq!(item["file"], "已存.md");
    assert_eq!(item["tags"][0], "分类/甲");
    assert_eq!(item["draft"]["tags"][0], "草稿/乙");
    assert_eq!(item["trashed"], true);
    assert!(
        map["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["path"] == "空标签")
    );
    assert_eq!(fs::read_to_string(dest.join("已存.md")).unwrap(), "原文");
    let restored = Store::open(&dest.join("library.sqlite")).unwrap();
    let note = restored.load(&id).unwrap();
    assert!(note.dirty && note.deleted);
}

#[test]
fn review_migration_retry() {
    use crate::store::sync::Scanner;
    let sandbox = Sandbox::new();
    let path = sandbox.0.join("library.sqlite");
    let old = legacy(&path);
    let id = new_id();
    old.execute("INSERT INTO notes(id,deleted_at) VALUES(?1,1)", [&id])
        .unwrap();
    put_document(&old, &id, false, "original", "old trash", &[]).unwrap();
    old.execute("INSERT INTO notes(id) VALUES('zz-invalid')", [])
        .unwrap();
    put_document(&old, "zz-invalid", false, "B", "second", &[]).unwrap();
    drop(old);
    assert!(Store::open(&path).is_err());
    assert!(sandbox.0.join("original.md").is_file());
    let db = Connection::open(&path).unwrap();
    let b = new_id();
    db.execute_batch("BEGIN; PRAGMA defer_foreign_keys=ON;")
        .unwrap();
    db.execute("UPDATE notes SET id=?1 WHERE id='zz-invalid'", [&b])
        .unwrap();
    db.execute(
        "UPDATE documents SET note_id=?1 WHERE note_id='zz-invalid'",
        [&b],
    )
    .unwrap();
    db.execute_batch("COMMIT;").unwrap();
    drop(db);
    let first = sandbox.0.join("original.md");
    fs::write(&first, "user edit").unwrap();
    assert!(Store::open(&path).is_err());
    assert_eq!(fs::read(&first).unwrap(), b"user edit");
    fs::write(&first, "old trash").unwrap();
    let db = Store::open(&path).unwrap();
    Scanner::default().scan(&db, &[], &[], true).unwrap();
    assert_eq!(db.notes().unwrap().len(), 2);
    assert!(db.search("old trash").unwrap().is_empty());
    assert!(db.load(&id).unwrap().deleted);
    assert!(!sandbox.0.join(format!(".qinote-v2-{id}.pending")).exists());
}
