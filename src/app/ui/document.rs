use super::*;

fn app_icon(dark: bool) -> &'static cpui::Bitmap {
    use std::sync::LazyLock;
    static LIGHT: LazyLock<cpui::Bitmap> = LazyLock::new(|| {
        cpui::Bitmap::from_png(include_bytes!(concat!(env!("OUT_DIR"), "/wnote-light.png")))
            .expect("embedded WNote light icon")
    });
    static DARK: LazyLock<cpui::Bitmap> = LazyLock::new(|| {
        cpui::Bitmap::from_png(include_bytes!(concat!(env!("OUT_DIR"), "/wnote-dark.png")))
            .expect("embedded WNote dark icon")
    });
    if dark { &DARK } else { &LIGHT }
}

#[derive(Clone, Copy)]
pub(super) enum Format {
    Undo,
    Redo,
    H1,
    H2,
    Bold,
    Italic,
    Code,
    List,
    Task,
}
use Format::*;
pub(super) const FORMATS: &[(I, &str, &str, Format)] = &[
    (I::Undo, "撤销", "Ctrl+Z", Undo),
    (I::Redo, "重做", "Ctrl+Y", Redo),
    (I::Heading1, "一级标题", "#", H1),
    (I::Heading2, "二级标题", "##", H2),
    (I::Bold, "加粗", "Ctrl+B", Bold),
    (I::Italic, "斜体", "Ctrl+I", Italic),
    (I::Code, "行内代码", "", Code),
    (I::List, "项目列表", "", List),
    (I::Checklist, "任务列表", "", Task),
];

impl Notebook {
    pub(super) fn track_visit(&mut self) {
        let Some(page) = self.session.pages.get(self.session.active) else {
            return;
        };
        let c = &mut self.chrome;
        if c.visits.get(c.cursor) == Some(&page.id) {
            return;
        }
        c.visits.truncate(c.cursor + 1);
        c.visits.push(page.id.clone());
        if c.visits.len() > 128 {
            c.visits.remove(0);
        }
        c.cursor = c.visits.len() - 1;
    }
    fn history_target(&self, back: bool) -> Option<usize> {
        let c = &self.chrome;
        let mut i = c.cursor;
        while let Some(step) = if back {
            i.checked_sub(1)
        } else {
            i.checked_add(1)
        } {
            let id = c.visits.get(step)?;
            if self.page().is_none_or(|p| p.id != *id)
                && (self.session.pages.iter().any(|p| p.id == *id)
                    || self.notes.iter().any(|n| n.id == *id && !n.deleted))
            {
                return Some(step);
            }
            i = step;
        }
        None
    }
    pub(super) fn navigate(&mut self, back: bool) -> R {
        if let Some(i) = self.history_target(back) {
            let id = self.chrome.visits[i].clone();
            if let Some(j) = self.session.pages.iter().position(|p| p.id == id) {
                self.activate(j)?;
            } else {
                self.open_note(id, false)?;
            }
            self.chrome.cursor = i;
        }
        Ok(())
    }
    pub(in crate::app) fn move_tab(&mut self, from: usize, to: usize) -> R {
        if from == to || from.max(to) >= self.session.pages.len() {
            return Ok(());
        }
        self.before_switch()?;
        let active = self.session.pages[self.session.active].id.clone();
        let tab = self.session.pages.remove(from);
        self.session.pages.insert(to, tab);
        self.session.active = self
            .session
            .pages
            .iter()
            .position(|p| p.id == active)
            .unwrap();
        self.session_write()
    }
    fn strip(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>, width: f32) {
        use tabs::Intent::*;
        let models: Vec<_> = self
            .session
            .pages
            .iter()
            .enumerate()
            .map(|(i, p)| tabs::Tab {
                title: &p.title,
                hint: p.path.as_ref().and_then(|p| p.to_str()).unwrap_or(&p.title),
                dirty: if i == self.session.active {
                    self.dirty()
                } else {
                    p.draft.is_some() || self.notes.iter().any(|n| n.id == p.id && n.dirty)
                },
                icon: if matches!(p.mode, Some(OpenMode::Hex(_))) {
                    I::Braces
                } else if p.mode == Some(OpenMode::Image) {
                    I::Image
                } else if p.path.as_ref().is_none_or(|path| {
                    path.extension()
                        .is_some_and(|s| s.eq_ignore_ascii_case("md"))
                }) {
                    I::Hash
                } else {
                    I::FileText
                },
            })
            .collect();
        let bar = tabs::Bar {
            width,
            tabs: &models,
            active: self.session.active,
            collapsed: self.session.workspace.hidden,
            back: self.history_target(true).is_some(),
            forward: self.history_target(false).is_some(),
        };
        if let Some(i) = self.chrome.strip.show(ui, bar) {
            match i {
                Activate(index) => *action = Some(Action::Tab(index)),
                Close(index) => *action = Some(Action::Close(index)),
                Context(index) => self.panel = Some(Panel::TabActions(index)),
                Move(from, to) => *action = Some(Action::Move(from, to)),
                New => *action = Some(Action::Scratch),
                List => self.panel = Some(Panel::Switcher),
                Back => *action = Some(Action::Navigate(true)),
                Forward => *action = Some(Action::Navigate(false)),
                ExpandSidebar => self.toggle_sidebar(),
                Menu => self.panel = Some(Panel::Menu),
            }
        }
    }
    pub(super) fn format_command(&mut self, cmd: Format) {
        if self.readonly || self.editor.composing() {
            return;
        }
        match cmd {
            Undo => self.editor.undo(),
            Redo => self.editor.redo(),
            H1 => self.editor.set_heading(1),
            H2 => self.editor.set_heading(2),
            Bold => self.editor.format(Mark::Strong),
            Italic => self.editor.format(Mark::Emphasis),
            Code => self.editor.format(Mark::Code),
            List => self.editor.toggle_line_prefix("- "),
            Task => self.editor.toggle_line_prefix("- [ ] "),
        }
        self.editor.focus();
    }
    fn toolbar(&mut self, ui: &mut Ui<'_>, width: f32) -> R {
        ui.row()
            .w_fill()
            .h(SIDEBAR_HEADER)
            .px(10)
            .gap(3)
            .items_center()
            .children(|ui| {
                if self.page().is_some_and(|p| p.path.is_some()) {
                    self.external_bar(ui, width)?;
                } else {
                    self.note_bar(ui, width)?;
                }
                if self.supports_outline() {
                    let open = self.session.workspace.outline_open;
                    let tip = if open {
                        "收起文档大纲"
                    } else {
                        "展开文档大纲"
                    };
                    if glyph_button(ui, I::ListTree, tip, open, BUTTON_SMALL).clicked() {
                        self.session.workspace.outline_open = !open;
                        ui.request_repaint();
                    }
                }
                Ok(())
            })
    }

