//! Coordinates user intents. All note mutations go through Notebook.
use super::*;
use crate::editor::Mark;
use crate::winc::{self, colors, controls::*, generated::*, tabs};
use cpui::{FileDialog, IconName as I, Key, KeyCode, Place, Ui};

mod batch;
mod document;
mod file_ui;
mod find;
mod panels;
mod sidebar;
pub(super) use batch::Batch;
use document::FORMATS;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub(super) mode: winc::Mode,
    hidden: bool,
    width: f32,
    pub(super) outline_open: bool,
    outline_width: f32,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: winc::Mode::System,
            hidden: false,
            width: 291.,
            outline_open: false,
            outline_width: 220.,
        }
    }
}
#[derive(Clone, Copy, Default, PartialEq)]
enum Pane {
    #[default]
    Notes,
    Search,
}

#[derive(Default)]
pub(super) struct Workspace {
    pub(super) note_selection: sidebar::NoteSelection,
    pub(super) find: find::Find,
    pending_export: Option<std::rc::Rc<[Summary]>>,
    restore_source: Option<PathBuf>,
    pane: Pane,
    pub(super) hex_grid: bool,
    strip: tabs::Strip,
    anchor: (f32, f32),
    visits: Vec<String>,
    cursor: usize,
    focus_search: bool,
    save_requested: bool,
    title_required: bool,
    folded: bool,
}

