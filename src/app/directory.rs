//! One active root. Keep the launch preference outside the managed documents.
use super::monitor::Monitor;
use super::*;
use crate::library;
use std::io::Write;
use std::thread::JoinHandle;

mod automatic;

pub(super) enum Operation {
    Merge,
    Copy,
    Switch,
}

enum Completed {
    Merged(String),
    Switch(PathBuf),
}

#[derive(Default)]
pub(super) struct Directory {
    pub(super) settings: Option<PathBuf>,
    pub(super) enabled: bool,
    pub(super) restore_id: Option<String>,
    first_frame: Option<Duration>,
    focused: bool,
    monitor: Option<Monitor>,
    automatic: automatic::Automatic,
    job: Option<JoinHandle<R<Completed>>>,
    pub(super) checking: bool,
}

#[cfg(test)]
impl Directory {
    pub(super) fn monitor_not_started(&self) -> bool {
        self.monitor.is_none()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        self.monitor.take();
        if let Some(job) = self.job.take() {
            let _ = job.join();
        }
    }
}

pub(super) fn contains_markdown(dir: &Path) -> R<bool> {
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn selected_path(settings: &Path) -> R<PathBuf> {
    files::regular(settings, false)?;
    let data = fs::read(settings).map_err(|e| e.to_string())?;
    let root: PathBuf = serde_json::from_slice(&data)
        .map_err(|_| "笔记库路径配置无法读取，请使用 --library 指定目录。")?;
    files::local(&root)?;
    let root = if root.is_absolute() {
        root
    } else {
        settings.parent().ok_or("找不到配置目录")?.join(root)
    };
    files::regular(&root, true)?;
    files::regular(&root.join(DB), false)?;
    Ok(root)
}

fn remember_path(settings: &Path, root: &Path) -> R {
    let dir = settings.parent().ok_or("找不到配置目录")?;
    let path = root.strip_prefix(dir).unwrap_or(root);
    write_json(settings, path)
}

fn write_json(settings: &Path, value: &(impl Serialize + ?Sized)) -> R {
    use sha2::{Digest, Sha256};
    let dir = settings.parent().ok_or("找不到配置目录")?;
    let data = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".qinote-{}.partial", ulid::Ulid::new()));
    let mut file = fs::File::create_new(&tmp).map_err(|e| format!("保存目录设置失败，{e}"))?;
    let written = file
        .write_all(&data)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string());
    drop(file);
    let result = written.and_then(|_| {
        if files::present(settings)? {
            files::regular(settings, false)?;
            let digest = Sha256::digest(fs::read(settings).map_err(|e| e.to_string())?).into();
            files::replace_checked(settings, &tmp, &digest)
        } else {
            files::move_new(&tmp, settings).map_err(|e| e.to_string())
        }
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(super) fn startup(bin: &Path) -> R<(PathBuf, Option<PathBuf>)> {
    let mut args = env::args_os().skip(1);
    // The public name changed in 0.4.1. Preserve library and settings
    // paths so upgrading QiNote never silently opens an empty notebook.
    let (default, config) = match args.next() {
        Some(s) if s == "--library" => {
            (PathBuf::from(args.next().ok_or("请指定本地库目录")?), None)
        }
        Some(_) => return Err("启动参数为 --library 本地目录".into()),
        _ if bin.join("portable").is_file() => (
            bin.join("notes-data"),
            Some(bin.join("qinote.library.json")),
        ),
        _ => {
            let local = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("未找到本地应用数据目录")?);
            (
                local.join("QiNote"),
                Some(local.join("QiNote.library.json")),
            )
        }
    };
    if let Some(f) = &config
        && files::present(f)?
    {
        match selected_path(f) {
            Ok(dir) => return Ok((dir, config)),
            Err(err) => {
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW,
                };
                let msg: Vec<u16> = format!(
                    "上次的笔记库暂不可用。{err}\n\n本次打开默认库 {}？\n原库和目录设置将保留。",
                    default.display()
                )
                .encode_utf16()
                .chain([0])
                .collect();
                // SAFETY: Both strings live for the duration of this synchronous dialog.
                if unsafe {
                    MessageBoxW(
                        std::ptr::null_mut(),
                        msg.as_ptr(),
                        windows_sys::w!("WNote"),
                        MB_YESNO | MB_ICONWARNING,
                    )
                } != IDYES
                {
                    return Err("请接回原磁盘后重试，或用 --library 指定可用目录。".into());
                }
            }
        }
    }
    let root = std::path::absolute(default).map_err(|e| e.to_string())?;
    files::local(&root)?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    Ok((root, config))
}

impl Notebook {
    pub(super) fn busy(&self) -> bool {
        self.directory.job.is_some()
    }

