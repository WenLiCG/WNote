use super::*;
mod recovery;
mod scratch;

#[test]
fn stale_or_failed_search_cannot_enable_actions_on_previous_results() {
    let (input, _requests) = mpsc::channel();
    let (tx, output) = mpsc::channel();
    let mut search = Search {
        input,
        output,
        seq: 0,
        busy: false,
        hits: None,
    };
    search.find("旧");
    tx.send((1, Ok(HashSet::from(["旧笔记".to_owned()]))))
        .unwrap();
    search.poll().unwrap();
    assert_eq!(search.hits.as_ref().unwrap().len(), 1);
    search.find("新");
    tx.send((1, Ok(HashSet::new()))).unwrap();
    tx.send((2, Err("模拟读取失败".into()))).unwrap();
    assert!(search.poll().is_err());
    assert!(!search.busy && search.hits.as_ref().unwrap().is_empty());
    drop(tx);
    search.find("其他");
    assert!(search.poll().is_err());
    assert!(!search.busy && search.hits.as_ref().unwrap().is_empty());
    search.find("");
    assert!(search.hits.is_none());
}

pub(super) struct Sandbox(PathBuf);
impl Sandbox {
    pub(super) fn new() -> Self {
        let root = env::temp_dir().join(format!("qinote-qa-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    pub(super) fn open(&self) -> Notebook {
        Notebook::open(self.0.clone(), Platform::default()).unwrap()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        for _ in 0..30 {
            if !self.0.exists() || fs::remove_dir_all(&self.0).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        panic!("failed to remove {:?}", self.0);
    }
}
#[test]
fn reopen_library_external_drafts_and_discard() -> R {
    let d = Sandbox::new();
    let ext = d.0.join("外部.txt");
    fs::write(&ext, "原文").unwrap();
    let mut nb = d.open();
    let first = nb.note.as_ref().unwrap().id.clone();
    nb.editor.insert("用户草稿");
    nb.external(ext.clone())?;
    nb.editor.insert("临时内容");
    nb.flush()?;
    drop(nb);
    let mut nb = d.open();
    assert_eq!(nb.session.pages.len(), 2);
    assert!(nb.editor.text().contains("临时内容"));
    assert_eq!(fs::read_to_string(&ext).unwrap(), "原文");
    fs::write(&ext, "别人修改").unwrap();
    assert!(nb.save().is_err());
    assert_eq!(fs::read_to_string(&ext).unwrap(), "别人修改");
    nb.request_close(1)?;
    assert!(matches!(nb.panel, Some(Panel::Close)));
    nb.close(true)?;
    assert!(nb.editor.text().contains("用户草稿"));
    nb.save()?;
    nb.editor.insert("不保留");
    nb.close(true)?;
    nb.open_note(first, false)?;
    assert!(!nb.editor.text().contains("不保留"));
    assert!(nb.editor.text().contains("用户草稿"));
    Ok(())
}
#[test]
fn reusable_tab_and_multiple_paths() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let first = nb.note.as_ref().unwrap().id.clone();
    nb.editor.insert("临时笔记");
    for i in 0..100 {
        let id = nb.store.create(&i.to_string(), "正文", &[])?;
        nb.open_note(id, false)?;
    }
    assert_eq!(nb.session.pages.len(), 1);
    nb.open_note(first.clone(), true)?;
    assert!(nb.editor.text().contains("临时笔记"));
    nb.add_to(&first, "工作/甲")?;
    nb.add_to(&first, "工作/乙")?;
    assert_eq!(nb.tags.iter().find(|t| t.path == "工作").unwrap().count, 1);
    let mut scope = Scope::branch("工作/甲");
    scope.choose("工作/乙", true);
    let example = nb.notes.iter().find(|n| n.id == first).unwrap();
    assert!(scope.includes(example));
    scope.choose("其他", true);
    assert!(!scope.includes(example));
    if let Scope::Branch { any, .. } = &mut scope {
        *any = true;
    }
    assert!(scope.includes(example));
    nb.open_note(first.clone(), false)?;
    assert_eq!(nb.session.pages.len(), 2);
    nb.trash(&first, false)?;
    assert!(nb.readonly);
    nb.trash(&first, true)?;
    assert!(!nb.readonly);
    assert!(nb.editor.text().contains("临时笔记"));
    Ok(())
}
#[test]
fn do_not_persist_preedit() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let id = nb.note.as_ref().unwrap().id.clone();
    let ed = nb.editor.raw();
    ed.ime.set_marked(&mut ed.engine, None, "zhongwen", None);
    assert!(nb.flush().is_err());
    assert!(!nb.store.load(&id)?.body.contains("zhongwen"));
    let ed = nb.editor.raw();
    ed.ime.commit(&mut ed.engine, None, "中文", ed.typing);
    nb.flush()?;
    let text = nb.store.load(&id)?.body;
    assert!(text.contains("中文") && !text.contains("zhongwen"));
    Ok(())
}
pub(super) fn snapshot(target: &cpui::Offscreen, name: &str) {
    let Some(dir) = env::var_os("WNOTE_QA") else {
        return;
    };
    let s = target.snapshot();
    let mut img = image::RgbaImage::new(s.width, s.height);
    for (i, p) in s.pixels.iter().enumerate() {
        img.put_pixel(
            i as u32 % s.width,
            i as u32 / s.width,
            image::Rgba([(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]),
        );
    }
    img.save(PathBuf::from(dir).join(name)).unwrap();
}
#[test]
fn empty_editor_shows_the_matching_wnote_icon() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    nb.close(false)?;
    assert!(nb.page().is_none());
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    for (dark, name) in [(false, "empty-light.png"), (true, "empty-dark.png")] {
        let mut ctx = cpui::Context::new(crate::winc::theme(dark));
        for _ in 0..3 {
            ctx.frame(&mut target, &mut nb);
        }
        snapshot(&target, name);
        // Look for the blue paper in the center panel, away from sidebar icons.
        let shot = target.snapshot();
        let blue = shot
            .pixels
            .chunks(shot.width as usize)
            .skip(200)
            .take(220)
            .flat_map(|row| &row[650..810])
            .filter(|&&p| {
                let (r, b) = ((p >> 16) & 255, p & 255);
                b > r + 75 && if dark { r > 70 } else { r < 50 }
            })
            .count();
        assert!(
            blue > 100,
            "WNote icon missing or incorrect for dark={dark}: {blue}"
        );
    }
    Ok(())
}

#[test]
fn offscreen_app() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "home.png");
    ctx.input.text.push_str("编辑测试");
    ctx.frame(&mut target, &mut nb);
    assert!(nb.editor.text().contains("编辑测试"));
    ctx.input
        .shortcuts
        .push(cpui::Shortcut::parse("ctrl-n").unwrap());
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "dialog.png");
    assert!(matches!(nb.panel, Some(Panel::New)));
    ctx.input.text.push_str("我是新笔记");
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.title, "我是新笔记");
    ctx.input.push_key(cpui::Key::Enter);
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.note.as_ref().unwrap().title, "我是新笔记");
    assert_eq!(nb.session.pages.len(), 1);
}
#[test]
#[ignore = "explicit local performance sample"]
fn benchmark() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    ctx.frame(&mut target, &mut nb);
    let body = "# 记录\n\n用于测试全库查询与恢复。**笔记** 12345\n\n".repeat(160);
    let mut ids = Vec::new();
    for i in 0..499 {
        ids.push(
            nb.store
                .create(&format!("项目 {i}"), &body, &[format!("组别/{}", i % 20)])?,
        );
    }
    nb.refresh()?;
    fn stats(label: &str, mut times: Vec<f64>) {
        times.sort_by(f64::total_cmp);
        println!(
            "QA {label} samples={} median_ms={:.3} p95_ms={:.3} max_ms={:.3}",
            times.len(),
            times[times.len() / 2],
            times[(times.len() * 95).div_ceil(100) - 1],
            times.last().unwrap()
        );
    }
    let mut times = Vec::new();
    for _ in 0..25 {
        let t = Instant::now();
        assert_eq!(nb.store.search("全库查询")?.len(), 499);
        times.push(t.elapsed().as_secs_f64() * 1000.);
    }
    println!("QA bytes={} notes={}", body.len(), nb.notes.len());
    stats("search", times);
    let mut times = Vec::new();
    for id in ids.into_iter().take(25) {
        let t = Instant::now();
        nb.open_note(id, false)?;
        ctx.frame(&mut target, &mut nb);
        times.push(t.elapsed().as_secs_f64() * 1000.);
    }
    stats("switch_frame", times);
    for n in [160, 1600] {
        let id = nb.store.create("长文", &body.repeat(n / 160), &[])?;
        nb.open_note(id, false)?;
        ctx.frame(&mut target, &mut nb);
        let mut times = Vec::new();
        for _ in 0..40 {
            ctx.input.text.push('字');
            let t = Instant::now();
            ctx.frame(&mut target, &mut nb);
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        assert!(nb.editor.text().contains("字字字"));
        stats(&format!("input_{}B", body.len() * n / 160), times);
        let mut times = Vec::new();
        ctx.input.pointer = Some((750., 500.));
        for _ in 0..40 {
            ctx.input.scroll = 48.;
            let t = Instant::now();
            ctx.frame(&mut target, &mut nb);
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        assert!(nb.editor.position().2 > 0.);
        let moved = nb.editor.position().2;
        let before = target.snapshot().pixels.clone();
        target.invalidate();
        ctx.frame(&mut target, &mut nb);
        let diff = before
            .iter()
            .zip(target.snapshot().pixels.iter())
            .filter(|(x, y)| x != y)
            .count();
        println!("QA scrolled_px={moved} diff_pixels={diff}");
        stats(&format!("scroll_{}B", body.len() * n / 160), times);
    }
    for limit in [32 * 1024, 128 * 1024, 1024 * 1024] {
        let mut numbered = String::new();
        let mut k = 0;
        while numbered.len() < limit {
            k += 1;
            numbered.push_str(&format!(
                "## 记录 {k} 号\n\n任务 {k} **工单** 中文与 English 混合输入，附加独立段落。\n\n"
            ));
        }
        let id = nb.store.create("独立编号", &numbered, &[])?;
        let t = Instant::now();
        nb.open_note(id, false)?;
        ctx.frame(&mut target, &mut nb);
        println!(
            "QA numbered={}B first_frame_ms={:.2}",
            numbered.len(),
            t.elapsed().as_secs_f64() * 1000.
        );
        let mut times = Vec::new();
        for _ in 0..if limit < 200000 { 25 } else { 5 } {
            ctx.input.text.push('字');
            let t = Instant::now();
            ctx.frame(&mut target, &mut nb);
            times.push(t.elapsed().as_secs_f64() * 1000.);
        }
        assert!(nb.editor.text().contains("字字字"));
        stats(&format!("numbered_{limit}B_input"), times);
    }
    Ok(())
}

#[test]
fn offscreen_drops_and_tabs() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    let one = d.0.join("一.md");
    let two = d.0.join("二.txt");
    fs::write(&one, "# 我是外部文件").unwrap();
    fs::write(&two, "二号").unwrap();
    ctx.input.pointer = Some((600., 24.));
    ctx.input.dropped = vec![one.clone(), two.clone()];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.session.pages.len(), 3);
    assert_eq!(nb.editor.text(), "二号");
    ctx.input.dropped = vec![one.clone()];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.session.pages.len(), 3);
    assert_eq!(nb.editor.text(), "# 我是外部文件");
    ctx.input.pointer = Some((399., 25.));
    ctx.frame(&mut target, &mut nb);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut nb);
    ctx.input.released = true;
    ctx.input.down = false;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(nb.note.is_some());
    ctx.input.pointer = Some((590., 360.));
    ctx.input.dropped = vec![two];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(nb.editor.text().contains("](assets/"));
    assert_eq!(nb.session.pages.len(), 3);
    ctx.input.pointer = Some((100., 269.));
    ctx.frame(&mut target, &mut nb);
    ctx.input.secondary = true;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(matches!(nb.panel, Some(Panel::Note(_))));
    snapshot(&target, "right.png");
    Ok(())
}

