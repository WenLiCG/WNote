"""Exercise a disposable Windows release via window messages, without foreground input."""
import ctypes as c
from ctypes import wintypes as w
from contextlib import closing
import json
from pathlib import Path
import runpy
import sqlite3
import subprocess
import sys
import tempfile
import time

native = runpy.run_path(str(Path(__file__).with_name("native-smoke.py")))
user, wait_for = native["user"], native["wait_for"]
user.GetDpiForWindow.argtypes = [w.HWND]
user.GetClientRect.argtypes = [w.HWND, c.POINTER(w.RECT)]


def check(exe, root):
    def query(sql, db="library.sqlite"):
        with closing(sqlite3.connect((root / db).as_uri() + "?mode=ro", uri=True)) as conn:
            return conn.execute(sql).fetchall()

    def expect(active, draft=None):
        def ready():
            rows = query("SELECT state FROM session WHERE slot=1", "library.sqlite.session")
            if rows:
                state = json.loads(rows[0][0])
                pages = state["pages"]
                if len(pages) == active + 1 and state["active"] == active:
                    if pages[active]["draft"] == draft and pages[active]["scratch"] == bool(active):
                        return pages
        return wait_for(f"tab {active}, draft {draft!r}", ready)

    def post(*messages):
        if proc.poll() is not None or native["owner"](hwnd) != proc.pid:
            raise RuntimeError("Lost isolated test window")
        for msg, value, data in messages:
            if not user.PostMessageW(hwnd, msg, value, data):
                raise c.WinError(c.get_last_error())

    def click(x, y=26):
        pos = round(x * scale) | (round(y * scale) << 16)
        paint = (0xF, 0, 0)
        # Bracket each press/release with WM_PAINT before the OS reports mouse leave.
        # Move one physical pixel so winit doesn't coalesce the second WM_MOUSEMOVE.
        for msg, down in ((0x201, 1), (0x202, 0)):
            post(paint, (0x200, 1 - down, pos), (msg, down, pos), paint)
            pos += 1
            time.sleep(.2)

    def digits(text):
        for ch in text:
            key = ord(ch)
            data = 1 | (user.MapVirtualKeyW(key, 0) << 16)
            post((0x100, key, data))  # Windows translates WM_KEYDOWN to WM_CHAR.
            time.sleep(.08)
            post((0x101, key, data | 0xC0000000))
            time.sleep(.06)

    for turn in range(2):
        proc = subprocess.Popen([exe, "--library", root], cwd=root)
        try:
            hwnd = wait_for("startup", lambda: native["window"](proc.pid))
            time.sleep(.5)
            if not turn:
                rect = w.RECT()
                assert user.GetClientRect(hwnd, c.byref(rect))
                scale = user.GetDpiForWindow(hwnd) / 96
                cx, cy = rect.right / scale / 2, rect.bottom / scale / 2
                original = query("SELECT * FROM documents")
                files = set(root.glob("*.md"))
                assert len(original) == len(files) == 1

                click(500)  # Plus after the welcome tab.
                first = expect(1)[1]
                digits("123")
                click(590)  # Plus moved after the new tab.
                assert expect(2)[1]["draft"] == "123"
                digits("45")
                expect(2, "45")
                assert query("SELECT * FROM documents") == original and set(root.glob("*.md")) == files
                print("PASS plus, typing, tab switch and private session only")

                click(675)  # Close second scratch.
                click(cx, cy + 70)  # Cancel, then continue typing.
                digits("6")
                expect(2, "456")
                click(675)
                click(cx, cy + 32)  # Discard.
                expect(1, "123")
                assert query("SELECT * FROM documents") == original and set(root.glob("*.md")) == files
                click(562)  # Close first scratch.
                click(cx, cy - 6)  # Save.
            expect(0)
            assert (root / "123.md").read_bytes() == b"123"
            assert query("SELECT note_id,body FROM documents WHERE draft=0 AND title='123'") == [
                (first["id"], "123")]
            assert query("SELECT COUNT(*) FROM documents") == [(2,)]
            native["post"](hwnd, proc, 0x0016, 1)  # WM_ENDSESSION for this instance only.
            assert proc.wait(15) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
        assert query("PRAGMA integrity_check") == [("ok",)]
        print("PASS reopen, note ID and SQLite integrity" if turn else "PASS cancel, discard and save")


if __name__ == "__main__":
    if not __debug__ or len(sys.argv) != 2:
        raise SystemExit("python tools/scratch-smoke.py WNOTE_EXE (without -O)")
    user.SetProcessDpiAwarenessContext(c.c_void_p(-4))  # per-monitor v2
    with tempfile.TemporaryDirectory(prefix="wnote-scratch-") as folder:
        check(Path(sys.argv[1]).resolve(strict=True), Path(folder))
