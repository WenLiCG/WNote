//! The UI never waits for a complete library scan. The watcher and SQLite
//! writer live behind this channel and are stopped before releasing the lock.
use super::{DB, R, Store, watcher::Watcher};
use crate::store::sync::{Report, Scanner};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};

enum Request {
    Event,
    Focus,
    Full,
    Stop,
}

pub(super) struct Monitor {
    tx: mpsc::Sender<Request>,
    pub(super) rx: mpsc::Receiver<R<(Report, bool)>>,
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    pub(super) fn start(root: PathBuf, wake: cpui::Waker) -> R<Self> {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let event_tx = tx.clone();
        let thread = thread::Builder::new()
            .name("library-index".into())
            .spawn(move || {
                // Lowering the priority of this worker never changes the UI thread.
                unsafe {
                    use windows_sys::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                    };
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let send = |r| {
                    if results.send(r).is_ok() {
                        wake.wake();
                    }
                };
                let store = match Store::open_deferred(&root.join(DB)) {
                    Ok(db) => db,
                    Err(e) => {
                        send(Err(e));
                        return;
                    }
                };
                let start_watcher = || {
                    let tx = event_tx.clone();
                    Watcher::start(&root, move || {
                        let _ = tx.send(Request::Event);
                    })
                };
                let mut watcher = start_watcher()
                    .map_err(|e| send(Err(format!("监听不可用，按 F5 刷新。{e}"))))
                    .ok();
                let mut scanner = Scanner::with_cancel(stop.clone());
                let mut initial = true;
                while !stop.load(Ordering::Acquire) {
                    let mut full = initial;
                    let mut manual = false;
                    if !initial {
                        let Ok(request) = requests.recv() else { break };
                        for req in std::iter::once(request).chain(requests.try_iter()) {
                            match req {
                                Request::Stop => return,
                                Request::Full => {
                                    full = true;
                                    manual = true;
                                }
                                Request::Event | Request::Focus => {}
                            }
                        }
                    }
                    initial = false;
                    let changes = watcher.as_ref().and_then(Watcher::poll).unwrap_or_default();
                    if changes.rescan || (watcher.is_none() && manual) {
                        full = true;
                        drop(watcher.take());
                        watcher = start_watcher().map_err(|e| send(Err(e))).ok();
                    }
                    let result = scanner.scan(&store, &changes.names, &changes.renames, full);
                    if !stop.load(Ordering::Acquire) {
                        send(result.map(|r| (r, manual)));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx,
            rx,
            cancel,
            thread: Some(thread),
        })
    }

    pub(super) fn scan(&self, full: bool) -> R {
        self.tx
            .send(if full { Request::Full } else { Request::Focus })
            .map_err(|_| "后台检查已停止，请按 F5 重新启动".to_owned())
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.tx.send(Request::Stop);
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}
