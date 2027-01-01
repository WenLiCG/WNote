use super::*;

#[test]
fn damaged_session_is_preserved_and_does_not_block_the_library() -> R {
    for damaged_db in [false, true] {
        let d = Sandbox::new();
        let nb = d.open();
        let id = nb.notes[0].id.clone();
        let path = d.0.join("library.sqlite.session");
        if !damaged_db {
            nb.store.set_session("{broken json")?;
        }
        drop(nb);
        if damaged_db {
            fs::write(&path, b"invalid session data").unwrap();
        }
        let mut recovered = Notebook::open(d.0.clone(), Platform::default())?;
        assert_eq!(recovered.notes[0].id, id);
        assert!(matches!(recovered.panel, Some(Panel::Info(_, _))));
        recovered.flush()?;
        let saved = fs::read_dir(&d.0)
            .unwrap()
            .flatten()
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("WNote-session-recovery-")
            })
            .expect("preserve original session");
        let original = fs::read(saved.path().join("library.sqlite.session")).unwrap();
        let pattern = if damaged_db {
            "invalid session data"
        } else {
            "{broken json"
        };
        assert!(
            original
                .windows(pattern.len())
                .any(|w| w == pattern.as_bytes())
        );
        drop(recovered);
        assert!(d.open().panel.is_none());
    }
    Ok(())
}

#[test]
fn failed_autosave_stops_retrying_without_losing_the_editor() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    nb.new_scratch()?;
    nb.editor.insert("尚未保存的文字");
    let db = rusqlite::Connection::open(d.0.join("library.sqlite.session")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_save BEFORE INSERT ON session BEGIN SELECT RAISE(FAIL,'disk full'); END;").unwrap();
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let old = Instant::now() - Duration::from_secs(5);
    nb.pending = Some((old, old, nb.editor.generation()));
    ctx.frame(&mut target, &mut nb);
    assert!(matches!(nb.panel, Some(Panel::Rescue(_))));
    ctx.frame(&mut target, &mut nb);
    snapshot(&target, "autosave-rescue.png");
    click(&mut ctx, &mut target, &mut nb, 292., 390.);
    assert!(matches!(nb.panel, Some(Panel::ConfirmQuit)));
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.frame(&mut target, &mut nb);
    assert!(nb.panel.is_none());
    nb.pending = Some((old, old, nb.editor.generation()));
    ctx.frame(&mut target, &mut nb);
    assert!(nb.panel.is_none(), "failed autosave reopened a modal");
    assert!(nb.editor.dirty());
    assert_eq!(nb.editor.text(), "尚未保存的文字");
    let dest = Sandbox::new();
    let copy = nb.rescue_copy(&dest.0)?;
    assert_eq!(fs::read_to_string(&copy).unwrap(), "尚未保存的文字");
    assert!(nb.editor.dirty() && nb.save_failed);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-q");
    assert!(matches!(nb.panel, Some(Panel::Rescue(_))));
    assert_eq!(nb.editor.text(), "尚未保存的文字");
    db.execute_batch("DROP TRIGGER fail_save").unwrap();
    nb.flush()?;
    assert!(!nb.editor.dirty());
    assert!(!nb.save_failed);
    Ok(())
}

#[test]
fn incompatible_session_is_not_treated_as_corruption() -> R {
    let d = Sandbox::new();
    drop(d.open());
    let path = d.0.join("library.sqlite.session");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.pragma_update(None, "user_version", 99).unwrap();
    drop(db);
    assert!(Notebook::open(d.0.clone(), Platform::default()).is_err());
    assert!(path.is_file());
    assert!(!fs::read_dir(&d.0).unwrap().flatten().any(|p| {
        p.file_name()
            .to_string_lossy()
            .starts_with("WNote-session-recovery-")
    }));
    Ok(())
}

#[test]
fn attachment_export_and_portable_restore_preserve_editor_and_identity() -> R {
    let d = Sandbox::new();
    let output = Sandbox::new();
    let mut nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let file = output.0.join("资料.txt");
    fs::write(&file, "附件内容").unwrap();
    nb.attach_files(id.clone(), vec![file])?;
    assert!(matches!(nb.panel, Some(Panel::Busy)));
    nb.finish_work()?;
    assert!(nb.editor.text().contains("assets/"));
    nb.archive(&output.0, false)?;
    nb.finish_work()?;
    let pack = fs::read_dir(&output.0)
        .unwrap()
        .flatten()
        .find(|e| e.path().is_dir())
        .unwrap()
        .path();
    nb.choose_directory(&pack)?;
    assert!(matches!(&nb.panel,Some(Panel::Portable(path)) if *path==pack));
    assert!(nb.restore_package(pack.clone(), &d.0).is_err());
    nb.restore_package(pack, &output.0)?;
    nb.finish_work()?;
    assert_eq!(nb.root, d.0);
    let restored = fs::read_dir(&output.0)
        .unwrap()
        .flatten()
        .find(|e| e.path().join(DB).is_file())
        .unwrap()
        .path();
    let restored = Store::open(&restored.join(DB))?.load_saved(&id)?;
    let before = nb.store.load(&id)?;
    assert!(before.dirty && !restored.dirty);
    assert_eq!(restored.body, before.body);
    assert_eq!(restored.tags, before.tags);
    Ok(())
}
