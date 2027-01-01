"""Windows release test. Only the disposable --library instance receives messages."""
import ctypes as c
from ctypes import wintypes as w
from contextlib import closing
from pathlib import Path
import sqlite3
import json
import subprocess
import sys
import tempfile
import time

user = c.WinDLL("user32", use_last_error=True)
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
user.EnumWindows.argtypes = [callback, w.LPARAM]
user.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
user.GetWindowTextW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
user.IsWindowVisible.argtypes = [w.HWND]
user.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]


def wait_for(label, check):
    end = time.monotonic() + 25
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(.12)
    raise TimeoutError(label)


def owner(hwnd):
    pid = w.DWORD()
    user.GetWindowThreadProcessId(hwnd, c.byref(pid))
    return pid.value


def window(pid):
    found = []

    @callback
    def inspect(hwnd, _):
        if owner(hwnd) == pid and user.IsWindowVisible(hwnd):
            title = c.create_unicode_buffer(256)
            user.GetWindowTextW(hwnd, title, len(title))
            if "WNote" in title.value:
                found.append(hwnd)
        return True

    user.EnumWindows(inspect, 0)
    return next(iter(found), None)


def post(hwnd, proc, msg, value):
    if owner(hwnd) != proc.pid or proc.poll() is not None:
        raise RuntimeError("Lost isolated window")
    if not user.PostMessageW(hwnd, msg, value, 0):
        raise c.WinError(c.get_last_error())


def check(exe, root, previous):
    uri = (root / "library.sqlite").as_uri() + "?mode=ro"

    def query(sql, *values):
        with closing(sqlite3.connect(uri, uri=True)) as db:
            return db.execute(sql, values).fetchall()

    def start():
        binary = previous if turn == 0 and previous else exe
        return subprocess.Popen([binary, "--library", root, *([doc] if turn else [])], cwd=root)

    def note(body):
        return query("SELECT note_id FROM documents WHERE body=? AND draft=0", body)

    doc = root / "外部记录 📝.md"
    payload = "第一次记录\n\n中文 English 📝"
    for turn in range(2):
        proc = start()
        try:
            hwnd = wait_for("startup", lambda: window(proc.pid))
            assert query("PRAGMA user_version") == [(2,)]
            assert not query("SELECT name FROM sqlite_master WHERE name='cloud_binding'")
            if not turn:
                assert query("SELECT COUNT(*) FROM documents WHERE draft=0") == [(1,)]
                post(hwnd, proc, 0x0010, 0)  # WM_CLOSE hides to tray.
                wait_for("hide", lambda: not user.IsWindowVisible(hwnd))
                with start() as second:
                    try:
                        assert second.wait(15) == 0
                    finally:
                        if second.poll() is None:
                            second.kill()
                wait_for("single-instance activation", lambda: window(proc.pid) == hwnd)
                doc.write_bytes(payload.encode())
                original = wait_for("detect addition", lambda: note(payload))
                payload = "改动后\n\n" + "内容🌐\n" * 8000
                doc.write_bytes(payload.encode())
                assert wait_for("detect change", lambda: note(payload)) == original
                renamed = doc.with_name("修改文件名.md")
                doc.rename(renamed)
                doc = renamed
                wait_for("detect rename", lambda: query(
                    "SELECT note_id FROM markdown WHERE name=?", doc.name) == original)
                print("PASS welcome, offline format, tray, instance lock, live add/edit/rename")
            else:
                assert note(payload) == original
                assert doc.read_bytes() == payload.encode()
                def current_note():
                    with closing(sqlite3.connect((root / "library.sqlite.session").as_uri() + "?mode=ro", uri=True)) as session:
                        row = session.execute("SELECT state FROM session WHERE slot=1").fetchone()
                    if not row:
                        return False
                    state = json.loads(row[0])
                    return bool(state["pages"]) and state["pages"][state["active"]]["id"] == original[0][0]
                wait_for("command-line file opens its mapped note", current_note)
                print("PASS reopen, same note ID, exact external UTF-8 bytes")
            post(hwnd, proc, 0x0016, 1)  # WM_ENDSESSION only on the test window.
            assert proc.wait(15) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        assert query("PRAGMA integrity_check") == [("ok",)]
        assert not query("PRAGMA foreign_key_check")
    print("PASS session-end exit and SQLite integrity twice")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Run without -O to enable assertions")
    if len(sys.argv) not in (2, 3):
        raise SystemExit("native-smoke.py NEW_EXE [PREVIOUS_EXE]")
    program = Path(sys.argv[1]).resolve(strict=True)
    previous = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) == 3 else None
    with tempfile.TemporaryDirectory(prefix="wnote-native-") as folder:
        check(program, Path(folder), previous)
