//! Non-modal, literal search in the active editor's LF/UTF-8 buffer.
use super::*;

// Bound both paint work and retained memory for e.g. a single letter in a book.
// Navigation and counts still cover all occurrences.
const PAINT_LIMIT: usize = 10_000;
const STRIDE: usize = 256;

#[derive(Default)]
pub(in crate::app) struct Find {
    pub(in crate::app) open: bool,
    focus: bool,
    needle: String,
    generation: Option<u64>,
    hits: Vec<usize>,
    // After the paint limit keep one UTF-8 boundary per 256 matches.
    pages: Vec<usize>,
    count: usize,
    current: Option<(usize, usize)>, // ordinal (1-based), byte offset
}

pub(super) fn shift_pressed(ui: &Ui<'_>, key: Key) -> bool {
    ui.input()
        .shortcuts
        .iter()
        .find(|s| s.key == KeyCode::Named(key))
        .map_or(ui.input().shift, |s| s.mods.shift)
}

impl Find {
    // A reload can replace an editor without changing its generation or page ID.
    pub(in crate::app) fn reset(&mut self, close: bool) {
        self.generation = None;
        self.hits.clear();
        self.pages.clear();
        self.count = 0;
        self.current = None;
        if close {
            self.open = false;
            self.focus = false;
        }
    }

    fn index(&mut self, editor: &Editor) {
        if self.generation == Some(editor.generation()) {
            return;
        }
        self.reset(false);
        self.generation = Some(editor.generation());
        if !self.needle.is_empty() {
            for (at, _) in editor.text().match_indices(&self.needle) {
                if self.hits.len() < PAINT_LIMIT {
                    self.hits.push(at);
                } else if (self.count - PAINT_LIMIT).is_multiple_of(STRIDE) {
                    self.pages.push(at);
                }
                self.count += 1;
            }
        }
    }

    fn paint(&self, editor: &mut Editor) {
        let current = self.current.map(|(_, at)| at);
        editor.set_highlights(
            self.hits
                .iter()
                .copied()
                .filter(|&at| Some(at) != current)
                .map(|at| at..at + self.needle.len())
                .collect(),
        );
    }

    fn page<'a>(&self, editor: &'a Editor, page: usize) -> std::borrow::Cow<'a, str> {
        let end = self.pages.get(page + 1).copied().unwrap_or(usize::MAX);
        editor.slice(self.pages[page]..end)
    }

    fn jump(&mut self, editor: &mut Editor, from: usize, back: bool) {
        self.index(editor);
        if self.count > 0 {
            // Before the selection when going back, after it when going forward.
            let before = |at: usize| {
                if back {
                    at + self.needle.len() <= from
                } else {
                    at < from
                }
            };
            let mut i = self.hits.partition_point(|&at| before(at));
            if i == PAINT_LIMIT && !self.pages.is_empty() {
                let page = self
                    .pages
                    .partition_point(|&at| before(at))
                    .saturating_sub(1);
                i += page * STRIDE
                    + self
                        .page(editor, page)
                        .match_indices(&self.needle)
                        .take_while(|&(at, _)| before(self.pages[page] + at))
                        .count();
            }
            let i = if back {
                (i + self.count - 1) % self.count
            } else {
                i % self.count
            };
            let at = self.hits.get(i).copied().or_else(|| {
                let page = (i - PAINT_LIMIT) / STRIDE;
                self.page(editor, page)
                    .match_indices(&self.needle)
                    .nth((i - PAINT_LIMIT) % STRIDE)
                    .map(|(at, _)| self.pages[page] + at)
            });
            if let Some(at) = at {
                self.current = Some((i + 1, at));
                editor.select_range(at..at + self.needle.len());
            }
        }
        if self.open {
            self.paint(editor);
        }
    }
}

impl Notebook {
    // Live Markdown moves caret stops out of checkboxes and list markers.
    // Reveal the exact bytes instead of selecting unrelated adjacent text.
    fn reveal_hidden_match(&mut self) {
        let find = &self.chrome.find;
        let Some((_, start)) = find.current else {
            return;
        };
        let end = start + find.needle.len();
        let (a, b, _) = self.editor.position();
        if (a, b) != (start, end)
            && let Some(page) = self.session.pages.get_mut(self.session.active)
            && page.can_render_markdown()
            && !page.view.source
        {
            page.view.source = true;
            self.editor.set_source_mode(true);
            self.editor.select_range(start..end);
            self.notice("匹配位于 Markdown 标记中，已显示源码。Ctrl+E 返回");
        }
    }

    pub(super) fn open_find(&mut self) {
        if self.editor.composing() {
            return;
        }
        let find = &mut self.chrome.find;
        find.open = true;
        find.focus = true;
        if let Some(selected) = self.editor.short_selection() {
            find.needle = selected;
            find.generation = None;
        }
    }

    pub(super) fn step_find(&mut self, back: bool) {
        let (a, b, _) = self.editor.position();
        let find = &mut self.chrome.find;
        if find.needle.is_empty() {
            self.open_find();
            return;
        }
        find.jump(
            &mut self.editor,
            if back { a.min(b) } else { a.max(b) },
            back,
        );
        if !find.open {
            self.editor.focus();
            if let Some((i, _)) = find.current {
                let count = find.count;
                self.notice(&format!("第 {i} / {count} 处"));
            } else {
                self.notice("未找到匹配的文字");
            }
        }
        self.reveal_hidden_match();
    }

