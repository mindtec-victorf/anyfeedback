import json
import tempfile
import os
import re
import shlex
import shutil
import subprocess
from pathlib import Path

PINNED = "github:mindtec-victorf/anysnap#v1.3.1"


def command() -> list[str]:
    """Return the AnySnap command line to run: ANYFEEDBACK_ANYSNAP when set, the `anysnap` on PATH, or npx with the pinned release."""
    if os.environ.get("ANYFEEDBACK_ANYSNAP"):
        return shlex.split(os.environ["ANYFEEDBACK_ANYSNAP"])
    found = shutil.which("anysnap")
    return [found] if found else ["npx", "-y", PINNED]


def snapshot(url: str, out: Path, width: int = 1100, wait_for: str | None = None, max_asset_kb: int = 2048,
             before: list[str] | None = None, state: str | None = None, click: list[str] | None = None, css_dir: str | None = None, clip: list[str] | None = None, clip_seconds: int | None = None, seed: str | None = None) -> dict:
    """Freeze `url` into an HTML file at `out` with AnySnap, self-contained unless `css_dir` is given (scripts run, then removed; CSS, fonts and images inlined; the data of the page kept as it shows, personal data included, or with it replaced by fakes, the same ones for the same `seed`, when `seed` is given) at a viewport `width` px wide, keeping the URL of any asset above `max_asset_kb` KB, after loading the saved session `state`, visiting each `before` URL and clicking each `click` target (visible text or CSS selector) in order, then waiting for the `wait_for` selector, recording each canvas matched by a `clip` CSS selector as a looping video `clip_seconds` long (3 when None) in place of a picture; with `css_dir`, the head CSS goes to one shared file `css_dir`/<hash>.css linked from the page, so screens of one app share it; return AnySnap's JSON report {"file", "css", "url", "title", "width", "height", "bytes", "replaced"}; raise SystemExit with AnySnap's message when it fails or cannot be found."""
    args = [*command(), url, "--out", str(out), "--width", str(width), "--max-asset-kb", str(max_asset_kb), "--data", "pii" if seed else "keep", "--json"]
    if seed:
        args += ["--seed", seed]
    for b in before or []:
        args += ["--before", b]
    if state:
        args += ["--state", state]
    for c in click or []:
        args += ["--click", c]
    for c in clip or []:
        args += ["--clip", c]
    if clip_seconds:
        args += ["--clip-seconds", str(clip_seconds)]
    if css_dir:
        args += ["--css-dir", str(css_dir)]
    if wait_for:
        args += ["--wait", wait_for]
    Path(out).parent.mkdir(parents=True, exist_ok=True)
    try:
        r = subprocess.run(args, capture_output=True, text=True, timeout=300)
    except FileNotFoundError:
        raise SystemExit("snapshot needs AnySnap: npm i -g " + PINNED)
    lines = [x for x in r.stdout.splitlines() if x.strip()]
    report = json.loads(lines[-1]) if lines else {}
    if r.returncode != 0:
        raise SystemExit(f"anysnap failed ({r.returncode}): {report.get('message') or r.stderr.strip()[-400:]}")
    return report


def batch(jobs: list[dict]) -> list[dict]:
    """Freeze every job of `jobs` ({"url", "out", "width", ...} as AnySnap's --batch reads them) in one browser, four at a time,
    each page keeping all the data it shows, and return AnySnap's report of each job in order: the report of `snapshot`, or {"error", "message", "url"} for a page that
    failed; raise SystemExit with AnySnap's message when no browser starts or AnySnap cannot be found."""
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8") as f:
        json.dump([{**j, "data": "keep"} for j in jobs], f)
    try:
        for j in jobs:
            Path(j["out"]).parent.mkdir(parents=True, exist_ok=True)
        r = subprocess.run([*command(), "--batch", f.name], capture_output=True, text=True, timeout=300 + 120 * len(jobs))
    except FileNotFoundError:
        raise SystemExit("publish-many needs AnySnap: npm i -g " + PINNED)
    finally:
        Path(f.name).unlink(missing_ok=True)
    reports = [json.loads(x) for x in r.stdout.splitlines() if x.strip().startswith("{")]
    if len(reports) != len(jobs):
        raise SystemExit(f"anysnap failed ({r.returncode}): {(reports[-1].get('message') if reports else '') or r.stderr.strip()[-400:]}")
    return reports


def warnings(html: str, url: str = "", height: int = 0, view_h: float | None = None) -> list[str]:
    """Return what can make the screen `html` look wrong on the canvas, one sentence each: `url` names the host localhost (it can
    resolve to ::1 and miss a server listening on IPv4 only, so styles are not inlined); viewport-height lengths in its CSS (shown as pixels of a `view_h`-pixel viewport, 900 or
    844 below 768 px wide when None, and left as `vh` when `view_h` is 0, so they grow with the frame); stylesheets, icons, images
    or CSS urls of a page frozen from `url` still pointing at http(s) addresses (counted, the first named); a page `height` at AnySnap's 12000 px cap (the
    bottom is cut)."""
    out = []
    if re.match(r"(?i)https?://localhost[:/]|https?://localhost$", url):
        out.append("the URL uses localhost: use 127.0.0.1, since localhost can resolve to ::1 and miss a server that listens on IPv4 only, leaving the styles out")
    css = " ".join(m[1] or m[2] or "" for m in re.finditer(r"""(?is)<style\b[^>]*>(.*?)</style>|\sstyle\s*=\s*("[^"]*"|'[^']*')""", html))
    if re.search(r"(?i)\d[dsl]?vh\b", css):
        if view_h == 0:
            out.append("the page uses vh and --keep-vh is on: vh follows the frame on the canvas, which grows with the page")
        else:
            vh = f"{view_h:g} px" if view_h else "900 px (844 px below 768 px wide)"
            out.append(f"the page uses vh: the canvas shows it with a {vh} viewport (--viewport-height to change it, --keep-vh to leave vh)")
    links = [t for t in re.findall(r"(?is)<link\b[^>]*>", html) if re.search(r"""(?i)\brel\s*=\s*["']?[^"'>]*\b(stylesheet|icon)\b""", t)]
    left = [m for t in links for m in re.findall(r"""(?i)\bhref\s*=\s*["']?(https?://[^"'\s>]+)""", t)]
    left += [a or b for a, b in re.findall(r"""(?i)<(?:img|source|video|image|input)\b[^>]*?\s(?:src|poster|href)\s*=\s*["']?(https?://[^"'\s>]+)|url\(\s*["']?(https?://[^"')\s]+)""", html)]
    if url and left:
        first = left[0]
        out.append(f"{len(left)} resource(s) still load from the network ({first}): the screen shows without them when that server is off; freeze again with it reachable")
    if height and height >= 12000:
        out.append("the page height reached AnySnap's 12000 px cap: the bottom of the page is cut")
    return out


def slug(text: str) -> str:
    """Return a short file-safe name for `text`, used to name snapshots of a URL."""
    s = re.sub(r"[^a-zA-Z0-9]+", "-", text).strip("-").lower()
    return s[:80] or "tela"