    pub(in crate::app) fn supports_outline(&self) -> bool {
        !self.missing
            && self
                .page()
                .is_some_and(|p| p.path.is_none() || p.mode == Some(OpenMode::Text))
    }

    fn note_bar(&mut self, ui: &mut Ui<'_>, width: f32) -> R {
        let t = colors(ui);
        if let Some(n) = &self.note {
            let deleted = n.deleted;
            let label = if deleted {
                "回收站".to_owned()
            } else if n.tags.is_empty() {
                "添加标签".to_owned()
            } else {
                n.tags.join("    ·    ")
            };
            let (_, r) = ui
                .row()
                .w_fill()
                .h(BUTTON_SMALL)
                .items_center()
                .rounded(RADIUS_ROW)
                .px(6)
                .gap(7)
                .hover(move |s| s.bg(t.hover))
                .children_with_response(|ui| {
                    ui.glyph(if deleted { I::Trash } else { I::Tag }, 14., t.muted);
                    ui.text(&label)
                        .w_fill()
                        .truncate()
                        .text_size(UI_FONT_SMALL)
                        .text_color(t.muted);
                });
            if r.clicked() {
                if deleted {
                    self.trash(&n.id.clone(), true)?;
                } else {
                    self.properties();
                }
            }
            ui.tooltip(
                &r,
                if deleted {
                    "还原笔记"
                } else {
                    "编辑标题与多层标签"
                },
            );
        } else {
            ui.spacer();
        }
        if !self.readonly {
            for &(i, s, tip, cmd) in FORMATS {
                if width
                    < match cmd {
                        H1 | List => 730.,
                        H2 | Italic | Code => 615.,
                        _ => 520.,
                    }
                {
                    continue;
                }
                if matches!(cmd, H1) || (width < 730. && matches!(cmd, H2)) {
                    divider(ui);
                }
                if icon(ui, i, &format!("{s}  {tip}")) {
                    self.format_command(cmd);
                }
            }
            if width < 730. && icon(ui, I::More, "Markdown 格式") {
                self.panel = Some(Panel::Format);
            }
            if self.note.is_some() && icon(ui, I::Paperclip, "插入本地图片或附件") {
                ui.show_file_dialog("attach", FileDialog::open_files());
            }
            divider(ui);
        }
        self.find_button(ui);
        let source = self.page().is_some_and(|p| p.view.source);
        if glyph_button(
            ui,
            if source { I::Eye } else { I::Markdown },
            if source {
                "切换到即时渲染  Ctrl+E"
            } else {
                "切换到源码  Ctrl+E"
            },
            source,
            BUTTON_SMALL,
        )
        .clicked()
        {
            self.toggle_source();
        }
        if !self.readonly && icon(ui, I::Save, "保存  Ctrl+S") {
            self.chrome.save_requested = true;
        }
        Ok(())
    }

