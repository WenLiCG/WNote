use super::*;
use std::rc::Rc;

/// The editor is the implicit selection until the first modified click.
/// Keep identities, not row numbers: autosaving a draft can reorder the list.
#[derive(Default)]
pub(in crate::app) struct NoteSelection {
    pub(in crate::app) ids: HashSet<String>,
    pub(in crate::app) needs_sync: bool,
    anchor: Option<String>,
    scope: Scope,
    query: String,
}

impl NoteSelection {
    pub(in crate::app) fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    fn sync(&mut self, scope: &Scope, query: &str, searching: bool, rows: &[&Summary]) {
        if &self.scope != scope || self.query != query {
            self.clear();
            self.scope.clone_from(scope);
            query.clone_into(&mut self.query);
        }
        // Search keeps the previous hits until its worker returns. Reconcile
        // once on completion or a library refresh, never on ordinary repaints.
        if searching {
            self.needs_sync = true;
        } else if std::mem::take(&mut self.needs_sync)
            && let Some(anchor) = &self.anchor
        {
            let visible: HashSet<_> = rows.iter().map(|n| n.id.as_str()).collect();
            self.ids.retain(|id| visible.contains(id.as_str()));
            if !visible.contains(anchor.as_str()) {
                self.anchor = rows
                    .iter()
                    .find(|n| self.ids.contains(&n.id))
                    .map(|n| n.id.clone());
            }
        }
    }

    fn click(&mut self, rows: &[&Summary], active: Option<&str>, index: usize, shift: bool) {
        let clicked = &rows[index].id;
        if self.anchor.is_none()
            && let Some(id) = active.filter(|id| rows.iter().any(|n| n.id == *id))
        {
            self.ids.insert(id.to_owned());
            self.anchor = Some(id.to_owned());
        }
        if shift {
            let anchor = self.anchor.get_or_insert_with(|| clicked.clone());
            let start = rows.iter().position(|n| n.id == *anchor).unwrap_or(index);
            self.ids = rows[start.min(index)..=start.max(index)]
                .iter()
                .map(|n| n.id.clone())
                .collect();
        } else {
            if !self.ids.remove(clicked) {
                self.ids.insert(clicked.clone());
            }
            self.anchor = Some(clicked.clone());
        }
    }
}

impl Notebook {
    pub(super) fn toggle_sidebar(&mut self) {
        if self.session.workspace.hidden {
            self.set_pane(self.chrome.pane);
        } else {
            self.session.workspace.hidden = true;
            self.chrome.focus_search = false;
            self.clear_query();
            self.editor.focus();
        }
    }

    pub(super) fn set_pane(&mut self, pane: Pane) {
        self.session.workspace.hidden = false;
        self.chrome.pane = pane;
        self.chrome.focus_search = pane == Pane::Search;
        if pane != Pane::Search {
            self.clear_query();
            self.editor.focus();
        }
    }

    fn clear_query(&mut self) {
        if !self.query.is_empty() || self.search.busy || self.search.hits.is_some() {
            self.query.clear();
            // Invalidate in-flight results as well as the currently visible hits.
            self.search.find("");
        }
    }

    pub(super) fn cycle_theme(&mut self, ui: &mut Ui<'_>) {
        let mode = self.session.workspace.mode.next();
        self.session.workspace.mode = mode;
        ui.set_appearance(mode.cpui());
        self.editor.set_appearance(colors(ui).dark);
        self.notice(mode.label());
        ui.request_repaint();
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) {
        let t = colors(ui);
        ui.column()
            .fill()
            .bg(t.card)
            .rounded(RADIUS_ISLAND)
            .px(SIDEBAR_GAP)
            .children(|ui| {
                self.pane_bar(ui);
                match self.chrome.pane {
                    Pane::Notes => {
                        self.library_header(ui);
                        if !self.chrome.folded {
                            ui.key("tags", |ui| self.tag_tree(ui, action));
                        }
                        line(ui);
                        self.note_list(ui, action, false);
                        line(ui);
                        let count = self.notes.iter().filter(|n| n.deleted).count();
                        ui.row()
                            .w_fill()
                            .h(SIDEBAR_HEADER)
                            .items_center()
                            .children(|ui| {
                                if item(
                                    ui,
                                    "回收站",
                                    I::Trash,
                                    self.scope == Scope::Trash,
                                    &count.to_string(),
                                )
                                .clicked()
                                {
                                    self.scope = Scope::Trash;
                                    ui.request_repaint();
                                }
                            });
                    }
                    Pane::Search => ui.key("search", |ui| {
                        let submit = self.search_field(ui);
                        self.note_list(ui, action, submit);
                    }),
                }
            });
    }