    pub(super) fn change_directory(&mut self, summary: &library::Summary, op: Operation) -> R {
        if self.cloud.syncing() {
            return Err("请等本轮同步结束后再切换笔记库。".into());
        }
        if self.busy() {
            return Err("上一次目录操作尚未结束".into());
        }
        self.flush()?;
        self.directory.automatic.pause()?;
        self.directory.monitor.take();
        self.directory.first_frame = None;
        self.directory.checking = false;
        let root = self.root.clone();
        let dest = summary.path.clone();
        self.directory.job = Some(
            std::thread::Builder::new()
                .name("library-transfer".into())
                .spawn(move || {
                    let check = library::inspect(&root, &dest)?;
                    if matches!(op, Operation::Switch) {
                        return Ok(Completed::Switch(check.path));
                    }
                    let db = Store::open_deferred(&root.join(DB))?;
                    match op {
                        Operation::Merge => {
                            library::merge(&db, &root, &dest).map(Completed::Merged)
                        }
                        Operation::Copy => {
                            if !check.empty {
                                return Err("目标目录已不为空，未覆盖任何文件。".into());
                            }
                            library::relocate(&db, &root, &dest)?;
                            Ok(Completed::Switch(dest))
                        }
                        Operation::Switch => unreachable!(),
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn switch_directory(&mut self, dest: PathBuf) -> R {
        // Acquire and validate the destination before releasing the old library.
        let platform =
            Platform::acquire(&dest)?.ok_or("目标库已在其他窗口打开，当前库没有改变。")?;
        let mut next = Self::open_library(dest, platform, false)?;
        if let Some(f) = &self.directory.settings {
            remember_path(f, &next.root)?;
        }
        next.directory.settings = self.directory.settings.clone();
        next.directory.enabled = self.directory.enabled;
        next.notice("已切换笔记库");
        *self = next;
        Ok(())
    }

    pub(super) fn request_scan(&mut self, ui: &mut cpui::Ui<'_>) -> R {
        if let Some(m) = &self.directory.monitor
            && m.scan(true).is_ok()
        {
            self.directory.checking = true;
        } else {
            self.directory.monitor = Some(Monitor::start(self.root.clone(), ui.waker())?);
            self.directory.checking = true;
        }
        ui.request_repaint();
        Ok(())
    }

    pub(super) fn directory_frame(&mut self, ui: &mut cpui::Ui<'_>) -> R {
        if let Some(job) = &self.directory.job {
            if !job.is_finished() {
                ui.request_repaint_after(Duration::from_millis(80));
                return Ok(());
            }
            self.panel = None;
            let job = self.directory.job.take().unwrap();
            let done = job.join().map_err(|_| "目录操作中断，当前目录未切换。")?;
            // A partial, explicitly reported import is still visible immediately.
            self.refresh()?;
            match done? {
                Completed::Merged(msg) => self.panel = Some(Panel::Info("合并结果".into(), msg)),
                Completed::Switch(path) => {
                    self.switch_directory(path)?;
                    ui.set_appearance(self.session.workspace.mode.cpui());
                }
            }
            ui.request_repaint();
        }
        let focused = ui.window_focused();
        if self.directory.enabled && self.directory.monitor.is_none() {
            // CPUI may lay out the UI twice in one frame. Use its stable
            // per-frame clock to defer worker startup until after first paint.
            let frame = ui.elapsed();
            if *self.directory.first_frame.get_or_insert(frame) == frame {
                ui.request_repaint();
                return Ok(());
            }
            self.directory.monitor = Some(Monitor::start(self.root.clone(), ui.waker())?);
            self.directory.checking = true;
        } else if focused
            && !self.directory.focused
            && let Some(m) = &self.directory.monitor
        {
            m.scan(false)?;
        }
        self.directory.focused = focused;
        if !cfg!(test) && self.directory.enabled {
            self.directory.automatic.frame(&self.root, ui);
        }
        if self.panel.is_some() || self.editor.composing() {
            return Ok(());
        }
        while let Some(m) = &self.directory.monitor {
            let result = match m.rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.directory.monitor.take();
                    self.directory.checking = false;
                    self.directory.enabled = false;
                    return Err("监听已停止，按 F5 重新检查。".into());
                }
            };
            self.directory.checking = false;
            let (report, manual) = match result {
                Ok(v) => v,
                Err(e) => {
                    self.notice(&e);
                    ui.request_repaint();
                    continue;
                }
            };
            // An exclusive writer can prevent opening the active page without
            // changing its digest. Retry on a fresh scan, including the first F5.
            let reload = self.page().is_some_and(|p| {
                report.changed.contains(&p.id)
                    || (self.missing
                        && p.path.is_none()
                        && (manual || self.notes.iter().any(|n| n.id == p.id && !n.unavailable)))
            });
            if !report.changed.is_empty() || manual || reload {
                self.refresh()?;
                if reload {
                    self.remember();
                    if self.dirty() {
                        // The editor's base digest predates the external update.
                        self.flush()?;
                    } else {
                        self.load_page(false);
                    }
                }
            }
            if report.skipped > 0 || manual || report.added > 0 || report.missing > 0 {
                self.notice(&format!(
                    "新增 {} · 缺失 {} · 跳过 {}",
                    report.added, report.missing, report.skipped
                ));
            } else if reload && !self.missing {
                self.notice(if self.dirty() {
                    "磁盘版本已变化，草稿已保留"
                } else {
                    "已同步文件变化"
                });
            }
            ui.request_repaint();
        }
        Ok(())
    }

    pub(super) fn recover_file(&mut self, id: &str, source: Option<&Path>) -> R {
        self.flush()?;
        if let Some(path) = source {
            self.store.relink(id, path)?;
        } else {
            self.store.restore_cached(id)?;
        }
        self.refresh()?;
        if self.page().is_some_and(|p| p.id == id) {
            self.load_current();
        }
        self.notice("已恢复文件");
        Ok(())
    }

    pub(super) fn resolve_copy(&mut self, id: &str, keep_both: bool) -> R {
        self.flush()?;
        let n = self.store.load(id)?;
        if !n.dirty {
            return Err("草稿状态已变化，请重新打开。".into());
        }
        let copy = if keep_both {
            Some(self.store.create(
                &crate::store::copy_title(&n.title, "（草稿副本）"),
                &n.body,
                &n.tags,
            )?)
        } else {
            None
        };
        self.store.discard(id)?;
        self.refresh()?;
        if self.page().is_some_and(|p| p.id == id) {
            self.load_current();
        }
        if let Some(copy) = copy {
            self.open_note(copy, true)?;
        }
        Ok(())
    }
}