#[test]
fn keyboard_and_menu_exit_flush_in_same_frame() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    nb.editor.insert("保留退出前的最后几个字");
    ctx.input
        .shortcuts
        .push(cpui::Shortcut::parse("ctrl-q").unwrap());
    assert!(ctx.frame(&mut target, &mut nb).quit);
    drop(nb);
    let mut nb = d.open();
    assert!(nb.editor.text().contains("保留退出前的最后几个字"));
    assert!(nb.dirty());
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 275., 26.);
    assert!(matches!(nb.panel, Some(Panel::Menu)));
    snapshot(&target, "menu.png");
    ctx.input.pointer = Some((147., 306.));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut nb);
    ctx.input.released = true;
    ctx.input.down = false;
    assert!(ctx.frame(&mut target, &mut nb).quit);
}

fn click(ctx: &mut cpui::Context, target: &mut cpui::Offscreen, nb: &mut Notebook, x: f32, y: f32) {
    ctx.input.pointer = Some((x, y));
    ctx.frame(target, nb);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(target, nb);
    ctx.input.released = true;
    ctx.input.down = false;
    for _ in 0..3 {
        ctx.frame(target, nb);
    }
}
fn shortcut(ctx: &mut cpui::Context, target: &mut cpui::Offscreen, nb: &mut Notebook, key: &str) {
    ctx.input.push_shortcut(cpui::Shortcut::parse(key).unwrap());
    for _ in 0..3 {
        ctx.frame(target, nb);
    }
}

