use crate::{
    backup, files,
    platform::{self, Platform},
    store::{Note, Store, Summary, Tag},
};
use antheia_view::{DocEditor, Fonts};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;
mod ui;

type R<T = ()> = Result<T, String>;
const DB: &str = "library.sqlite";
const WELCOME: &str = include_str!("welcome.md");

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
    path: Option<PathBuf>,
    file: Option<files::External>,
    draft: Option<String>,
    view: View,
}

#[derive(Default, Serialize, Deserialize)]
struct Session {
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
        match self {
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
    Note(String),
    Tag(String),
    Menu,
    New,
    Find,
    Properties,
    AddTag,
    Rename(String),
    Remove(String),
    Trash(String),
    Close,
    Error(String),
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
            let db = Store::open_reader(&path);
            while let Ok(mut req) = rx.recv() {
                while let Ok(new) = rx.try_recv() {
                    req = new;
                }
                let hits = db
                    .as_ref()
                    .map_err(Clone::clone)
                    .and_then(|s| s.search(&req.1))
                    .map(|v| v.into_iter().collect());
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
        self.busy = !q.trim().is_empty();
        if self.busy {
            self.busy = self.input.send((self.seq, q.trim().to_owned())).is_ok();
        } else {
            self.hits = None;
        }
    }
    fn poll(&mut self) -> R {
        while let Ok((n, result)) = self.output.try_recv() {
            if n == self.seq {
                self.busy = false;
                self.hits = Some(result?);
            }
        }
        Ok(())
    }
}
struct Notebook {
    root: PathBuf,
    store: Store,
    platform: Platform,
    session: Session,
    notes: Vec<Summary>,
    tags: Vec<Tag>,
    note: Option<Note>,
    editor: DocEditor,
    readonly: bool,
    missing: bool,
    scope: Scope,
    query: String,
    search: Search,
    panel: Option<Panel>,
    title: String,
    labels: String,
    pending: Option<(Instant, Instant, u64)>,
    quit: bool,
    tab_start: usize,
    needle: String,
    toast: Option<(Instant, String)>,
}
impl Notebook {
    fn open(root: PathBuf, platform: Platform) -> R<Self> {
        let path = root.join(DB);
        let first = !path.exists();
        let store = Store::open(&path)?;
        if first {
            store.create("从这里开始", WELCOME, &["栖页/入门".into()])?;
        }
        let stored = store.session()?;
        let mut session: Session = match &stored {
            Some(data) => serde_json::from_str(&data)
                .map_err(|e| format!("无法读取上次会话，已保留原数据。{e}"))?,
            None => Session {
                zoom: 17,
                ..Default::default()
            },
        };
        let notes = store.notes()?;
        if stored.is_none()
            && let Some(n) = notes.iter().find(|n| !n.deleted)
        {
            session.pages.push(Page {
                id: n.id.clone(),
                ..Default::default()
            });
        }
        session.active = session.active.min(session.pages.len().saturating_sub(1));
        let tags = store.tags()?;
        let mut nb = Self {
            root,
            store,
            session,
            platform,
            notes,
            tags,
            note: None,
            editor: DocEditor::new("", None),
            readonly: true,
            missing: false,
            scope: Scope::All,
            query: String::new(),
            search: Search::new(path),
            panel: None,
            title: String::new(),
            labels: String::new(),
            pending: None,
            quit: false,
            tab_start: 0,
            needle: String::new(),
            toast: None,
        };
        nb.load_current();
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
        self.notes = self.store.notes()?;
        self.tags = self.store.tags()?;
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
        }
        Ok(())
    }
    fn load_current(&mut self) {
        self.note = None;
        self.readonly = false;
        self.missing = false;
        self.pending = None;
        let Some(page) = self.session.pages.get_mut(self.session.active) else {
            self.readonly = true;
            self.editor = DocEditor::new("", None);
            return;
        };
        let path = page
            .path
            .clone()
            .unwrap_or_else(|| self.root.join(format!("{}.md", page.id)));
        let result = if page.path.is_none() {
            self.store.load(&page.id).map(|mut note| {
                page.title = note.title.clone();
                self.readonly = note.deleted;
                let text = std::mem::take(&mut note.body);
                self.note = Some(note);
                text
            })
        } else if let Some(draft) = &page.draft {
            Ok(draft.clone())
        } else if files::is_text(&path) {
            files::open_external(&path).map(|(text, ext)| {
                page.file = Some(ext);
                text
            })
        } else {
            self.readonly = true;
            fs::metadata(&path).map_err(|e| e.to_string()).map(|m| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if files::is_image(&path) && !name.contains(['<', '>', '\n']) {
                    format!(
                        "![图片](<{}>)",
                        name.replace('%', "%25").replace('#', "%23")
                    )
                } else {
                    format!(
                        "## 文件信息\n\n    {name}\n\n{} 字节\n\n使用上方的文件夹按钮定位原件。",
                        m.len()
                    )
                }
            })
        };
        let text = result.unwrap_or_else(|e| {
            self.readonly = true;
            self.missing = true;
            format!("## 暂时无法打开\n\n    {e}\n\n可重新打开文件，或关闭这个标签页。")
        });
        let v = &page.view;
        let mut editor = DocEditor::new(&text, Some(path));
        editor.set_theme(&antheia_theme::LIGHT);
        editor.set_font_size(self.session.zoom.clamp(12, 30) as f32);
        editor.set_source_mode(v.source);
        editor.set_readonly(self.readonly);
        editor
            .engine
            .set_selection(antheia_engine::text::Selection::new(
                text.floor_char_boundary(v.anchor.min(text.len())),
                text.floor_char_boundary(v.head.min(text.len())),
            ));
        editor.scroll_y = v.y;
        editor.mark_saved();
        editor.focus();
        self.editor = editor;
    }
    fn ready(&self) -> R {
        if self.editor.ime.marked().is_some() {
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
            let sel = self.editor.engine.buffer().selection();
            page.view.head = sel.head;
            page.view.anchor = sel.anchor;
            page.view.y = self.editor.scroll_y;
            if page.path.is_none() {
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
        self.remember();
        let changed = self.editor.dirty() && !self.readonly;
        if changed {
            if let Some(n) = &mut self.note {
                n.body = self.editor.text();
                self.store.draft(n)?;
                n.body = String::new();
                n.dirty = true;
            } else if let Some(p) = self.session.pages.get_mut(self.session.active) {
                p.draft = Some(self.editor.text());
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
        if self.readonly || !self.editor.dirty() || self.editor.ime.marked().is_some() {
            return Ok(());
        }
        let gen_id = self.editor.engine.buffer().generation();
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
    fn find_next(&mut self) {
        if self.needle.is_empty() || self.page().is_none() {
            return;
        }
        let text = self.editor.text();
        let head = self.editor.engine.buffer().selection().end();
        let found = text[head..]
            .find(&self.needle)
            .map(|i| i + head)
            .or_else(|| text.find(&self.needle));
        if let Some(i) = found {
            self.editor.select_range(i..i + self.needle.len());
            self.editor.focus();
        } else {
            self.notice("未找到匹配的文字");
        }
    }
    fn save(&mut self) -> R {
        if self.readonly || self.page().is_none() {
            return Ok(());
        }
        self.flush()?;
        if !self.dirty() {
            return Ok(());
        }
        if let Some(n) = &mut self.note {
            n.body = self.editor.text();
            n.rev = self.store.save(n)?;
            n.body = String::new();
            n.dirty = false;
            self.refresh()?;
        } else {
            let p = &mut self.session.pages[self.session.active];
            let file = p.file.as_mut().ok_or("外部文件记录不完整，请另存副本")?;
            if file.path.starts_with(self.root.join("assets")) {
                return Err("请先复制附件到库外编辑".into());
            }
            files::save_external(file, p.draft.as_deref().ok_or("草稿不存在")?)?;
            p.draft = None;
            self.session_write()?;
        }
        self.notice("已保存");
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
    fn external(&mut self, path: PathBuf) -> R {
        if path.to_string_lossy().starts_with("\\\\") || !path.is_file() {
            return Err("请选择本地文件".into());
        }
        let full = fs::canonicalize(&path).map_err(|e| e.to_string())?;
        if let Ok(dir) = fs::canonicalize(self.root.join("assets"))
            && full.starts_with(dir)
        {
            return Err("库内附件只读，请先将副本存到库外。".into());
        }
        let id = full.to_str().ok_or("路径无法转换")?.to_lowercase();
        let title = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.open_page(Page {
            id,
            title,
            path: Some(path),
            pinned: true,
            ..Default::default()
        })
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
        if !self.readonly && self.dirty() {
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
        let tags: Vec<String> = self
            .labels
            .split([',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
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
            n.body = self.editor.text();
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
                n.rev = self.store.save(&n)?;
            }
            if self.note.as_ref().is_some_and(|c| c.id == id) {
                n.body = String::new();
                self.note = Some(n);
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
        self.flush()?;
        let name = if full { "整库备份" } else { "Markdown" };
        let dest = folder.join(format!("栖页-{name}-{}", ulid::Ulid::new()));
        if full {
            backup::backup(&self.store, &self.root, &dest)?;
        } else {
            let docs = self
                .notes
                .iter()
                .filter(|n| !n.deleted)
                .map(|n| {
                    let v = self.store.load(&n.id)?;
                    Ok(files::ExportNote {
                        id: v.id,
                        title: v.title,
                        text: v.body,
                        tags: v.tags,
                        draft: v.dirty,
                    })
                })
                .collect::<R<Vec<_>>>()?;
            files::export(&self.root, &dest, &docs)?;
        }
        self.panel = Some(Panel::Info(
            format!("{name}已完成"),
            dest.display().to_string(),
        ));
        Ok(())
    }
    fn fail(&mut self, e: String) {
        self.panel = Some(Panel::Error(e));
    }
}
fn fonts() -> Fonts {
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
fn run() -> R {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let bin = exe.parent().ok_or("无法定位程序")?;
    let mut args = env::args_os().skip(1);
    let root = match args.next() {
        Some(s) if s == "--library" => PathBuf::from(args.next().ok_or("请指定本地库目录")?),
        Some(_) => return Err("启动参数为 --library 本地目录".into()),
        _ if bin.join("portable").is_file() => bin.join("notes-data"),
        _ => PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("未找到本地应用数据目录")?)
            .join("QiNote"),
    };
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    if root.to_string_lossy().starts_with("\\\\") {
        return Err("笔记库需要位于本地磁盘".into());
    }
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let Some(platform) = Platform::acquire(&root)? else {
        return Ok(());
    };
    let nb = Notebook::open(root, platform)?;
    cpui::run(
        cpui::Options::new("栖页    ·    QiNote")
            .size(1160, 780)
            .min_size(840, 560)
            .fonts(fonts().font_set())
            .theme(cpui::Theme::light()),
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
                windows_sys::w!("栖页启动失败"),
                16,
            );
        }
    }
}