    fn pane_bar(&mut self, ui: &mut Ui<'_>) {
        ui.row()
            .w_fill()
            .h(TOP_BAR)
            .gap(2)
            .items_center()
            .drag_window()
            .children(|ui| {
                if glyph_button(ui, I::Sidebar, "收起侧栏  Ctrl+Shift+B", false, BUTTON).clicked()
                {
                    self.toggle_sidebar();
                    ui.request_repaint();
                }
                for (pane, glyph, hint) in [
                    (Pane::Notes, I::Files, "笔记"),
                    (Pane::Search, I::Search, "搜索笔记  Ctrl+Shift+F"),
                ] {
                    if glyph_button(ui, glyph, hint, self.chrome.pane == pane, BUTTON).clicked() {
                        self.set_pane(pane);
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if glyph_button(ui, I::FilePlus, "新建笔记  Ctrl+N", false, BUTTON).clicked() {
                    self.compose();
                }
                if glyph_button(ui, I::Menu, "主菜单", false, BUTTON).clicked() {
                    self.panel = Some(Panel::Menu);
                }
            });
    }

    fn library_header(&mut self, ui: &mut Ui<'_>) {
        let t = colors(ui);
        ui.row()
            .w_fill()
            .h(SIDEBAR_HEADER)
            .pl(7)
            .gap(3)
            .items_center()
            .children(|ui| {
                ui.text("WNote")
                    .text_color(t.text)
                    .text_size(UI_FONT)
                    .font_semibold();
                caption(ui, " · 本地笔记");
                ui.spacer();
                if icon(ui, I::Tag, "新建多层标签") {
                    self.chrome.folded = false;
                    self.title.clear();
                    self.panel = Some(Panel::AddTag);
                }
                let (glyph, hint) = if self.chrome.folded {
                    (I::ExpandAll, "展开分类与标签")
                } else {
                    (I::CollapseAll, "折叠分类与标签")
                };
                if icon(ui, glyph, hint) {
                    self.chrome.folded = !self.chrome.folded;
                }
            });
    }

    fn tag_tree(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>) {
        let live = self.notes.iter().filter(|n| !n.deleted && !n.unavailable);
        for (scope, glyph, title, count) in [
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
                self.notes.iter().filter(|n| !n.deleted && n.dirty).count(),
            ),
        ] {
            if tree_row(ui, glyph, title, self.scope == scope, 0, &count.to_string())
                .0
                .clicked()
            {
                self.scope = scope;
            }
        }
        let missing = self
            .notes
            .iter()
            .filter(|n| n.unavailable && !n.deleted)
            .count();
        if missing > 0
            && tree_row(
                ui,
                I::FolderOpen,
                "文件缺失",
                self.scope == Scope::Missing,
                0,
                &missing.to_string(),
            )
            .0
            .clicked()
        {
            self.scope = Scope::Missing;
        }
        ui.row()
            .h(TREE_ROW)
            .w_fill()
            .px(8)
            .items_center()
            .children(|ui| {
                caption(ui, "标签");
                if self.tags.is_empty() {
                    ui.spacer();
                    caption(ui, "暂无标签");
                }
            });
        let mut hidden = None;
        let visible: Vec<_> = self
            .tags
            .iter()
            .enumerate()
            .filter_map(|(i, tag)| {
                if hidden.is_some_and(|d| tag.depth > d) {
                    return None;
                }
                hidden = self
                    .session
                    .collapsed
                    .contains(&tag.id)
                    .then_some(tag.depth);
                Some(i)
            })
            .collect();
        if visible.is_empty() {
            return;
        }
        let height = (ui.window_size().1 * 0.30).min(visible.len() as f32 * TREE_ROW);
        ui.list(visible.len())
            .row_height(TREE_ROW)
            .h(height)
            .row_key(|row| &self.tags[visible[row]].id)
            .show(|ui, row| {
                let i = visible[row];
                let tag = &self.tags[i];
                let parent = self
                    .tags
                    .get(i + 1)
                    .is_some_and(|next| next.depth > tag.depth);
                let closed = self.session.collapsed.contains(&tag.id);
                let glyph = if !parent {
                    I::Hash
                } else if closed {
                    I::ChevronRight
                } else {
                    I::ChevronDown
                };
                let selected =
                    matches!(&self.scope, Scope::Branch { paths, .. } if paths.contains(&tag.path));
                let (r, fold) = tree_row(
                    ui,
                    glyph,
                    &tag.name,
                    selected,
                    tag.depth,
                    &tag.count.to_string(),
                );
                if fold {
                    if closed {
                        self.session.collapsed.remove(&tag.id);
                    } else {
                        self.session.collapsed.insert(tag.id.clone());
                    }
                    ui.request_repaint();
                } else if r.clicked() {
                    self.scope.choose(&tag.path, ui.input().command);
                }
                if r.secondary_clicked() {
                    self.panel = Some(Panel::Tag(tag.id.clone()));
                }
                if let Some(note) = ui.drop_target::<String>(&r).drop() {
                    *action = Some(Action::Assign(note, tag.path.clone()));
                }
                ui.tooltip(&r, format!("{}    Ctrl + 单击多选", tag.path));
            });
    }

    fn search_field(&mut self, ui: &mut Ui<'_>) -> bool {
        let hint = match self.scope {
            Scope::Trash => "搜索回收站标题",
            Scope::Missing => "搜索缺失笔记标题",
            _ => "搜索标题和正文",
        };
        ui.row()
            .h(TOP_BAR)
            .w_fill()
            .items_center()
            .gap(4)
            .children(|ui| {
                let field = ui
                    .text_input(&mut self.query)
                    .icon(I::Search)
                    .placeholder(hint)
                    .w_fill()
                    .response();
                if std::mem::take(&mut self.chrome.focus_search) {
                    ui.focus(&field);
                }
                if field.changed() {
                    // flush() already refreshes the query for a modified library note.
                    if self.note.is_some() && self.editor.dirty() && !self.readonly {
                        if let Err(e) = self.flush() {
                            self.fail(e);
                        }
                    } else if !matches!(self.scope, Scope::Trash | Scope::Missing) {
                        self.search.find(&self.query);
                    }
                    ui.request_repaint();
                }
                let escape = self.panel.is_none()
                    && field.focused()
                    && ui.input().preedit.is_empty()
                    && ui.take_key(Key::Escape);
                if !self.query.is_empty() {
                    if icon(ui, I::Close, "清除搜索") || escape {
                        self.clear_query();
                        ui.focus(&field);
                    }
                } else if escape {
                    self.set_pane(Pane::Notes);
                    ui.request_repaint();
                }
                field.submitted() && !self.search.busy && !self.query.trim().is_empty()
            })
    }

    fn note_list(&mut self, ui: &mut Ui<'_>, action: &mut Option<Action>, submit: bool) {
        let filtered: Vec<_> = self
            .notes
            .iter()
            .filter(|n| {
                self.scope.includes(n)
                    && if matches!(self.scope, Scope::Trash | Scope::Missing) {
                        n.title.contains(self.query.trim())
                    } else {
                        self.search
                            .hits
                            .as_ref()
                            .is_none_or(|hits| hits.contains(&n.id))
                    }
            })
            .collect();
        let selection = &mut self.chrome.note_selection;
        selection.sync(&self.scope, &self.query, self.search.busy, &filtered);
        if selection.anchor.is_some()
            && self.panel.is_none()
            && !self.chrome.find.open
            && !self.editor.composing()
            && ui.input().preedit.is_empty()
            && ui.take_key(Key::Escape)
        {
            selection.clear();
            ui.request_repaint();
        }
        ui.row()
            .h(SIDEBAR_HEADER)
            .w_fill()
            .px(if selection.anchor.is_some() { 2 } else { 8 })
            .gap(if selection.anchor.is_some() { 1 } else { 4 })
            .items_center()
            .children(|ui| {
                if selection.anchor.is_some() && !self.search.busy {
                    let total = filtered.len();
                    let count = selection.ids.len();
                    let all = total > 0 && count == total;
                    let tip = if all {
                        "取消全选"
                    } else {
                        "全选当前列表"
                    };
                    let check = if all { I::SquareCheck } else { I::Checklist };
                    if glyph_button(ui, check, tip, all, BUTTON_SMALL).clicked() {
                        selection.ids.clear();
                        if !all {
                            selection.ids.extend(filtered.iter().map(|n| n.id.clone()));
                        }
                        ui.clear_focus();
                        ui.request_repaint();
                    }
                    let accent = colors(ui).accent;
                    ui.text(format!("已选 {count}"))
                        .text_size(UI_FONT_SMALL)
                        .text_color(accent)
                        .font_semibold()
                        .w_fill()
                        .truncate();
                    if count > 0 {
                        let actions: &[Batch] = match self.scope {
                            Scope::Trash => &[Batch::Restore],
                            Scope::Missing => &[Batch::Trash],
                            _ => &[Batch::Tag, Batch::Export, Batch::Trash],
                        };
                        for &kind in actions {
                            if kind.tool(ui, self.session.workspace.width) {
                                let ids = filtered
                                    .iter()
                                    .filter(|n| selection.ids.contains(&n.id))
                                    .map(|n| n.id.clone())
                                    .collect();
                                *action = Some(Action::Batch(kind, ids));
                            }
                        }
                    }
                    if icon(ui, I::Close, "退出多选  Esc") {
                        selection.clear();
                        ui.request_repaint();
                    }
                    return;
                }
                let joined;
                let label = match &mut self.scope {
                    Scope::Branch { paths, any } if paths.len() > 1 => {
                        if icon(ui, I::Filter, "切换全部匹配与任一匹配") {
                            *any = !*any;
                            ui.request_repaint();
                        }
                        joined = format!(
                            "{} · {}",
                            if *any { "任一" } else { "全部" },
                            paths.join("，")
                        );
                        joined.as_str()
                    }
                    Scope::Branch { paths, .. } => {
                        paths.first().map(String::as_str).unwrap_or("标签")
                    }
                    Scope::Trash => "回收站",
                    Scope::Missing => "文件缺失",
                    Scope::Empty => "未分类",
                    Scope::Drafts => "草稿",
                    Scope::All if self.chrome.pane == Pane::Search => "全部笔记",
                    Scope::All => "最近编辑",
                };
                let t = colors(ui);
                ui.text(label)
                    .text_size(UI_FONT_SMALL)
                    .text_color(t.muted)
                    .w_fill()
                    .truncate();
                if self.search.busy {
                    caption(ui, "搜索中…");
                } else {
                    caption(ui, &format!("{} 篇", filtered.len()));
                }
                if self.scope != Scope::All && icon(ui, I::Close, "清除分类筛选") {
                    self.scope = Scope::All;
                    self.search.find(&self.query);
                    ui.request_repaint();
                }
            });
        if filtered.is_empty() {
            if !self.search.busy {
                empty_hint(
                    ui,
                    if self.query.trim().is_empty() {
                        "暂无笔记"
                    } else {
                        "没有匹配的笔记"
                    },
                );
            }
            ui.spacer();
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let active_id = self.note.as_ref().map(|n| n.id.as_str());
        let mut notice = None;
        ui.list(filtered.len())
            .row_height(BUTTON)
            .fill()
            .row_key(|i| &filtered[i].id)
            .show(|ui, i| {
                let n = filtered[i];
                let active = active_id == Some(n.id.as_str());
                let selecting = selection.anchor.is_some();
                let selected = if selecting {
                    selection.ids.contains(&n.id)
                } else {
                    active
                };
                let glyph = if n.dirty { I::Edit } else { I::FileText };
                let hint = match (active && selecting, n.unavailable, n.conflict) {
                    (true, true, _) => "当前 · 找回",
                    (false, true, _) => "找回",
                    (true, _, true) => "当前 · 有冲突",
                    (false, _, true) => "有冲突",
                    (true, _, _) => "当前",
                    _ => "",
                };
                let r = item(ui, &n.title, glyph, selected, hint);
                if r.clicked() && (ui.input().command || ui.input().shift) {
                    if self.search.busy {
                        notice = Some("请在搜索完成后选择笔记");
                    } else if self.panel.is_none()
                        && !self.editor.composing()
                        && ui.input().preedit.is_empty()
                    {
                        selection.click(&filtered, active_id, i, ui.input().shift);
                        // Subsequent Delete / Ctrl+A must not act on the editor behind the list.
                        ui.clear_focus();
                    }
                    ui.request_repaint();
                    return;
                }
                let dragging = !n.unavailable && !n.deleted && ui.drag_source(&r, || n.id.clone());
                if selecting
                    && (r.secondary_clicked() || dragging)
                    && (!selected || selection.ids.len() > 1)
                {
                    selection.ids.clear();
                    selection.ids.insert(n.id.clone());
                    selection.anchor = Some(n.id.clone());
                    notice = Some(if dragging {
                        "仅拖动这一篇笔记"
                    } else {
                        "右键菜单仅操作这一篇笔记"
                    });
                    ui.request_repaint();
                }
                if r.clicked() || r.middle_clicked() {
                    selection.clear();
                }
                if n.unavailable && (r.clicked() || r.secondary_clicked() || r.middle_clicked()) {
                    self.panel = Some(Panel::Recover(n.id.clone()));
                    return;
                }
                if r.clicked() || r.middle_clicked() {
                    *action = Some(Action::Open(n.id.clone(), r.middle_clicked()));
                    self.editor.focus();
                }
                if r.secondary_clicked() {
                    self.panel = Some(Panel::Note(n.id.clone()));
                }
                if r.hovered() {
                    let minutes = now.saturating_sub(n.updated as u128) / 60000;
                    let when = match minutes {
                        0 => "刚刚".into(),
                        1..60 => format!("{minutes} 分钟前"),
                        60..1440 => format!("{} 小时前", minutes / 60),
                        _ => format!("{} 天前", minutes / 1440),
                    };
                    let help = if selection.ids.len() > 1 {
                        "右键和拖动仅操作这一篇"
                    } else {
                        "Ctrl + 单击多选，Shift + 单击连选"
                    };
                    ui.tooltip(&r, format!("{}   ·   {when}    {help}", n.title));
                }
            });
        if submit {
            selection.clear();
            *action = Some(Action::Open(filtered[0].id.clone(), false));
            self.editor.focus();
        }
        if let Some(message) = notice {
            self.notice(message);
        }
    }

    pub(super) fn document_outline(&mut self, ui: &mut Ui<'_>) {
        let t = colors(ui);
        ui.row()
            .w_fill()
            .h(SIDEBAR_HEADER)
            .pl(7)
            .items_center()
            .children(|ui| {
                ui.text("文档大纲")
                    .text_size(UI_FONT)
                    .font_semibold()
                    .text_color(t.text);
                ui.spacer();
                if icon(ui, I::Close, "收起文档大纲") {
                    self.session.workspace.outline_open = false;
                    ui.request_repaint();
                }
            });
        let page = &self.session.pages[self.session.active];
        // A disk reload can replace the buffer without changing the page ID or generation.
        let base = self.note.as_ref().and_then(|note| note.base);
        let headings = ui.local((&page.id, base, self.editor.generation()), || {
            Rc::new(self.editor.outline())
        });
        if headings.is_empty() {
            empty_hint(ui, "文档中暂无标题");
            return;
        }
        let head = self.editor.position().1;
        let active = headings.partition_point(|h| h.at <= head).checked_sub(1);
        ui.key(("outline", &page.id), |ui| {
            ui.list(headings.len())
                .row_height(TREE_ROW)
                .fill()
                .show(|ui, i| {
                    let h = &headings[i];
                    let title = if h.title.is_empty() {
                        "无标题"
                    } else {
                        &h.title
                    };
                    let (r, _) = tree_row(
                        ui,
                        I::Hash,
                        title,
                        active == Some(i),
                        h.level.saturating_sub(1) as usize,
                        "",
                    );
                    if r.clicked() && !self.editor.composing() {
                        self.editor.jump_to(h.at);
                        self.editor.focus();
                        ui.request_repaint();
                    }
                    ui.tooltip(&r, title);
                });
        });
    }
}

fn tree_row(
    ui: &mut Ui<'_>,
    glyph: I,
    title: &str,
    selected: bool,
    depth: usize,
    hint: &str,
) -> (cpui::Response, bool) {
    let t = colors(ui);
    let (fold, row) = ui
        .row()
        .w_fill()
        .h(TREE_ROW)
        .pl(6. + depth.min(6) as f32 * TREE_INDENT)
        .pr(9)
        .gap(6)
        .items_center()
        .rounded(RADIUS_ROW)
        .when(selected, |s| s.bg(t.row))
        .hover(move |s| s.bg(if selected { t.row } else { t.hover }))
        .children_with_response(|ui| {
            let fold = if matches!(glyph, I::ChevronDown | I::ChevronRight) {
                glyph_button(ui, glyph, "展开或折叠", false, 18.).clicked()
            } else {
                ui.row().size(18, 18).center().children(|ui| {
                    ui.glyph(glyph, 14., if selected { t.accent } else { t.muted });
                });
                false
            };
            ui.text(title)
                .text_size(UI_FONT)
                .text_color(if selected { t.accent } else { t.text })
                .w_fill()
                .truncate();
            if !hint.is_empty() {
                caption(ui, hint);
            }
            fold
        });
    (row, fold)
}

fn empty_hint(ui: &mut Ui<'_>, text: &str) {
    ui.row()
        .w_fill()
        .h(44)
        .center()
        .children(|ui| caption(ui, text));
}