#[test]
fn workspace_shortcuts_and_session_upgrade() -> R {
    let d = Sandbox::new();
    let nb = d.open();
    let mut saved = serde_json::to_value(&nb.session).unwrap();
    saved.as_object_mut().unwrap().remove("workspace");
    nb.store.set_session(&saved.to_string())?;
    drop(nb);
    let mut nb = d.open();
    assert_eq!(nb.session.workspace.mode, crate::winc::Mode::System);
    assert!(!nb.session.workspace.outline_open);
    let a = nb.page().unwrap().id.clone();
    let b = nb
        .store
        .create("记录与复盘", "## 总结\n\n测试内容", &["工作/设备".into()])?;
    let c = nb
        .store
        .create("材料清单", "## 物料", &["工作/库存".into()])?;
    nb.refresh()?;
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    for command in ["ctrl-o", "ctrl-shift-e"] {
        ctx.input
            .push_shortcut(cpui::Shortcut::parse(command).unwrap());
        assert!(ctx.frame(&mut target, &mut nb).file_dialog.is_some());
        assert!(nb.panel.is_none());
    }
    nb.editor.select_range(0..2);
    let old = nb.editor.text();
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-b");
    assert_eq!(nb.editor.text(), old);
    assert!(
        serde_json::to_value(&nb.session).unwrap()["workspace"]["hidden"]
            .as_bool()
            .unwrap()
    );
    snapshot(&target, "collapsed.png");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-b");
    nb.open_note(b.clone(), false)?;
    ctx.frame(&mut target, &mut nb);
    shortcut(&mut ctx, &mut target, &mut nb, "alt-left");
    assert_eq!(nb.page().unwrap().id, a);
    shortcut(&mut ctx, &mut target, &mut nb, "alt-right");
    assert_eq!(nb.page().unwrap().id, b);
    nb.open_note(c.clone(), true)?;
    ctx.frame(&mut target, &mut nb);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-tab");
    assert_eq!(nb.page().unwrap().id, b);
    nb.editor.insert("重要修订");
    nb.move_tab(0, 1)?;
    assert_eq!(nb.session.active, 1);
    assert_eq!(nb.page().unwrap().id, b);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-tab");
    assert_eq!(nb.page().unwrap().id, c);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("测试内容");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.query, "测试内容");
    assert!(!nb.editor.text().contains("测试内容"));
    snapshot(&target, "search.png");
    nb.flush()?;
    drop(nb);
    let mut later = d.open();
    assert_eq!(later.page().unwrap().id, c);
    later.activate(1)?;
    assert_eq!(later.page().unwrap().id, b);
    assert!(later.editor.text().contains("重要修订"));
    Ok(())
}

