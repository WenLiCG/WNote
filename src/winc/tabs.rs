//! A tab strip shared by notes and external files. It only emits intents.
use super::{colors, controls::*, generated::*};
use cpui::{IconName as I, Ui};

pub struct Tab<'a> {
    pub title: &'a str,
    pub hint: &'a str,
    pub dirty: bool,
    pub icon: I,
}
#[derive(Debug, PartialEq)]
pub enum Intent {
    Activate(usize),
    Close(usize),
    Context(usize),
    Move(usize, usize),
    New,
    List,
    Back,
    Forward,
    ExpandSidebar,
    Menu,
}
struct Drag(usize);
#[derive(Default)]
pub struct Strip {
    hover: Option<usize>,
}

// Only measure visible labels. Reserve close/draft space on the active tab,
// then share the remaining pixels without truncating short CJK titles first.
fn fit(
    tabs: &[Tab<'_>],
    active: usize,
    space: f32,
    measure: impl Fn(&str) -> f32,
) -> (usize, Vec<f32>) {
    if tabs.is_empty() {
        return (0, vec![]);
    }
    let capacity = (((space + TAB_GAP) / (TAB_WIDTH_MIN + TAB_GAP)).floor() as usize).max(1);
    let n = tabs.len().min(capacity);
    let start = (active + 1).saturating_sub(n).min(tabs.len() - n);
    let current = active - start;
    let mut widths: Vec<_> = tabs[start..start + n]
        .iter()
        .enumerate()
        .map(|(i, tab)| {
            let mut width = 36. + measure(tab.title).ceil();
            if i == current || tab.dirty {
                width += 23.;
            }
            width.clamp(TAB_WIDTH_MIN, TAB_WIDTH_MAX)
        })
        .collect();
    let room = (space - (n - 1) as f32 * TAB_GAP).max(1.);
    let base = TAB_WIDTH_MIN.min((room / n as f32).floor());
    widths[current] = widths[current].min(room - (n - 1) as f32 * base);
    let extra = room - widths[current] - (n - 1) as f32 * base;
    let need = widths
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != current)
        .map(|(_, w)| *w - base)
        .sum::<f32>();
    if need > extra && need > 0. {
        for (i, w) in widths.iter_mut().enumerate() {
            if i != current {
                *w = (base + (*w - base) * extra / need).floor();
            }
        }
    }
    (start, widths)
}

