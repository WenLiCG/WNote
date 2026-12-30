use super::*;
use std::path::PathBuf;

fn memory() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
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
    n.rev = db.save(&n).unwrap();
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