#[test]
fn dark_workspace_and_narrow_overflow() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let first = nb.page().unwrap().id.clone();
    for (title, tag) in [
        ("周会纪要", "工作/项目甲"),
        ("接口说明", "工作/项目乙"),
        ("阅读清单", "学习/书摘"),
        ("出行准备", "生活/旅行"),
        ("季度复盘", "工作/项目甲"),
    ] {
        let id = nb
            .store
            .create(title, "## 待办\n\n- [ ] 验证需求", &[tag.to_owned()])?;
        nb.open_note(id, true)?;
    }
    nb.refresh()?;
    nb.activate(0)?;
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut light = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..4 {
        light.frame(&mut target, &mut nb);
    }
    snapshot(&target, "light.png");
    let mut ctx = cpui::Context::new(crate::winc::theme(true));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "dark.png");
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    assert!(nb.session.workspace.outline_open);
    snapshot(&target, "outline.png");
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1.5, &fonts().font_set()).unwrap();
    nb.activate(5)?;
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "narrow.png");
    click(&mut ctx, &mut target, &mut nb, 700., 26.);
    assert!(matches!(nb.panel, Some(Panel::Switcher)));
    for _ in 0..4 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "switcher.png");
    click(&mut ctx, &mut target, &mut nb, 546., 62.);
    assert_eq!(nb.page().unwrap().id, first);
    assert!(nb.panel.is_none());
    Ok(())
}

#[test]
fn right_outline_preserves_search_and_follows_the_active_document() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    snapshot(&target, "outline-light.png");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-f");
    ctx.input.text.push_str("笔记");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 1134., 94.);
    assert!(!nb.session.workspace.outline_open);
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    assert!(nb.session.workspace.outline_open);
    assert_eq!(nb.query, "笔记");
    snapshot(&target, "outline-search.png");

    let outside = Sandbox::new();
    let path = outside.0.join("在库外.md");
    let body = "# 简介\n\n## 第二节\n";
    fs::write(&path, body).unwrap();
    nb.external(path.clone())?;
    assert!(nb.supports_outline());
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 1022., 146.);
    assert_eq!(nb.editor.position().1, body.find("##").unwrap());
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    assert!(!nb.session.workspace.outline_open);
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    assert!(nb.session.workspace.outline_open);
    nb.change_view(OpenMode::Hex(0))?;
    assert!(!nb.supports_outline());
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(nb.session.workspace.outline_open);
    nb.activate(0)?;
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-shift-b");
    click(&mut ctx, &mut target, &mut nb, 1022., 170.);
    assert_eq!(nb.editor.position().1, nb.editor.outline()[2].at);
    assert_eq!(fs::read_to_string(path).unwrap(), body);
    Ok(())
}

