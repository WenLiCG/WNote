//! Independent of window redraws: the timer continues while WNote is in the tray.
use super::*;
use crate::backup::automatic;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::SystemTime;

#[cfg(test)]
mod tests;

const FIRST: Duration = Duration::from_secs(3 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const RETRY: Duration = Duration::from_secs(15 * 60);
const KEEP: usize = 7;
const INDEX: &str = ".wnote-backups-v1.json";

fn folder(root: &Path) -> R<PathBuf> {
    let root = library::local_dir(root)?;
    let mut name = root
        .file_name()
        .ok_or("磁盘根目录没有可用的同级备份目录。")?
        .to_owned();
    name.push(".WNote-backups");
    let path = root.with_file_name(name);
    if let Err(e) = fs::create_dir(&path)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(format!("无法创建自动备份目录（{e}）"));
    }
    let info = library::inspect(&root, &path)?;
    if info.existing || info.count != 0 {
        return Err("自动备份目录已用作笔记库，请先检查。".into());
    }
    Ok(info.path)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    wnote_automatic_v1: Vec<Record>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    id: String,
    seal: String,
}

impl Record {
    fn path(&self, folder: &Path) -> R<PathBuf> {
        let id = ulid::Ulid::from_string(&self.id).map_err(|_| "自动备份记录无效")?;
        Ok(folder.join(format!("WNote-自动备份-{id}")))
    }
}

fn check(root: &Path) -> R<(Duration, &'static str)> {
    let folder = folder(root)?;
    let index = folder.join(INDEX);
    let mut history: History = if files::present(&index)? {
        serde_json::from_reader(files::open_managed(&index)?)
            .map_err(|_| "自动备份记录损坏，请检查备份目录。")?
    } else {
        History::default()
    };
    let records = &mut history.wnote_automatic_v1;
    let mut seen = HashSet::new();
    if records.len() > KEEP
        || records
            .iter()
            .any(|r| r.seal.len() != 64 || !seen.insert(&r.id))
    {
        return Err("自动备份记录无效，请检查备份目录。".into());
    }
    let prior = records
        .last()
        .map(|entry| entry.path(&folder))
        .transpose()?;
    // The atomic index write records the last completed check across restarts.
    if let Some(path) = &prior
        && files::present(path)?
    {
        files::regular(path, true)?;
        if files::present(&path.join("manifest.json"))?
            && let Ok(at) = fs::metadata(&index).and_then(|m| m.modified())
            && let Ok(age) = at.elapsed()
            && age < DAY
        {
            return Ok((DAY - age, "每天 · 保留 7 份"));
        }
    }
    let previous = prior
        .as_deref()
        .zip(records.last().map(|r| r.seal.as_str()));
    let mut record = Record {
        id: ulid::Ulid::new().to_string(),
        seal: String::new(),
    };
    let created = automatic::create(root, &record.path(&folder)?, previous)?;
    let status = if let Some(seal) = created {
        record.seal = seal;
        records.push(record);
        "已备份 · 保留 7 份"
    } else {
        "无变化 · 保留 7 份"
    };
    // Publish the new history first. A failed write can leave an extra copy
    // but can never consume an earlier restore point.
    let retired = (records.len() > KEEP).then(|| records.remove(0));
    write_json(&index, &history)?;
    if let Some(old) = retired {
        automatic::retire(&old.path(&folder)?, &old.seal)?;
    }
    Ok((DAY, status))
}

struct Worker {
    stop: mpsc::Sender<()>,
    updates: mpsc::Receiver<R<&'static str>>,
    busy: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.busy.store(true, Ordering::Release);
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Worker {
    fn start(root: PathBuf, wake: cpui::Waker, first: Duration) -> R<Self> {
        let (stop, exit) = mpsc::channel();
        let (send, updates) = mpsc::channel();
        let busy = Arc::new(AtomicBool::new(false));
        let active = busy.clone();
        let thread = std::thread::Builder::new()
            .name("library-backup".into())
            .spawn(move || {
                let mut delay = first;
                loop {
                    // Limit the wait so a sleep/resume across the deadline catches up.
                    let start = SystemTime::now();
                    while let Some(wait) = delay.checked_sub(start.elapsed().unwrap_or(delay)) {
                        if wait.is_zero() {
                            break;
                        }
                        if !matches!(
                            exit.recv_timeout(wait.min(FIRST)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        ) {
                            return;
                        }
                    }
                    if active.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    let result = check(&root);
                    active.store(false, Ordering::Release);
                    delay = result.as_ref().map_or(RETRY, |(next, _)| *next);
                    if send.send(result.map(|(_, status)| status)).is_err() {
                        return;
                    }
                    wake.wake();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            updates,
            busy,
            thread: Some(thread),
        })
    }
}

#[derive(Default)]
pub(super) struct Automatic {
    worker: Option<Worker>,
    status: Option<R<&'static str>>,
}

impl Automatic {
    pub(super) fn pause(&mut self) -> R {
        if let Some(worker) = &self.worker
            && worker.busy.swap(true, Ordering::AcqRel)
        {
            return Err("正在自动备份，请稍后再更换笔记库。".into());
        }
        self.worker.take();
        self.status = None;
        Ok(())
    }

    pub(super) fn frame(&mut self, root: &Path, ui: &mut cpui::Ui<'_>) -> Option<String> {
        if let Some(worker) = &self.worker {
            if let Some(result) = worker.updates.try_iter().last() {
                self.status = Some(result);
                return self.status.as_ref().and_then(|r| r.as_ref().err()).cloned();
            }
        } else if !matches!(self.status, Some(Err(_))) {
            match Worker::start(root.to_owned(), ui.waker(), FIRST) {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    self.status = Some(Err(e.clone()));
                    return Some(e);
                }
            }
        }
        None
    }
}

impl Notebook {
    pub(in crate::app) fn automatic_status(&self) -> &str {
        let auto = &self.directory.automatic;
        if auto
            .worker
            .as_ref()
            .is_some_and(|worker| worker.busy.load(Ordering::Acquire))
        {
            return "正在检查";
        }
        match &auto.status {
            Some(Ok(status)) => status,
            Some(Err(_)) => "异常 · 查看详情",
            None => "每天 · 保留 7 份",
        }
    }

    pub(in crate::app) fn open_automatic_folder(&self) -> R {
        crate::app::explorer()?
            .arg(folder(&self.root)?)
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(Err(e)) = &self.directory.automatic.status {
            return Err(format!("自动备份异常，{e}"));
        }
        Ok(())
    }
}
