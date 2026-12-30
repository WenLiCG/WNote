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
        // Otherwise Antheia interprets Ctrl+Shift+B as a request to bold the selection.
        doc.passthrough.push(cpui::Shortcut::command('b').shift());
        Self {
            doc,
            appearance: None,
        }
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
        self.doc.dirty()
    }

    pub fn text(&self) -> String {
        self.doc.text()
    }

    pub fn caret_line_col(&self) -> (usize, usize) {
        self.doc.caret_line_col()
    }

    pub fn outline(&self) -> Vec<Heading> {
        self.doc.outline()
    }

    commands! {
        mark_saved(), focus(), select_range(range: Range<usize>), jump_to(at: usize),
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