#[test]
fn window_controls_theme_and_outline() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    for (i, x) in [1074., 1104., 1134.].into_iter().enumerate() {
        ctx.input.pointer = Some((x, 26.));
        ctx.frame(&mut target, &mut nb);
        ctx.input.pressed = true;
        ctx.input.down = true;
        ctx.frame(&mut target, &mut nb);
        ctx.input.released = true;
        ctx.input.down = false;
        let out = ctx.frame(&mut target, &mut nb);
        assert!(!out.quit && !out.close_window);
        match i {
            0 => assert!(out.minimize_window),
            1 => assert_eq!(out.window_maximized, Some(true)),
            _ => assert!(out.request_close),
        }
    }
    let before = nb.editor.text();
    click(&mut ctx, &mut target, &mut nb, 245., 26.);
    assert!(matches!(nb.panel, Some(Panel::New)));
    assert_eq!(nb.session.workspace.mode, crate::winc::Mode::System);
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    click(&mut ctx, &mut target, &mut nb, 275., 26.);
    assert!(matches!(nb.panel, Some(Panel::Menu)));
    click(&mut ctx, &mut target, &mut nb, 147., 246.);
    assert_eq!(nb.session.workspace.mode, crate::winc::Mode::Dark);
    click(&mut ctx, &mut target, &mut nb, 1132., 62.);
    assert!(nb.session.workspace.outline_open);
    let h = nb.editor.outline();
    click(&mut ctx, &mut target, &mut nb, 1022., 146.);
    assert_eq!(nb.editor.position().1, h[1].at);
    assert_eq!(nb.editor.text(), before);
    nb.flush().unwrap();
    drop(nb);
    let restored = d.open();
    assert_eq!(restored.session.workspace.mode, crate::winc::Mode::Dark);
    assert!(restored.session.workspace.outline_open);
}

#[test]
fn about_opens_only_the_project_repository() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 275., 26.);
    click(&mut ctx, &mut target, &mut nb, 147., 276.);
    assert!(matches!(nb.panel, Some(Panel::About)));
    snapshot(&target, "about.png");
    click(&mut ctx, &mut target, &mut nb, 310., 260.);
    assert!(matches!(nb.panel, Some(Panel::About)));
    click(&mut ctx, &mut target, &mut nb, 310., 320.);
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.frame(&mut target, &mut nb);
    assert!(nb.panel.is_none());
    crate::remote::BROWSER_REQUESTS.with_borrow(|requests| {
        assert_eq!(requests, &["https://github.com/WenLiCG/WNote"]);
    });
}

#[test]
fn cloud_is_opt_in_from_the_first_menu_row() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 275., 26.);
    assert!(matches!(nb.panel, Some(Panel::Menu)));
    click(&mut ctx, &mut target, &mut nb, 147., 64.);
    assert!(matches!(nb.panel, Some(Panel::Cloud)));
    assert!(!nb.cloud.connected() && !nb.cloud.syncing());
    snapshot(&target, "cloud.png");
    ctx.input.keys.push(cpui::Key::Escape);
    ctx.frame(&mut target, &mut nb);
    assert!(nb.panel.is_none());
    assert!(!nb.cloud.connected() && !nb.cloud.syncing());
}

#[test]
fn tab_context_pin_drag_and_close() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let a = nb.page().unwrap().id.clone();
    let b = nb.store.create("第二篇", "## 保存内容", &[])?;
    nb.refresh()?;
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    ctx.input.pointer = Some((400., 24.));
    ctx.frame(&mut target, &mut nb);
    ctx.input.secondary = true;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(matches!(nb.panel, Some(Panel::TabActions(0))));
    click(&mut ctx, &mut target, &mut nb, 456., 48.);
    assert!(nb.page().unwrap().pinned);
    nb.open_note(b.clone(), false)?;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.session.pages.len(), 2);
    ctx.input.pointer = Some((390., 24.));
    ctx.frame(&mut target, &mut nb);
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut nb);
    for x in [405., 418., 458., 490., 500.] {
        ctx.input.pointer = Some((x, 24.));
        ctx.frame(&mut target, &mut nb);
    }
    ctx.input.down = false;
    ctx.input.released = true;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.session.pages[1].id, a);
    assert_eq!(nb.page().unwrap().id, b);
    nb.editor.insert("草稿");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "beforeclose.png");
    click(&mut ctx, &mut target, &mut nb, 446., 26.);
    snapshot(&target, "afterclose.png");
    assert!(matches!(nb.panel, Some(Panel::Close)));
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert!(nb.panel.is_none());
    assert!(nb.editor.text().contains("草稿"));
    Ok(())
}

