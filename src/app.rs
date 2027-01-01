use crate::editor::{Editor, fonts};
use crate::{
    backup, files,
    platform::{self, Platform},
    store::{Note, Store, Summary, Tag},
};
use antheia_io::Eol;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

mod batch_export;
mod cloud;
mod directory;
mod monitor;
mod outside;
mod recovery;
mod tag_input;
#[cfg(test)]
mod tests;
mod ui;
mod watcher;
use outside::OpenMode;

type R<T = ()> = Result<T, String>;
const DB: &str = "library.sqlite";
const WELCOME: &str = include_str!("welcome.md");

fn explorer() -> R<std::process::Command> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
    let mut buf = [0u16; 1024];
    // SAFETY: the buffer is writable for the full length passed to Windows.
    let n = unsafe { GetSystemWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return Err("无法确定 Windows 系统目录".into());
    }
    let root = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n]));
    Ok(std::process::Command::new(root.join("explorer.exe")))
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct View {
    head: usize,
    anchor: usize,
    y: f32,
    source: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Page {
    id: String,
    title: String,
    pinned: bool,
    #[serde(default)]
    scratch: bool,
    path: Option<PathBuf>,
    file: Option<files::External>,
    #[serde(default)]
    mode: Option<OpenMode>,
    draft: Option<String>,
    view: View,
}

#[derive(Default, Serialize, Deserialize)]
struct Session {
    #[serde(default)]
    workspace: ui::Preferences,
    pages: Vec<Page>,
    active: usize,
    history: HashMap<String, View>,
    collapsed: HashSet<String>,
    zoom: u8,
}

#[derive(Clone, PartialEq, Default)]
enum Scope {
    #[default]
    All,
    Empty,
    Drafts,
    Trash,
    Missing,
    Branch {
        paths: Vec<String>,
        any: bool,
    },
}
impl Scope {
    fn branch(path: &str) -> Self {
        Self::Branch {
            paths: vec![path.to_owned()],
            any: false,
        }
    }
    fn choose(&mut self, path: &str, multi: bool) {
        if multi && let Self::Branch { paths, .. } = self {
            if paths.iter().any(|p| p == path) {
                paths.retain(|p| p != path);
            } else {
                paths.push(path.to_owned());
            }
            if paths.is_empty() {
                *self = Self::All;
            }
        } else {
            *self = Self::branch(path);
        }
    }
    fn includes(&self, n: &Summary) -> bool {
        if n.unavailable {
            return if n.deleted {
                matches!(self, Self::Trash)
            } else {
                matches!(self, Self::Missing) || matches!(self, Self::Drafts) && n.dirty
            };
        }
        match self {
            Self::Missing => false,
            Self::All => !n.deleted,
            Self::Drafts => n.dirty && !n.deleted,
            Self::Empty => !n.deleted && n.tags.is_empty(),
            Self::Trash => n.deleted,
            Self::Branch { paths, any } => {
                !n.deleted
                    && if *any {
                        paths.iter().any(|p| n.in_branch(p))
                    } else {
                        paths.iter().all(|p| n.in_branch(p))
                    }
            }
        }
    }
}

#[derive(Clone)]
enum Panel {
    TabActions(usize),
    OpenAs(PathBuf),
    ChangeView(OpenMode),
    HexJump,
    Switcher,
    Format,
    Note(String),
    Tag(String),
    Menu,
    Cloud,
    KeepCloudCopies,
    Directory(crate::library::Summary),
    Portable(PathBuf),
    WebLink(String),
    Recover(String),
    Conflict(String),
    Busy,
    New,
    Batch(ui::Batch, std::rc::Rc<[Summary]>),
    Properties,
    AddTag,
    Rename(String),
    Remove(String),
    Trash(String),
    Close,
    ExitScratch,
    Error(String),
    Rescue(String),
    ConfirmQuit,
    About,
    Info(String, String),
    Context,
}

struct Search {
    input: mpsc::Sender<(u64, String)>,
    output: mpsc::Receiver<(u64, R<HashSet<String>>)>,
    seq: u64,
    busy: bool,
    hits: Option<HashSet<String>>,
}
impl Search {
    fn new(path: PathBuf) -> Self {
        let (input, rx) = mpsc::channel::<(u64, String)>();
        let (tx, output) = mpsc::channel();
        std::thread::spawn(move || {
            let mut db = Store::open_reader(&path);
            while let Ok(mut req) = rx.recv() {
                while let Ok(new) = rx.try_recv() {
                    req = new;
                }
                if db.is_err() {
                    db = Store::open_reader(&path);
                }
                let hits = db
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|db| db.search(&req.1))
                    .map(|ids| ids.into_iter().collect());
                if tx.send((req.0, hits)).is_err() {
                    break;
                }
            }
        });
        Self {
            input,
            output,
            seq: 0,
            busy: false,
            hits: None,
        }
    }
    fn find(&mut self, q: &str) {
        self.seq += 1;
        let q = q.trim();
        self.busy = !q.is_empty();
        if self.busy {
            // poll reports a disconnected worker and clears stale hits.
            let _ = self.input.send((self.seq, q.to_owned()));
        } else {
            self.hits = None;
        }
    }
    fn poll(&mut self) -> R {
        while self.busy {
            let result = match self.output.try_recv() {
                Ok((n, _)) if n != self.seq => continue,
                Ok((_, result)) => result,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => Err("搜索线程已停止，请重新打开笔记库".into()),
            };
            self.busy = false;
            // A failed search must not make the preceding list actionable.
            match result {
                Ok(hits) => self.hits = Some(hits),
                Err(error) => {
                    self.hits = Some(HashSet::new());
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}
struct Notebook {
    cloud: cloud::Cloud,
    directory: directory::Directory,
    root: PathBuf,
    store: Store,
    platform: Platform,
    session: Session,
    notes: Vec<Summary>,
    tags: Vec<Tag>,
    note: Option<Note>,
    note_eol: Eol,
    editor: Editor,
    readonly: bool,
    missing: bool,
    scope: Scope,
    query: String,
    search: Search,
    panel: Option<Panel>,
    title: String,
    labels: String,
    pending: Option<(Instant, Instant, u64)>,
    save_failed: bool,
    quit: bool,
    chrome: ui::Workspace,
    toast: Option<(Instant, String)>,
    queue: std::collections::VecDeque<PathBuf>,
    offset_input: String,
}
impl Notebook {
    fn open(root: PathBuf, platform: Platform) -> R<Self> {
        Self::open_library(root, platform, true)
    }
    fn open_library(root: PathBuf, platform: Platform, welcome: bool) -> R<Self> {
        let path = root.join(DB);
        let first = !path.exists();
        let (store, stored, recovery) = recovery::open(&path)?;
        if first && welcome && !directory::contains_markdown(&root)? {
            store.create("从这里开始", WELCOME, &["WNote/入门".into()])?;
        }
        let fresh = stored.is_none();
        let mut session = stored.unwrap_or_else(|| Session {
            zoom: 16,
            ..Default::default()
        });
        session.zoom = session.zoom.clamp(12, 28);
        let (notes, tags) = store.catalog()?;
        // The library and the local session use separate databases. A crash after
        // publishing but before clearing the scratch flag must not publish twice.
        for page in session.pages.iter_mut().filter(|p| p.scratch) {
            if notes.iter().any(|n| n.id == page.id) {
                if store
                    .load_saved(&page.id)
                    .is_ok_and(|n| Some(n.body) == page.draft)
                {
                    page.scratch = false;
                    page.draft = None;
                } else {
                    page.id = crate::store::new_id();
                }
            }
        }
        if fresh && let Some(n) = notes.iter().find(|n| !n.deleted) {
            session.pages.push(Page {
                id: n.id.clone(),
                ..Default::default()
            });
        }
        session.active = session.active.min(session.pages.len().saturating_sub(1));
        let mut nb = Self {
            cloud: cloud::Cloud::open(&root),
            directory: directory::Directory::default(),
            root,
            store,
            session,
            platform,
            notes,
            tags,
            note: None,
            note_eol: Eol::Lf,
            editor: Editor::new("", None),
            readonly: true,
            missing: false,
            scope: Scope::All,
            query: String::new(),
            search: Search::new(path),
            panel: None,
            title: String::new(),
            labels: String::new(),
            pending: None,
            save_failed: false,
            quit: false,
            chrome: ui::Workspace::default(),
            toast: None,
            queue: Default::default(),
            offset_input: String::new(),
        };
        nb.load_current();
        if let Some(dir) = recovery {
            nb.panel = Some(Panel::Info(
                "已重新打开笔记库".into(),
                format!(
                    "上次会话损坏，已单独保留。临时页和外部文件的未保存内容可能需要从原会话找回。\n\n{}",
                    dir.display()
                ),
            ));
        }
        Ok(nb)
    }
    fn page(&self) -> Option<&Page> {
        self.session.pages.get(self.session.active)
    }
    fn dirty(&self) -> bool {
        self.editor.dirty()
            || self.note.as_ref().is_some_and(|n| n.dirty)
            || self.page().is_some_and(|p| p.draft.is_some())
    }
    fn refresh(&mut self) -> R {
        (self.notes, self.tags) = self.store.catalog()?;
        self.chrome.note_selection.needs_sync = true;
        if self.scope == Scope::Missing && !self.notes.iter().any(|n| n.unavailable && !n.deleted) {
            self.scope = Scope::All;
        }
        self.search.find(&self.query);
        for page in &mut self.session.pages {
            if let Some(n) = self.notes.iter().find(|n| n.id == page.id) {
                page.title = n.title.clone();
            }
        }
        if let Some(note) = &mut self.note
            && let Some(n) = self.notes.iter().find(|n| n.id == note.id)
        {
            note.tags = n.tags.clone();
            if !n.dirty || note.title == note.saved_title {
                note.saved_title.clone_from(&n.title);
            }
            note.title = n.title.clone();
        }
        Ok(())
    }
    fn load_current(&mut self) {
        self.chrome.note_selection.clear();
        self.load_page(true);
    }
    fn load_page(&mut self, focus: bool) {
        self.chrome.find.reset(focus);
        self.chrome.hex_grid = false;
        self.note = None;
        self.readonly = false;
        self.missing = false;
        self.pending = None;
        let Some(page) = self.session.pages.get_mut(self.session.active) else {
            self.readonly = true;
            self.editor = Editor::new("", None);
            return;
        };
        let mut path = page.path.clone();
        let result = if page.scratch {
            Ok(page.draft.clone().unwrap_or_default())
        } else if page.path.is_none() {
            path = self.store.document_path(&page.id).ok();
            self.store.load(&page.id).map(|mut note| {
                page.title = note.title.clone();
                self.readonly = note.deleted;
                let text = std::mem::take(&mut note.body);
                self.note_eol = Eol::detect(&text);
                self.note = Some(note);
                if text.contains('\r') {
                    Eol::normalize(&text)
                } else {
                    text
                }
            })
        } else {
            page.external_contents(&self.root).map(|(text, readonly)| {
                self.readonly = readonly;
                text
            })
        };
        let text = result.unwrap_or_else(|e| {
            self.readonly = true;
            self.missing = true;
            format!("## 暂时无法打开\n\n    {e}\n\n可重新打开文件，或关闭这个标签页。")
        });
        self.chrome.hex_grid =
            !self.missing && page.draft.is_none() && matches!(page.mode, Some(OpenMode::Hex(_)));
        let v = &page.view;
        let mut editor = Editor::new(&text, path);
        editor.set_font_size(page.font_size(self.session.zoom));
        editor.set_source_mode(!self.missing && (page.force_source() || v.source));
        editor.set_readonly(self.readonly);
        editor.restore(
            text.floor_char_boundary(v.anchor.min(text.len())),
            text.floor_char_boundary(v.head.min(text.len())),
            v.y,
        );
        editor.mark_saved();
        if focus {
            editor.focus();
        }
        self.editor = editor;
    }
    // Markdown drafts, conflict digests and saved files all use disk line endings.
    // Selection, layout and undo use the editor's LF-only byte offsets.
    fn note_body(editor: &Editor, eol: Eol) -> String {
        let text = editor.text();
        match eol {
            Eol::Lf => text,
            Eol::Crlf => eol.apply(&text).into_owned(),
        }
    }
    fn ready(&self) -> R {
        if self.editor.composing() {
            Err("请先完成输入法组字。".into())
        } else {
            Ok(())
        }
    }
    fn remember(&mut self) {
        if self.missing {
            return;
        }
        if let Some(page) = self.session.pages.get_mut(self.session.active) {
            (page.view.anchor, page.view.head, page.view.y) = self.editor.position();
            if page.path.is_none() && !page.scratch {
                self.session
                    .history
                    .insert(page.id.clone(), page.view.clone());
            }
        }
    }
    fn session_write(&self) -> R {
        self.store
            .set_session(&serde_json::to_string(&self.session).map_err(|e| e.to_string())?)
    }
    // A checkpoint never writes through to an external file or advances a saved revision.
    fn flush(&mut self) -> R {
        self.ready()?;
        let result = self.checkpoint();
        self.save_failed = result.is_err();
        result
    }
    fn checkpoint(&mut self) -> R {
        self.remember();
        let changed = self.editor.dirty() && !self.readonly;
        if changed {
            if let Some(n) = &mut self.note {
                n.body = Self::note_body(&self.editor, self.note_eol);
                self.store.draft(n)?;
                n.body = String::new();
                n.dirty = true;
            } else if let Some(p) = self.session.pages.get_mut(self.session.active) {
                let text = self.editor.text();
                p.draft = (!p.scratch || !text.is_empty()).then_some(text);
            }
        }
        self.session_write()?;
        if changed {
            self.editor.mark_saved();
            if self.note.is_some() {
                self.refresh()?;
            }
        }
        self.pending = None;
        Ok(())
    }
    fn autosave(&mut self, ui: &mut cpui::Ui<'_>) -> R {
        if self.save_failed || self.readonly || !self.editor.dirty() || self.editor.composing() {
            return Ok(());
        }
        let gen_id = self.editor.generation();
        let now = Instant::now();
        let (first, last, g) = self.pending.get_or_insert((now, now, gen_id));
        if *g != gen_id {
            *last = now;
            *g = gen_id;
        }
        let due = (*first + Duration::from_secs(2)).min(*last + Duration::from_millis(650));
        if now >= due {
            self.pending = None;
            self.flush()?;
        } else {
            ui.request_repaint_after(due - now);
        }
        Ok(())
    }
    fn save_or_resolve(&mut self) -> R {
        if let Some(n) = self.note.as_ref()
            && let Some(row) = self.notes.iter().find(|item| item.id == n.id)
            && (row.unavailable || row.conflict)
        {
            self.panel = Some(if row.unavailable {
                Panel::Recover(n.id.clone())
            } else {
                Panel::Conflict(n.id.clone())
            });
            return Ok(());
        }
        self.save()
    }
    fn save(&mut self) -> R {
        if self.readonly || self.page().is_none() {
            return Ok(());
        }
        self.flush()?;
        if self.page().is_some_and(|p| p.scratch) {
            return self.save_scratch();
        }
        if !self.dirty() {
            return Ok(());
        }
        if let Some(n) = &mut self.note {
            n.body = Self::note_body(&self.editor, self.note_eol);
            self.store.save_current(n)?;
            n.body = String::new();
            n.dirty = false;
            self.refresh()?;
        } else {
            let p = &mut self.session.pages[self.session.active];
            let file = p.file.as_mut().ok_or("外部文件记录不完整，请另存副本")?;
            outside::check_writable(
                &self.root,
                &self.store,
                p.path.as_deref().ok_or("没有原文件路径")?,
                file,
            )?;
            files::save_external(file, p.draft.as_deref().ok_or("草稿不存在")?)?;
            p.draft = None;
            self.session_write()?;
        }
        self.notice("已保存");
        self.cloud.soon();
        Ok(())
    }
    fn notice(&mut self, msg: &str) {
        self.toast = Some((Instant::now(), msg.into()));
    }
    // Keep the previous editor alive until its pending text has reached storage.
    // A clean switch persists both views once, after the destination is loaded.
    fn before_switch(&mut self) -> R {
        self.ready()?;
        if self.editor.dirty() {
            self.flush()
        } else {
            self.remember();
            Ok(())
        }
    }
    fn activate(&mut self, index: usize) -> R {
        if index != self.session.active || self.missing {
            self.before_switch()?;
            self.session.active = index;
            self.load_current();
            self.session_write()?;
        }
        Ok(())
    }
    fn open_page(&mut self, mut page: Page) -> R {
        if let Some(i) = self.session.pages.iter().position(|p| p.id == page.id) {
            if page.pinned {
                self.session.pages[i].pinned = true;
                self.session_write()?;
            }
            return self.activate(i);
        }
        self.before_switch()?;
        if let Some(v) = self.session.history.get(&page.id) {
            page.view = v.clone();
        }
        if !page.pinned
            && let Some(i) = self.session.pages.iter().position(|p| !p.pinned)
        {
            self.session.pages[i] = page;
            self.session.active = i;
        } else {
            self.session.active = self.session.pages.len();
            self.session.pages.push(page);
        }
        self.load_current();
        self.session_write()
    }
    fn open_note(&mut self, id: String, pinned: bool) -> R {
        self.open_page(Page {
            id,
            pinned,
            ..Default::default()
        })
    }
    fn new_scratch(&mut self) -> R {
        let mut number = 1;
        let title = loop {
            let name = format!("未命名 {number}");
            if !self.session.pages.iter().any(|p| p.title == name) {
                break name;
            }
            number += 1;
        };
        self.open_page(Page {
            id: crate::store::new_id(),
            title,
            pinned: true,
            scratch: true,
            ..Default::default()
        })?;
        self.toast = None;
        Ok(())
    }
    fn save_scratch(&mut self) -> R {
        let page = &mut self.session.pages[self.session.active];
        let body = page.draft.as_deref().unwrap_or_default();
        let title: String = body
            .lines()
            .map(|s| s.trim().trim_start_matches('#').trim())
            .find(|s| !s.is_empty())
            .unwrap_or(&page.title)
            .chars()
            .take(40)
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        self.store
            .create_with_id(&page.id, title.trim(), body, &[])?;
        page.scratch = false;
        // Keep undo, selection and focus on Ctrl+S. Never attach a newer disk
        // revision to different text if a writer changed the file after creation.
        let saved = self.store.load(&page.id);
        if let Ok(mut note) = saved
            && note.body == body
            && !note.deleted
        {
            page.title.clone_from(&note.title);
            note.body = String::new();
            self.note = Some(note);
            self.note_eol = Eol::Lf;
            self.editor
                .set_path(self.store.document_path(&page.id).ok());
            page.draft = None;
        } else {
            page.draft = None;
            self.load_current();
        }
        self.session_write()?;
        self.refresh()?;
        self.cloud.soon();
        self.notice("已保存到未分类");
        Ok(())
    }
    fn prepare_quit(&mut self) -> R<bool> {
        self.flush()?;
        let unsaved = |p: &Page| p.scratch && p.draft.is_some();
        if !self.page().is_some_and(unsaved) {
            let Some(i) = self.session.pages.iter().position(unsaved) else {
                return Ok(true);
            };
            self.activate(i)?;
        }
        self.panel = Some(Panel::ExitScratch);
        Ok(false)
    }
    fn close(&mut self, discard: bool) -> R {
        self.flush()?;
        if let Some(n) = &self.note
            && n.dirty
            && discard
        {
            self.store.discard(&n.id)?;
        }
        if self.page().is_some() {
            self.session.pages.remove(self.session.active);
            self.session.active = self
                .session
                .active
                .min(self.session.pages.len().saturating_sub(1));
        }
        self.load_current();
        self.refresh()?;
        self.session_write()
    }
    fn request_close(&mut self, i: usize) -> R {
        self.activate(i)?;
        let prompt = match self.page() {
            Some(p) if p.scratch => {
                self.flush()?;
                self.dirty()
            }
            Some(p) if p.path.is_some() => self.dirty() || (!self.missing && p.plain_text()),
            _ => !self.readonly && self.dirty(),
        };
        if prompt {
            self.panel = Some(Panel::Close);
            Ok(())
        } else {
            self.close(false)
        }
    }
    fn metadata(&mut self, new: bool) -> R {
        let title = self.title.trim().to_owned();
        if title.is_empty() {
            return Err("请输入笔记标题".into());
        }
        let tags = tag_input::parse(&self.labels);
        self.flush()?;
        if new {
            let id = self.store.create(&title, "", &tags)?;
            if !matches!(&self.scope,Scope::Branch{paths,..} if paths==&tags) {
                self.scope = Scope::All;
            }
            self.query.clear();
            self.refresh()?;
            self.open_note(id, false)
        } else {
            let mut n = self.note.clone().ok_or("请选择库内笔记")?;
            n.title = title;
            n.tags = tags;
            n.body = Self::note_body(&self.editor, self.note_eol);
            self.store.draft(&n)?;
            n.body = String::new();
            n.dirty = true;
            self.note = Some(n);
            self.refresh()
        }
    }
    fn add_to(&mut self, id: &str, path: &str) -> R {
        self.flush()?;
        let mut n = self.store.load(id)?;
        if !n.tags.iter().any(|t| t == path) {
            n.tags.push(path.into());
            if n.dirty {
                self.store.draft(&n)?;
            } else {
                self.store.save_current(&mut n)?;
            }
            if self.note.as_ref().is_some_and(|c| c.id == id) {
                // Loading metadata can observe an external edit before the
                // watcher does. Never pair that newer save token with stale text.
                if self.note.as_ref().is_some_and(|old| old.base != n.base) {
                    self.remember();
                    self.load_current();
                } else {
                    n.body = String::new();
                    self.note = Some(n);
                }
            }
            self.refresh()?;
            self.notice("已添加标签");
        }
        Ok(())
    }
    fn trash(&mut self, id: &str, restore: bool) -> R {
        self.flush()?;
        if restore {
            self.store.restore(id)?;
        } else {
            self.store.trash(id)?;
        }
        if self.note.as_ref().is_some_and(|c| c.id == id) {
            self.load_current();
        }
        self.refresh()
    }
    fn archive(&mut self, folder: &Path, full: bool) -> R {
        if full && self.cloud.syncing() {
            return Err("正在同步，请稍后再备份。".into());
        }
        self.flush()?;
        let root = self.root.clone();
        let folder = folder.to_owned();
        self.background(move || {
            let db = Store::open_deferred(&root.join(DB))?;
            let name = if full { "整库备份" } else { "Markdown" };
            let dest = folder.join(format!("WNote-{name}-{}", ulid::Ulid::new()));
            let mut message = dest.display().to_string();
            if full {
                backup::backup(&db, &root, &dest)?;
                if dest.join("missing").is_dir() {
                    message.push_str("\n\n缺失笔记的已保存缓存单独放在 missing 目录中。");
                }
            } else {
                let notes = db.notes()?;
                let docs = notes
                    .iter()
                    .filter(|n| !n.deleted && (!n.unavailable || n.dirty))
                    .map(|n| {
                        let v = db.load(&n.id)?;
                        Ok(files::ExportNote {
                            id: v.id,
                            title: v.title,
                            text: v.body,
                            tags: v.tags,
                            draft: v.dirty,
                        })
                    });
                files::export_iter(&root, &dest, docs)?;
                for n in notes
                    .iter()
                    .filter(|n| n.unavailable && !n.dirty && !n.deleted)
                {
                    message.push_str(&format!("\n缺失且无草稿，已跳过《{}》", n.title));
                }
            }
            Ok(directory::Completed::Info(format!("{name}已完成"), message))
        })
    }
    fn fail(&mut self, e: String) {
        self.panel = Some(if self.save_failed {
            Panel::Rescue(e)
        } else {
            Panel::Error(e)
        });
    }
}
fn run() -> R {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let bin = exe.parent().ok_or("无法定位程序")?;
    let mut files = Default::default();
    let (root, settings) = directory::startup(bin, &mut files)?;
    let Some(platform) = Platform::acquire(&root)? else {
        if !files.is_empty() {
            return Err("笔记库已在另一个窗口打开。请将文件拖入已打开的窗口或按 Ctrl+O。".into());
        }
        return Ok(());
    };
    let mut nb = Notebook::open(root, platform)?;
    nb.queue = files;
    nb.directory.settings = settings;
    nb.directory.enabled = true;
    cpui::run(
        cpui::Options::new("WNote")
            .size(1160, 780)
            .min_size(840, 560)
            .fonts(fonts().font_set())
            .decorations(false)
            .themes(crate::winc::theme(false), crate::winc::theme(true))
            .appearance(nb.session.workspace.mode.cpui()),
        nb,
    )
    .map_err(|e| e.to_string())
}
pub fn start() {
    if let Err(e) = run() {
        let msg: Vec<u16> = e.encode_utf16().chain([0]).collect();
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                msg.as_ptr(),
                windows_sys::w!("WNote 启动失败"),
                16,
            );
        }
    }
}
