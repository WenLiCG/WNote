use super::*;

#[test]
fn plus_opens_independent_scratch_and_close_offers_three_choices() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "scratch-before.png");
    nb.scope = Scope::branch("WNote/入门");
    click(&mut ctx, &mut target, &mut nb, 506., 26.);
    assert!(nb.panel.is_none() && nb.page().unwrap().scratch && !nb.readonly);
    assert_eq!(nb.session.pages.len(), 2);
    assert_eq!(nb.editor.text(), "");
    ctx.input.text.push_str("标题测试");
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.editor.text(), "标题测试");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-t");
    assert!(nb.page().unwrap().scratch);
    assert_ne!(nb.session.pages[1].title, nb.session.pages[2].title);
    ctx.input.text.push_str("这页不保存");
    ctx.frame(&mut target, &mut nb);
    snapshot(&target, "scratch.png");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    assert!(matches!(nb.panel, Some(Panel::Close)));
    snapshot(&target, "scratch-close.png");
    click(&mut ctx, &mut target, &mut nb, 516., 470.);
    assert!(nb.panel.is_none());
    assert_eq!(nb.editor.text(), "这页不保存");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    click(&mut ctx, &mut target, &mut nb, 516., 430.);
    assert_eq!(nb.editor.text(), "标题测试");
    assert_eq!(nb.store.notes()?.len(), 1);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    click(&mut ctx, &mut target, &mut nb, 516., 393.);
    assert_eq!(nb.session.pages.len(), 1);
    assert_eq!(nb.store.notes()?.len(), 2);
    let note = nb.notes.iter().find(|n| n.title == "标题测试").unwrap();
    assert!(Scope::Empty.includes(note));
    assert_eq!(nb.store.load(&note.id)?.body, "标题测试");
    assert!(!nb.store.session()?.unwrap().contains("这页不保存"));
    Ok(())
}

#[test]
fn scratch_recovers_locally_and_save_promotes_the_same_tab_only_once() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    nb.new_scratch()?;
    let id = nb.page().unwrap().id.clone();
    let heading = "文".repeat(80);
    let text = format!("\n# {heading}\n\n保留原文\n");
    nb.editor.insert(&text);
    nb.activate(0)?;
    assert!(!nb.session.history.contains_key(&id));
    assert_eq!(nb.store.notes()?.len(), 1);
    assert!(nb.store.document_path(&id).is_err());
    drop(nb);
    let mut nb = d.open();
    nb.activate(1)?;
    assert_eq!(nb.editor.text(), text);
    let checkpoint = nb.store.session()?.unwrap();
    nb.save()?;
    assert!(!nb.page().unwrap().scratch && !nb.dirty());
    let n = nb.note.as_ref().unwrap();
    assert!(n.tags.is_empty() && n.id == id);
    assert_eq!(n.title, "文".repeat(40));
    assert_eq!(
        fs::read_to_string(nb.store.document_path(&id)?).unwrap(),
        text
    );
    nb.save()?;
    // Simulate interruption after committing the note, before updating the session.
    nb.store.set_session(&checkpoint)?;
    drop(nb);
    let mut nb = d.open();
    assert!(!nb.page().unwrap().scratch && !nb.dirty());
    nb.editor.insert("继续编辑");
    nb.save()?;
    assert_eq!(nb.store.notes()?.len(), 2);
    assert!(nb.store.load(&id)?.body.contains("继续编辑"));
    nb.new_scratch()?;
    nb.editor.insert("首次保存");
    nb.save()?;
    nb.editor.undo();
    assert!(nb.dirty() && nb.editor.text().is_empty());
    nb.editor.redo();
    assert_eq!(nb.editor.text(), "首次保存");
    Ok(())
}

#[test]
fn quit_confirms_each_nonempty_scratch_and_failed_save_preserves_contents() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    nb.new_scratch()?;
    nb.editor.insert("第一份");
    nb.new_scratch()?;
    nb.editor.insert("第二份");
    nb.activate(0)?;
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-q");
    assert!(matches!(nb.panel, Some(Panel::ExitScratch)));
    assert_eq!(nb.editor.text(), "第一份");
    click(&mut ctx, &mut target, &mut nb, 516., 393.);
    assert!(matches!(nb.panel, Some(Panel::ExitScratch)));
    assert_eq!(nb.editor.text(), "第二份");
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert!(nb.panel.is_none() && !nb.quit);
    assert_eq!(nb.editor.text(), "第二份");
    nb.editor.insert("\0不允许写入");
    assert!(nb.save().is_err());
    assert!(nb.page().unwrap().scratch && nb.editor.text().contains("第二份"));
    assert_eq!(nb.store.notes()?.len(), 2);
    nb.close(true)?;
    nb.new_scratch()?;
    nb.request_close(nb.session.active)?;
    assert!(nb.panel.is_none() && nb.prepare_quit()?);
    Ok(())
}