#[test]
fn on_disk_notes_keep_assets_after_rename_and_external_open() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    nb.title = "英语学习".into();
    nb.labels = "学习/英语".into();
    nb.metadata(true)?;
    let id = nb.note.as_ref().unwrap().id.clone();
    let old = nb.store.document_path(&id)?;
    assert_eq!(old.file_name().unwrap(), "英语学习.md");
    let source = d.0.join("练习.pdf");
    fs::write(&source, b"sample").unwrap();
    let link = files::attach(&d.0, &id, &source)?;
    nb.editor.insert(&format!("正文\n{link}"));
    nb.flush()?;
    assert_eq!(fs::read_to_string(&old).unwrap(), "");
    nb.save()?;
    let before = fs::read_to_string(&old).unwrap();
    assert!(before.contains(&format!("assets/{id}/")));
    assert_eq!(files::asset_dir(&d.0, &id)?.read_dir().unwrap().count(), 1);
    nb.title = "英语口语".into();
    nb.metadata(false)?;
    nb.save()?;
    let renamed = nb.store.document_path(&id)?;
    assert!(!old.exists());
    assert_eq!(renamed.file_name().unwrap(), "英语口语.md");
    assert_eq!(fs::read_to_string(&renamed).unwrap(), before);
    let count = nb.session.pages.len();
    nb.external(renamed.clone())?;
    assert_eq!(nb.session.pages.len(), count);
    assert_eq!(nb.note.as_ref().unwrap().id, id);
    assert!(nb.page().unwrap().path.is_none());
    fs::write(&renamed, "外部修改").unwrap();
    nb.editor.insert("尚未保存的输入");
    assert!(nb.save().is_err());
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "外部修改");
    assert!(nb.editor.text().contains("尚未保存的输入"));
    Ok(())
}

#[test]
fn collect_text_snapshot_and_keep_original() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let path = d.0.join("导入.html");
    fs::write(&path, b"<p>old</p>\r\n").unwrap();
    nb.external(path.clone())?;
    assert_eq!(nb.page().unwrap().mode, Some(OpenMode::Text));
    assert!(nb.page().unwrap().force_source());
    nb.editor.select_all();
    nb.editor.insert("<p>新版</p>\n");
    nb.save()?;
    let saved = fs::read_to_string(&path).unwrap();
    assert_eq!(saved, "<p>新版</p>\r\n");
    nb.editor.insert("副本独有");
    nb.scope = Scope::branch("工作/资料");
    nb.request_close(nb.session.active)?;
    assert!(matches!(nb.panel, Some(Panel::Close)));
    let snapshot = nb.editor.text();
    let id = nb.collect_current()?;
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    assert_eq!(nb.store.load(&id)?.tags, ["工作/资料"]);
    assert_eq!(
        fs::read_to_string(nb.store.document_path(&id)?).unwrap(),
        snapshot
    );
    assert_eq!(nb.session.pages.len(), 1);
    nb.panel = None;
    nb.external(path.clone())?;
    nb.request_close(nb.session.active)?;
    assert!(matches!(nb.panel, Some(Panel::Close)));
    let copy = nb.collect_current()?;
    assert_eq!(nb.store.load(&copy)?.body, "<p>新版</p>\n");
    assert!(!d.0.join("assets").join(copy).exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    Ok(())
}

#[test]
fn hex_save_draft_jump_and_collect_are_lossless() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let path = d.0.join("sample.bin");
    let mut bytes: Vec<u8> = (0..8400).map(|i| (i % 249) as u8).collect();
    fs::write(&path, &bytes).unwrap();
    nb.external(path.clone())?;
    assert!(matches!(nb.panel, Some(Panel::OpenAs(_))));
    nb.panel = None;
    nb.open_as(path.clone(), OpenMode::Hex(0))?;
    assert!(nb.chrome.hex_grid);
    nb.offset_input = "0x1009".into();
    nb.goto_offset()?;
    let (a, b, _) = nb.editor.position();
    assert_eq!(
        &nb.editor.text()[a.min(b)..a.max(b)],
        format!("{:02X}", bytes[4105])
    );
    nb.editor.insert("FF");
    nb.change_view(OpenMode::Hex(0))?;
    assert!(matches!(nb.panel, Some(Panel::ChangeView(_))));
    nb.flush()?;
    assert_eq!(fs::read(&path).unwrap(), bytes);
    drop(nb);
    let mut nb = d.open();
    assert!(nb.dirty());
    assert_eq!(nb.page().unwrap().mode, Some(OpenMode::Hex(1)));
    nb.save()?;
    bytes[4105] = 255;
    assert_eq!(fs::read(&path).unwrap(), bytes);
    nb.change_view(OpenMode::Hex(2))?;
    nb.select_hex_byte(0)?;
    nb.editor.insert("A5");
    nb.request_close(nb.session.active)?;
    let copy = nb.collect_current()?;
    assert_eq!(fs::read(&path).unwrap(), bytes);
    bytes[8192] = 0xA5;
    let file = files::asset_dir(&d.0, &copy)?
        .read_dir()
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::read(file).unwrap(), bytes);
    Ok(())
}

