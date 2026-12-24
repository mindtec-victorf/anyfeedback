import hashlib
import os
import shutil
import subprocess
import sys
import struct
import threading
import zlib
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


def kept(home: Path, src: str, rev: str, w: int, h: int) -> Path:
    """Return the file in `home/shots` that holds the picture of page `src` at revision `rev` in a `w`x`h` window, made or not."""
    return home / "shots" / f"{hashlib.sha256(f'{src}{chr(10)}{rev}{chr(10)}{w}{chr(10)}{h}'.encode()).hexdigest()[:24]}.png"


def cached(home: Path, port: int, src: str, rev: str, w: int, h: int, only: bool = False) -> Path:
    """Return the cached picture of the local page `src` (a path starting with /a/ or /f/) at revision `rev` in a `w`x`h`
    window, taking it from the server at `port` when it is not in `home/shots` yet. Raises ValueError for any other `src` and
    FileNotFoundError, instead of taking it, with `only` or for a picture of a check (`/a/check/...`, see `kept`) that is gone."""
    if not src.startswith(("/a/", "/f/")) or ".." in src or "//" in src:
        raise ValueError("src must be a page of this server (/a/... or /f/...)")
    out = kept(home, src, rev, w, h)
    if not out.is_file():
        if only or src.startswith("/a/check/"):
            raise FileNotFoundError(src)
        shot(home, f"http://127.0.0.1:{port}{src}?r={quote(rev, safe='')}", w, h, out)
    return out


def png_read(data: bytes) -> tuple[int, int, bytearray]:
    """Decode the 8-bit, non-interlaced PNG `data` (gray, gray with alpha, RGB, RGBA or palette) and return its width, height
    and pixels as RGBA bytes, row by row. Raises ValueError for anything else."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos, idat, pal, w, h, depth, kind, lace = 8, b"", b"", 0, 0, 0, 0, 0
    while pos < len(data):
        n, tag = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + n]
        if tag == b"IHDR":
            w, h, depth, kind, _, _, lace = struct.unpack(">IIBBBBB", body)
        elif tag == b"PLTE":
            pal = body
        elif tag == b"IDAT":
            idat += body
        pos += n + 12
    chans = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}.get(kind)
    if depth != 8 or lace or not chans:
        raise ValueError("only 8-bit non-interlaced PNG pictures are read")
    raw, stride, out, prev = zlib.decompress(idat), w * chans, bytearray(), bytearray(w * chans)
    for y in range(h):
        f, row = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a = row[i - chans] if i >= chans else 0
            b, c = prev[i], prev[i - chans] if i >= chans else 0
            if f == 1:
                row[i] = (row[i] + a) & 255
            elif f == 2:
                row[i] = (row[i] + b) & 255
            elif f == 3:
                row[i] = (row[i] + (a + b) // 2) & 255
            elif f == 4:
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                row[i] = (row[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        prev = row
        for x in range(w):
            px = row[x * chans:(x + 1) * chans]
            out += (bytes(pal[px[0] * 3:px[0] * 3 + 3]) + b"\xff" if kind == 3 else bytes(px) if chans == 4 else
                    bytes(px) + b"\xff" if chans == 3 else bytes([px[0]] * 3) + (bytes(px[1:2]) if chans == 2 else b"\xff"))
    return w, h, out


def png_write(w: int, h: int, rgba: bytes) -> bytes:
    """Encode `rgba`, `w`x`h` pixels as RGBA bytes row by row, as a PNG and return it."""
    def chunk(tag: bytes, body: bytes) -> bytes:
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))
    raw = b"".join(b"\x00" + bytes(rgba[y * w * 4:(y + 1) * w * 4]) for y in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 6)) + chunk(b"IEND", b"")


def compare(approved: bytes, delivered: bytes, out: Path) -> float:
    """Compare the PNG pictures `approved` and `delivered` pixel by pixel and return the fraction of pixels that differ (a channel
    apart by more than 16, or a pixel only one picture has when their sizes differ), writing to `out` a PNG with the approved
    picture on the left and the delivered one on the right, its differing pixels tinted red."""
    (aw, ah, a), (bw, bh, b) = png_read(approved), png_read(delivered)
    w, h = max(aw, bw), max(ah, bh)
    pic, bad = bytearray(w * 2 * h * 4), 0
    for y in range(h):
        for x in range(w):
            pa = a[(y * aw + x) * 4:(y * aw + x) * 4 + 4] if x < aw and y < ah else None
            pb = b[(y * bw + x) * 4:(y * bw + x) * 4 + 4] if x < bw and y < bh else None
            differs = pa is None or pb is None or max(abs(pa[i] - pb[i]) for i in range(3)) > 16
            bad += differs
            o = (y * w * 2 + x) * 4
            pic[o:o + 4] = pa or b"\xff\xff\xff\xff"
            q = pb or b"\xff\xff\xff\xff"
            pic[o + w * 4:o + w * 4 + 4] = bytes([(q[0] + 255) // 2, q[1] // 2, q[2] // 2, 255]) if differs else q
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(png_write(w * 2, h, pic))
    return bad / (w * h) if w * h else 0.0
