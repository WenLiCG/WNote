use super::*;
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let root = env::temp_dir().join(format!("qinote-qa-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    fn open(&self) -> Notebook {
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
    let ed = &mut nb.editor;
    ed.ime.set_marked(&mut ed.engine, None, "zhongwen", None);
    assert!(nb.flush().is_err());
    assert!(!nb.store.load(&id)?.body.contains("zhongwen"));
    let ed = &mut nb.editor;
    ed.ime.commit(&mut ed.engine, None, "中文", ed.typing);
    nb.flush()?;
    let text = nb.store.load(&id)?.body;
    assert!(text.contains("中文") && !text.contains("zhongwen"));
    Ok(())
}
fn snapshot(target: &cpui::Offscreen, name: &str) {
    let Some(dir) = env::var_os("QINOTE_QA") else {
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
fn offscreen_app() {
    let d = Sandbox::new();
    let mut nb = d.open();
    let mut target = cpui::Offscreen::with_fonts(1160., 780., 1., &fonts().font_set()).unwrap();
    let mut ctx = cpui::Context::new(cpui::Theme::light());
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
    let mut ctx = cpui::Context::new(cpui::Theme::light());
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
            ctx.input.text.push_str("字");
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
        assert!(nb.editor.scroll_y > 0.);
        let moved = nb.editor.scroll_y;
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
            ctx.input.text.push_str("字");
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
    let mut ctx = cpui::Context::new(cpui::Theme::light());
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
    ctx.input.pointer = Some((325., 23.));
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
    ctx.input.pointer = Some((100., 397.));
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
    let mut ctx = cpui::Context::new(cpui::Theme::light());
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
    let mut ctx = cpui::Context::new(cpui::Theme::light());
    nb.panel = Some(Panel::Menu);
    ctx.input.pointer = Some((582., 526.));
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