#[test]
fn dropped_binary_choices_and_external_close_dialog() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    let path = d.0.join("sample.bin");
    let bytes: Vec<_> = (0..8247).map(|i| (i % 256) as u8).collect();
    fs::write(&path, &bytes).unwrap();
    ctx.input.pointer = Some((605., 24.));
    ctx.input.dropped = vec![path.clone()];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(matches!(nb.panel, Some(Panel::OpenAs(_))));
    snapshot(&target, "open-as.png");
    click(&mut ctx, &mut target, &mut nb, 540., 403.);
    assert!(nb.chrome.hex_grid);
    assert_eq!(nb.page().unwrap().mode, Some(OpenMode::Hex(0)));
    snapshot(&target, "hex.png");
    click(&mut ctx, &mut target, &mut nb, 415., 126.);
    snapshot(&target, "hex-edit.png");
    assert!(!nb.chrome.hex_grid);
    assert_ne!(nb.editor.position().0, nb.editor.position().1);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    assert!(nb.panel.is_none());
    assert_eq!(nb.session.pages.len(), 1);
    assert_eq!(nb.notes.len(), 1);
    nb.open_as(path.clone(), OpenMode::Hex(0))?;
    nb.select_hex_byte(0)?;
    nb.editor.insert("FF");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    assert!(matches!(nb.panel, Some(Panel::Close)));
    snapshot(&target, "collect-binary.png");
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert!(nb.panel.is_none());
    assert_eq!(nb.session.pages.len(), 2);
    let txt = d.0.join("示例.txt");
    fs::write(&txt, "最初的内容").unwrap();
    ctx.input.pointer = Some((604., 22.));
    ctx.input.dropped = vec![txt.clone()];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.editor.text(), "最初的内容");
    ctx.input.pointer = None;
    nb.editor.insert("这里有草稿");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    snapshot(&target, "collect-dirty.png");
    assert!(matches!(nb.panel, Some(Panel::Close)));
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert_eq!(fs::read_to_string(&txt).unwrap(), "最初的内容");
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-s");
    assert!(fs::read_to_string(&txt).unwrap().contains("这里有草稿"));
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    snapshot(&target, "collect-text.png");
    assert!(matches!(nb.panel, Some(Panel::Close)));
    let count = nb.notes.len();
    click(&mut ctx, &mut target, &mut nb, 516., 401.);
    assert!(nb.panel.is_none());
    assert_eq!(nb.session.pages.len(), 2);
    assert_eq!(nb.notes.len(), count + 1);
    assert_eq!(nb.page().unwrap().mode, Some(OpenMode::Hex(0)));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-w");
    click(&mut ctx, &mut target, &mut nb, 501., 380.);
    assert!(nb.panel.is_none());
    assert_eq!(nb.session.pages.len(), 1);
    assert_eq!(nb.notes.len(), count + 1);
    let mut expected = bytes;
    expected[0] = 0xff;
    assert_eq!(fs::read(path).unwrap(), expected);
    Ok(())
}

#[test]
fn queued_drops_cancel_one_and_protect_binary_preview() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let first = d.0.join("a.exe");
    let second = d.0.join("unknown");
    let third = d.0.join("第二篇.md");
    for p in [&first, &second] {
        fs::write(p, b"\0\0\x01\xff").unwrap();
    }
    fs::write(&third, "# 文字").unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(true));
    let mut target = cpui::Offscreen::with_fonts(840., 560., 1.5, &fonts().font_set()).unwrap();
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    ctx.input.pointer = Some((600., 24.));
    ctx.input.dropped = vec![first.clone(), second.clone(), third.clone()];
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert!(matches!(&nb.panel,Some(Panel::OpenAs(p)) if p.ends_with("a.exe")));
    shortcut(&mut ctx, &mut target, &mut nb, "escape");
    assert!(matches!(&nb.panel,Some(Panel::OpenAs(p)) if p.ends_with("unknown")));
    snapshot(&target, "binary-dark.png");
    nb.panel = None;
    nb.open_as(second.clone(), OpenMode::Text)?;
    assert!(nb.readonly);
    assert!(nb.page().unwrap().file.as_ref().unwrap().is_preview());
    nb.save()?;
    assert_eq!(fs::read(&second).unwrap(), b"\0\0\x01\xff");
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    assert_eq!(nb.session.pages.len(), 3);
    assert_eq!(nb.editor.text(), "# 文字");
    nb.activate(1)?;
    nb.change_view(OpenMode::Hex(0))?;
    ctx.input.pointer = None;
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    snapshot(&target, "hex-narrow.png");
    Ok(())
}

