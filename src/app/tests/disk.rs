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
