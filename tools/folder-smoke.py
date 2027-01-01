"""Check native folder pickers in one disposable WNote process without taking focus."""
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time

native = runpy.run_path(str(Path(__file__).with_name("native-smoke.py")))
user, wait_for, callback = native["user"], native["wait_for"], native["callback"]
user.GetDpiForWindow.argtypes = [w.HWND]
user.IsWindowEnabled.argtypes = [w.HWND]
user.GetPropW.argtypes = [w.HWND, w.LPCWSTR]
user.GetPropW.restype = w.HANDLE
user.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
user.EnumThreadWindows.argtypes = [w.DWORD, callback, w.LPARAM]
user.EnumChildWindows.argtypes = [w.HWND, callback, w.LPARAM]
user.GetDlgItem.argtypes = [w.HWND, c.c_int]
user.GetDlgItem.restype = w.HWND


def check(exe, root):
    def click(x, y):
        pos = round(x * scale) | (round(y * scale) << 16)
        paint = (0xF, 0, 0)
        for msg, down in ((0x201, 1), (0x202, 0)):
            if proc.poll() is not None or native["owner"](main) != proc.pid:
                raise RuntimeError("Lost isolated window")
            for event in (paint, (0x200, 1 - down, pos), (msg, down, pos), paint):
                if not user.PostMessageW(main, *event):
                    raise c.WinError(c.get_last_error())
            pos += 1
            time.sleep(.2)

    def windows(enumerate_windows, parent):
        found = {}

        @callback
        def inspect(hwnd, _):
            if native["owner"](hwnd) == proc.pid and user.IsWindowVisible(hwnd):
                name = c.create_unicode_buffer(128)
                user.GetClassNameW(hwnd, name, len(name))
                found[name.value] = hwnd
            return True

        enumerate_windows(parent, inspect, 0)
        return found

    def dialog():
        thread = user.GetPropW(main, "CpuiFileDialogThread")
        return thread and windows(user.EnumThreadWindows, thread).get("#32770")

    proc = subprocess.Popen([exe, "--library", root], cwd=root)
    try:
        main = wait_for("startup", lambda: native["window"](proc.pid))
        scale = user.GetDpiForWindow(main) / 96
        time.sleep(.5)
        notes = set(root.glob("*.md"))
        assert len(notes) == 1
        for label, row in (("change library", 183), ("backup", 93)):
            click(275, 26)
            click(126, row)
            picker = wait_for(label, dialog)
            assert not user.IsWindowEnabled(main)
            expected = {"DirectUIHWND", "Address Band Root", "Breadcrumb Parent", "Search Box"}
            wait_for("Explorer controls", lambda: expected <= windows(user.EnumChildWindows, picker).keys())
            button = user.GetDlgItem(picker, 1)
            assert button and native["owner"](button) == proc.pid and user.GetDlgItem(picker, 2)
            # Only inspect the action button. The shell view and path can contain personal data.
            text = c.create_unicode_buffer(80)
            assert user.GetWindowTextW(button, text, len(text))
            language = c.windll.kernel32.GetUserDefaultUILanguage()
            if language in (0x0804, 0x1004):
                assert "选择文件夹" in text.value
            elif language & 0x3ff == 9:
                assert "select folder" in text.value.replace("&", "").lower()
            native["post"](picker, proc, 0x111, 2)  # WM_COMMAND / IDCANCEL.
            wait_for("dismiss", lambda: not dialog() and user.IsWindowEnabled(main))
            time.sleep(.25)
            assert set(root.glob("*.md")) == notes
            print(f"PASS {label}, address bar, search, folder button and cancel")
        native["post"](main, proc, 0x0016, 1)
        assert proc.wait(15) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 2:
        raise SystemExit("python tools/folder-smoke.py WNOTE_EXE (without -O)")
    user.SetProcessDpiAwarenessContext(c.c_void_p(-4))
    with tempfile.TemporaryDirectory(prefix="wnote-folder-") as folder:
        check(Path(sys.argv[1]).resolve(strict=True), Path(folder))
