use super::*;
use crate::app::directory::Operation;
use crate::library;
use crate::store::sync::Scanner;
use std::time::Duration;

fn settle(
    nb: &mut Notebook,
    ctx: &mut cpui::Context,
    target: &mut cpui::Offscreen,
    done: impl Fn(&Notebook) -> bool,
) {
    let start = Instant::now();
    loop {
        ctx.frame(target, nb);
        if let Some(Panel::Error(e)) = &nb.panel {
            panic!("unexpected error: {e}");
        }
        if done(nb) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "background job timeout: {:?}",
            nb.toast
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..3 {
        ctx.frame(target, nb);
    }
}

#[test]
fn keeping_a_long_local_draft_preserves_the_entire_title() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut draft = nb.note.clone().unwrap();
    draft.title = "备忘🔖".repeat(400) + "终";
    draft.body = "仅此一份".into();
    nb.store.draft(&draft)?;
    nb.resolve_copy(&draft.id, true)?;
    let copy = nb.note.as_ref().unwrap();
    assert_ne!(copy.id, draft.id);
    assert_eq!(copy.title, draft.title);
    assert_eq!(nb.store.load(&copy.id)?.body, draft.body);
    assert_eq!(nb.editor.text(), draft.body);
    assert!(!nb.store.load(&draft.id)?.dirty);
    Ok(())
}

#[test]
fn native_watch_reconciles_a_live_editor_and_preserves_drafts() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let original = nb.note.as_ref().unwrap().id.clone();
    let file = nb.store.document_path(&original)?;
    nb.directory.enabled = true;
    ctx.frame(&mut target, &mut nb);
    assert!(!nb.directory.checking && nb.directory.monitor_not_started());
    settle(&mut nb, &mut ctx, &mut target, |nb| {
        !nb.directory.monitor_not_started() && !nb.directory.checking
    });
    let incoming = d.0.join("英语学习.md");
    fs::write(&incoming, "# 课堂笔记\n\n听力练习").unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| n.notes.len() == 2);
    let new_id = nb.store.document_id(&incoming)?.unwrap();
    assert_eq!(nb.store.load(&new_id)?.title, "英语学习");
    assert!(nb.store.load(&new_id)?.tags.is_empty());
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    let revised = "# 新\n\n## 由另一个程序修改";
    fs::write(&file, revised).unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| {
        n.editor.text() == revised
    });
    click(&mut ctx, &mut target, &mut nb, 1022., 146.);
    assert_eq!(nb.editor.position().1, revised.find("##").unwrap());
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    let renamed = d.0.join("阅读计划.md");
    fs::rename(&file, &renamed).unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| {
        n.page().unwrap().title == "阅读计划"
    });
    assert_eq!(nb.store.document_id(&renamed)?, Some(original.clone()));
    assert_eq!(nb.note.as_ref().unwrap().tags, ["WNote/入门"]);
    nb.editor.insert("本地未保存");
    fs::write(&renamed, "磁盘版本").unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| {
        n.notes.iter().any(|n| n.conflict)
    });
    assert!(nb.editor.text().contains("本地未保存"));
    assert!(nb.save().is_err());
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "磁盘版本");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-s");
    assert!(matches!(&nb.panel,Some(Panel::Conflict(id)) if *id==original));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "conflict.png");
    nb.resolve_copy(&original, true)?;
    nb.panel = None;
    assert!(nb.editor.text().contains("本地未保存"));
    assert_eq!(nb.store.load(&original)?.body, "磁盘版本");
    fs::remove_file(&incoming).unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| {
        n.notes.iter().any(|n| n.unavailable)
    });
    assert!(!incoming.exists());
    nb.scope = Scope::Missing;
    nb.panel = Some(Panel::Recover(new_id.clone()));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "missing.png");
    nb.trash(&new_id, false)?;
    let removed = nb.notes.iter().find(|n| n.id == new_id).unwrap();
    assert!(Scope::Trash.includes(removed) && !Scope::Missing.includes(removed));
    nb.trash(&new_id, true)?;
    nb.recover_file(&new_id, None)?;
    nb.panel = None;
    assert_eq!(
        fs::read_to_string(&incoming).unwrap(),
        "# 课堂笔记\n\n听力练习"
    );
    assert_eq!(nb.store.document_id(&incoming)?, Some(new_id));
    Ok(())
}

