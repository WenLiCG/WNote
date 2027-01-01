use super::*;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let path = env::temp_dir().join(format!("wnote-auto-{}", ulid::Ulid::new()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn library(&self) -> (PathBuf, Store) {
        let root = self.0.join("笔记");
        fs::create_dir(&root).unwrap();
        let db = Store::open(&root.join(DB)).unwrap();
        (root, db)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn expire(dir: &Path) {
    fs::File::options()
        .write(true)
        .open(dir.join(INDEX))
        .unwrap()
        .set_modified(SystemTime::now() - DAY - Duration::from_secs(5))
        .unwrap();
}

fn copies(dir: &Path) -> Vec<PathBuf> {
    let history: History = serde_json::from_slice(&fs::read(dir.join(INDEX)).unwrap()).unwrap();
    history
        .wnote_automatic_v1
        .iter()
        .map(|r| r.path(dir).unwrap())
        .collect()
}

#[test]
fn tray_worker_and_restart_observe_the_same_interval_and_include_drafts() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    let id = db.create("已保存", "正文", &[])?;
    let worker = Worker::start(root.clone(), cpui::Waker::new(|| {}), Duration::ZERO)?;
    let status = worker
        .updates
        .recv_timeout(Duration::from_secs(15))
        .unwrap()?;
    assert!(status.starts_with("已备份"));
    drop(worker);
    let dir = folder(&root)?;
    assert!(!dir.starts_with(&root) && dir.starts_with(&sandbox.0));
    let original = copies(&dir);
    assert_eq!(original.len(), 1);
    db.set_session("private")?;
    expire(&dir);
    assert!(check(&root)?.1.starts_with("无变化"));
    assert_eq!(copies(&dir), original);
    let mut note = db.load(&id)?;
    note.body = "未保存".into();
    db.draft(&note)?;
    assert!(check(&root)?.0 < DAY);
    assert_eq!(copies(&dir), original);
    expire(&dir);
    check(&root)?;
    let updated = copies(&dir);
    assert_eq!(updated.len(), 2);
    assert!(!updated[1].join("library.sqlite.session").exists());
    let restored = Store::open_reader(&updated[1].join(DB))?;
    assert_eq!(restored.load(&id)?.body, "未保存");
    assert_eq!(restored.load_saved(&id)?.body, "正文");
    Ok(())
}

#[test]
fn ordinary_links_and_unreferenced_assets_are_detected_without_sql_changes() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    fs::create_dir(root.join("assets")).unwrap();
    fs::write(root.join("file.txt"), "甲").unwrap();
    db.create("普通链接", "[原件](file.txt)", &[])?;
    check(&root)?;
    let dir = folder(&root)?;
    for (file, body) in [("file.txt", "乙"), ("assets/orphan.txt", "丙")] {
        fs::write(root.join(file), body).unwrap();
        expire(&dir);
        assert!(check(&root)?.1.starts_with("已备份"));
        let last = copies(&dir).pop().unwrap();
        assert_eq!(fs::read_to_string(last.join(file)).unwrap(), body);
    }
    assert_eq!(copies(&dir).len(), 3);
    Ok(())
}

#[test]
fn incomplete_automatic_copies_do_not_rotate_or_repeat_and_retry_after_repair() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    let owner = crate::store::new_id();
    let link = files::attach_bytes(&root, &owner, Path::new("文件.bin"), b"ok")?;
    db.create("记录", &link, &[])?;
    check(&root)?;
    let dir = folder(&root)?;
    let old = copies(&dir);
    let item = fs::read_dir(files::asset_dir(&root, &owner)?)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(&item).unwrap();
    expire(&dir);
    for _ in 0..2 {
        assert!(check(&root).unwrap_err().contains("不完整备份"));
        assert_eq!(copies(&dir), old);
        assert!(old[0].join("manifest.json").is_file());
    }
    let partial: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("WNote-缺失附件.json").exists())
        .collect();
    assert_eq!(partial.len(), 1);
    assert!(!partial[0].join(".wnote-automatic").exists());
    fs::write(&item, b"ok").unwrap();
    db.create("恢复", "已修复", &[])?;
    assert!(check(&root)?.1.starts_with("已备份"));
    assert_eq!(copies(&dir).len(), 2);
    assert!(partial[0].is_dir());
    Ok(())
}

