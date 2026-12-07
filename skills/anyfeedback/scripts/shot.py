import hashlib
import os
import shutil
import subprocess
import sys
import threading
from pathlib import Path
from urllib.parse import quote

_TURN = threading.Lock()


def browser() -> Path | None:
    """Return the browser to run: the ANYFEEDBACK_CHROME path when set, otherwise the first Chrome, Chromium or Edge found in
    the usual install places of this system (and, outside Windows and macOS, on the PATH); None when there is none."""
    if os.environ.get("ANYFEEDBACK_CHROME"):
        return Path(os.environ["ANYFEEDBACK_CHROME"])
    found: list[Path] = []
    if sys.platform == "win32":
        for base in filter(None, (os.environ.get(k) for k in ("ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"))):
            found += [Path(base) / "Google/Chrome/Application/chrome.exe", Path(base) / "Microsoft/Edge/Application/msedge.exe"]
    elif sys.platform == "darwin":
        found += [Path("/Applications") / a for a in ("Google Chrome.app/Contents/MacOS/Google Chrome", "Chromium.app/Contents/MacOS/Chromium",
                                                       "Microsoft Edge.app/Contents/MacOS/Microsoft Edge")]
    else:
        found += [Path(p) for p in (shutil.which(n) for n in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge")) if p]
    return next((p for p in found if p.is_file()), None)


def shot(home: Path, url: str, w: int, h: int, out: Path) -> None:
    """Take a PNG picture of `url` in a `w`x`h` px window (each clamped to 100-4000) and write it to `out`, waiting for the page
    to load; one picture at a time, each giving up after 30 s. The browser keeps its profile in `home/chrome`, apart from the
    person's own. Raises FileNotFoundError when no browser is installed and RuntimeError when the browser makes no picture."""
    exe = browser()
    if not exe:
        raise FileNotFoundError("Chrome or Edge (set ANYFEEDBACK_CHROME)")
    w, h = min(max(int(w), 100), 4000), min(max(int(h), 100), 4000)
    out.parent.mkdir(parents=True, exist_ok=True)
    part = out.with_suffix(".part.png")
    with _TURN:
        part.unlink(missing_ok=True)
        args = [str(exe), "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run", "--no-default-browser-check", "--mute-audio",
                f"--user-data-dir={home / 'chrome'}", f"--window-size={w},{h}", f"--screenshot={part}", url]
        try:
            subprocess.run(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
        except subprocess.TimeoutExpired:
            pass
        if not part.is_file():
            raise RuntimeError("the browser made no picture")
        part.replace(out)


def cached(home: Path, port: int, src: str, rev: str, w: int, h: int) -> Path:
    """Return the cached picture of the local page `src` (a path starting with /a/ or /f/) at revision `rev` in a `w`x`h`
    window, taking it from the server at `port` when it is not in `home/shots` yet. Raises ValueError for any other `src`."""
    if not src.startswith(("/a/", "/f/")) or ".." in src or "//" in src:
        raise ValueError("src must be a page of this server (/a/... or /f/...)")
    key = hashlib.sha256(f"{src}\n{rev}\n{w}\n{h}".encode()).hexdigest()[:24]
    out = home / "shots" / f"{key}.png"
    if not out.is_file():
        shot(home, f"http://127.0.0.1:{port}{src}?r={quote(rev, safe='')}", w, h, out)
    return out