#[test]
fn deferred_open_verifies_active_page_and_refreshes_other_files_later() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let first = nb.note.as_ref().unwrap().id.clone();
    let second = nb.store.create("另一页", "原始内容", &[])?;
    nb.open_note(second.clone(), true)?;
    nb.activate(0)?;
    nb.flush()?;
    let active = nb.store.document_path(&first)?;
    let inactive = nb.store.document_path(&second)?;
    drop(nb);
    fs::write(active, "活动页新内容").unwrap();
    fs::write(inactive, "待刷新正文").unwrap();
    let mut nb = d.open();
    assert_eq!(nb.editor.text(), "活动页新内容");
    assert!(nb.store.search("待刷新正文")?.is_empty());
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1., &fonts().font_set()).unwrap();
    ctx.input.push_key(cpui::Key::F5);
    ctx.frame(&mut target, &mut nb);
    assert!(nb.directory.checking);
    settle(&mut nb, &mut ctx, &mut target, |n| !n.directory.checking);
    assert_eq!(nb.store.search("待刷新正文")?, [second]);
    nb.activate(1)?;
    assert_eq!(nb.editor.text(), "待刷新正文");
    Ok(())
}

#[test]
fn edit_before_checkpoint_cannot_overwrite_changed_file() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let path = nb.store.document_path(&id)?;
    nb.editor.insert("当前输入");
    fs::write(&path, "其他程序的写入").unwrap();
    Scanner::default().scan(&nb.store, &[], &[], true)?;
    nb.flush()?;
    assert!(nb.save().is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "其他程序的写入");
    drop(nb);
    let mut reopened = d.open();
    assert!(reopened.editor.text().contains("当前输入"));
    assert!(reopened.save().is_err());
    reopened.resolve_copy(&id, false)?;
    assert_eq!(reopened.editor.text(), "其他程序的写入");
    Ok(())
}

#[test]
fn directory_actions_change_only_one_root_and_preserve_session() -> R {
    let d = Sandbox::new();
    let from = Sandbox::new();
    let dest = Sandbox::new();
    let settings = Sandbox::new();
    let mut nb = d.open();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let conf = settings.0.join("active.json");
    nb.directory.settings = Some(conf.clone());
    let path = from.0.join("项目日志.md");
    fs::write(&path, "原样保留").unwrap();
    let info = library::inspect(&d.0, &from.0)?;
    nb.panel = Some(Panel::Directory(info.clone()));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "library.png");
    nb.change_directory(&info, Operation::Merge)?;
    nb.panel = Some(Panel::Busy);
    settle(&mut nb, &mut ctx, &mut target, |n| !n.busy());
    assert_eq!(nb.root, d.0);
    assert_eq!(nb.notes.len(), 2);
    assert!(!conf.exists());
    nb.panel = None;
    nb.editor.insert("待切换草稿");
    let empty = library::inspect(&d.0, &dest.0)?;
    nb.panel = Some(Panel::Directory(empty.clone()));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "library-empty.png");
    nb.change_directory(&empty, Operation::Copy)?;
    nb.panel = Some(Panel::Busy);
    settle(&mut nb, &mut ctx, &mut target, |n| !n.busy());
    assert_eq!(
        nb.root.canonicalize().unwrap(),
        dest.0.canonicalize().unwrap()
    );
    assert!(nb.editor.text().contains("待切换草稿"));
    assert_eq!(nb.notes.len(), 2);
    assert_eq!(
        fs::read_to_string(d.0.join("项目日志.md")).unwrap(),
        "原样保留"
    );
    assert_eq!(
        crate::app::directory::selected_path(&conf)?
            .canonicalize()
            .unwrap(),
        dest.0.canonicalize().unwrap()
    );
    nb.directory.enabled = true;
    let plain = library::inspect(&nb.root, &from.0)?;
    nb.change_directory(&plain, Operation::Switch)?;
    nb.panel = Some(Panel::Busy);
    settle(&mut nb, &mut ctx, &mut target, |n| {
        !n.busy() && n.notes.len() == 1
    });
    assert_eq!(nb.notes[0].title, "项目日志");
    assert_eq!(fs::read_to_string(path).unwrap(), "原样保留");
    assert_eq!(
        nb.root.canonicalize().unwrap(),
        from.0.canonicalize().unwrap()
    );
    assert_eq!(
        crate::app::directory::selected_path(&conf)?
            .canonicalize()
            .unwrap(),
        from.0.canonicalize().unwrap()
    );
    assert!(d.0.join(DB).exists() && dest.0.join(DB).exists());
    Ok(())
}