    pub(super) fn find_button(&mut self, ui: &mut Ui<'_>) {
        if self.supports_outline()
            && glyph_button(
                ui,
                I::Search,
                "在文中查找  Ctrl+F",
                self.chrome.find.open,
                BUTTON_SMALL,
            )
            .clicked()
        {
            self.open_find();
        }
    }

    fn editor_area(&mut self, ui: &mut Ui<'_>, width: f32) -> cpui::Rect {
        let id = &self.session.pages[self.session.active].id;
        let modal = self.panel.is_some();
        if !self.session.workspace.outline_open || !self.supports_outline() {
            return ui.key(id, |ui| self.editor.show(ui, modal));
        }

        // Keep the toolbar full-width. Only the editor accepts drops as inline attachments.
        let mut area = cpui::Rect::default();
        let mut preferred = self.session.workspace.outline_width;
        ui.resizable(&mut preferred)
            .size_second()
            .min(152)
            .max((width * 0.34).clamp(152., 360.))
            .min_rest(290)
            .first(|ui| {
                area = ui.key(id, |ui| self.editor.show(ui, modal));
            })
            .second(|ui| {
                ui.column()
                    .fill()
                    .px(SIDEBAR_GAP)
                    .children(|ui| self.document_outline(ui));
            });
        self.session.workspace.outline_width = preferred;
        area
    }