#[test]
fn missing_title_refocuses_without_losing_labels_or_creating_a_note() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 245., 26.);
    click(&mut ctx, &mut target, &mut nb, 425., 433.);
    let paths = "test 1/test2;test3";
    ctx.input.text.push_str(paths);
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.labels, paths);
    click(&mut ctx, &mut target, &mut nb, 733., 474.);
    assert!(matches!(nb.panel, Some(Panel::New)));
    assert_eq!(nb.store.notes()?.len(), 1);
    snapshot(&target, "title-required.png");
    ctx.input.text.push_str("英语学习");
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.title, "英语学习");
    assert_eq!(nb.labels, paths);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert!(nb.panel.is_none());
    let n = nb.note.as_ref().unwrap();
    assert_eq!(n.title, "英语学习");
    assert_eq!(n.tags, ["test 1/test2", "test3"]);
    assert!(nb.tags.iter().any(|t| t.path == "test3" && t.depth == 0));
    assert!(
        nb.tags
            .iter()
            .any(|t| t.path == "test 1/test2" && t.depth == 1)
    );
    let id = n.id.clone();
    snapshot(&target, "root-tags.png");
    click(&mut ctx, &mut target, &mut nb, 351., 62.);
    assert!(matches!(nb.panel, Some(Panel::Properties)));
    nb.title = "   ".into();
    nb.labels = "test 1/test2;test 1/test3".into();
    click(&mut ctx, &mut target, &mut nb, 465., 433.);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert!(matches!(nb.panel, Some(Panel::Properties)));
    assert_eq!(nb.store.load(&id)?.title, "英语学习");
    assert_eq!(nb.labels, "test 1/test2;test 1/test3");
    ctx.input.text.push_str("同级标签");
    ctx.frame(&mut target, &mut nb);
    assert_eq!(nb.title.trim(), "同级标签");
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert!(nb.panel.is_none());
    nb.save()?;
    let saved = nb.store.load(&id)?;
    assert_eq!(saved.title, "同级标签");
    assert_eq!(saved.tags, ["test 1/test2", "test 1/test3"]);
    assert_eq!(nb.store.notes()?.len(), 2);
    assert_eq!(
        nb.tags.iter().find(|t| t.path == "test 1").unwrap().count,
        1
    );
    Ok(())
}

#[test]
fn create_sibling_tags_from_sidebar_in_one_step() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(crate::winc::theme(false));
    for _ in 0..3 {
        ctx.frame(&mut target, &mut nb);
    }
    click(&mut ctx, &mut target, &mut nb, 250., 62.);
    assert!(matches!(nb.panel, Some(Panel::AddTag)));
    ctx.input.text.push_str("test 1/test2;test 1/test3");
    ctx.frame(&mut target, &mut nb);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert!(nb.panel.is_none());
    assert!(
        matches!(&nb.scope, Scope::Branch{paths,..} if paths == &["test 1/test2", "test 1/test3"])
    );
    assert_eq!(
        nb.tags
            .iter()
            .filter(|t| t.path.starts_with("test 1/") && t.depth == 1)
            .count(),
        2
    );
    assert!(
        !nb.tags
            .iter()
            .any(|t| t.path == "test3" || t.path.contains(';'))
    );
    shortcut(&mut ctx, &mut target, &mut nb, "ctrl-n");
    assert_eq!(nb.labels, "test 1/test2; test 1/test3");
    ctx.input.text.push_str("英语学习");
    ctx.frame(&mut target, &mut nb);
    shortcut(&mut ctx, &mut target, &mut nb, "enter");
    assert_eq!(
        nb.note.as_ref().unwrap().tags,
        ["test 1/test2", "test 1/test3"]
    );
    snapshot(&target, "sibling-tags.png");
    click(&mut ctx, &mut target, &mut nb, 275., 26.);
    assert!(matches!(nb.panel, Some(Panel::Menu)));
    snapshot(&target, "simple-menu.png");
    Ok(())
}

#[test]
fn tag_lists_keep_old_literal_separators_and_roll_back_invalid_batches() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    assert_eq!(
        tag_input::parse("a/b; c 3； ， d/e, f ;"),
        ["a/b", "c 3", "d/e", "f"]
    );
    let old = vec![r"老;标签/名；称".to_owned(), r"旧\分类".to_owned()];
    let id = nb.store.create("旧标题", "原文", &old)?;
    nb.open_note(id.clone(), false)?;
    let ids = nb.store.create_tags(&old)?;
    let mut labels = tag_input::format(&old);
    labels.push_str(";新增");
    nb.labels = labels;
    nb.title = "新标题".into();
    nb.metadata(false)?;
    nb.save()?;
    assert_eq!(
        nb.store.load(&id)?.tags,
        [old[0].as_str(), old[1].as_str(), "新增"]
    );
    assert_eq!(nb.store.create_tags(&old)?, ids);
    assert!(
        nb.store
            .create_tags(&tag_input::parse("先建/子项;无效//标签"))
            .is_err()
    );
    assert!(
        !nb.store
            .tags()?
            .iter()
            .any(|t| t.path == "先建" || t.path == "无效")
    );
    Ok(())
}

#[test]
fn unmodified_non_text_files_close_without_importing() -> R {
    let d = Sandbox::new();
    let mut nb = d.open();
    let path = d.0.join("图.png");
    fs::write(&path, b"\0\0\xff").unwrap();
    for mode in [OpenMode::Image, OpenMode::Text, OpenMode::Hex(0)] {
        nb.open_as(path.clone(), mode)?;
        nb.request_close(nb.session.active)?;
        assert!(nb.panel.is_none());
        assert_eq!(nb.session.pages.len(), 1);
        assert_eq!(nb.store.notes()?.len(), 1);
    }
    assert!(!d.0.join("assets").exists());
    Ok(())
}

mod batch_export;
mod disk;
mod find;
mod selection;
