use super::*;
use crate::winc::generated::{BUTTON, ISLAND_MARGIN, SIDEBAR_HEADER, TOP_BAR, TREE_ROW};

fn fixture(narrow_dark: bool) -> R<(Sandbox, Notebook, cpui::Context, cpui::Offscreen)> {
    let d = Sandbox::new();
    let mut nb = d.open();
    for title in ["点检记录", "备件清单", "点检记录", "交接事项", "点检计划"] {
        nb.store.create(title, "这是已保存的正文。", &[])?;
    }
    nb.refresh()?;
    let mut ctx = cpui::Context::new(crate::winc::theme(narrow_dark));
    let (width, height, scale) = if narrow_dark {
        (840., 560., 1.5)
    } else {
        (1160., 780., 1.)
    };
    let mut target =
        cpui::Offscreen::with_fonts(width, height, scale, &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    Ok((d, nb, ctx, target))
}

fn search_row(index: usize) -> f32 {
    ISLAND_MARGIN + 2. * TOP_BAR + SIDEBAR_HEADER + (index as f32 + 0.5) * BUTTON
}

fn assert_selected(nb: &Notebook, ids: &[String]) {
    assert_eq!(nb.chrome.note_selection.ids, ids.iter().cloned().collect());
}

fn settle_search(ctx: &mut cpui::Context, target: &mut cpui::Offscreen, nb: &mut Notebook) {
    let start = Instant::now();
    loop {
        ctx.frame(target, nb);
        if !nb.search.busy {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn batch_tag_dialog_keeps_active_draft_undo_and_targets_only_the_selection() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(false)?;
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    let ids: Vec<_> = nb.notes.iter().map(|n| n.id.clone()).collect();
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    let body = nb.editor.text();
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(2));
    ctx.input.shift = false;
    nb.editor.insert("未保存的改动");
    let draft = nb.editor.text();
    click(&mut ctx, &mut target, &mut nb, 152., search_row(0) - BUTTON);
    assert!(
        matches!(&nb.panel, Some(Panel::Batch(ui::Batch::Tag, selected)) if selected.len()==3 && selected[0].dirty)
    );
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert_selected(&nb, &ids[..3]);
    assert!(nb.store.load(&ids[1])?.tags.is_empty());
    click(&mut ctx, &mut target, &mut nb, 152., search_row(0) - BUTTON);
    ctx.input.text.push_str("设备/电机; 待复核");
    ctx.frame(&mut target, &mut nb);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert!(nb.panel.is_none());
    assert_selected(&nb, &[]);
    assert_eq!(nb.editor.text(), draft);
    assert_eq!(nb.store.load_saved(&ids[0])?.body, body);
    assert!(nb.store.load_saved(&ids[0])?.tags.is_empty());
    for id in &ids[..3] {
        assert_eq!(nb.store.load(id)?.tags, ["设备/电机", "待复核"]);
    }
    assert!(nb.store.load(&ids[3])?.tags.is_empty());
    nb.editor.undo();
    assert_eq!(nb.editor.text(), body);
    nb.save()?;
    assert_eq!(nb.store.load_saved(&ids[0])?.tags, ["设备/电机", "待复核"]);
    Ok(())
}

#[test]
fn batch_export_uses_confirmed_ids_and_handles_folder_cancel() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(false)?;
    let output = Sandbox::new();
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    let ids: Vec<_> = nb.notes.iter().take(2).map(|n| n.id.clone()).collect();
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(1));
    ctx.input.shift = false;
    for folders in [vec![], vec![output.0.clone()]] {
        click(&mut ctx, &mut target, &mut nb, 209., search_row(0) - BUTTON);
        assert!(matches!(nb.panel, Some(Panel::Batch(ui::Batch::Export, _))));
        ctx.input.pointer = Some((700., 430.));
        ctx.frame(&mut target, &mut nb);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut nb);
        ctx.input.released = true;
        ctx.input.down = false;
        let (picker, dialog) = ctx
            .frame(&mut target, &mut nb)
            .file_dialog
            .expect("folder picker");
        assert_eq!(dialog.kind, cpui::FileDialogKind::OpenFolder);
        let cancel = folders.is_empty();
        nb.notes.reverse();
        ctx.input.file_dialog = Some((picker, folders));
        ctx.frame(&mut target, &mut nb);
        if cancel {
            assert!(nb.panel.is_none());
            assert_selected(&nb, &ids);
            assert!(fs::read_dir(&output.0).unwrap().next().is_none());
            nb.notes.reverse();
        }
    }
    assert_selected(&nb, &[]);
    if nb.busy() {
        nb.finish_work()?;
    }
    assert!(matches!(nb.panel, Some(Panel::Info(_, _))));
    let path = fs::read_dir(&output.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(path.join("manifest.json")).unwrap()).unwrap();
    let items = manifest["notes"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], ids[0]);
    assert_eq!(items[1]["id"], ids[1]);
    Ok(())
}

