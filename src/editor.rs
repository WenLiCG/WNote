//! The shell owns persistence and session state. Antheia owns the active
//! document, selection, undo history, IME composition and rendering.

use std::ops::Range;
use std::path::PathBuf;

pub(crate) use antheia_engine::Mark;
use antheia_engine::{text::Selection, typeset::Color};
use antheia_theme::Rgb;
use antheia_view::{DocEditor, Fonts, api::Heading};
use cpui::{Frame, Rect, Sizing, Ui};

use crate::winc::generated::{dark, light};

pub(crate) fn fonts() -> Fonts {
    let ui = vec!["Segoe UI".into(), "Microsoft YaHei UI".into()];
    Fonts {
        prose: ui.clone(),
        english: ui.clone(),
        ui,
        mono: vec!["Consolas".into()],
        math: vec!["Cambria Math".into()],
        ..Default::default()
    }
}

pub(crate) struct Editor {
    doc: DocEditor,
    appearance: Option<bool>,
    saved_state: u64,
}

// Expose just the selected editing operations, never DocEditor::save.
macro_rules! commands {
    ($($name:ident($($arg:ident: $ty:ty),*)),* $(,)?) => {$(
        pub fn $name(&mut self, $($arg: $ty),*) {
            self.doc.$name($($arg),*);
        }
    )*};
}

impl Editor {
    pub fn new(text: &str, path: Option<PathBuf>) -> Self {
        let mut doc = DocEditor::new(text, path);
        // Fill the pane between Antheia's normal gutters. Wrapping, hit testing
        // and the IME caret then share a fixed left edge as sidebars toggle.
        doc.body_width = 1.0;
        // Otherwise Antheia interprets Ctrl+Shift+B as a request to bold the selection.
        doc.passthrough.push(cpui::Shortcut::command('b').shift());
        Self {
            saved_state: doc.engine.buffer().history_state(),
            doc,
            appearance: None,
        }
    }

    pub fn set_path(&mut self, path: Option<PathBuf>) {
        self.doc.engine.set_doc_path(path.clone());
        self.doc.path = path;
    }

    pub fn set_appearance(&mut self, dark: bool) {
        if self.appearance == Some(dark) {
            return;
        }
        macro_rules! token {
            ($name:ident) => {
                if dark { dark::$name } else { light::$name }
            };
        }
        let mut theme = if dark {
            antheia_theme::DARK.clone()
        } else {
            antheia_theme::LIGHT.clone()
        };
        theme.bg = Rgb::hex(token!(CARD));
        theme.text = Rgb::hex(token!(TEXT));
        theme.text_muted = Rgb::hex(token!(TEXT_MUTED));
        theme.syntax.plain = theme.text;
        theme.accent = Rgb::hex(token!(ACCENT));
        theme.caret = theme.text;
        theme.scrollbar_thumb = Rgb::hex(token!(TEXT_DIM));
        theme.danger = Rgb::hex(token!(ERROR));
        self.doc.set_theme(&theme);
        // Antheia normally applies transparency. These colors already include
        // the background, so use them directly for a seamless selection.
        self.doc.palette.selection = Color::hex(token!(SELECTION));
        self.doc.palette.check = Color::hex(token!(ACCENT_FILL));
        self.doc.palette.check_mark = Color::hex(0xffffff);
        self.appearance = Some(dark);
    }

    pub fn set_font_size(&mut self, size: f32) {
        let size = size.clamp(11.0, 28.0);
        if self.doc.base != size {
            self.doc.set_font_size(size);
        }
    }

    pub fn set_source_mode(&mut self, on: bool) {
        if self.doc.source_mode() != on {
            self.doc.set_source_mode(on);
        }
    }

    pub fn set_readonly(&mut self, on: bool) {
        if self.doc.engine.readonly != on {
            self.doc.set_readonly(on);
        }
    }

    /// Selection endpoints are UTF-8 byte offsets. Keep reversed selections.
    pub fn restore(&mut self, anchor: usize, head: usize, y: f32) {
        self.doc.engine.set_selection(Selection::new(anchor, head));
        self.doc.scroll_y = y.max(0.0);
    }

    pub fn position(&self) -> (usize, usize, f32) {
        let sel = self.doc.engine.buffer().selection();
        (sel.anchor, sel.head, self.doc.scroll_y)
    }

