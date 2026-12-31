use super::*;

fn fixture(text: &str, dark: bool) -> R<(Sandbox, Notebook, cpui::Context, cpui::Offscreen)> {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.store.create("电机点检记录", text, &[])?;
    nb.open_note(id, false)?;
    let mut ctx = cpui::Context::new(crate::winc::theme(dark));
    let mut target = cpui::Offscreen::with_fonts(
        if dark { 840. } else { 1100. },
        600.,
        1.,
        &fonts().font_set(),
    )
    .unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    Ok((d, nb, ctx, target))
}

fn selected(nb: &Notebook) -> (usize, usize) {
    let (a, b, _) = nb.editor.position();
    (a.min(b), a.max(b))
}

#[test]
fn find_bar_searches_live_wraps_and_keeps_typing_out_of_body() -> R {
    let text =
        "# 设备点检\r\n\r\n电机 A 运行正常。\r\n\r\n🛠 电机 B 需复查。\r\n\r\n电机 C 已停机。";
    let (_d, mut nb, mut ctx, mut target) = fixture(text, false)?;
    let body = nb.editor.text();
    let hits: Vec<_> = body
        .match_indices("电机")
        .map(|(i, _)| (i, i + "电机".len()))
        .collect();
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    assert!(nb.panel.is_none() && nb.chrome.find.open);
    ctx.input.text.push_str("电机");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(selected(&nb), hits[0]);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert_eq!(selected(&nb), hits[1]);
    snapshot(&target, "find-light.png");
    shortcut(&mut ctx, &mut target, &mut nb, "shift-enter");
    assert_eq!(selected(&nb), hits[0]);
    shortcut(&mut ctx, &mut target, &mut nb, "shift-f3");
    assert_eq!(selected(&nb), hits[2]);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), hits[0]);
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert!(!nb.chrome.find.open);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), hits[1]);
    assert_eq!(nb.editor.text(), body);
    assert!(!nb.dirty());
    Ok(())
}

#[test]
fn find_bar_uses_selection_reindexes_after_edit_reload_and_tab_change() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture("PLC 1\n\nPLC 2\n\nPLC 3", true)?;
    nb.editor.restore(3, 0, 0.);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (7, 10));
    snapshot(&target, "find-dark.png");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    ctx.input.text.push_str("missing");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "find-none.png");
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (7, 10));
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-a");
    ctx.input.text.push_str("PLC");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert_eq!(selected(&nb), (14, 17));
    nb.editor.insert("X");
    ctx.frame(&mut target, &mut nb);
    assert_eq!(selected(&nb), (15, 15));
    shortcut(&mut ctx, &mut target, &mut nb, "shift-f3");
    assert_eq!(selected(&nb), (7, 10));
    nb.save()?;
    let path = nb.store.document_path(&nb.note.as_ref().unwrap().id)?;
    fs::write(path, "新 PLC").unwrap();
    nb.load_page(false);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (4, 7));
    let id = nb.store.create("另一页", "aPLC", &[])?;
    nb.open_note(id, true)?;
    assert!(!nb.chrome.find.open);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (1, 4));
    Ok(())
}

#[test]
fn find_shortcuts_after_text_never_replace_a_match_or_lose_the_last_char() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture("文档 A 文档 B", false)?;
    ctx.input.text.push('新');
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    assert_eq!(nb.editor.text(), "新文档 A 文档 B");
    ctx.input.text.push_str("文档");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    nb.editor.select_range(0..0);
    ctx.input.text.push('末');
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(nb.editor.text(), "末新文档 A 文档 B");
    assert_eq!(selected(&nb), (6, 12));
    Ok(())
}

#[test]
fn find_shortcut_between_body_and_query_routes_both_text_runs() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture("文档 A 文档 B", false)?;
    ctx.input.text.push('新');
    ctx.input.push_shortcut(cpui::Shortcut::command('f'));
    ctx.input.text.push_str("文档");
    for _ in 0..6 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.editor.text(), "新文档 A 文档 B");
    assert_eq!(selected(&nb), (3, 9));
    Ok(())
}

#[test]
fn find_steps_across_task_markers_in_live_markdown() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture("- [ ] A\n- [ ] B", false)?;
    let initial = selected(&nb);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    ctx.input.text.push_str("[ ]");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    let first = selected(&nb);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    let second = selected(&nb);
    // The first live caret can be past the first checkbox. Match from
    // that caret, then wrap, and require both exact source ranges.
    let mut expected = [(2, 5), (10, 13)];
    if initial.0 > 2 && initial.0 <= 10 {
        expected.reverse();
    }
    assert_eq!([first, second], expected, "initial selection {initial:?}");
    assert!(nb.page().unwrap().view.source);
    shortcut(&mut ctx, &mut target, &mut nb, "shift-f3");
    assert_eq!(selected(&nb), first);
    assert!(!nb.dirty());
    Ok(())
}

#[test]
fn find_bar_does_not_limit_navigation_to_painted_results() -> R {
    let (_d, mut nb, mut ctx, mut target) = fixture(&"a".repeat(10_001), false)?;
    nb.editor.select_range(0..1);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-f");
    shortcut(&mut ctx, &mut target, &mut nb, "shift-f3");
    assert_eq!(selected(&nb), (10_000, 10_001));
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (0, 1));
    nb.editor.select_range(9_999..10_000);
    shortcut(&mut ctx, &mut target, &mut nb, "f3");
    assert_eq!(selected(&nb), (10_000, 10_001));
    Ok(())
}