#[test]
fn batch_select_all_respects_filter_and_cancellation() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(true)?;
    nb.session.workspace = serde_json::from_str(r#"{"width":206}"#).unwrap();
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("点检");
    settle_search(&mut ctx, &mut target, &mut nb);
    let ids: Vec<_> = nb
        .notes
        .iter()
        .filter(|n| n.title.contains("点检"))
        .map(|n| n.id.clone())
        .collect();
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    ctx.input.command = false;
    let header = search_row(0) - BUTTON;
    click(&mut ctx, &mut target, &mut nb, 28., header);
    assert_selected(&nb, &ids);
    snapshot(&target, "batch-narrow.png");
    click(&mut ctx, &mut target, &mut nb, 28., header);
    assert_selected(&nb, &[]);
    click(&mut ctx, &mut target, &mut nb, 28., header);
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert_selected(&nb, &[]);
    assert_eq!(nb.query, "点检");
    Ok(())
}

#[test]
fn modified_note_clicks_preserve_editor_and_undo() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(false)?;
    let ids: Vec<_> = nb.notes.iter().map(|n| n.id.clone()).collect();
    // The default library has three category rows, a tag heading, and two tags.
    let first = ISLAND_MARGIN + TOP_BAR + 2. * SIDEBAR_HEADER + 6. * TREE_ROW + 1. + BUTTON / 2.;
    click(&mut ctx, &mut target, &mut nb, 70., first);
    assert_eq!(nb.page().unwrap().id, ids[0]);
    let original = nb.editor.text();
    nb.editor.insert("未提交的输入");
    let edited = nb.editor.text();
    let position = nb.editor.position();
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 70., first + 2. * BUTTON);
    assert_selected(&nb, &[ids[0].clone(), ids[2].clone()]);
    click(&mut ctx, &mut target, &mut nb, 70., first + 2. * BUTTON);
    assert_selected(&nb, &ids[..1]);
    click(&mut ctx, &mut target, &mut nb, 70., first + 2. * BUTTON);
    ctx.input.command = false;
    snapshot(&target, "selection-ctrl.png");
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., first + 4. * BUTTON);
    assert_selected(&nb, &ids[2..=4]);
    click(&mut ctx, &mut target, &mut nb, 70., first + BUTTON);
    ctx.input.shift = false;
    assert_selected(&nb, &ids[1..=2]);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-a");
    shortcut(&mut ctx, &mut target, &mut nb, "delete");
    assert_selected(&nb, &ids[1..=2]);
    assert_eq!(nb.session.pages.len(), 1);
    assert_eq!(nb.page().unwrap().id, ids[0]);
    assert_eq!(nb.editor.text(), edited);
    assert_eq!(nb.editor.position(), position);
    // Deselect everything while the active editor is outside the selected range.
    // A further Ctrl click must not silently re-add the open document.
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 70., first + BUTTON);
    click(&mut ctx, &mut target, &mut nb, 70., first + 2. * BUTTON);
    assert_selected(&nb, &[]);
    click(&mut ctx, &mut target, &mut nb, 70., first + BUTTON);
    assert_selected(&nb, &ids[1..2]);
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., first + 3. * BUTTON);
    ctx.input.command = false;
    ctx.input.shift = false;
    assert_selected(&nb, &ids[1..=3]);
    assert_eq!(nb.page().unwrap().id, ids[0]);
    nb.editor.undo();
    assert_eq!(nb.editor.text(), original);
    click(&mut ctx, &mut target, &mut nb, 70., first + BUTTON);
    assert_selected(&nb, &[]);
    assert_eq!(nb.page().unwrap().id, ids[1]);
    let parent = ISLAND_MARGIN + TOP_BAR + SIDEBAR_HEADER + 4.5 * TREE_ROW;
    click(&mut ctx, &mut target, &mut nb, 90., parent);
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 90., parent + TREE_ROW);
    assert!(matches!(&nb.scope, Scope::Branch { paths, .. } if paths == &["WNote", "WNote/入门"]));
    assert_selected(&nb, &[]);
    Ok(())
}