#[test]
fn backup_keeps_a_verified_missing_copy_separate() -> R {
    let d = Sandbox::new();
    let nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let file = nb.store.document_path(&id)?;
    let name = file.file_name().unwrap();
    let saved = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    let dst = d.0.join("备份");
    backup::backup(&nb.store, &d.0, &dst)?;
    assert!(!file.exists() && !dst.join(name).exists());
    assert_eq!(fs::read(dst.join("missing").join(name)).unwrap(), saved);
    let copy = Store::open_deferred(&dst.join(DB))?;
    assert!(copy.notes()?[0].unavailable);
    copy.restore_cached(&id)?;
    assert_eq!(fs::read(dst.join(name)).unwrap(), saved);
    assert!(!file.exists());
    Ok(())
}

#[test]
fn tagging_before_watcher_notification_keeps_the_external_text() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let path = nb.store.document_path(&id)?;
    fs::write(&path, "外部刚写入的正文").unwrap();
    nb.add_to(&id, "工作/记录")?;
    assert_eq!(nb.editor.text(), "外部刚写入的正文");
    nb.editor.insert("继续写");
    nb.save()?;
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.contains("外部刚写入的正文") && saved.contains("继续写"));
    Ok(())
}

#[test]
fn reindex_before_a_watch_event_preserves_pending_edits_and_refreshes_clean_pages() -> R {
    let d = Sandbox::new();
    let dest = Sandbox::new();
    let mut nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let path = nb.store.document_path(&id)?;
    for (full, text) in [(true, "备份前的变动"), (false, "导出前的变动")] {
        fs::write(&path, text).unwrap();
        nb.archive(&dest.0, full)?;
        assert!(nb.busy());
        nb.finish_work()?;
        assert_eq!(nb.editor.text(), text);
        nb.panel = None;
    }
    nb.editor.insert("未提交的输入");
    fs::write(&path, "其他软件写入").unwrap();
    assert_eq!(nb.store.load(&id)?.body, "其他软件写入");
    nb.flush()?;
    assert!(nb.save().is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "其他软件写入");
    drop(nb);
    assert!(d.open().editor.text().contains("未提交的输入"));
    Ok(())
}

#[test]
fn review_ime() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.store.create("IME", "abc", &[])?;
    nb.open_note(id.clone(), false)?;
    nb.editor.select_range(1..2);
    let ed = nb.editor.raw();
    ed.ime.set_marked(&mut ed.engine, None, "n", None);
    ed.ime.set_marked(&mut ed.engine, None, "ni", None);
    ed.ime.commit(&mut ed.engine, None, "你", ed.typing);
    assert_eq!(nb.editor.text(), "a你c");
    nb.editor.undo();
    nb.flush()?;
    let after = nb.store.load(&id)?.body;
    let mut editor = Editor::new("abc", None);
    editor.select_range(1..2);
    let ed = editor.raw();
    ed.ime.set_marked(&mut ed.engine, None, "ni", None);
    ed.ime.set_marked(&mut ed.engine, None, "", None);
    ed.ime.unmark(&ed.engine);
    assert_eq!((after.as_str(), editor.text().as_str()), ("abc", "abc"));
    Ok(())
}

#[test]
fn review_nested_md() -> R {
    let d = Sandbox::new();
    let other = Sandbox::new();
    let nb = d.open();
    let id = nb
        .store
        .create("A", "[spec](docs/spec.md) [txt](docs/sibling.txt)", &[])?;
    fs::create_dir(d.0.join("docs")).unwrap();
    fs::write(d.0.join("docs/spec.md"), "spec data").unwrap();
    fs::write(d.0.join("docs/sibling.txt"), "txt data").unwrap();
    let target = other.0.join("backup");
    backup::backup(&nb.store, &d.0, &target)?;
    let restored = Store::open_deferred(&target.join(DB))?;
    assert_eq!(restored.load(&id)?.body, nb.store.load(&id)?.body);
    assert_eq!(fs::read(target.join("docs/spec.md")).unwrap(), b"spec data");
    assert_eq!(
        fs::read(target.join("docs/sibling.txt")).unwrap(),
        b"txt data"
    );
    Ok(())
}

