use super::*;
use antheia_engine::Mark;
use cpui::{Color, FileDialog, IconName as I, Key, KeyCode, Place, Response, Sizing, Ui};
use std::process::Command;

fn c(hex: u32) -> Color {
    Color::hex(hex)
}
fn pine() -> Color {
    c(0x146c58)
}
fn ink() -> Color {
    c(0x263936)
}
fn fog() -> Color {
    c(0x667975)
}
fn paper() -> Color {
    c(0xffffff)
}
fn wash() -> Color {
    c(0xf4f7f6)
}
fn edge() -> Color {
    c(0xe0e8e5)
}
fn mint() -> Color {
    c(0xd9eee6)
}
fn line(ui: &mut Ui<'_>) {
    ui.row().h(1).w_fill().bg(edge()).children(|_| {});
}
fn divider(ui: &mut Ui<'_>) {
    ui.column().w(1).h(16).bg(edge()).children(|_| {});
}
fn icon(ui: &mut Ui<'_>, i: I, tip: &str) -> bool {
    let (_, r) = ui
        .row()
        .size(28, 28)
        .rounded(6)
        .center()
        .hover(|s| s.bg(edge()))
        .children_with_response(|ui| ui.glyph(i, 16., ink()));
    ui.tooltip(&r, tip);
    r.clicked()
}
fn button(ui: &mut Ui<'_>, label: &str, i: I, accent: bool) -> bool {
    let (_, r) = ui
        .row()
        .h(32)
        .px(12)
        .gap(6)
        .rounded(7)
        .items_center()
        .bg(if accent { pine() } else { wash() })
        .hover(move |s| s.bg(if accent { c(0x115743) } else { edge() }))
        .children_with_response(|ui| {
            let fg = if accent { paper() } else { ink() };
            ui.glyph(i, 15., fg);
            ui.text(label).text_size(13).text_color(fg);
        });
    r.clicked()
}
fn item(ui: &mut Ui<'_>, name: &str, i: I, selected: bool, hint: &str) -> Response {
    let fg = if selected { pine() } else { ink() };
    let (_, r) = ui
        .row()
        .w_fill()
        .h(32)
        .px(10)
        .gap(10)
        .items_center()
        .rounded(6)
        .when(selected, |s| s.bg(mint()))
        .hover(move |s| s.bg(if selected { mint() } else { edge() }))
        .children_with_response(|ui| {
            ui.glyph(i, 16., fg);
            ui.text(name)
                .text_size(13)
                .text_color(fg)
                .w_fill()
                .truncate();
            if !hint.is_empty() {
                ui.text(hint).text_size(12).text_color(fog());
            }
        });
    r
}
fn caption(ui: &mut Ui<'_>, s: &str) {
    ui.text(s).text_size(12).text_color(fog()).truncate();
}
fn reveal(path: &Path) -> R {
    Command::new("explorer.exe")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
enum Action {
    Open(String, bool),
    Tab(usize),
    Close(usize),
    Assign(String, String),
    Files(Vec<PathBuf>, bool),
}

impl Notebook {
    fn perform(&mut self, a: Action) -> R {
        match a {
            Action::Open(id, extra) => self.open_note(id, extra),
            Action::Tab(i) => self.activate(i),
            Action::Close(i) => self.request_close(i),
            Action::Assign(id, p) => self.add_to(&id, &p),
            Action::Files(paths, insert) => {
                self.ready()?;
                for p in paths {
                    if insert {
                        if self.readonly || self.note.is_none() {
                            return Err("请打开一篇可编辑的库内笔记后再插入附件。".into());
                        }
                        let link = files::attach(&self.root, &p)?;
                        self.editor.insert(&format!("\n{link}\n"));
                        self.editor.focus();
                    } else {
                        self.external(p)?;
                    }
                }
                Ok(())
            }
        }
    }
    fn compose(&mut self) {
        self.title.clear();
        self.labels = match &self.scope {
            Scope::Branch { paths, .. } => paths.join("，"),
            _ => String::new(),
        };
        self.panel = Some(Panel::New);
    }
    fn properties(&mut self) {
        if let Some(n) = &self.note
            && !n.deleted
        {
            self.title = n.title.clone();
            self.labels = n.tags.join("，");
            self.panel = Some(Panel::Properties);
        }
    }
    fn sidebar(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) {
        let h = ui.window_size().1;
        ui.column()
            .w(256)
            .h_fill()
            .bg(wash())
            .px(12)
            .py(12)
            .gap(4)
            .children(|ui| {
                ui.row()
                    .h(42)
                    .w_fill()
                    .px(4)
                    .items_center()
                    .gap(9)
                    .children(|ui| {
                        ui.row()
                            .size(30, 30)
                            .center()
                            .bg(pine())
                            .rounded(8)
                            .children(|ui| ui.glyph(I::Leaf, 19., paper()));
                        ui.text("栖页")
                            .text_color(ink())
                            .text_size(19)
                            .font_semibold();
                        ui.spacer();
                        if button(ui, "新建", I::Plus, true) {
                            self.compose();
                        }
                    });
                ui.row().w_fill().h(48).items_center().children(|ui| {
                    let old = self.query.clone();
                    ui.text_input(&mut self.query)
                        .placeholder("搜索标题和正文")
                        .w_fill();
                    if self.query != old {
                        if self.editor.dirty()
                            && let Err(e) = self.flush()
                        {
                            self.fail(e);
                        }
                        self.search.find(&self.query);
                    }
                    if !self.query.is_empty() && icon(ui, I::Close, "清除搜索") {
                        self.query.clear();
                        self.search.find("");
                    }
                });
                let live = self.notes.iter().filter(|n| !n.deleted);
                for (s, i, label, num) in [
                    (Scope::All, I::Layers, "全部笔记", live.clone().count()),
                    (
                        Scope::Empty,
                        I::Inbox,
                        "未分类",
                        live.clone().filter(|n| n.tags.is_empty()).count(),
                    ),
                    (
                        Scope::Drafts,
                        I::Edit,
                        "草稿",
                        live.filter(|n| n.dirty).count(),
                    ),
                ] {
                    if item(ui, label, i, self.scope == s, &num.to_string()).clicked() {
                        self.scope = s;
                    }
                }
                ui.row().w_fill().h(36).px(6).items_center().children(|ui| {
                    caption(ui, "标签");
                    ui.spacer();
                    if icon(ui, I::Plus, "新建多层标签") {
                        self.title.clear();
                        self.panel = Some(Panel::AddTag);
                    }
                });
                let mut hidden = None;
                let visible: Vec<usize> = self
                    .tags
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| {
                        if hidden.is_some_and(|d| t.depth > d) {
                            return None;
                        }
                        hidden = self.session.collapsed.contains(&t.id).then_some(t.depth);
                        Some(i)
                    })
                    .collect();
                let tree_h = (h * 0.27).min((visible.len().max(2) as f32 * 32.).max(74.));
                ui.list(visible.len())
                    .row_height(32)
                    .h(tree_h)
                    .show(|ui, j| {
                        let i = visible[j];
                        let t = &self.tags[i];
                        let is_parent = self.tags.get(i + 1).is_some_and(|n| n.depth > t.depth);
                        let closed = self.session.collapsed.contains(&t.id);
                        let on = matches!(&self.scope,Scope::Branch{paths,..} if paths.contains(&t.path));
                        let (_, r) = ui
                            .row()
                            .w_fill()
                            .h(31)
                            .px(8)
                            .gap(4)
                            .items_center()
                            .rounded(6)
                            .when(on, |s| s.bg(mint()))
                            .hover(move |s| s.bg(if on { mint() } else { edge() }))
                            .children_with_response(|ui| {
                                if t.depth > 0 {
                                    ui.row().w(t.depth.min(6) as f32 * 14.).children(|_| {});
                                }
                                if is_parent {
                                    if icon(
                                        ui,
                                        if closed {
                                            I::ChevronRight
                                        } else {
                                            I::ChevronDown
                                        },
                                        "展开或折叠",
                                    ) {
                                        if closed {
                                            self.session.collapsed.remove(&t.id);
                                        } else {
                                            self.session.collapsed.insert(t.id.clone());
                                        }
                                    }
                                } else {
                                    ui.row()
                                        .size(28, 28)
                                        .center()
                                        .children(|ui| ui.glyph(I::Hash, 15., pine()));
                                }
                                ui.text(&t.name)
                                    .text_size(13)
                                    .text_color(if on { pine() } else { ink() })
                                    .w_fill()
                                    .truncate();
                                caption(ui, &t.count.to_string());
                            });
                        if r.clicked() {
                            self.scope.choose(&t.path,ui.input().command);
                        }
                        if r.secondary_clicked() {
                            self.panel = Some(Panel::Tag(t.id.clone()));
                        }
                        if let Some(note) = ui.drop_target::<String>(&r).drop() {
                            *action = Some(Action::Assign(note, t.path.clone()));
                        }
                        ui.tooltip(&r, format!("{}    Ctrl + 单击多选", t.path));
                    });
                line(ui);
                let filtered: Vec<_> = self
                    .notes
                    .iter()
                    .filter(|n| {
                        self.scope.includes(n)
                            && if self.scope == Scope::Trash {
                                n.title.contains(self.query.trim())
                            } else {
                                self.search
                                    .hits
                                    .as_ref()
                                    .is_none_or(|hits| hits.contains(&n.id))
                            }
                    })
                    .collect();
                ui.row().h(34).px(8).w_fill().items_center().children(|ui| {
                    let joined;
                    let name = match &mut self.scope {
                        Scope::Branch{paths,any} => {
                            if paths.len()>1 {
                                if icon(ui,I::Filter,"切换同时满足或命中任一"){*any=!*any;}
                                joined=format!("{} · {}",if *any{"任一"}else{"全部"},paths.join("，"));
                            }else{joined=paths.join("，");}
                            joined.as_str()
                        },
                        Scope::Trash => "回收站",
                        Scope::Empty => "未分类",
                        Scope::Drafts => "草稿",
                        Scope::All => "最近编辑",
                    };
                    ui.text(name)
                        .text_size(12)
                        .text_color(fog())
                        .w_fill()
                        .truncate();
                    caption(ui, &format!("{} 篇", filtered.len()));
                });
                if filtered.is_empty() {
                    ui.row().h(44).center().w_fill().children(|ui| {
                        caption(
                            ui,
                            if self.query.is_empty() {
                                "暂无笔记"
                            } else {
                                "没有匹配的笔记"
                            },
                        )
                    });
                    ui.spacer();
                } else {
                    ui.list(filtered.len()).row_height(38).fill().show(|ui, i| {
                        let n = filtered[i];
                        let on = self.note.as_ref().is_some_and(|c| c.id == n.id);
                        let r = item(
                            ui,
                            &n.title,
                            if n.dirty { I::Edit } else { I::FileText },
                            on,
                            "",
                        );
                        if r.clicked() {
                            *action = Some(Action::Open(n.id.clone(), false));
                        }
                        if r.secondary_clicked() {
                            self.panel = Some(Panel::Note(n.id.clone()));
                        }
                        if !n.deleted {
                            ui.drag_source(&r, || n.id.clone());
                        }
                        let minutes = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis()
                            .saturating_sub(n.updated as u128)
                            / 60000;
                        let when = match minutes {
                            0 => "刚刚".into(),
                            1..60 => format!("{minutes} 分钟前"),
                            60..1440 => format!("{} 小时前", minutes / 60),
                            _ => format!("{} 天前", minutes / 1440),
                        };
                        ui.tooltip(&r, format!("{}   ·   {when}", n.title));
                    });
                }
                line(ui);
                ui.row()
                    .w_fill()
                    .h(40)
                    .gap(4)
                    .items_center()
                    .children(|ui| {
                        ui.column().w_fill().children(|ui| {
                            let num = self.notes.iter().filter(|n| n.deleted).count();
                            if item(
                                ui,
                                "回收站",
                                I::Trash,
                                self.scope == Scope::Trash,
                                &num.to_string(),
                            )
                            .clicked()
                            {
                                self.scope = Scope::Trash;
                            }
                        });
                        if icon(ui, I::More, "文件、备份与退出") {
                            self.panel = Some(Panel::Menu);
                        }
                    });
            });
    }
    fn tabs(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) {
        let cap = ((ui.window_size().0 - 380.) / 155.).floor().max(1.) as usize;
        let count = self.session.pages.len();
        self.tab_start = self.tab_start.min(count.saturating_sub(cap));
        let current = self.session.active;
        ui.row()
            .h(46)
            .w_fill()
            .px(10)
            .gap(4)
            .items_center()
            .bg(wash())
            .children(|ui| {
                if count > cap && icon(ui, I::ChevronLeft, "上一组标签页") {
                    self.tab_start = self.tab_start.saturating_sub(1);
                }
                for (i, p) in self
                    .session
                    .pages
                    .iter()
                    .enumerate()
                    .skip(self.tab_start)
                    .take(cap)
                {
                    let on = i == current;
                    let dirty = if on {
                        self.dirty()
                    } else {
                        p.draft.is_some() || self.notes.iter().any(|n| n.id == p.id && n.dirty)
                    };
                    let (_, r) = ui
                        .row()
                        .w(151)
                        .h(34)
                        .rounded(7)
                        .items_center()
                        .gap(6)
                        .px(7)
                        .when(on, |s| s.bg(paper()).border(1, edge()))
                        .hover(|s| s.bg(edge()))
                        .children_with_response(|ui| {
                            ui.glyph(
                                if p.path.is_some() {
                                    I::FileOpen
                                } else if p.pinned {
                                    I::Bookmark
                                } else {
                                    I::FileText
                                },
                                15.,
                                pine(),
                            );
                            ui.text(&p.title)
                                .text_color(ink())
                                .text_size(13)
                                .w_fill()
                                .truncate();
                            if dirty {
                                ui.text("•").text_color(pine());
                            }
                            if icon(ui, I::Close, "关闭标签页  Ctrl+W") {
                                *action = Some(Action::Close(i));
                            }
                        });
                    if r.clicked() && action.is_none() {
                        *action = Some(Action::Tab(i));
                    }
                    if r.middle_clicked() {
                        *action = Some(Action::Close(i));
                    }
                    ui.tooltip(&r, &p.title);
                }
                if count > cap && icon(ui, I::ChevronRight, "下一组标签页") {
                    self.tab_start = (self.tab_start + 1).min(count - cap);
                }
                if icon(ui, I::FilePlus, "新建笔记  Ctrl+N") {
                    self.compose();
                }
                ui.spacer();
                if icon(ui, I::FolderOpen, "打开本地文件  Ctrl+O") {
                    ui.show_file_dialog("open", FileDialog::open_files());
                }
                if icon(ui, I::Menu, "文件、备份与退出") {
                    self.panel = Some(Panel::Menu);
                }
            });
    }
    fn toggle_source(&mut self) {
        if let Some(p) = self.session.pages.get_mut(self.session.active) {
            p.view.source = !p.view.source;
            self.editor.set_source_mode(p.view.source);
            self.editor.focus();
        }
    }
    fn toolbar(&mut self, ui: &mut Ui<'_>) {
        let small = ui.window_size().0 < 960.;
        ui.row()
            .w_fill()
            .h(46)
            .items_center()
            .px(14)
            .gap(4)
            .children(|ui| {
                if !self.readonly {
                    if icon(ui, I::Undo, "撤销  Ctrl+Z") {
                        self.editor.undo();
                    }
                    if icon(ui, I::Redo, "重做  Ctrl+Y") {
                        self.editor.redo();
                    }
                    divider(ui);
                    if !small && icon(ui, I::Heading1, "一级标题") {
                        self.editor.set_heading(1);
                    }
                    if icon(ui, I::Heading2, "二级标题") {
                        self.editor.set_heading(2);
                    }
                    if icon(ui, I::Bold, "加粗  Ctrl+B") {
                        self.editor.format(Mark::Strong);
                    }
                    if icon(ui, I::Italic, "斜体  Ctrl+I") {
                        self.editor.format(Mark::Emphasis);
                    }
                    if icon(ui, I::Code, "行内代码") {
                        self.editor.format(Mark::Code);
                    }
                    if !small && icon(ui, I::List, "项目列表") {
                        self.editor.toggle_line_prefix("- ");
                    }
                    if icon(ui, I::Checklist, "任务列表") {
                        self.editor.toggle_line_prefix("- [ ] ");
                    }
                    if self.note.is_some() {
                        divider(ui);
                        if icon(ui, I::Paperclip, "插入图片或附件") {
                            ui.show_file_dialog("attach", FileDialog::open_files());
                        }
                    }
                }
                if let Some(p) = self.page().and_then(|p| p.path.as_ref())
                    && icon(ui, I::FolderOpen, "定位原文件")
                    && let Err(e) = reveal(p)
                {
                    self.fail(e);
                }
                ui.spacer();
                if !small && icon(ui, I::Search, "在文中查找  Ctrl+F") {
                    self.panel = Some(Panel::Find);
                }
                let source = self.page().is_some_and(|p| p.view.source);
                if button(
                    ui,
                    if source { "即时" } else { "源码" },
                    if source { I::Eye } else { I::Markdown },
                    false,
                ) {
                    self.toggle_source();
                }
                if !self.readonly
                    && button(ui, "保存", I::Save, true)
                    && let Err(e) = self.save()
                {
                    self.fail(e);
                }
            });
        line(ui);
        if let Some(n) = &self.note {
            let (_, r) = ui
                .row()
                .h(40)
                .px(24)
                .items_center()
                .w_fill()
                .gap(9)
                .children_with_response(|ui| {
                    ui.text(&n.title)
                        .text_color(ink())
                        .text_size(13)
                        .font_semibold()
                        .truncate();
                    divider(ui);
                    ui.glyph(I::Tag, 14., pine());
                    let labels = if n.deleted {
                        "已移入回收站".into()
                    } else if n.tags.is_empty() {
                        "添加标签".into()
                    } else {
                        n.tags.join("     ·     ")
                    };
                    ui.text(labels)
                        .text_color(pine())
                        .text_size(12)
                        .truncate()
                        .w_fill();
                    if !n.deleted {
                        ui.glyph(I::Edit, 14., fog());
                    }
                });
            if r.clicked() {
                self.properties();
            }
            ui.tooltip(&r, "编辑标题和多层标签");
        }
    }
    fn status(&mut self, ui: &mut Ui<'_>) {
        line(ui);
        ui.row()
            .h(32)
            .w_fill()
            .px(15)
            .gap(10)
            .items_center()
            .children(|ui| {
                let status = if let Some((_, s)) = self
                    .toast
                    .as_ref()
                    .filter(|(t, _)| t.elapsed() < Duration::from_secs(3))
                {
                    ui.request_repaint_after(Duration::from_secs(1));
                    s.as_str()
                } else if self.readonly {
                    "只读"
                } else if self.editor.dirty() {
                    "正在编辑"
                } else if self.dirty() {
                    "草稿已保留"
                } else if self.note.is_none() {
                    "外部文件"
                } else {
                    "已保存到本机"
                };
                ui.glyph(I::Check, 14., pine());
                caption(ui, status);
                ui.spacer();
                let (line, col) = self.editor.caret_line_col();
                caption(ui, &format!("第 {line} 行    第 {col} 列"));
                divider(ui);
                if icon(ui, I::Minus, "缩小字号") {
                    self.session.zoom = self.session.zoom.saturating_sub(1).max(12);
                }
                caption(ui, &format!("{} px", self.session.zoom));
                if icon(ui, I::Plus, "放大字号") {
                    self.session.zoom = (self.session.zoom + 1).min(30);
                }
                if self.editor.base != self.session.zoom as f32 {
                    self.editor.set_font_size(self.session.zoom as f32);
                }
            });
    }

    fn paste(&mut self, ui: &Ui<'_>) -> R {
        if self.readonly {
            return Ok(());
        }
        if self.note.is_some()
            && let Some(im) = ui.clipboard_image()
        {
            let link = files::paste_png(&self.root, &im.into_png())?;
            self.editor.insert(&format!("\n{link}\n"));
        } else {
            self.editor.paste();
        }
        Ok(())
    }
    fn body(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) -> R {
        self.tabs(ui, action);
        if self.page().is_none() {
            ui.column().fill().gap(16).center().children(|ui| {
                ui.glyph(I::Leaf, 40., pine());
                ui.text("写点什么吧").text_size(22).text_color(ink());
                caption(ui, "选择左侧笔记，或将本地文件拖到标签栏");
                if button(ui, "新建笔记", I::Plus, true) {
                    self.compose();
                }
            });
        } else {
            self.toolbar(ui);
            self.editor.waker = Some(ui.waker());
            self.editor.modal = self.panel.is_some();
            let id = &self.session.pages[self.session.active].id;
            let (area, _) = ui.key(id, |ui| self.editor.show(ui, 1, Sizing::FILL, Sizing::FILL));
            if self.panel.is_none() {
                if !ui.dropped_files().is_empty() {
                    let insert = platform::dropped_on_editor(ui, area.rect());
                    *action = Some(Action::Files(ui.dropped_files().to_vec(), insert));
                }
                if std::mem::take(&mut self.editor.paste_request) {
                    self.paste(ui)?;
                }
                if self.editor.context_request.take().is_some() {
                    self.panel = Some(Panel::Context);
                }
                if let Some(href) = self.editor.link_request.take() {
                    if self.note.is_some() && href.starts_with("assets/") {
                        reveal(&files::asset_path(&self.root, &href)?)?;
                    } else {
                        self.panel = Some(Panel::Info("链接地址".into(), href));
                    }
                }
            }
            self.status(ui);
        }
        if action.is_none() && !ui.dropped_files().is_empty() && self.panel.is_none() {
            *action = Some(Action::Files(ui.dropped_files().to_vec(), false));
        }
        Ok(())
    }
    fn panel_contents(&mut self, ui: &mut Ui<'_>, panel: Panel) -> R<(bool, Option<Panel>)> {
        let mut enter = false;
        let mut dismiss = ui.input().preedit.is_empty() && ui.take_key(Key::Escape);
        let mut next = None;
        let heading = match &panel {
            Panel::Menu => "栖页",
            Panel::Note(_) => "笔记操作",
            Panel::Tag(_) => "标签操作",
            Panel::New => "新建笔记",
            Panel::Find => "在文中查找",
            Panel::Properties => "标题与标签",
            Panel::AddTag => "新建标签",
            Panel::Rename(_) => "重命名或移动标签",
            Panel::Remove(_) => "移除标签",
            Panel::Trash(_) => "移到回收站",
            Panel::Close => "保存修改吗？",
            Panel::Info(s, _) => s.as_str(),
            Panel::Error(_) => "操作未完成",
            Panel::Context => "编辑",
        };
        ui.row().h(28).w_fill().items_center().children(|ui| {
            ui.text(heading)
                .text_color(ink())
                .font_semibold()
                .text_size(17);
            ui.spacer();
            if icon(ui, I::Close, "取消") {
                dismiss = true;
            }
        });
        let mut choice = |ui: &mut Ui<'_>, label: &str, i: I, tip: &str| {
            let click = item(ui, label, i, false, tip).clicked();
            if click {
                dismiss = true;
            }
            click
        };
        match &panel {
            Panel::Menu => {
                if choice(ui, "打开外部文件", I::FolderOpen, "Ctrl+O") {
                    ui.show_file_dialog("open", FileDialog::open_files());
                }
                if choice(ui, "整库备份", I::Database, "含回收站与附件") {
                    ui.show_file_dialog("backup", FileDialog::open_folder());
                }
                if choice(ui, "导出 Markdown", I::Download, "当前版本与附件") {
                    ui.show_file_dialog("export", FileDialog::open_folder());
                }
                if choice(ui, "查看本地库", I::HardDrive, "") {
                    reveal(&self.root.join(DB))?;
                }
                line(ui);
                if choice(ui, "关于栖页", I::Info, "0.1.0") {
                    next = Some(Panel::Info(
                        "栖页  QiNote  0.1.0".into(),
                        format!(
                            "本地 Markdown 笔记\n\n编辑器基于 Antheia 与 CPUI。开源许可见随附文档。\n\n当前库\n{}",
                            self.root.display()
                        ),
                    ));
                }
                if choice(ui, "退出栖页", I::LogOut, "Ctrl+Q") {
                    self.quit = true;
                }
            }
            Panel::Context => {
                if choice(ui, "复制", I::Copy, "Ctrl+C") {
                    self.editor.copy();
                }
                if !self.readonly {
                    if choice(ui, "剪切", I::Scissors, "Ctrl+X") {
                        self.editor.cut();
                    }
                    if choice(ui, "粘贴", I::Clipboard, "Ctrl+V") {
                        self.paste(ui)?;
                    }
                    if choice(ui, "撤销", I::Undo, "Ctrl+Z") {
                        self.editor.undo();
                    }
                }
                if choice(ui, "全选", I::FileText, "Ctrl+A") {
                    self.editor.select_all();
                }
            }
            Panel::Note(id) => {
                if choice(ui, "在新标签页中打开", I::FilePlus, "") {
                    self.open_note(id.clone(), true)?;
                }
                if self.notes.iter().any(|n| &n.id == id && n.deleted) {
                    if choice(ui, "还原笔记", I::Undo, "") {
                        self.trash(id, true)?;
                    }
                } else {
                    if choice(ui, "编辑标题与标签", I::Edit, "") {
                        self.open_note(id.clone(), false)?;
                        self.properties();
                        next = self.panel.clone();
                    }
                    if choice(ui, "移到回收站", I::Trash, "") {
                        next = Some(Panel::Trash(id.clone()));
                    }
                }
            }
            Panel::Tag(id) => {
                let t = self.tags.iter().find(|t| &t.id == id).ok_or("未找到标签")?;
                caption(ui, &t.path);
                if choice(ui, "新建子标签", I::Plus, "") {
                    self.title = format!("{}/", t.path);
                    next = Some(Panel::AddTag);
                }
                if choice(ui, "重命名或移动", I::Edit, "") {
                    self.title = t.path.clone();
                    next = Some(Panel::Rename(id.clone()));
                }
                if choice(ui, "移除标签", I::Trash, "保留笔记") {
                    next = Some(Panel::Remove(id.clone()));
                }
            }
            Panel::Find => {
                enter |= ui
                    .text_input(&mut self.needle)
                    .placeholder("查找文字")
                    .autofocus()
                    .w_fill()
                    .submitted();
                caption(ui, "按 F3 查找下一处，文末自动回到开头。");
                if button(ui, "查找下一处", I::Search, true) || enter {
                    self.find_next();
                    dismiss = true;
                }
            }
            Panel::New | Panel::Properties | Panel::AddTag | Panel::Rename(_) => {
                let note = matches!(panel, Panel::New | Panel::Properties);
                if note {
                    caption(ui, "标题");
                } else {
                    caption(ui, "完整标签路径，用 / 分层");
                    if let Panel::Rename(id) = &panel
                        && let Some(t) = self.tags.iter().find(|t| &t.id == id)
                    {
                        caption(ui, &format!("将连同子标签移动，涉及 {} 篇笔记", t.count));
                    }
                }
                enter |= ui
                    .text_input(&mut self.title)
                    .placeholder(if note {
                        "笔记标题"
                    } else {
                        "工作/项目甲"
                    })
                    .autofocus()
                    .w_fill()
                    .submitted();
                if note {
                    caption(ui, "标签可留空，用 / 分层，逗号分隔多个标签");
                    enter |= ui
                        .text_input(&mut self.labels)
                        .placeholder("工作/项目甲，学习/资料")
                        .w_fill()
                        .submitted();
                }
                let submit = ui.row().w_fill().gap(10).items_center().children(|ui| {
                    ui.spacer();
                    if button(ui, "取消", I::Close, false) {
                        dismiss = true;
                    }
                    button(
                        ui,
                        if matches!(panel, Panel::New | Panel::AddTag) {
                            "创建"
                        } else {
                            "确定"
                        },
                        I::Check,
                        true,
                    )
                });
                if !dismiss && (submit || enter) {
                    if note {
                        self.metadata(matches!(panel, Panel::New))?;
                    } else {
                        self.flush()?;
                        if self.title.contains([',', '，']) {
                            return Err("单个标签不能包含逗号".into());
                        }
                        let id = if let Panel::Rename(id) = &panel {
                            self.store.move_tag(id, &self.title)?;
                            id.clone()
                        } else {
                            self.store.create_tag(&self.title)?
                        };
                        self.refresh()?;
                        if let Some(t) = self.tags.iter().find(|t| t.id == id) {
                            self.scope = Scope::branch(&t.path);
                        }
                    }
                    dismiss = true;
                }
            }
            Panel::Remove(id) => {
                let t = self.tags.iter().find(|t| &t.id == id).ok_or("未找到标签")?;
                ui.text(format!(
                    "移除「{}」后子标签上移，{} 篇笔记仍会保留。",
                    t.path, t.count
                ))
                .text_size(14)
                .line_clamp(4);
                if choice(ui, "确认移除", I::Trash, "") {
                    self.flush()?;
                    self.store.delete_tag(id)?;
                    self.scope = Scope::All;
                    self.refresh()?;
                }
            }
            Panel::Trash(id) => {
                caption(ui, "将从所有标签下移除，可从回收站还原。");
                if choice(ui, "确认移到回收站", I::Trash, "") {
                    self.trash(id, false)?;
                }
            }
            Panel::Close => {
                if let Some(p) = self.page() {
                    caption(ui, &p.title);
                }
                if choice(ui, "保存并关闭", I::Save, "") {
                    self.save()?;
                    self.close(false)?;
                }
                if choice(ui, "不保存，丢弃本次修改", I::Trash, "") {
                    self.close(true)?;
                }
                choice(ui, "取消", I::Close, "Esc");
            }
            Panel::Info(_, s) | Panel::Error(s) => {
                ui.text(s).text_size(14).text_color(ink()).line_clamp(12);
                if button(ui, "知道了", I::Check, true) {
                    dismiss = true;
                }
            }
        }
        Ok((dismiss, next))
    }
    fn dialog(&mut self, ui: &mut Ui<'_>, panel: Panel) -> R {
        let (res, scrim) = ui
            .overlay(Place::Fill)
            .fill()
            .center()
            .bg(ink().alpha(0.22))
            .children_with_response(|ui| {
                let (res, card) = ui
                    .column()
                    .w(426)
                    .p(20)
                    .gap(12)
                    .rounded(14)
                    .bg(paper())
                    .border(1, edge())
                    .shadow_lg()
                    .children_with_response(|ui| self.panel_contents(ui, panel));
                (res, card.rect())
            });
        let (mut dismiss, next) = res.0?;
        if scrim.clicked() && ui.pointer().is_some_and(|(x, y)| !res.1.contains(x, y)) {
            dismiss = true;
        }
        if dismiss {
            let cap = ((ui.window_size().0 - 380.) / 155.).floor().max(1.) as usize;
            self.tab_start = self
                .tab_start
                .min(self.session.active)
                .max((self.session.active + 1).saturating_sub(cap));
            self.panel = next;
            if self.panel.is_none() {
                self.editor.focus();
            }
            ui.request_repaint();
        }
        Ok(())
    }
    fn frame(&mut self, ui: &mut Ui<'_>) -> R {
        self.platform.attach(ui);
        self.search.poll()?;
        if self.search.busy {
            ui.request_repaint_after(Duration::from_millis(16));
        }
        let mut action = None;
        let panel = self.panel.clone();
        let has_panel = panel.is_some();
        if panel.is_none() {
            for (key, full) in [("backup", true), ("export", false)] {
                if let Some(p) = ui.file_dialog_result(key).and_then(|files| files.first()) {
                    self.archive(p, full)?;
                }
            }
            for (key, insert) in [("open", false), ("attach", true)] {
                if let Some(files) = ui.file_dialog_result(key) {
                    action = Some(Action::Files(files.to_vec(), insert));
                }
            }
            if ui.key_pressed(Key::F3) && self.editor.ime.marked().is_none() {
                self.find_next();
            }
            for key in ui.input().shortcuts.clone() {
                if key.mods.ctrl
                    && !key.mods.alt
                    && self.editor.ime.marked().is_none()
                    && let KeyCode::Char(ch) = key.key
                {
                    match ch.to_ascii_lowercase() {
                        'n' => self.compose(),
                        'f' if self.page().is_some() => self.panel = Some(Panel::Find),
                        's' => self.save()?,
                        'q' => self.quit = true,
                        'w' if self.page().is_some() => {
                            action = Some(Action::Close(self.session.active))
                        }
                        'o' => ui.show_file_dialog("open", FileDialog::open_files()),
                        'e' => self.toggle_source(),
                        _ => {}
                    }
                }
            }
        }
        let result = ui.row().fill().items_stretch().bg(paper()).children(|ui| {
            self.sidebar(ui, &mut action);
            ui.column().w(1).h_fill().bg(edge()).children(|_| {});
            ui.column().fill().children(|ui| self.body(ui, &mut action))
        });
        result?;
        if let Some(panel) = panel {
            self.dialog(ui, panel)?;
        } else if let Some(a) = action {
            self.perform(a)?;
            let cap = ((ui.window_size().0 - 380.) / 155.).floor().max(1.) as usize;
            self.tab_start = self
                .tab_start
                .min(self.session.active)
                .max((self.session.active + 1).saturating_sub(cap));
            ui.request_repaint();
        }
        if self.panel.is_some() && !has_panel {
            ui.request_repaint();
        }
        // CPUI calls App::update on platform wakes, not after every UI action.
        // A menu/keyboard quit must be returned in the frame that received it.
        if std::mem::take(&mut self.quit) {
            self.flush()?;
            ui.quit();
        } else if !matches!(self.panel, Some(Panel::Error(_))) {
            self.autosave(ui)?;
        }
        Ok(())
    }
}
impl cpui::App for Notebook {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if let Err(e) = self.frame(ui) {
            self.fail(e);
            ui.request_repaint();
        }
    }
    fn paint(&mut self, tag: u32, frame: &mut cpui::Frame<'_>, rect: cpui::Rect) {
        if tag == 1 {
            self.editor.paint(frame, rect);
        }
    }
    fn close_requested(&mut self, _: cpui::Window) -> bool {
        match self.flush() {
            Ok(()) => self.platform.hide(),
            Err(e) => self.fail(e),
        }
        false
    }
    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        if self.platform.update(app) {
            match self.flush() {
                Ok(()) => app.quit(),
                Err(e) => {
                    self.fail(e);
                    app.focus_window(cpui::Window::MAIN);
                }
            }
        }
    }
}
