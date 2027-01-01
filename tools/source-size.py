"""Count WNote application source, excluding tests, generated bindings and vendored code."""
from pathlib import Path
import re
import subprocess
import sys


def git(*args):
    return subprocess.check_output(["git", *args])


def report(rev):
    names = git("ls-tree", "-r", "--name-only", rev) if rev else git("ls-files")
    files = []
    for name in names.decode().splitlines():
        if not re.fullmatch(r"src/.+\.rs|cloud/web/src/.+\.(?:tsx?|css)|cloud/worker/.+\.ts|cloud/shell-worker\.js", name):
            continue
        if "/tests/" in name or name.endswith(("/tests.rs", "/generated.rs", "/interop.rs")):
            continue
        raw = git("show", f"{rev}:{name}") if rev else Path(name).read_bytes()
        text = raw.decode().replace("\r\n", "\n")
        if name.endswith(".rs"):
            # In this tree each cfg(test) item is a module, impl or function.
            text = re.sub(r"(?ms)^([ \t]*)#\[cfg\(test\)\]\n(?:\1#\[test\]\n)?\1(?:mod \w+;|[^\n]*\{.*?^\1\})\n?", "", text)
            assert "#[cfg(test)]" not in text and "#[test]" not in text, name
        files.append(text)
    lines = [line for text in files for line in text.splitlines()]
    print(rev or "tracked working tree", len(files), "files,", len(lines), "lines,",
          sum(bool(x.strip()) for x in lines), "nonblank,", sum(len(x.encode()) for x in files), "bytes")


for revision in sys.argv[1:] or [None]:
    report(revision)