    pub(super) fn find_bar(&mut self, ui: &mut Ui<'_>, width: f32) {
        let t = colors(ui);
        let enabled =
            self.panel.is_none() && ui.input().preedit.is_empty() && !self.editor.composing();
        let mut close = enabled && ui.take_key(Key::Escape);
        let mut step = None;
        let find = &mut self.chrome.find;
        ui.row()
            .w_fill()
            .h(45)
            .px(12)
            .items_center()
            .children(|ui| {
                ui.spacer();
                ui.row()
                    .w((width - 28.).clamp(300., 478.))
                    .h(37)
                    .px(6)
                    .gap(4)
                    .items_center()
                    .rounded(RADIUS_POPUP)
                    .bg(t.popup)
                    .border(1, t.edge)
                    .children(|ui| {
                        let field = ui
                            .text_input(&mut find.needle)
                            .icon(I::Search)
                            .placeholder("在文中查找")
                            .unframed()
                            .w_fill()
                            .response();
                        let focus = enabled && std::mem::take(&mut find.focus);
                        if focus {
                            ui.focus(&field);
                            ui.select_text(&field, 0..find.needle.len());
                        }
                        if field.changed() {
                            find.generation = None;
                        }
                        let (a, b, _) = self.editor.position();
                        if enabled && (focus || field.changed()) {
                            find.jump(&mut self.editor, a.min(b), false);
                            ui.request_repaint();
                        } else if !self.editor.composing()
                            && (find.generation != Some(self.editor.generation())
                                || find.current.is_some_and(|(_, at)| {
                                    a.min(b) != at || a.abs_diff(b) != find.needle.len()
                                }))
                        {
                            // A user editing the document must keep their own caret.
                            find.index(&self.editor);
                            find.current = None;
                            find.paint(&mut self.editor);
                        }
                        let empty = find.count == 0 && !find.needle.is_empty();
                        let counter = match find.current {
                            Some((i, _)) => format!("{i} / {}", find.count),
                            None if empty => "无结果".into(),
                            None if find.count > 0 => format!("共 {} 处", find.count),
                            None => String::new(),
                        };
                        ui.text(counter)
                            .text_size(UI_FONT_SMALL)
                            .text_color(if empty { t.error } else { t.muted });
                        divider(ui);
                        let prev = icon(ui, I::ChevronUp, "上一处  Shift+Enter / Shift+F3");
                        let next = icon(ui, I::ChevronDown, "下一处  Enter / F3");
                        if enabled && find.count > 0 && (prev || next || field.submitted()) {
                            step = Some(prev || field.submitted() && shift_pressed(ui, Key::Enter));
                            ui.focus(&field);
                        }
                        close |= icon(ui, I::Close, "关闭查找  Esc") && enabled;
                    });
            });
        if close {
            find.reset(true);
            self.editor.set_highlights(Vec::new());
            self.editor.focus();
            ui.request_repaint();
        } else if let Some(back) = step {
            self.step_find(back);
            ui.request_repaint();
        } else if enabled {
            self.reveal_hidden_match();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dense_find_matches_nonoverlapping_unicode_in_both_directions() {
        let text = "中中中🔧".repeat(PAINT_LIMIT + 2 * STRIDE + 7);
        let mut editor = Editor::new(&text, None);
        let mut find = Find {
            needle: "中中".into(),
            ..Default::default()
        };
        let hits: Vec<_> = text.match_indices("中中").map(|(i, _)| i).collect();
        for i in [
            0,
            PAINT_LIMIT - 1,
            PAINT_LIMIT,
            PAINT_LIMIT + STRIDE,
            hits.len() - 1,
        ] {
            for from in [hits[i], hits[i] + 3, hits[i] + 6, text.len()] {
                for back in [false, true] {
                    let expected = if back {
                        hits.iter()
                            .rposition(|&at| at + 6 <= from)
                            .unwrap_or(hits.len() - 1)
                    } else {
                        hits.iter().position(|&at| at >= from).unwrap_or(0)
                    };
                    find.jump(&mut editor, from, back);
                    assert_eq!(find.current, Some((expected + 1, hits[expected])));
                }
            }
        }
    }

    #[test]
    #[ignore = "measure navigation beyond the highlight limit"]
    fn benchmark_dense_find() {
        let mut editor = Editor::new(&"ab ".repeat(350_000), None);
        let mut find = Find {
            open: true,
            needle: "ab".into(),
            ..Default::default()
        };
        find.index(&editor);
        let mut times = Vec::new();
        for i in 340_000..340_031 {
            let now = Instant::now();
            find.jump(&mut editor, i * 3, false);
            times.push(now.elapsed());
            assert_eq!(find.current, Some((i + 1, i * 3)));
        }
        times.sort_unstable();
        println!(
            "QA dense_find samples=31 median={:?} p95={:?}",
            times[15], times[29]
        );
    }
}