#[test]
fn shift_uses_filtered_order_and_selection_tracks_ids() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(true)?;
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("点检");
    settle_search(&mut ctx, &mut target, &mut nb);
    let ids: Vec<_> = nb
        .notes
        .iter()
        .filter(|n| n.title.contains("点检"))
        .map(|n| n.id.clone())
        .collect();
    assert_eq!(ids.len(), 3);
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    assert_selected(&nb, &ids[..1]);
    click(&mut ctx, &mut target, &mut nb, 70., search_row(2));
    assert_selected(&nb, &ids);
    snapshot(&target, "selection-search.png");
    nb.notes.reverse();
    click(&mut ctx, &mut target, &mut nb, 70., search_row(1));
    ctx.input.shift = false;
    assert_selected(&nb, &ids[..2]);
    nb.trash(&ids[0], false)?;
    settle_search(&mut ctx, &mut target, &mut nb);
    assert_selected(&nb, &ids[1..2]);
    nb.scope = Scope::Empty;
    ctx.frame(&mut target, &mut nb);
    assert_selected(&nb, &[]);
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    ctx.input.command = false;
    assert_selected(&nb, &ids[1..2]);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("计划");
    ctx.frame(&mut target, &mut nb);
    assert!(nb.query.contains("计划"));
    assert_selected(&nb, &[]);
    Ok(())
}

#[test]
fn menu_drag_and_middle_click_still_target_one_note() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(false)?;
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    let ids: Vec<_> = nb.notes.iter().map(|n| n.id.clone()).collect();
    click(&mut ctx, &mut target, &mut nb, 70., search_row(0));
    ctx.input.shift = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(2));
    ctx.input.shift = false;
    assert_selected(&nb, &ids[..=2]);
    ctx.input.secondary = true;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(matches!(&nb.panel, Some(Panel::Note(id)) if *id == ids[2]));
    assert_selected(&nb, &ids[2..=2]);
    assert!(nb.toast.as_ref().unwrap().1.contains("右键"));
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    ctx.input.command = true;
    click(&mut ctx, &mut target, &mut nb, 70., search_row(1));
    ctx.input.command = false;
    assert_selected(&nb, &ids[1..=2]);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut nb);
    ctx.input.pointer = Some((120., search_row(1)));
    ctx.frame(&mut target, &mut nb);
    assert_selected(&nb, &ids[1..=1]);
    assert!(nb.toast.as_ref().unwrap().1.contains("拖动"));
    ctx.input.down = false;
    ctx.input.released = true;
    ctx.frame(&mut target, &mut nb);
    ctx.input.middle_pressed = true;
    ctx.input.middle_down = true;
    ctx.frame(&mut target, &mut nb);
    ctx.input.middle_released = true;
    ctx.input.middle_down = false;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_selected(&nb, &[]);
    assert_eq!(nb.page().unwrap().id, ids[1]);
    assert!(nb.page().unwrap().pinned);
    assert_eq!(nb.session.pages.len(), 2);
    Ok(())
}

#[test]
fn export_shortcut_uses_folder_picker_while_open_still_accepts_multiple_files() -> R {
    use cpui::FileDialogKind::{OpenFiles, OpenFolder};
    let (_d, mut nb, mut ctx, mut target) = fixture(false)?;
    let output = Sandbox::new();
    for (key, kind, paths) in [
        ("ctrl-o", OpenFiles, vec![]),
        ("ctrl-shift-e", OpenFolder, vec![]),
        ("ctrl-shift-e", OpenFolder, vec![output.0.clone()]),
    ] {
        ctx.input.push_shortcut(cpui::Shortcut::parse(key).unwrap());
        let (request, dialog) = ctx.frame(&mut target, &mut nb).file_dialog.expect(key);
        assert_eq!(dialog.kind, kind);
        let cancelled = paths.is_empty();
        ctx.input.file_dialog = Some((request, paths));
        ctx.frame(&mut target, &mut nb);
        if cancelled {
            assert!(nb.panel.is_none());
            assert!(fs::read_dir(&output.0).unwrap().next().is_none());
        }
    }
    if nb.busy() {
        nb.finish_work()?;
    }
    assert!(matches!(nb.panel, Some(Panel::Info(_, _))));
    let archive = fs::read_dir(&output.0)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(archive.join("manifest.json").is_file());
    Ok(())
}