#[test]
fn review_name_collision() -> R {
    let d = Sandbox::new();
    let nb = d.open();
    let a = nb.store.create("A", "AAA", &["tagA".into()])?;
    let b = nb.store.create("B", "BBB", &["tagB".into()])?;
    let path_a = d.0.join("A.md");
    let path_b = d.0.join("B.md");
    let mut scanner = Scanner::default();
    scanner.scan(&nb.store, &[], &[], true)?;
    fs::rename(&path_b, d.0.join("B.old")).unwrap();
    scanner.scan(&nb.store, &[], &[], true)?;
    assert!(nb.store.notes()?.iter().any(|n| n.id == b && n.unavailable));
    fs::rename(&path_a, &path_b).unwrap();
    scanner.scan(&nb.store, &[], &[("A.md".into(), "B.md".into())], true)?;
    let owner = nb.store.document_id(&path_b)?.unwrap();
    let note = nb.store.load(&owner)?;
    assert_eq!(owner, a);
    assert_eq!(note.body, "AAA");
    assert_eq!(note.tags, ["tagA"]);
    fs::rename(&path_b, d.0.join("A.old")).unwrap();
    scanner.scan(&nb.store, &[], &[], true)?;
    nb.store.restore_cached(&b)?;
    let recovered = fs::read_to_string(&path_b).unwrap();
    assert_eq!(recovered, "BBB");
    assert_eq!(nb.store.load(&b)?.tags, ["tagB"]);
    Ok(())
}

#[test]
fn review_offline_merge() -> R {
    let d = Sandbox::new();
    let other = Sandbox::new();
    let nb = d.open();
    let db = Store::open_deferred(&other.0.join(DB))?;
    let a = db.create("A", "secret-in-trash", &["tagA".into()])?;
    db.trash(&a)?;
    Scanner::default().scan(&db, &[], &[], true)?;
    drop(db);
    fs::rename(other.0.join("A.md"), other.0.join("C.md")).unwrap();
    library::merge(&nb.store, &d.0, &other.0)?;
    assert!(nb.store.search("secret-in-trash")?.is_empty());
    Ok(())
}

#[test]
fn review_deferred_rename() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let a = nb.store.create("A", "AAA", &[])?;
    nb.open_note(a, false)?;
    nb.editor.insert("edit");
    nb.flush()?;
    nb.request_close(nb.session.active)?;
    assert!(matches!(nb.panel, Some(Panel::Close)));
    fs::rename(d.0.join("A.md"), d.0.join("B.md")).unwrap();
    Scanner::default().scan(&nb.store, &[], &[("A.md".into(), "B.md".into())], true)?;
    nb.save()?;
    nb.close(false)?;
    assert!(!d.0.join("A.md").exists());
    assert_eq!(fs::read_to_string(d.0.join("B.md")).unwrap(), "editAAA");
    Ok(())
}

#[test]
fn external_rename_and_explicit_new_title_require_review() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.store.create("A", "original", &[])?;
    nb.open_note(id.clone(), false)?;
    nb.title = "My title".to_string();
    nb.metadata(false)?;
    fs::rename(d.0.join("A.md"), d.0.join("B.md")).unwrap();
    Scanner::default().scan(&nb.store, &[], &[("A.md".into(), "B.md".into())], true)?;
    assert!(nb.save().is_err());
    assert_eq!(nb.store.load(&id)?.title, "My title");
    assert_eq!(fs::read(d.0.join("B.md")).unwrap(), b"original");
    assert!(!d.0.join("My title.md").exists());
    nb.load_current();
    nb.save()?;
    assert_eq!(fs::read(d.0.join("My title.md")).unwrap(), b"original");
    Ok(())
}

#[test]
fn review_focus_reload() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let file = nb.store.document_path(&nb.note.as_ref().unwrap().id)?;
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    nb.directory.enabled = true;
    ctx.frame(&mut target, &mut nb);
    settle(&mut nb, &mut ctx, &mut target, |n| {
        !n.directory.monitor_not_started() && !n.directory.checking
    });
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("ab");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.query, "ab");
    fs::write(&file, "external").unwrap();
    settle(&mut nb, &mut ctx, &mut target, |n| {
        n.editor.text() == "external"
    });
    ctx.input.text.push_str("cd");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.query, "abcd");
    assert_eq!(nb.editor.text(), "external");
    assert!(!nb.dirty());
    Ok(())
}