fn reveal(path: &Path) -> R {
    explorer()?
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
enum Action {
    Scratch,
    FindStep(bool),
    Batch(Batch, Vec<String>),
    Open(String, bool),
    Tab(usize),
    Navigate(bool),
    Move(usize, usize),
    Close(usize),
    Assign(String, String),
    Files(Vec<PathBuf>, bool),
}

impl Notebook {
    fn perform(&mut self, a: Action) -> R {
        match a {
            Action::Scratch => self.new_scratch(),
            Action::FindStep(back) => {
                self.step_find(back);
                Ok(())
            }
            Action::Batch(kind, ids) => self.begin_batch(kind, &ids),
            Action::Open(id, extra) => self.open_note(id, extra),
            Action::Tab(i) => self.activate(i),
            Action::Navigate(back) => self.navigate(back),
            Action::Move(from, to) => self.move_tab(from, to),
            Action::Close(i) => self.request_close(i),
            Action::Assign(id, p) => self.add_to(&id, &p),
            Action::Files(paths, insert) => {
                self.ready()?;
                if !insert {
                    self.queue.extend(paths);
                    return self.advance_queue();
                }
                if self.page().is_some_and(|p| p.scratch) {
                    return Err("请先按 Ctrl+S 保存临时页，再拖入图片或附件。".into());
                }
                let note = self
                    .note
                    .as_ref()
                    .filter(|_| !self.readonly)
                    .ok_or("请打开一篇可编辑的库内笔记后再插入附件。")?;
                self.attach_files(note.id.clone(), paths)
            }
        }
    }
    fn compose(&mut self) {
        self.chrome.title_required = false;
        self.title.clear();
        self.labels = match &self.scope {
            Scope::Branch { paths, .. } => tag_input::format(paths),
            _ => String::new(),
        };
        self.panel = Some(Panel::New);
    }
    fn properties(&mut self) {
        if let Some(n) = &self.note
            && !n.deleted
        {
            self.chrome.title_required = false;
            self.title = n.title.clone();
            self.labels = tag_input::format(&n.tags);
            self.panel = Some(Panel::Properties);
        }
    }
    fn toggle_source(&mut self) {
        if let Some(p) = self.session.pages.get_mut(self.session.active) {
            if !p.can_render_markdown() {
                return;
            }
            p.view.source = !p.view.source;
            self.editor.set_source_mode(p.view.source);
            self.editor.focus();
        }
    }
    fn paste(&mut self, ui: &Ui<'_>) -> R {
        if self.readonly {
            return Ok(());
        }
        if let Some(text) = ui.clipboard_text().filter(|s| !s.is_empty()) {
            self.editor.insert(&text.replace("\r\n", "\n"));
        } else if let Some(im) = ui.clipboard_image() {
            if self.page().is_some_and(|p| p.scratch) {
                return Err("请先按 Ctrl+S 保存临时页，再粘贴图片。".into());
            }
            let Some(note) = &self.note else {
                self.editor.paste();
                return Ok(());
            };
            let paste = if self.store.sync_enabled()? {
                files::assets::paste_png_for_sync
            } else {
                files::paste_png
            };
            let link = paste(&self.root, &note.id, &im.into_png())?;
            self.editor.insert(&format!("\n{link}\n"));
        } else {
            self.editor.paste();
        }
        Ok(())
    }
    fn frame(&mut self, ui: &mut Ui<'_>) -> R {
        self.directory_frame(ui)?;
        self.cloud_frame(ui);
        self.platform.attach(ui);
        if self.panel.is_none() && !self.queue.is_empty() {
            self.advance_queue()?;
            ui.request_repaint();
        }
        self.track_visit();
        self.editor.set_appearance(colors(ui).dark);
        self.search.poll()?;
        if self.search.busy {
            ui.request_repaint_after(Duration::from_millis(16));
        }
        let mut action = None;
        self.chrome.save_requested = false;
        let panel = self.panel.clone();
        let has_panel = panel.is_some();
        if panel.is_none() {
            if let Some(path) = ui.file_dialog_result("rescue").and_then(|v| v.first()) {
                let dest = self.rescue_copy(path)?;
                self.panel = Some(Panel::Rescue(format!(
                    "当前正文已导出到 {}。原草稿仍待保存。",
                    dest.display()
                )));
                ui.request_repaint();
                return Ok(());
            }
            if let Some(path) = ui
                .file_dialog_result("library")
                .and_then(|list| list.first())
            {
                self.choose_directory(path)?;
                ui.request_repaint();
            }
            if let Some(outcome) = ui.file_dialog_outcome("restore-export")
                && let Some(source) = self.chrome.restore_source.take()
                && let cpui::FileDialogOutcome::Chosen([parent]) = outcome
            {
                self.restore_package(source, parent)?;
                ui.request_repaint();
                return Ok(());
            }
            if let Some(path) = ui
                .file_dialog_result("recover")
                .and_then(|list| list.first())
                && let Some(id) = self.directory.restore_id.take()
            {
                self.recover_file(&id, Some(path))?;
            }
            if ui.key_pressed(Key::F5) && !self.editor.composing() {
                self.request_scan(ui)?;
            }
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
            self.batch_export_result(ui)?;
            if self.supports_outline()
                && !self.editor.composing()
                && ui.input().preedit.is_empty()
                && ui.key_pressed(Key::F3)
            {
                let back = find::shift_pressed(ui, Key::F3);
                // Let the previous target consume text that preceded F3 in
                // this input frame before selecting a different range.
                action = Some(Action::FindStep(back));
            }
            for key in ui.input().shortcuts.clone() {
                // The editor consumes text (including an IME result) later in this frame.
                // Save before switching tabs, but only after that input is visible.
                if key.mods.ctrl && !key.mods.alt && matches!(key.key, KeyCode::Char('s' | 'S')) {
                    self.chrome.save_requested = ui.input().preedit.is_empty();
                    continue;
                }
                if self.editor.composing() {
                    continue;
                }
                if key.mods.alt {
                    if key.key == KeyCode::Named(Key::Left) {
                        action = Some(Action::Navigate(true));
                    }
                    if key.key == KeyCode::Named(Key::Right) {
                        action = Some(Action::Navigate(false));
                    }
                }
                if key.mods.ctrl
                    && key.key == KeyCode::Named(Key::Tab)
                    && !self.session.pages.is_empty()
                {
                    let n = self.session.pages.len();
                    action = Some(Action::Tab(
                        (self.session.active + if key.mods.shift { n - 1 } else { 1 }) % n,
                    ));
                }
                if key.mods.ctrl
                    && !key.mods.alt
                    && !self.editor.composing()
                    && let KeyCode::Char(ch) = key.key
                {
                    match ch.to_ascii_lowercase() {
                        'b' if key.mods.shift => self.toggle_sidebar(),
                        'f' if key.mods.shift => self.set_pane(Pane::Search),
                        'g' if self
                            .page()
                            .is_some_and(|p| matches!(p.mode, Some(OpenMode::Hex(_)))) =>
                        {
                            self.offset_input.clear();
                            self.panel = Some(Panel::HexJump);
                        }
                        'n' => self.compose(),
                        't' => action = Some(Action::Scratch),
                        'f' if self.supports_outline() && ui.input().preedit.is_empty() => {
                            self.open_find();
                        }
                        'q' => self.quit = true,
                        'w' if self.page().is_some() => {
                            action = Some(Action::Close(self.session.active))
                        }
                        'o' => ui.show_file_dialog("open", FileDialog::open_files()),
                        'e' if key.mods.shift => {
                            ui.show_file_dialog("export", FileDialog::open_folder());
                        }
                        'e' => self.toggle_source(),
                        _ => {}
                    }
                }
            }
        }
        let t = colors(ui);
        let available = (ui.window_size().0 - 2. * ISLAND_MARGIN).max(0.);
        let mut sidebar = self
            .session
            .workspace
            .width
            .clamp(206., (available - 460.).clamp(206., 536.));
        let hidden = self.session.workspace.hidden;
        let main_width = if hidden {
            available
        } else {
            available - sidebar - ISLAND_GAP
        };
        ui.column()
            .fill()
            .bg(t.frame)
            .px(ISLAND_MARGIN)
            .pt(ISLAND_MARGIN)
            .children(|ui| -> R {
                if hidden {
                    self.workspace_body(ui, &mut action, main_width)?;
                } else {
                    // The CPUI splitter provides a five-pixel hit target and keyboard resizing.
                    ui.resizable(&mut sidebar)
                        .min(206)
                        .max(536)
                        .min_rest(460)
                        .first(|ui| self.sidebar(ui, &mut action))
                        .second(|ui| {
                            ui.column()
                                .fill()
                                .pl((ISLAND_GAP - 5.).max(0.))
                                .children(|ui| self.workspace_body(ui, &mut action, main_width))
                        })?;
                    self.session.workspace.width = sidebar;
                }
                self.status(ui);
                Ok(())
            })?;
        if self.chrome.save_requested && !self.editor.composing() {
            self.save_or_resolve()?;
            ui.request_repaint();
        }
        if let Some(panel) = panel {
            self.dialog(ui, panel)?;
        } else if let Some(a) = action
            && self.panel.is_none()
        {
            self.perform(a)?;
            ui.request_repaint();
        }
        if self.panel.is_some() && !has_panel {
            self.chrome.anchor = ui.pointer().unwrap_or((ISLAND_MARGIN, TOP_BAR));
            ui.request_repaint();
        }
        // CPUI calls App::update on platform wakes, not after every UI action.
        // A menu/keyboard quit must be returned in the frame that received it.
        if std::mem::take(&mut self.quit) {
            if self.prepare_quit()? {
                ui.quit();
            } else {
                ui.request_repaint();
            }
        } else if !self.busy() && !matches!(self.panel, Some(Panel::Error(_))) {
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
        self.cloud.dismiss_login();
        if self.busy() {
            self.platform.hide();
            return false;
        }
        match self.flush() {
            Ok(()) => self.platform.hide(),
            Err(e) => self.fail(e),
        }
        false
    }
    fn update(&mut self, app: &mut cpui::AppControl<'_>) {
        if self.platform.update(app) {
            if self.busy() {
                app.focus_window(cpui::Window::MAIN);
                return;
            }
            match self.prepare_quit() {
                Ok(true) => app.quit(),
                Ok(false) => app.focus_window(cpui::Window::MAIN),
                Err(e) => {
                    self.fail(e);
                    app.focus_window(cpui::Window::MAIN);
                }
            }
        }
    }
}
