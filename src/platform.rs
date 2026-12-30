//! Windows 只负责通知。隐藏、恢复和安全退出都由 CPUI 的事件循环执行。

use std::cell::{Cell, RefCell};
use std::fs::{File, OpenOptions, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::{Rc, Weak};

use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use cpui::{AppControl, Rect, Ui, Waker, Window};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows_sys::Win32::UI::Shell::{
    DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4, NOTIFYICONDATAW,
    RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, HWND_BROADCAST, ICON_BIG,
    ICON_SMALL, IDI_APPLICATION, IMAGE_ICON, LR_SHARED, LoadIconW, LoadImageW, MF_SEPARATOR,
    MF_STRING, PostMessageW, RegisterWindowMessageW, SM_CXICON, SM_CXSMICON, SendMessageW,
    SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP,
    WM_CONTEXTMENU, WM_DPICHANGED, WM_ENDSESSION, WM_GETICON, WM_LBUTTONDBLCLK, WM_NCDESTROY,
    WM_NULL, WM_RBUTTONUP, WM_SETICON,
};
use windows_sys::w;

/// CPUI 的 Windows OLE 目标把实际落点换算为客户区逻辑像素并写进当前帧。
/// 无法确定位置时宁可开新页，也不向当前文章插入文件。
pub fn dropped_on_editor(ui: &Ui<'_>, editor: Rect) -> bool {
    !ui.dropped_files().is_empty() && ui.pointer().is_some_and(|(x, y)| editor.contains(x, y))
}

const SUBCLASS: usize = 0x514e;
const TRAY_MSG: u32 = WM_APP + 0x514;
const TRAY_ID: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

fn icon_resource(dark: bool) -> usize {
    // MAKEINTRESOURCEW，见 assets/wnote.rc。第一个资源也是资源管理器的默认图标。
    if dark { 102 } else { 101 }
}

fn set_window_icons(hwnd: HWND, dpi: u32, dark: bool) {
    let resource = icon_resource(dark) as *const u16;
    // SAFETY: 图标来自当前 EXE，由系统共享管理。没有编译资源时保留默认图标。
    unsafe {
        let module = GetModuleHandleW(null());
        for (kind, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            let icon = LoadImageW(module, resource, IMAGE_ICON, size, size, LR_SHARED);
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, kind as usize, icon as LPARAM);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Hide,
    Restore,
    Exit,
}

/// 只有实际打开笔记库才获取锁。Default 用于离屏渲染和测试，不碰 Windows Shell。
#[derive(Default)]
pub struct Platform {
    tray: Option<Rc<Tray>>,
    activation: u32,
    _lock: Option<File>,
}

impl Platform {
    /// 文件锁与句柄同寿命，包括异常退出。锁文件不存数据、不删除，防止并发重建。
    pub fn acquire(library: &Path) -> Result<Option<Self>, String> {
        let dir = if library.is_dir() {
            library
        } else {
            library
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let dir = dir
            .canonicalize()
            .map_err(|e| format!("找不到笔记库目录：{e}"))?;
        let mut hash = DefaultHasher::new();
        dir.to_string_lossy().to_uppercase().hash(&mut hash);
        // 与旧版共用唤醒消息和锁，避免两个进程同时写同一笔记库。
        let name: Vec<_> = format!("QiNote.Activate.{:016x}\0", hash.finish())
            .encode_utf16()
            .collect();
        // SAFETY: name 是调用期间有效且以 NUL 结尾的 UTF-16 字符串。
        let activation = unsafe { RegisterWindowMessageW(name.as_ptr()) };
        if activation == 0 {
            return Err("无法注册笔记库唤醒消息".into());
        }
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(dir.join(".qinote.lock"))
            .map_err(|e| format!("无法打开笔记库锁：{e}"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self {
                tray: None,
                activation,
                _lock: Some(lock),
            })),
            Err(TryLockError::WouldBlock) => {
                // SAFETY: 跨进程消息使用注册 ID，不传递路径、指针或应用数据。
                unsafe { PostMessageW(HWND_BROADCAST, activation, 0, 0) };
                Ok(None)
            }
            Err(TryLockError::Error(e)) => Err(format!("无法锁定笔记库：{e}")),
        }
    }

    pub fn attach(&mut self, ui: &Ui<'_>) {
        if self.activation == 0 {
            return;
        }
        // 与编辑区使用相同的 CPUI 实际主题，覆盖手动切换和跟随系统。
        let dark = ui.theme().is_dark();
        if let Some(tray) = &self.tray {
            if tray.dark.replace(dark) != dark {
                // SAFETY: CPUI 主窗口所属线程，只在主题切换时查询窗口 DPI。
                tray.refresh_icons(unsafe { GetDpiForWindow(tray.hwnd) });
            }
            return;
        }
        let Ok(handle) = ui.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return;
        };
        let hwnd = handle.hwnd.get() as HWND;
        // SAFETY: CPUI 主窗口所属线程，主窗口句柄从当前帧取得。
        let (dpi, taskbar) = unsafe {
            (
                GetDpiForWindow(hwnd),
                RegisterWindowMessageW(w!("TaskbarCreated")),
            )
        };
        let tray = Rc::new(Tray {
            hwnd,
            dark: Cell::new(dark),
            activation: self.activation,
            taskbar,
            waker: ui.waker(),
            pending: Cell::new(None),
            connected: Cell::new(false),
            version4: Cell::new(false),
        });
        // SAFETY: 只子类化当前线程的窗口，不把任何 Rust 指针交给系统。
        if taskbar != 0 && unsafe { SetWindowSubclass(hwnd, Some(subclass), SUBCLASS, 0) } != 0 {
            tray.connected.set(true);
            ACTIVE.with(|slot| slot.replace(Rc::downgrade(&tray)));
        }
        tray.refresh_icons(dpi);
        self.tray = Some(tray);
    }

    pub fn hide(&self) {
        if let Some(tray) = &self.tray {
            tray.request(Action::Hide);
        }
    }

    /// true 表示用户请求退出。由调用方成功写完草稿和会话后再 app.quit()。
    pub fn update(&self, app: &mut AppControl<'_>) -> bool {
        let Some(tray) = &self.tray else { return false };
        match tray.pending.take() {
            Some(Action::Hide) if tray.ensure_icon() => app.hide_window(Window::MAIN),
            Some(Action::Hide) => app.minimize_window(Window::MAIN),
            Some(Action::Restore) => app.focus_window(Window::MAIN),
            Some(Action::Exit) => return true,
            None => {}
        }
        false
    }
}

// 单一主窗口。窗口回调先升级弱引用并结束借用，允许原生菜单进入嵌套消息循环。
thread_local! {
    static ACTIVE: RefCell<Weak<Tray>> = const { RefCell::new(Weak::new()) };
}

struct Tray {
    hwnd: HWND,
    dark: Cell<bool>,
    activation: u32,
    taskbar: u32,
    waker: Waker,
    pending: Cell<Option<Action>>,
    connected: Cell<bool>,
    version4: Cell<bool>,
}

impl Tray {
    fn refresh_icons(&self, dpi: u32) {
        set_window_icons(self.hwnd, dpi, self.dark.get());
        self.ensure_icon();
    }

    fn request(&self, action: Action) {
        if self.pending.get() != Some(Action::Exit) {
            self.pending.set(Some(action));
            self.waker.wake();
        }
    }

    fn icon_data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    fn ensure_icon(&self) -> bool {
        if !self.connected.get() {
            return false;
        }
        let mut data = self.icon_data();
        // SAFETY: 仅借用主窗口或系统的共享图标。Shell 在调用期间复制结构内容。
        unsafe {
            data.hIcon = SendMessageW(self.hwnd, WM_GETICON, ICON_SMALL as usize, 0) as HICON;
            if data.hIcon.is_null() {
                data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
            }
            if data.hIcon.is_null() {
                return false;
            }
            // 主题或 DPI 改变时必须把新图标传给已有托盘项。Explorer 重启则重新添加。
            data.uFlags = NIF_ICON;
            if Shell_NotifyIconW(NIM_MODIFY, &data) != 0 {
                return true;
            }
            data.uFlags |= NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            data.uCallbackMessage = TRAY_MSG;
            for (dst, ch) in data
                .szTip
                .iter_mut()
                .zip("WNote · 双击打开，右键退出".encode_utf16())
            {
                *dst = ch;
            }
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                return false;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            self.version4
                .set(Shell_NotifyIconW(NIM_SETVERSION, &data) != 0);
        }
        true
    }

    fn detach(&self) {
        if self.connected.replace(false) {
            // SAFETY: 在窗口销毁前或 WM_NCDESTROY 内至多一次注销本窗口的回调和图标。
            unsafe {
                RemoveWindowSubclass(self.hwnd, Some(subclass), SUBCLASS);
                Shell_NotifyIconW(NIM_DELETE, &self.icon_data());
            }
        }
    }

    fn menu(&self, position: WPARAM) {
        const OPEN: usize = 1;
        const QUIT: usize = 2;
        let mut at = POINT {
            x: position as i16 as i32,
            y: (position >> 16) as i16 as i32,
        };
        // SAFETY: 菜单归此函数所有。选择后先销毁菜单，再通知应用，不直接终止进程。
        unsafe {
            if !self.version4.get() || (at.x == -1 && at.y == -1) {
                GetCursorPos(&mut at);
            }
            let menu = CreatePopupMenu();
            if menu.is_null() {
                self.request(Action::Restore);
                return;
            }
            AppendMenuW(menu, MF_STRING, OPEN, w!("打开 WNote"));
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, QUIT, w!("退出 WNote"));
            SetForegroundWindow(self.hwnd);
            let selected = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                at.x,
                at.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            match selected as usize {
                OPEN => self.request(Action::Restore),
                QUIT => self.request(Action::Exit),
                _ => {}
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.detach();
    }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let tray = ACTIVE
        .try_with(|slot| slot.borrow().upgrade())
        .ok()
        .flatten();
    if let Some(tray) = tray.filter(|t| t.hwnd == hwnd) {
        match message {
            TRAY_MSG => {
                match lp as u32 & 0xffff {
                    WM_LBUTTONDBLCLK | NIN_KEYSELECT => tray.request(Action::Restore),
                    WM_CONTEXTMENU => tray.menu(wp),
                    WM_RBUTTONUP if !tray.version4.get() => tray.menu(wp),
                    _ => {}
                }
                return 0;
            }
            WM_NCDESTROY => tray.detach(),
            WM_DPICHANGED => tray.refresh_icons(wp as u32 & 0xffff),
            WM_ENDSESSION if wp != 0 => tray.request(Action::Exit),
            m if m == tray.activation => {
                tray.request(Action::Restore);
                return 0;
            }
            m if m == tray.taskbar && !tray.ensure_icon() => tray.request(Action::Restore),
            _ => {}
        }
    }
    // SAFETY: 未处理的消息按原参数转发给后续子类过程。
    unsafe { DefSubclassProc(hwnd, message, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_icons_match_the_light_and_dark_resource_entries() {
        let rc = include_str!("../assets/wnote.rc");
        for (dark, suffix) in [(false, "-light.ico"), (true, "-dark.ico")] {
            let expected = icon_resource(dark).to_string();
            let matches_theme = rc.lines().any(|line| {
                let mut parts = line.split_whitespace();
                parts.next() == Some(expected.as_str())
                    && parts.next() == Some("ICON")
                    && parts
                        .next()
                        .is_some_and(|file| file.trim_matches('"').ends_with(suffix))
            });
            assert!(matches_theme, "Missing {expected} ICON *{suffix}");
        }
    }

    #[test]
    fn lock_survives_closing_other_handles_and_releases_on_drop() {
        let dir = std::env::temp_dir().join(format!("qinote-lock-{}", ulid::Ulid::new()));
        std::fs::create_dir(&dir).unwrap();
        let owner = Platform::acquire(&dir).unwrap().unwrap();
        let path = dir.join(".qinote.lock");
        for _ in 0..2 {
            let other = File::open(&path).unwrap();
            assert!(matches!(other.try_lock(), Err(TryLockError::WouldBlock)));
        }
        drop(owner);
        let next = Platform::acquire(&dir.join("library.sqlite"))
            .unwrap()
            .unwrap();
        drop(next);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn queued_exit_cannot_be_lost_to_close_or_activation() {
        let tray = Rc::new(Tray {
            hwnd: null_mut(),
            dark: Cell::new(false),
            activation: 0,
            taskbar: 0,
            waker: Waker::new(|| {}),
            pending: Cell::new(None),
            connected: Cell::new(false),
            version4: Cell::new(false),
        });
        let platform = Platform {
            tray: Some(tray.clone()),
            ..Default::default()
        };
        cpui::doctest::update(|app| {
            platform.hide();
            assert!(!platform.update(app));
            tray.request(Action::Exit);
            platform.hide();
            tray.request(Action::Restore);
            assert!(platform.update(app));
            assert!(!platform.update(app));
        });
    }
}