#[test]
fn review_last_key_save() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.store.create("A", "abc", &[])?;
    nb.open_note(id.clone(), false)?;
    let file = nb.store.document_path(&id)?;
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    nb.editor.select_range(3..3);
    ctx.input.text.push('y');
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.editor.text(), "abcy");
    ctx.input.text.push('x');
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-s");
    let disk = fs::read_to_string(&file).unwrap();
    assert!(!nb.dirty());
    ctx.input.text.push('z');
    shortcut(&mut ctx, &mut target, &mut nb, "backspace");
    assert_eq!(
        (disk.as_str(), nb.editor.text().as_str()),
        ("abcyx", "abcyx")
    );
    ctx.input.preedit.push_str("ni");
    ctx.frame(&mut target, &mut nb);
    ctx.input.preedit.clear();
    ctx.input.text.push('你');
    ctx.input.push_shortcut(cpui::Shortcut::command('s'));
    ctx.input.text.push('好');
    ctx.frame(&mut target, &mut nb);
    assert_eq!(fs::read_to_string(file).unwrap(), "abcyx你");
    assert_eq!(nb.editor.text(), "abcyx你好");
    assert!(nb.dirty());
    Ok(())
}

#[test]
fn review_crlf() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let file = d.0.join("windows.md");
    fs::write(&file, b"A\r\nB").unwrap();
    Scanner::default().scan(&nb.store, &[], &[], true)?;
    nb.refresh()?;
    nb.open_note(nb.store.document_id(&file)?.unwrap(), false)?;
    nb.editor.set_source_mode(true);
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    let offset = nb.editor.text().find('B').unwrap();
    nb.editor.select_range(offset..offset);
    shortcut(&mut ctx, &mut target, &mut nb, "backspace");
    nb.save()?;
    let disk = fs::read_to_string(&file).unwrap();
    assert_eq!(disk, "AB");
    Ok(())
}

#[test]
fn crlf_survives_draft_reopen_and_save() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.store.create("line breaks", "A\r\nB\r\n", &[])?;
    nb.open_note(id.clone(), false)?;
    assert_eq!(nb.editor.text(), "A\nB\n");
    nb.editor.select_range(2..2);
    nb.editor.insert("行\n");
    nb.flush()?;
    assert_eq!(nb.store.load(&id)?.body, "A\r\n行\r\nB\r\n");
    drop(nb);
    let mut nb = d.open();
    assert_eq!(nb.editor.text(), "A\n行\nB\n");
    nb.save()?;
    assert_eq!(
        fs::read(nb.store.document_path(&id)?).unwrap(),
        "A\r\n行\r\nB\r\n".as_bytes()
    );
    Ok(())
}

#[test]
fn review_rename_chain() -> R {
    let d = Sandbox::new();
    let nb = d.open();
    let a = nb.store.create("A", "aaa", &["first".into()])?;
    let orig_d = nb.store.create("D", "ddd", &["second".into()])?;
    let mut scanner = Scanner::default();
    scanner.scan(&nb.store, &[], &[], true)?;
    let changes: Vec<(String, String)> = vec![
        ("A.md".into(), "B.md".into()),
        ("B.md".into(), "C.md".into()),
        ("D.md".into(), "B.md".into()),
    ];
    for (old, new) in &changes {
        fs::rename(d.0.join(old), d.0.join(new)).unwrap();
    }
    let result = scanner.scan(&nb.store, &[], &changes, true)?;
    let b_ok = nb.store.document_id(&d.0.join("B.md"))? == Some(orig_d);
    let c_ok = nb.store.document_id(&d.0.join("C.md"))? == Some(a);
    assert!(b_ok && c_ok && result.missing == 0);
    Ok(())
}

#[test]
fn review_refresh_after_lock() -> R {
    use std::os::windows::fs::OpenOptionsExt;
    let d = Sandbox::new();
    let nb = d.open();
    let file = nb.store.document_path(&nb.note.as_ref().unwrap().id)?;
    let original = nb.editor.text();
    drop(nb);
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let mut nb = d.open();
    assert!(nb.missing);
    drop(lock);
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    shortcut(&mut ctx, &mut target, &mut nb, "f5");
    settle(&mut nb, &mut ctx, &mut target, |n| {
        !n.directory.monitor_not_started() && !n.directory.checking
    });
    assert!(!nb.missing && nb.editor.text() == original);
    Ok(())
}