    pub(super) fn workspace_body(
        &mut self,
        ui: &mut Ui<'_>,
        action: &mut Option<Action>,
        width: f32,
    ) -> R {
        let t = colors(ui);
        ui.column()
            .fill()
            .rounded(RADIUS_ISLAND)
            .bg(t.card)
            .pb(ISLAND_MARGIN)
            .children(|ui| {
                self.strip(ui, action, width);
                if self.page().is_none() {
                    ui.column().fill().gap(14).center().children(|ui| {
                        let icon = app_icon(ui.theme().is_dark());
                        ui.image(icon).size(48., 48.).alt("WNote");
                        ui.text("WNote")
                            .text_color(t.text)
                            .text_size(21)
                            .font_semibold();
                        caption(ui, "选择笔记，或将本地文件拖到标签栏");
                        if button(ui, "新建笔记", I::Plus, true) {
                            self.compose();
                        }
                    });
                } else {
                    self.toolbar(ui, width)?;
                    if self.chrome.find.open && self.supports_outline() {
                        self.find_bar(ui, width);
                    }
                    if self.chrome.hex_grid {
                        self.hex_table(ui, width)?;
                        if !ui.dropped_files().is_empty() && self.panel.is_none() {
                            *action = Some(Action::Files(ui.dropped_files().to_vec(), false));
                        }
                        return Ok(());
                    }
                    let area = self.editor_area(ui, width);
                    if self.panel.is_none() {
                        if !ui.dropped_files().is_empty() {
                            let insert = platform::dropped_on_editor(ui, area);
                            *action = Some(Action::Files(ui.dropped_files().to_vec(), insert));
                        }
                        if self.editor.take_paste() {
                            self.paste(ui)?;
                        }
                        if self.editor.take_context().is_some() {
                            self.panel = Some(Panel::Context);
                        }
                        if let Some(href) = self.editor.take_link() {
                            if href.split_once("://").is_some_and(|(scheme, _)| {
                                scheme.eq_ignore_ascii_case("https")
                                    || scheme.eq_ignore_ascii_case("http")
                            }) {
                                self.panel = Some(Panel::WebLink(href));
                            } else if self.note.is_some()
                                && href
                                    .strip_prefix("./")
                                    .unwrap_or(&href)
                                    .starts_with("assets/")
                            {
                                reveal(&files::asset_path(&self.root, &href)?)?;
                            } else {
                                self.panel = Some(Panel::Info("链接地址".into(), href));
                            }
                        }
                    }
                }
                if action.is_none() && !ui.dropped_files().is_empty() && self.panel.is_none() {
                    *action = Some(Action::Files(ui.dropped_files().to_vec(), false));
                }
                Ok(())
            })
    }
    pub(super) fn status(&mut self, ui: &mut Ui<'_>) {
        let t = colors(ui);
        ui.row()
            .w_fill()
            .h(STATUS_HEIGHT)
            .px(8)
            .gap(9)
            .items_center()
            .children(|ui| {
                if let Some(p) = self.page() {
                    ui.glyph(
                        if p.path.is_some() {
                            I::FileText
                        } else {
                            I::Hash
                        },
                        13.,
                        t.muted,
                    );
                    ui.text(&p.title)
                        .text_size(UI_FONT_SMALL)
                        .text_color(t.muted)
                        .truncate()
                        .w_fill();
                } else {
                    caption(ui, "WNote");
                    ui.spacer();
                }
                if let Some(p) = self.page().filter(|p| p.path.is_none())
                    && let Some(n) = self.notes.iter().find(|n| n.id == p.id)
                {
                    let action = if n.unavailable {
                        Some(("找回文件", Panel::Recover(n.id.clone())))
                    } else if n.conflict {
                        Some(("处理冲突", Panel::Conflict(n.id.clone())))
                    } else {
                        None
                    };
                    if let Some((text, panel)) = action
                        && button(ui, text, I::Copy, false)
                    {
                        self.panel = Some(panel);
                    }
                }
                let status = if self.save_failed {
                    if button(ui, "自动保存暂停", I::Save, false) {
                        self.panel = Some(Panel::Rescue(
                            "请检查磁盘空间和目录写入权限，或将正文另存到其他位置。".into(),
                        ));
                    }
                    ""
                } else if let Some((_, s)) = self.toast.as_ref().filter(|(t, s)| {
                    t.elapsed() < Duration::from_secs(3) && !(s == "已保存" && self.dirty())
                }) {
                    ui.request_repaint_after(Duration::from_secs(1));
                    s.as_str()
                } else if self.directory.checking {
                    "正在检查目录"
                } else if self.page().is_none() {
                    "就绪"
                } else if self.readonly {
                    "只读"
                } else if self.page().is_some_and(|p| p.scratch) {
                    "临时页 · 保存到未分类"
                } else if self.editor.dirty() {
                    "正在编辑"
                } else if self.dirty() {
                    "草稿已保留"
                } else if self.note.is_none() {
                    "外部文件"
                } else {
                    "已保存到本机"
                };
                caption(ui, status);
                if let Some(p) = self.page() {
                    divider(ui);
                    if let Some(f) = p.file.as_ref().filter(|f| f.is_hex()) {
                        let within = if self.chrome.hex_grid {
                            0
                        } else {
                            let (anchor, head, _) = self.editor.position();
                            self.editor
                                .text()
                                .bytes()
                                .take(anchor.min(head))
                                .filter(|b| b.is_ascii_hexdigit())
                                .count() as u64
                                / 2
                        };
                        caption(
                            ui,
                            &format!(
                                "0x{:08X}",
                                f.page() * files::External::HEX_PAGE_BYTES + within
                            ),
                        );
                        caption(ui, &format!("{} 字节", f.size()));
                        caption(
                            ui,
                            if self.chrome.hex_grid {
                                "十六进制"
                            } else {
                                "十六进制 · 等长编辑"
                            },
                        );
                        return;
                    }
                    let (line, col) = self.editor.caret_line_col();
                    if p.mode != Some(OpenMode::Image) {
                        caption(ui, &format!("行 {line}，列 {col}"));
                    }
                    if let Some(f) = &p.file {
                        caption(ui, f.encoding());
                    } else if p.path.is_none() {
                        caption(ui, "UTF-8");
                    }
                    caption(
                        ui,
                        if p.mode == Some(OpenMode::Image) {
                            "图片预览"
                        } else if p.file.as_ref().is_some_and(|f| f.is_preview()) {
                            "文本预览 · 最多 64 KiB"
                        } else if !p.can_render_markdown() {
                            "文本"
                        } else if p.view.source {
                            "Markdown 源码"
                        } else {
                            "Markdown"
                        },
                    );
                    divider(ui);
                    if icon(ui, I::Minus, "缩小字号") {
                        self.session.zoom = self.session.zoom.saturating_sub(1).max(12);
                    }
                    caption(ui, &format!("{} px", self.session.zoom));
                    if icon(ui, I::Plus, "放大字号") {
                        self.session.zoom = (self.session.zoom + 1).min(28);
                    }
                    self.editor.set_font_size(self.session.zoom as f32);
                }
            });
    }
}
