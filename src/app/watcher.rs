//! The worker only reports file names. Reconciliation owns all database writes.
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME,
    FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, ReadDirectoryChangesW,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects,
};

const WINDOW: Duration = Duration::from_millis(90);
const LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct Changes {
    pub(super) names: Vec<String>,
    pub(super) renames: Vec<(String, String)>,
    pub(super) rescan: bool,
}

impl Changes {
    fn empty(&self) -> bool {
        self.names.is_empty() && !self.rescan
    }

    fn overflow(&mut self) {
        *self = Self {
            rescan: true,
            ..Self::default()
        };
    }

    fn name(&mut self, name: String) {
        if !self.names.contains(&name) {
            self.names.push(name);
        }
    }

    // FILE_NOTIFY_INFORMATION consists of three DWORDs and a non-NUL-terminated
    // UTF-16 name. Only pair consecutive OLD/NEW records in the same completion.
    fn records(&mut self, mut bytes: &[u8]) -> Option<()> {
        let mut old = None;
        while !self.rescan {
            let field = |i: usize| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
            let next = field(0)? as usize;
            let action = field(4)?;
            let len = field(8)? as usize;
            let end = 12usize.checked_add(len)?;
            if len == 0 || !len.is_multiple_of(2) || (next != 0 && next < end) {
                return None;
            }
            let units = bytes
                .get(12..end)?
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes);
            let name = char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?;
            if name.contains(['/', '\\', ':', '\0']) {
                return None;
            }
            let previous = old.take();
            if Path::new(&name)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                match action {
                    FILE_ACTION_RENAMED_OLD_NAME => old = Some(name.clone()),
                    FILE_ACTION_RENAMED_NEW_NAME => {
                        if let Some(from) = previous {
                            self.renames.push((from, name.clone()));
                        }
                    }
                    FILE_ACTION_ADDED | FILE_ACTION_MODIFIED | FILE_ACTION_REMOVED => {}
                    _ => return None,
                }
                self.name(name);
                if self.names.len() + self.renames.len() > LIMIT {
                    self.overflow();
                }
            }
            if next == 0 {
                break;
            }
            bytes = bytes.get(next..)?;
        }
        Some(())
    }

    fn publish(&mut self, out: &Mutex<Self>, wake: &impl Fn()) {
        let mut pending = out.lock().unwrap();
        let batch = std::mem::take(self);
        if batch.rescan
            || pending.names.len() + batch.names.len() + pending.renames.len() + batch.renames.len()
                > LIMIT
        {
            pending.overflow();
        } else if !pending.rescan {
            for name in batch.names {
                pending.name(name);
            }
            pending.renames.extend(batch.renames);
        }
        drop(pending);
        wake();
    }
}

pub(super) struct Watcher {
    stop: Arc<OwnedHandle>,
    pending: Arc<Mutex<Changes>>,
    worker: Option<JoinHandle<()>>,
}