pub struct Bar<'a> {
    pub width: f32,
    pub tabs: &'a [Tab<'a>],
    pub active: usize,
    pub collapsed: bool,
    pub back: bool,
    pub forward: bool,
}
impl Strip {
    pub fn show(&mut self, ui: &mut Ui<'_>, bar: Bar<'_>) -> Option<Intent> {
        let t = colors(ui);
        let mut action = None;
        let mut hover = None;
        let mut area =
            bar.width - 2. * ISLAND_MARGIN - CONTROLS_W - 2. * (BUTTON_SMALL + 2.) - BUTTON - 28.;
        if bar.collapsed {
            area -= 2. * (BUTTON + 2.);
        }
        let overflow = (TAB_WIDTH_MIN + TAB_GAP) * bar.tabs.len() as f32 - TAB_GAP > area;
        if overflow {
            area -= BUTTON + 2.;
        }
        let (first, widths) = fit(bar.tabs, bar.active, area, |title| {
            let sample = &title[..title.floor_char_boundary(96.min(title.len()))];
            ui.font_system().measure(cpui::Font::ui(UI_FONT), sample)
        });
        ui.row()
            .h(TOP_BAR)
            .w_fill()
            .px(ISLAND_MARGIN)
            .gap(2)
            .items_center()
            .children(|ui| {
                if bar.collapsed {
                    if glyph_button(
                        ui,
                        I::SidebarCollapsed,
                        "展开侧栏  Ctrl+Shift+B",
                        false,
                        BUTTON,
                    )
                    .clicked()
                    {
                        action = Some(Intent::ExpandSidebar);
                    }
                    if glyph_button(ui, I::Menu, "主菜单", false, BUTTON).clicked() {
                        action = Some(Intent::Menu);
                    }
                }
                for (i, tip, enabled, event) in [
                    (I::ArrowLeft, "后退  Alt+←", bar.back, Intent::Back),
                    (I::ArrowRight, "前进  Alt+→", bar.forward, Intent::Forward),
                ] {
                    if enabled {
                        if icon(ui, i, tip) {
                            action = Some(event);
                        }
                    } else {
                        ui.row()
                            .size(BUTTON_SMALL, BUTTON_SMALL)
                            .center()
                            .children(|ui| ui.glyph(i, 14., t.dim));
                    }
                }
                ui.row().gap(TAB_GAP).items_center().children(|ui| {
                    for (offset, &width) in widths.iter().enumerate() {
                        let index = first + offset;
                        let tab = &bar.tabs[index];
                        let selected = index == bar.active;
                        let hot = self.hover == Some(index);
                        let (_, r) = ui
                            .row()
                            .h(TAB_HEIGHT)
                            .w(width)
                            .items_center()
                            .gap(6)
                            .pl(9)
                            .pr(4)
                            .rounded(RADIUS_TAB)
                            .when(selected, |s| s.bg(t.tab))
                            .hover(move |s| s.bg(if selected { t.tab } else { t.hover }))
                            .children_with_response(|ui| {
                                ui.glyph(
                                    tab.icon,
                                    14.,
                                    if tab.icon == I::Hash {
                                        t.accent
                                    } else {
                                        t.muted
                                    },
                                );
                                ui.text(tab.title)
                                    .text_size(UI_FONT)
                                    .text_color(if selected { t.text } else { t.muted })
                                    .w_fill()
                                    .truncate();
                                if selected || hot || tab.dirty {
                                    // Keep the same hit target when the dirty dot becomes a close glyph.
                                    let (_, close) = ui
                                        .row()
                                        .size(17, 17)
                                        .rounded(4)
                                        .center()
                                        .hover(move |s| s.bg(t.edge))
                                        .children_with_response(|ui| {
                                            if tab.dirty && !hot {
                                                ui.row()
                                                    .size(6, 6)
                                                    .rounded(3)
                                                    .bg(t.text)
                                                    .children(|_| {});
                                            } else {
                                                ui.glyph(I::Close, 13., t.muted);
                                            }
                                        });
                                    ui.tooltip(&close, "关闭标签页  Ctrl+W");
                                    if close.clicked() {
                                        action = Some(Intent::Close(index));
                                    }
                                }
                            });
                        if ui.pointer().is_some_and(|(x, y)| r.rect().contains(x, y)) {
                            hover = Some(index);
                        }
                        if r.clicked() && action.is_none() {
                            action = Some(Intent::Activate(index));
                        }
                        if r.middle_clicked() {
                            action = Some(Intent::Close(index));
                        }
                        if r.secondary_clicked() {
                            action = Some(Intent::Context(index));
                        }
                        ui.drag_source(&r, || Drag(index));
                        if let Some(Drag(from)) = ui.drop_target::<Drag>(&r).drop()
                            && from != index
                        {
                            action = Some(Intent::Move(from, index));
                        }
                        ui.tooltip(&r, tab.hint);
                    }
                });
                if glyph_button(ui, I::Plus, "新建临时页  Ctrl+T", false, BUTTON).clicked() {
                    action = Some(Intent::New);
                }
                if overflow
                    && glyph_button(ui, I::ChevronDown, "所有标签页", false, BUTTON).clicked()
                {
                    action = Some(Intent::List);
                }
                let (_, drag) = ui
                    .row()
                    .w_fill()
                    .h(TOP_BAR)
                    .drag_window()
                    .children_with_response(|_| {});
                if drag.secondary_clicked()
                    && let Some((x, y)) = ui.pointer()
                {
                    ui.show_window_menu(x, y);
                }
                window_controls(ui);
            });
        if hover != self.hover {
            self.hover = hover;
            ui.request_repaint();
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_tabs_keep_full_titles_when_space_permits() {
        let tabs: Vec<_> = [
            "从这里开始",
            "工作计划",
            "材料清单",
            "接口说明",
            "出行准备",
            "周会纪要",
        ]
        .into_iter()
        .map(|title| Tab {
            title,
            hint: "",
            dirty: false,
            icon: I::Hash,
        })
        .collect();
        let (_, widths) = fit(&tabs, 0, 635., |label| label.chars().count() as f32 * 13.);
        assert!(widths[0] >= 121.);
        assert!(widths[1..].iter().all(|w| *w >= 85.));
    }
    #[test]
    fn focus_stays_visible_in_narrow_tab_strip() {
        let tabs: Vec<_> = (0..70)
            .map(|_| Tab {
                title: "超长标题有很多内容不能覆盖窗口按钮",
                hint: "",
                dirty: true,
                icon: I::Hash,
            })
            .collect();
        for width in [180., 310., 530., 1080.] {
            for i in 0..tabs.len() {
                let (first, sizes) = fit(&tabs, i, width, |_| 300.);
                assert!((first..first + sizes.len()).contains(&i));
                assert!(sizes.iter().sum::<f32>() + (sizes.len() - 1) as f32 * TAB_GAP <= width);
            }
        }
    }
}