#[test]
fn rotation_preserves_manual_backups_and_retains_modified_directories() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    db.create("初版", "正文", &[])?;
    check(&root)?;
    let dir = folder(&root)?;
    let first = copies(&dir).pop().unwrap();
    fs::write(first.join("用户文件.txt"), "原件").unwrap();
    let manual = dir.join(format!("WNote-自动备份-{}", ulid::Ulid::new()));
    backup::backup(&db, &root, &manual)?;
    for i in 1..KEEP {
        db.create(&i.to_string(), "新增", &[])?;
        expire(&dir);
        check(&root)?;
    }
    let second = copies(&dir)[1].clone();
    for i in KEEP..KEEP + 2 {
        db.create(&i.to_string(), "新增", &[])?;
        expire(&dir);
        let result = check(&root);
        if i == KEEP {
            assert!(result.unwrap_err().contains("保留"));
        } else {
            result?;
        }
        assert_eq!(copies(&dir).len(), KEEP);
    }
    assert!(manual.join(DB).is_file());
    assert!(first.join(DB).is_file());
    assert_eq!(
        fs::read_to_string(first.join("用户文件.txt")).unwrap(),
        "原件"
    );
    assert!(!second.exists());
    Ok(())
}

#[test]
fn failed_check_preserves_history_and_retries_after_indexing() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    let id = db.create("原文", "已保存", &[])?;
    check(&root)?;
    let dir = folder(&root)?;
    let before = copies(&dir);
    expire(&dir);
    fs::write(root.join("外部.md"), "新文件").unwrap();
    assert!(check(&root).unwrap_err().contains("尚未收录"));
    assert_eq!(copies(&dir), before);
    assert!(!fs::read_dir(&dir).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".partial")
    }));
    crate::store::sync::Scanner::default().scan(&db, &[], &[], true)?;
    assert!(check(&root)?.1.starts_with("已备份"));
    assert_eq!(copies(&dir).len(), 2);
    assert_eq!(db.notes()?.len(), 2);
    let file = db.document_path(&id)?;
    expire(&dir);
    fs::write(&file, "外部修改").unwrap();
    assert!(check(&root).is_err());
    assert!(db.load_saved(&id).is_err(), "备份线程不得重建活动库索引");
    assert_eq!(fs::read_to_string(&file).unwrap(), "外部修改");
    fs::remove_file(&file).unwrap();
    assert!(check(&root).is_err());
    assert_eq!(copies(&dir).len(), 2);
    crate::store::sync::Scanner::default().scan(&db, &[], &[], true)?;
    check(&root)?;
    let recovery = copies(&dir)
        .pop()
        .unwrap()
        .join("missing")
        .join(file.file_name().unwrap());
    assert_eq!(fs::read_to_string(recovery).unwrap(), "已保存");
    Ok(())
}

#[test]
fn another_library_or_damaged_history_blocks_writes() -> R {
    let sandbox = Sandbox::new();
    let (root, db) = sandbox.library();
    db.create("原文", "已保存", &[])?;
    let dir = folder(&root)?;
    let other = dir.join("另一个库.md");
    fs::write(&other, "应当保留").unwrap();
    assert!(check(&root).is_err());
    assert_eq!(fs::read_to_string(&other).unwrap(), "应当保留");
    assert!(!dir.join(INDEX).exists());
    fs::remove_file(other).unwrap();
    fs::write(dir.join(INDEX), b"unrecognized").unwrap();
    assert!(check(&root).is_err());
    assert_eq!(fs::read(dir.join(INDEX)).unwrap(), b"unrecognized");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    Ok(())
}