fn event() -> io::Result<OwnedHandle> {
    // SAFETY: unnamed manual-reset event with default security, uniquely owned here.
    let handle = unsafe { CreateEventW(null(), 1, 0, null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

impl Watcher {
    pub(super) fn start(root: &Path, wake: impl Fn() + Send + 'static) -> Result<Self, String> {
        crate::files::local(root)?;
        crate::files::regular(root, true)?;
        let dir = OpenOptions::new()
            .read(true)
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED | FILE_FLAG_OPEN_REPARSE_POINT,
            )
            .open(root)
            .map_err(|e| e.to_string())?;
        let stop = Arc::new(event().map_err(|e| e.to_string())?);
        let pending = Arc::new(Mutex::new(Changes::default()));
        let (signal, out) = (stop.clone(), pending.clone());
        let (ready, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("note-watch".into())
            .spawn(move || {
                let mut ready = Some(ready);
                if let Err(e) = watch(&dir, &signal, &out, &wake, &mut ready) {
                    if let Some(tx) = ready {
                        let _ = tx.send(Err(e.to_string()));
                    } else {
                        out.lock().unwrap().overflow();
                        wake();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let watcher = Self {
            stop,
            pending,
            worker: Some(worker),
        };
        // Closing the gap between the first snapshot and starting the listener
        // requires the first read to be armed when the caller starts its scan.
        rx.recv().map_err(|_| "目录监听启动失败")??;
        Ok(watcher)
    }

    pub(super) fn poll(&self) -> Option<Changes> {
        let mut pending = self.pending.lock().unwrap();
        (!pending.empty()).then(|| std::mem::take(&mut *pending))
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: both the watcher and worker retain the stop event until joined.
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

// The directory handle has just one outstanding request. Drain cancellation
// before releasing the worker's stack storage, including on callback unwind.
struct Cancel<'a>(&'a File, *mut OVERLAPPED);
impl Drop for Cancel<'_> {
    fn drop(&mut self) {
        let mut count = 0;
        // SAFETY: this guard is scoped inside the buffer and OVERLAPPED lifetimes.
        unsafe {
            CancelIoEx(self.0.as_raw_handle(), self.1);
            GetOverlappedResult(self.0.as_raw_handle(), self.1, &mut count, 1);
        }
    }
}

fn watch(
    dir: &File,
    stop: &OwnedHandle,
    out: &Mutex<Changes>,
    wake: &impl Fn(),
    ready: &mut Option<mpsc::Sender<Result<(), String>>>,
) -> io::Result<()> {
    #[repr(align(4))]
    struct Buffer([u8; 32768]);
    let mut buffer = Buffer([0; 32768]);
    let done = event()?;
    let handles = [stop.as_raw_handle(), done.as_raw_handle()];
    let mut batch = Changes::default();
    let mut deadline: Option<Instant> = None;
    loop {
        let mut op = OVERLAPPED {
            hEvent: handles[1],
            ..Default::default()
        };
        // SAFETY: Windows resets the event on submission. The aligned buffer
        // and op remain at fixed addresses until completion or cancel+drain.
        let ok = unsafe {
            ReadDirectoryChangesW(
                dir.as_raw_handle(),
                buffer.0.as_mut_ptr().cast(),
                buffer.0.len() as u32,
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE,
                null_mut(),
                &raw mut op,
                None,
            )
        };
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(err);
            }
        }
        let cancel = Cancel(dir, &raw mut op);
        if let Some(tx) = ready.take() {
            let _ = tx.send(Ok(()));
        }
        loop {
            let timeout = match deadline {
                None => INFINITE,
                Some(d) if d <= Instant::now() => {
                    batch.publish(out, wake);
                    deadline = None;
                    INFINITE
                }
                Some(d) => d.saturating_duration_since(Instant::now()).as_millis() as u32 + 1,
            };
            // SAFETY: both event handles remain open for the worker's lifetime.
            match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) } {
                WAIT_OBJECT_0 => return Ok(()),
                WAIT_TIMEOUT => continue,
                n if n == WAIT_OBJECT_0 + 1 => break,
                _ => return Err(io::Error::last_os_error()),
            }
        }
        let mut count = 0;
        // SAFETY: the I/O event has fired. Waiting ensures completion before reuse.
        let ok = unsafe { GetOverlappedResult(dir.as_raw_handle(), &raw const op, &mut count, 1) };
        std::mem::forget(cancel);
        if ok == 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_NOTIFY_ENUM_DIR as i32) {
                return Err(err);
            }
            count = 0;
        }
        if batch.records(&buffer.0[..count as usize]).is_none() {
            batch.overflow();
        }
        if !batch.empty() {
            deadline.get_or_insert_with(|| Instant::now() + WINDOW);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn packet(records: &[(u32, &str)]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (i, (action, name)) in records.iter().enumerate() {
            let name: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let size = (12 + name.len()).next_multiple_of(4);
            let next = if i + 1 == records.len() {
                0
            } else {
                size as u32
            };
            bytes.extend(next.to_le_bytes());
            bytes.extend(action.to_le_bytes());
            bytes.extend((name.len() as u32).to_le_bytes());
            bytes.extend(name);
            bytes.resize(bytes.len().next_multiple_of(4), 0);
        }
        bytes
    }

    #[test]
    fn only_pairs_adjacent_markdown_renames_in_one_packet() {
        let mut changes = Changes::default();
        changes
            .records(&packet(&[
                (FILE_ACTION_RENAMED_OLD_NAME, "原名.md"),
                (FILE_ACTION_RENAMED_NEW_NAME, "新名.MD"),
                (FILE_ACTION_MODIFIED, "新名.MD"),
                (FILE_ACTION_RENAMED_OLD_NAME, "文本.md"),
                (FILE_ACTION_RENAMED_NEW_NAME, "文本.txt"),
                (FILE_ACTION_RENAMED_OLD_NAME, "草稿.tmp"),
                (FILE_ACTION_RENAMED_NEW_NAME, "笔记.md"),
                (FILE_ACTION_RENAMED_OLD_NAME, "甲.md"),
            ]))
            .unwrap();
        changes
            .records(&packet(&[(FILE_ACTION_RENAMED_NEW_NAME, "乙.md")]))
            .unwrap();
        assert_eq!(
            changes.names,
            ["原名.md", "新名.MD", "文本.md", "笔记.md", "甲.md", "乙.md"]
        );
        assert_eq!(changes.renames, [("原名.md".into(), "新名.MD".into())]);
        assert!(!changes.rescan);
    }

    #[test]
    fn truncated_notifications_and_overflow_request_a_scan() {
        let mut changes = Changes::default();
        assert!(changes.records(&[]).is_none());
        assert!(changes.records(&[0; 11]).is_none());
        let mut event = packet(&[(FILE_ACTION_ADDED, "a.md")]);
        event[..4].copy_from_slice(&4u32.to_le_bytes());
        assert!(changes.records(&event).is_none());
        for i in 0..=LIMIT {
            changes
                .records(&packet(&[(FILE_ACTION_ADDED, &format!("{i}.md"))]))
                .unwrap();
        }
        assert!(changes.rescan);
        assert!(changes.names.is_empty());
    }

    #[test]
    fn native_changes_ignore_sqlite_and_assets_and_stop_while_idle() {
        struct Sandbox(std::path::PathBuf);
        impl Drop for Sandbox {
            fn drop(&mut self) {
                fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let path = std::env::temp_dir().join(format!("qinote-watch-{}", ulid::Ulid::new()));
        fs::create_dir(&path).unwrap();
        let dir = Sandbox(path);
        let root = &dir.0;
        fs::create_dir(root.join("assets")).unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::start(root, move || {
            let _ = tx.send(());
        })
        .unwrap();
        let wait = || {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
                if let Some(batch) = watcher.poll() {
                    assert!(!batch.rescan);
                    return batch;
                }
            }
        };
        for name in [
            "library.sqlite-wal",
            "assets/test.md",
            ".qinote-file.partial",
        ] {
            fs::write(root.join(name), "ignored").unwrap();
        }
        assert!(rx.recv_timeout(WINDOW * 2).is_err());
        fs::write(root.join("草稿.md"), "一").unwrap();
        assert_eq!(wait().names, ["草稿.md"]);
        fs::write(root.join("草稿.md"), "二").unwrap();
        assert_eq!(wait().names, ["草稿.md"]);
        fs::rename(root.join("草稿.md"), root.join("改名.MD")).unwrap();
        assert_eq!(wait().renames, [("草稿.md".into(), "改名.MD".into())]);
        fs::remove_file(root.join("改名.MD")).unwrap();
        assert_eq!(wait().names, ["改名.MD"]);
        let started = Instant::now();
        drop(watcher);
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