    pub fn composing(&self) -> bool {
        self.doc.ime.marked().is_some()
    }

    pub fn generation(&self) -> u64 {
        self.doc.engine.buffer().generation()
    }

    pub fn dirty(&self) -> bool {
        self.saved_state != self.doc.engine.buffer().history_state()
    }

    pub fn mark_saved(&mut self) {
        self.doc.mark_saved();
        self.saved_state = self.doc.engine.buffer().history_state();
    }

    pub fn text(&self) -> String {
        self.doc.text()
    }

    pub fn slice(&self, bytes: Range<usize>) -> std::borrow::Cow<'_, str> {
        self.doc.engine.buffer().slice(bytes)
    }

    pub fn short_selection(&self) -> Option<String> {
        let (a, b, _) = self.position();
        if !(1..=1024).contains(&a.abs_diff(b)) {
            return None;
        }
        let (_, selected) = self.doc.selected();
        (!selected.contains(['\r', '\n'])).then_some(selected)
    }

    pub fn caret_line_col(&self) -> (usize, usize) {
        self.doc.caret_line_col()
    }

    pub fn outline(&self) -> Vec<Heading> {
        self.doc.outline()
    }

    commands! {
        focus(), select_range(range: Range<usize>), jump_to(at: usize),
        set_highlights(ranges: Vec<Range<usize>>),
        copy(), paste(), cut(), undo(), redo(), select_all(), insert(text: &str),
        format(mark: Mark), toggle_line_prefix(prefix: &str), set_heading(level: u8),
    }

    pub fn show(&mut self, ui: &mut Ui<'_>, modal: bool) -> Rect {
        self.doc.waker = Some(ui.waker());
        self.doc.modal = modal;
        self.doc.show(ui, 1, Sizing::FILL, Sizing::FILL).0.rect()
    }

    pub fn paint(&mut self, frame: &mut Frame<'_>, rect: Rect) {
        self.doc.paint(frame, rect);
    }

    pub fn take_paste(&mut self) -> bool {
        std::mem::take(&mut self.doc.paste_request)
    }

    pub fn take_context(&mut self) -> Option<(f32, f32)> {
        self.doc.context_request.take()
    }

    pub fn take_link(&mut self) -> Option<String> {
        self.doc.link_request.take()
    }

    #[cfg(test)]
    pub fn raw(&mut self) -> &mut DocEditor {
        &mut self.doc
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pane {
        editor: Editor,
        left: f32,
        right: f32,
        area: Rect,
    }

    impl cpui::App for Pane {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            ui.row()
                .fill()
                .pl(self.left)
                .pr(self.right)
                .children(|ui| self.area = self.editor.show(ui, false));
        }

        fn paint(&mut self, _: u32, frame: &mut Frame<'_>, rect: Rect) {
            self.editor.paint(frame, rect);
        }
    }

    #[test]
    fn left_gutter_tracks_the_pane_for_typing_and_pointer_hits() {
        let mut pane = Pane {
            editor: Editor::new("中文测试", None),
            left: 0.,
            right: 0.,
            area: Rect::default(),
        };
        let mut ctx = cpui::Context::new(crate::winc::theme(false));
        for (left, right, size, scale, source) in [
            (0., 0., 16., 1., false),
            (280., 0., 12., 1., false),
            (280., 280., 28., 1.5, true),
            (0., 280., 16., 1.5, false),
        ] {
            let mut target =
                cpui::Offscreen::with_fonts(1320., 300., scale, &fonts().font_set()).unwrap();
            pane.left = left;
            pane.right = right;
            pane.editor.set_font_size(size);
            pane.editor.set_source_mode(source);
            pane.editor.restore(0, 0, 0.);
            pane.editor.focus();
            for _ in 0..3 {
                ctx.frame(&mut target, &mut pane);
            }
            let caret = ctx.frame(&mut target, &mut pane).ime_area.unwrap();
            assert!((pane.area.x - left).abs() <= 1.);
            assert!((pane.area.w - (1320. - left - right)).abs() <= 1.);
            let layout = pane.editor.doc.engine.laid().unwrap();
            let x0 = layout.point_of(0).unwrap().0;
            let x1 = layout.point_of("中".len()).unwrap().0;
            let gutter = caret.x - pane.area.x - x0;
            assert!((gutter - antheia_view::editor::PAD_X).abs() <= 1.);
            ctx.input.pointer = Some((caret.x + x1 - x0, caret.y + caret.h / 2.));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.frame(&mut target, &mut pane);
            ctx.input.down = false;
            ctx.input.released = true;
            ctx.frame(&mut target, &mut pane);
            assert_eq!(pane.editor.position().1, "中".len());
            assert!(!pane.editor.dirty());
        }
    }

    #[test]
    fn clipboard_png_and_all_preview_formats_reach_the_editor() {
        use std::time::{Duration, Instant};
        struct Picture(PathBuf);
        impl Drop for Picture {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }

        let mut target = cpui::Offscreen::with_fonts(1024., 300., 1., &fonts().font_set()).unwrap();
        for ext in ["png", "jpg", "gif", "webp", "bmp"] {
            let name = format!("wnote-preview-{}.{ext}", ulid::Ulid::new());
            let pic = Picture(std::env::temp_dir().join(&name));
            if ext == "png" {
                let bitmap = cpui::Bitmap::from_rgba(48, 24, vec![255; 48 * 24 * 4]).unwrap();
                let clip = cpui::ClipboardImage::from_bitmap(&bitmap).unwrap();
                std::fs::write(&pic.0, clip.into_png()).unwrap();
            } else {
                image::DynamicImage::new_rgb8(48, 24).save(&pic.0).unwrap();
            }
            let mut pane = Pane {
                editor: Editor::new(&format!("![图]({name})"), Some(pic.0.with_extension("md"))),
                left: 0.,
                right: 0.,
                area: Rect::default(),
            };
            pane.editor.set_readonly(true);
            let mut ctx = cpui::Context::new(crate::winc::theme(false));
            let deadline = Instant::now() + Duration::from_secs(10);
            while pane.editor.doc.engine.image_pixels(&pic.0).is_none() {
                ctx.frame(&mut target, &mut pane);
                assert!(!pane.editor.doc.engine.image_failed(&pic.0), "{ext}");
                assert!(Instant::now() < deadline, "{ext} preview timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
            ctx.frame(&mut target, &mut pane);
            assert_eq!(pane.editor.doc.engine.image_pixels(&pic.0), Some((48, 24)));
            assert!(!pane.editor.dirty());
        }
    }

    #[test]
    fn ime_cancel_restores_selection_and_redo_commit_becomes_one_step() {
        let mut editor = Editor::new("a中c", None);
        editor.restore(4, 1, 0.);
        editor.insert("old");
        editor.undo();
        assert!(!editor.dirty());
        for cancel in [true, false] {
            let ed = editor.raw();
            for pinyin in ["n", "ni", "ni'h", "ni'hao"] {
                ed.ime.set_marked(&mut ed.engine, None, pinyin, Some(1..1));
            }
            if cancel {
                ed.ime.set_marked(&mut ed.engine, None, "", None);
                ed.ime.unmark(&ed.engine);
                assert_eq!(editor.text(), "a中c");
                assert_eq!(editor.position(), (4, 1, 0.));
                assert!(!editor.dirty());
                editor.redo();
                assert_eq!(editor.text(), "aoldc");
            } else {
                ed.ime.commit(&mut ed.engine, None, "你好", ed.typing);
                assert_eq!(editor.text(), "a你好c");
                assert!(editor.dirty());
            }
            editor.undo();
            assert_eq!(editor.text(), "a中c");
            assert_eq!(editor.position(), (4, 1, 0.));
            assert!(!editor.dirty());
        }
        editor.redo();
        assert_eq!(editor.text(), "a你好c");
    }

    #[test]
    fn ime_does_not_merge_with_adjacent_typing() {
        let mut editor = Editor::new("", None);
        editor.insert("a");
        let ed = editor.raw();
        ed.ime.set_marked(&mut ed.engine, None, "ni", None);
        ed.ime.commit(&mut ed.engine, None, "你", ed.typing);
        editor.insert("b");
        for expected in ["a你", "a", ""] {
            editor.undo();
            assert_eq!(editor.text(), expected);
        }
        for expected in ["a", "a你", "a你b"] {
            editor.redo();
            assert_eq!(editor.text(), expected);
        }
    }

    #[test]
    fn input_and_paste_follow_their_order_within_a_frame() {
        struct Host(Editor);
        impl cpui::App for Host {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.0.show(ui, false);
                if self.0.take_paste() {
                    // Stand in for a host choosing an image over clipboard text.
                    self.0.insert("IMG");
                }
            }
            fn paint(&mut self, _: u32, frame: &mut Frame<'_>, rect: Rect) {
                self.0.paint(frame, rect);
            }
        }
        use cpui::{Context, Key, Offscreen, Shortcut};
        let mut host = Host(Editor::new("a", None));
        host.0.restore(1, 1, 0.);
        host.0.focus();
        let mut ctx = Context::new(crate::winc::theme(false));
        let mut target = Offscreen::with_fonts(500., 300., 1., &fonts().font_set()).unwrap();
        for _ in 0..3 {
            ctx.frame(&mut target, &mut host);
        }
        let backspace = Shortcut::new(Key::Backspace);
        ctx.input.text.push('x');
        ctx.input.push_shortcut(backspace);
        ctx.input.text.push('y');
        ctx.input.push_shortcut(backspace);
        ctx.input.text.push('z');
        ctx.frame(&mut target, &mut host);
        assert_eq!(host.0.text(), "az");
        ctx.input.text.push('前');
        ctx.input.push_shortcut(Shortcut::command('v'));
        ctx.input.push_paste_text("clipboard");
        ctx.input.push_shortcut(backspace);
        ctx.input.text.push('后');
        for _ in 0..2 {
            ctx.frame(&mut target, &mut host);
        }
        assert_eq!(host.0.text(), "az前IM后");
        ctx.input.push_shortcut(Shortcut::command('v').shift());
        ctx.input.push_paste_text("纯文本");
        ctx.frame(&mut target, &mut host);
        assert_eq!(host.0.text(), "az前IM后纯文本");
        host.0.restore(2, 1, 0.);
        host.0.mark_saved();
        ctx.input.preedit.push('n');
        ctx.frame(&mut target, &mut host);
        assert!(host.0.composing());
        ctx.input.preedit.clear();
        ctx.input.push_shortcut(backspace);
        ctx.frame(&mut target, &mut host);
        assert_eq!(host.0.text(), "az前IM后纯文本");
        assert_eq!(host.0.position(), (2, 1, 0.));
        assert!(!host.0.dirty());

        let end = host.0.text().len();
        host.0.restore(end, end, 0.);
        for shortcut in [
            Shortcut::command('v').shift(),
            Shortcut::new(Key::Insert).shift(),
        ] {
            let before = host.0.text();
            ctx.input.push_shortcut(shortcut);
            ctx.input.push_paste_text("(");
            ctx.frame(&mut target, &mut host);
            assert_eq!(host.0.text(), format!("{before}("));
        }
        for clipboard in ["剪贴板", ""] {
            let before = host.0.text();
            ctx.input.text.push('前');
            ctx.input.push_shortcut(Shortcut::command('v'));
            ctx.input.push_paste_text(clipboard);
            // A direct IME commit adds no shortcut after the paste.
            ctx.input.text.push_str("上屏");
            ctx.frame(&mut target, &mut host);
            assert_eq!(host.0.text(), format!("{before}前IMG上屏"));
        }
        let before = host.0.text();
        ctx.input.text.push('(');
        ctx.frame(&mut target, &mut host);
        assert_eq!(host.0.text(), format!("{before}()"));
    }

    #[test]
    fn appearance_reuses_the_theme_and_preserves_document_state() {
        let mut editor = Editor::new("# 栖页\n\n正文", None);
        editor.restore("# 栖页".len(), 2, 48.);
        let before = editor.generation();
        editor.set_appearance(false);
        assert_eq!(editor.raw().theme.surface, Color::hex(light::CARD));
        let token = editor.raw().theme.token.clone();
        editor.set_appearance(false);
        assert!(std::sync::Arc::ptr_eq(&token, &editor.raw().theme.token));
        editor.set_appearance(true);
        assert_eq!(editor.raw().theme.surface, Color::hex(dark::CARD));
        assert_eq!(editor.raw().palette.selection, Color::hex(dark::SELECTION));
        assert_eq!(editor.position(), ("# 栖页".len(), 2, 48.));
        assert_eq!(editor.generation(), before);
        assert_eq!(editor.outline()[0].title, "栖页");
    }
}
