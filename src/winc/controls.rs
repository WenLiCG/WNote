use super::{colors, generated::*};
use cpui::{Color, IconName as I, Response, Ui};

pub fn line(ui: &mut Ui<'_>) {
    let edge = colors(ui).edge;
    ui.row().h(1).w_fill().bg(edge).children(|_| {});
}
pub fn divider(ui: &mut Ui<'_>) {
    let edge = colors(ui).edge;
    ui.column().w(1).h(14).bg(edge).children(|_| {});
}
pub fn caption(ui: &mut Ui<'_>, s: &str) {
    let fg = colors(ui).muted;
    ui.text(s)
        .text_size(UI_FONT_SMALL)
        .text_color(fg)
        .truncate();
}
pub fn glyph_button(ui: &mut Ui<'_>, i: I, tip: &str, on: bool, size: f32) -> Response {
    let t = colors(ui);
    let fg = if on { t.accent } else { t.muted };
    let (_, r) = ui
        .row()
        .size(size, size)
        .rounded(RADIUS_ROW)
        .center()
        .when(on, |s| s.bg(t.tab))
        .hover(move |s| s.bg(if on { t.row } else { t.hover }))
        .active(move |s| s.bg(t.inactive))
        .children_with_response(|ui| ui.glyph(i, if size >= BUTTON { 16. } else { 14. }, fg));
    ui.tooltip(&r, tip);
    r
}
pub fn icon(ui: &mut Ui<'_>, i: I, tip: &str) -> bool {
    glyph_button(ui, i, tip, false, BUTTON_SMALL).clicked()
}
pub fn button(ui: &mut Ui<'_>, s: &str, i: I, accent: bool) -> bool {
    let t = colors(ui);
    let fg = if accent { Color::hex(0xffffff) } else { t.text };
    let (_, r) = ui
        .row()
        .h(31)
        .px(12)
        .gap(6)
        .rounded(RADIUS_ROW)
        .items_center()
        .bg(if accent { t.fill } else { t.hover })
        .hover(move |s| {
            s.bg(if accent {
                t.fill.mix(t.text, 0.12)
            } else {
                t.edge
            })
        })
        .children_with_response(|ui| {
            ui.glyph(i, 15., fg);
            ui.text(s).text_size(UI_FONT).text_color(fg);
        });
    r.clicked()
}
pub fn item(ui: &mut Ui<'_>, name: &str, i: I, selected: bool, hint: &str) -> Response {
    let t = colors(ui);
    let (_, r) = ui
        .row()
        .w_fill()
        .h(BUTTON)
        .px(9)
        .gap(9)
        .items_center()
        .rounded(RADIUS_ROW)
        .when(selected, |s| s.bg(t.row))
        .hover(move |s| s.bg(if selected { t.row } else { t.hover }))
        .children_with_response(|ui| {
            ui.glyph(i, 15., if selected { t.accent } else { t.muted });
            ui.text(name)
                .text_size(UI_FONT)
                .text_color(t.text)
                .w_fill()
                .truncate();
            if !hint.is_empty() {
                caption(ui, hint);
            }
        });
    r
}
pub const CONTROLS_W: f32 = 3. * BUTTON + 4.;
pub fn window_controls(ui: &mut Ui<'_>) {
    let t = colors(ui);
    let maximized = ui.window_maximized();
    let (w, _) = ui.window_size();
    let over_close = ui.pointer().is_some_and(|(x, y)| {
        (w - 2. * ISLAND_MARGIN - BUTTON..w - 2. * ISLAND_MARGIN).contains(&x)
            && (y - ISLAND_MARGIN - TOP_BAR / 2.).abs() <= BUTTON / 2.
    });
    let mut click = |i: I, label: &str, close: bool| {
        let (_, r) = ui
            .row()
            .size(BUTTON, BUTTON)
            .center()
            .rounded(RADIUS_ROW)
            .hover(move |s| s.bg(if close { Color::hex(0xe81123) } else { t.hover }))
            .children_with_response(|ui| {
                ui.glyph(
                    i,
                    if close { 13. } else { 12. },
                    if close && over_close {
                        Color::hex(0xffffff)
                    } else {
                        t.muted
                    },
                );
            });
        ui.tooltip(&r, label);
        r.clicked()
    };
    let min = click(I::Minus, "最小化", false);
    let max = if maximized {
        click(I::WindowRestore, "还原", false)
    } else {
        click(I::WindowMaximize, "最大化", false)
    };
    let close = click(I::Close, "收起到托盘", true);
    if min {
        ui.minimize_window();
    }
    if max {
        ui.set_window_maximized(!maximized);
    }
    if close {
        ui.request_close();
    }
}
