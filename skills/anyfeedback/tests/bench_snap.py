import argparse
import contextlib
import http.server
import json
import os
import random
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any, Iterator

PAGES = 10
FAIL_LABEL = "falha-de-login"
MENU = "".join(f'<a href="/p{i}">Item {i}</a>' for i in range(12))
FRAMES = "iframe[data-artboard]"


def free_port() -> int:
    """Return a TCP port of 127.0.0.1 that is free now."""
    import socket
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def build_assets() -> tuple[bytes, bytes]:
    """Return (app.css, bench.woff2): about 3 MB of CSS rules (with the @font-face of the font) and 1 MB of font bytes, the same
    for every page of the app."""
    rng = random.Random(7)
    rules = []
    size = 0
    i = 0
    while size < 3_000_000:
        r = f".c{i}{{color:#{rng.randrange(1 << 24):06x};margin:{rng.randrange(40)}px;padding:{rng.randrange(40)}px;background:#{rng.randrange(1 << 24):06x}}}\n"
        rules.append(r)
        size += len(r)
        i += 1
    css = ("@font-face{font-family:Bench;src:url(/fonts/bench.woff2) format('woff2')}"
           "body{font-family:Bench,sans-serif;margin:0}header{background:#123;color:#fff;padding:12px}nav a{margin-right:10px;color:#9cf}"
           "table{border-collapse:collapse}td,th{border:1px solid #888;padding:4px}\n" + "".join(rules)).encode()
    return css, rng.randbytes(1_000_000)


def page_html(n: int) -> str:
    """Return page `n` of the app: the stylesheet every page shares and one of its own, the header and menu every page shares
    plus a table, except the last page, which holds the login failure message and no table."""
    head = (f'<!doctype html><html><head><meta charset="utf-8"><title>Page {n}</title><link rel="stylesheet" href="/app.css">'
            f'<link rel="stylesheet" href="/p{n}.css"></head><body>')
    shell = f'<header><h1 id="t">Bench app</h1><nav>{MENU}</nav></header>'
    if n == PAGES - 1:
        body = '<main class="c1"><h2>Falha de login</h2><p>Usuario ou senha invalidos.</p></main>'
    else:
        rows = "".join(f"<tr><td>{n}-{r}</td><td>Row {r}</td></tr>" for r in range(20))
        body = f'<main class="c2"><h2>Screen {n}</h2><table><tr><th>Id</th><th>Name</th></tr>{rows}</table></main>'
    return head + shell + body + "</body></html>"


def serve_app(port: int) -> http.server.ThreadingHTTPServer:
    """Start the 10-page local app on 127.0.0.1:`port` in a daemon thread and return its server; shut it down to end it."""
    css, font = build_assets()
    pages = {f"/p{i}": page_html(i).encode() for i in range(PAGES)}
    own = {f"/p{i}.css": f"main h2{{letter-spacing:{i}px;color:#{i:06x}}}".encode() for i in range(PAGES)}

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            """Answer a page, the stylesheet or the font; 404 for anything else."""
            path = self.path.split("?")[0]
            if path in pages:
                data, mime = pages[path], "text/html"
            elif path == "/app.css":
                data, mime = css, "text/css"
            elif path in own:
                data, mime = own[path], "text/css"
            elif path == "/fonts/bench.woff2":
                data, mime = font, "font/woff2"
            else:
                self.send_response(404)
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *a: Any) -> None:
            """Stay silent."""

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


class Rig:
    def __init__(self, binary: str, tmp: Path, app_port: int) -> None:
        """Start `binary serve` on a free port with ANYFEEDBACK_HOME in `tmp`/home and wait for it to answer; end the process with
        a message when it does not within 10 s."""
        self.bin = binary
        self.tmp = tmp
        self.app = f"http://127.0.0.1:{app_port}"
        self.port = free_port()
        self.env = dict(os.environ, ANYFEEDBACK_HOME=str(tmp / "home"), ANYFEEDBACK_PORT=str(self.port))
        self.server = subprocess.Popen([binary, "serve", "--port", str(self.port)], env=self.env,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.base = f"http://127.0.0.1:{self.port}"
        op = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        for _ in range(200):
            try:
                op.open(self.base + "/api/health", timeout=1).read()
                break
            except OSError:
                time.sleep(0.05)
        else:
            self.close()
            raise SystemExit("the AnyFeedback server did not start")
        try:
            op.open(self.base + "/c/x", timeout=5).read()
        except OSError as e:
            self.close()
            raise SystemExit(f"the server answers no canvas page ({e}); a debug build reads skills/anyfeedback/assets from the path it was compiled in, which must still exist")

    def run(self, *args: str, check: bool = True, timeout: int = 300) -> subprocess.CompletedProcess:
        """Run the binary with `args` against the temporary home; raise RuntimeError with its message when `check` and it fails."""
        r = subprocess.run([self.bin, *args], env=self.env, capture_output=True, text=True, timeout=timeout)
        if check and r.returncode:
            raise RuntimeError(f"{args[0]} failed: {r.stderr.strip() or r.stdout.strip()}")
        return r

    def json(self, *args: str) -> Any:
        """Run the binary with `args` and return its JSON output."""
        return json.loads(self.run(*args).stdout)

    def has_verb(self, verb: str) -> bool:
        """Return whether the binary lists `verb` among its commands."""
        return any(l.split()[:1] == [verb] for l in self.run("--help").stdout.splitlines())

    def close(self) -> None:
        """End the server this rig started and any other server recorded in the rig's server.json."""
        with contextlib.suppress(OSError, ValueError, KeyError):
            pid = json.loads((self.tmp / "home" / "server.json").read_text())["pid"]
            if pid != self.server.pid:
                os.kill(pid, 15)
        self.server.terminate()
        try:
            self.server.wait(10)
        except subprocess.TimeoutExpired:
            self.server.kill()


def pages_json(rig: Rig, name: str) -> Path:
    """Write the list of the 10 pages ({id, label, url}; the login failure has id "login") as `name` in the temporary folder and
    return its path."""
    p = rig.tmp / name
    p.write_text(json.dumps([{"id": "login" if i == PAGES - 1 else f"p{i}", "label": FAIL_LABEL if i == PAGES - 1 else f"Page {i}",
                              "url": f"{rig.app}/p{i}"} for i in range(PAGES)]))
    return p


def loose_import(rig: Rig, title: str) -> tuple[dict, float]:
    """Import the app as loose artboards with publish-many into a new canvas titled `title`; return the canvas and the seconds taken."""
    c = rig.json("create-canvas", "--title", title, "--chat", "bench")
    pj = pages_json(rig, f"pages-{c['id']}.json")
    t = time.time()
    rig.run("publish-many", "--canvas", c["id"], "--pages", str(pj))
    return c, time.time() - t


def flow_import(rig: Rig, folder: Path) -> float:
    """Import the app into the new flow folder `folder` and return the seconds taken: with flow-init and flow-import when the
    binary has the verb, else one snapshot per page (four at a time) into folder/shared, and a flow.json written after them."""
    folder.mkdir(parents=True)
    t = time.time()
    pj = pages_json(rig, f"{folder.name}-pages.json")
    if rig.has_verb("flow-import"):
        rig.run("flow-init", "--flow", str(folder), "--title", "Bench")
        rig.run("flow-import", "--flow", str(folder), "--pages", str(pj))
        return time.time() - t
    (folder / "screens").mkdir()

    def one(p: dict) -> dict:
        """Freeze page `p` into screens/<id>.html and return its screen entry of flow.json."""
        sid = "login" if p["label"] == FAIL_LABEL else p["url"].rsplit("/", 1)[1]
        rig.run("snapshot", "--url", p["url"], "--out", str(folder / "screens" / f"{sid}.html"), "--css-dir", str(folder / "shared"))
        return {"id": sid, "label": p["label"], "file": f"screens/{sid}.html", "width": 1440, "height": 900}

    with ThreadPoolExecutor(max_workers=4) as pool:
        screens = list(pool.map(one, json.loads(pj.read_text())))
    (folder / "flow.json").write_text(json.dumps({"version": 1, "title": "Bench", "screens": screens, "edges": []}))
    return time.time() - t


def second_screen(rig: Rig) -> dict:
    """Import the first page into a new flow folder with flow-import, add the second with flow-add-screen and return how many
    bytes the folder grew by (second_screen_added_bytes) and the bytes of the second screen's HTML (second_screen_html_bytes)."""
    folder = rig.tmp / "flow-second"
    pj = rig.tmp / "flow-second-pages.json"
    pj.write_text(json.dumps([{"id": "p0", "label": "Page 0", "url": f"{rig.app}/p0"}]))
    rig.run("flow-init", "--flow", str(folder), "--title", "Second")
    rig.run("flow-import", "--flow", str(folder), "--pages", str(pj))
    before = tree_size(folder)
    rig.run("flow-add-screen", "--flow", str(folder), "--id", "p1", "--label", "Page 1", "--url", f"{rig.app}/p1")
    return {"second_screen_added_bytes": tree_size(folder) - before, "second_screen_html_bytes": (folder / "screens" / "p1.html").stat().st_size}


def tree_size(p: Path) -> int:
    """Return the summed size in bytes of the files under `p`, 0 when it does not exist."""
    return sum(f.stat().st_size for f in p.rglob("*") if f.is_file())


def db_artboards(home: Path, canvas: str) -> list[tuple[str, str, int]]:
    """Return (id, label, length(html)) for the artboards of `canvas`, read from the database of the temporary `home`."""
    db = sqlite3.connect(f"file:{home / 'anyfeedback.db'}?mode=ro", uri=True)
    try:
        return db.execute("SELECT id, label, length(html) FROM artboards WHERE canvas_id=? ORDER BY rowid", (canvas,)).fetchall()
    finally:
        db.close()


def export_bytes(rig: Rig, canvas: str) -> int:
    """Return the size in bytes of the .anyc that `export` writes for the file holding `canvas`."""
    files = rig.json("files")
    files = files if isinstance(files, list) else files.get("files", [])
    fid = next(f["id"] for f in files if canvas in json.dumps(f))
    out = rig.tmp / f"{canvas}.anyc"
    rig.run("export", "--file", fid, "--out", str(out))
    return out.stat().st_size


def show_screens(page: Any, urls: list[str]) -> float:
    """Load each of `urls` in an iframe of `page` (a page of the AnyFeedback server), one after the other, waiting for the frame to load (stylesheet and font
    included) and for its h1 to be attached, then removing the frame; return the seconds taken."""
    t = time.time()
    for u in urls:
        page.evaluate("u => new Promise(r => { const f = document.createElement('iframe'); f.src = u; f.onload = r; document.documentElement.append(f); })", u)
        next(f for f in page.frames if f.url == u).wait_for_selector("h1", state="attached", timeout=60000)
        page.evaluate("document.querySelectorAll('iframe').forEach(f => f.remove())")
    return time.time() - t


def frame_color(f: Any) -> str:
    """Return the computed h1 colour of frame `f`, or an empty string while the frame is gone or not loaded."""
    try:
        return f.evaluate("getComputedStyle(document.querySelector('h1')).color")
    except Exception:
        return ""


def reload_seconds(page: Any, write: Any, color: str = "rgb(1, 2, 3)") -> tuple[float | None, int]:
    """Call `write()`, which changes the h1 colour of every screen through shared/ to `color`, and return the seconds until every live
    screen frame of the canvas open in `page` shows the new colour (frames the canvas replaces are looked up again each 50 ms)
    and how many live frames there were; the seconds are None when not every screen changed within 60 s (each screen with a
    stylesheet of its own)."""
    live = len([f for f in page.frames if "/f/" in f.url])
    t = time.time()
    write()
    while True:
        now = [f for f in page.frames if "/f/" in f.url]
        if len(now) >= live and all(frame_color(f) == color for f in now):
            return time.time() - t, live
        if time.time() - t > 60:
            return None, live
        time.sleep(0.05)


def is_anysnap(pid: int) -> bool:
    """Return whether the process `pid` runs AnySnap (its command line names anysnap)."""
    try:
        return b"anysnap" in Path(f"/proc/{pid}/cmdline").read_bytes()
    except OSError:
        return False


def proportional(pid: int) -> int:
    """Return the proportional set size of the process `pid` in bytes (its own pages plus its share of the pages it shares),
    or 0 when it cannot be read."""
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            if line.startswith("Pss:"):
                return int(line.split()[1]) * 1024
    except (OSError, ValueError, IndexError):
        pass
    return 0


def server_sampler(rig: Rig, stop: threading.Event, out: dict) -> None:
    """Until `stop` is set, every 200 ms read server.json of the rig's home and ask /api/health of the port it names; keep in
    `out` the distinct {pid, port} pairs seen (servers), the slowest health answer in seconds (max_health_seconds), how many
    answers took over 1 s (slow_health) and how many got none within 30 s (failed_health)."""
    op = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    seen: list = []
    out.update(servers=seen, max_health_seconds=0.0, slow_health=0, failed_health=0)
    while not stop.is_set():
        try:
            r = json.loads((rig.tmp / "home" / "server.json").read_text())
        except (OSError, ValueError):
            r = {}
        pair = {"pid": r.get("pid"), "port": r.get("port")}
        if pair not in seen:
            seen.append(pair)
        t = time.time()
        try:
            op.open(f"http://127.0.0.1:{pair['port']}/api/health", timeout=30).read()
            took = time.time() - t
            out["max_health_seconds"] = round(max(out["max_health_seconds"], took), 2)
            out["slow_health"] += took > 1
        except OSError:
            out["failed_health"] += 1
        time.sleep(0.2)


def process_sampler(root_pid: int, stop: threading.Event, out: dict) -> None:
    """Until `stop` is set, sample every 50 ms the processes below `root_pid` and keep in `out` the peak summed RSS of the
    anyfeedback, node and chrome ones (peak_rss_bytes) with its split by process name at that moment (peak_rss_by_kind, AnySnap's
    node and every process below it counted as anysnap), the peak summed proportional set size of the same processes
    (peak_pss_bytes, shared pages counted once) and the peak count of node processes running AnySnap (max_node_processes)."""
    page = os.sysconf("SC_PAGE_SIZE")
    while not stop.is_set():
        procs = {}
        for d in os.listdir("/proc"):
            if d.isdigit():
                try:
                    stat = Path(f"/proc/{d}/stat").read_text()
                    rest = stat[stat.rindex(")") + 2:].split()
                    procs[int(d)] = (stat[stat.index("(") + 1:stat.rindex(")")], int(rest[1]), int(rest[21]) * page)
                except (OSError, ValueError, IndexError):
                    pass
        mine = {root_pid}
        grew = True
        while grew:
            grew = False
            for pid, (_, ppid, _) in procs.items():
                if ppid in mine and pid not in mine:
                    mine.add(pid)
                    grew = True
        snaps = {pid for pid in mine if procs[pid][0] == "node" and is_anysnap(pid)}
        under = set(snaps)
        grew = True
        while grew:
            grew = False
            for pid in mine:
                if procs[pid][1] in under and pid not in under:
                    under.add(pid)
                    grew = True
        rss = pss = 0
        nodes = len(snaps)
        kinds: dict = {}
        for pid in mine:
            comm, _, r = procs.get(pid, ("", 0, 0))
            if comm.startswith(("anyfeedback", "node", "chrome", "headless_shell")):
                rss += r
                pss += proportional(pid)
                kind = "anysnap" if pid in under else comm.split("-")[0]
                kinds[kind] = kinds.get(kind, 0) + r
        if rss > out.get("peak_rss_bytes", 0):
            out["peak_rss_by_kind"] = kinds
        out["peak_rss_bytes"] = max(out.get("peak_rss_bytes", 0), rss)
        out["peak_pss_bytes"] = max(out.get("peak_pss_bytes", 0), pss)
        out["max_node_processes"] = max(out.get("max_node_processes", 0), nodes)
        time.sleep(0.05)


def stress(rig: Rig, n: int, flow_url: str, pw: Any) -> dict:
    """Open `flow_url` in the browser, fire `n` simultaneous `publish --url` into a new canvas and return the number and messages
    of the failures, the seconds taken, the peak summed RSS, the most AnySnap node processes alive at once, the servers seen in
    server.json and the health answer times (see `server_sampler`)."""
    c = rig.json("create-canvas", "--title", "stress", "--chat", "bench")
    with view(pw, flow_url):
        return _stress(rig, n, c["id"])


def _stress(rig: Rig, n: int, canvas: str) -> dict:
    """Fire `n` simultaneous `publish --url` into `canvas` while sampling the processes; return the numbers `stress` reports."""
    stop = threading.Event()
    peaks: dict = {}
    health: dict = {}
    th = threading.Thread(target=process_sampler, args=(os.getpid(), stop, peaks))
    hs = threading.Thread(target=server_sampler, args=(rig, stop, health))
    th.start()
    hs.start()
    t = time.time()

    def one(i: int) -> tuple[int, str]:
        """Publish page i of the app as artboard s<i> and return the exit status and the start of the error message."""
        r = rig.run("publish", "--canvas", canvas, "--label", f"s{i}", "--url", f"{rig.app}/p{i % PAGES}", check=False)
        return r.returncode, r.stderr.strip()[:200]

    with ThreadPoolExecutor(max_workers=n) as pool:
        res = list(pool.map(one, range(n)))
    seconds = time.time() - t
    stop.set()
    th.join()
    hs.join()
    fails = [e for rc, e in res if rc]
    return {"n": n, "failures": len(fails), "failure_messages": sorted(set(fails)), "seconds": round(seconds, 2),
            "peak_rss_bytes": peaks.get("peak_rss_bytes", 0), "peak_rss_by_kind": peaks.get("peak_rss_by_kind", {}), "peak_pss_bytes": peaks.get("peak_pss_bytes", 0), "max_node_processes": peaks.get("max_node_processes", 0), **health}


@contextlib.contextmanager
def view(pw: Any, url: str) -> Iterator[Any]:
    """Launch a Chromium, open `url` in a page and yield the page; the browser is closed when the block ends."""
    browser = pw.chromium.launch(args=["--disable-dev-shm-usage"])
    try:
        page = browser.new_page()
        page.goto(url)
        yield page
    finally:
        browser.close()


def cid(opened: dict) -> str:
    """Return the canvas id of the answer of `open`."""
    return opened.get("canvas") or opened["id"]


def flow_run(rig: Rig, pw: Any, tmp: Path, repeats: int) -> tuple[dict, list[Path]]:
    """Import the app into `repeats` + 1 flow folders (the first import is a discarded warm-up), open the first as a canvas and
    return its numbers (bytes of each HTML, of the folder and of the .anyc, the median import seconds, the median seconds until
    the 10 screens show and until a write in shared/ reloads them, and the second-screen growth when the binary has
    flow-add-screen) with the list of folders."""
    flow_t, folders = [], []
    for i in range(repeats + 1):
        folders.append(tmp / f"flow-{i}")
        secs = flow_import(rig, folders[-1])
        if i:
            flow_t.append(secs)
    f0 = folders[0]
    htmls = {p.stem: p.stat().st_size for p in (f0 / "screens").glob("*.html")}
    req = urllib.request.Request(f"{rig.base}/api/flows", json.dumps({"dir": str(f0), "chat_id": "bench", "chat_label": "bench"}).encode(), {"Content-Type": "application/json"})
    fc = cid(json.loads(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=30).read()))
    css = max((f0 / "shared").rglob("*.css"), key=lambda p: p.stat().st_size, default=None)
    with view(pw, f"{rig.base}/api/health") as page:
        names = [x["file"] for x in json.loads((f0 / "flow.json").read_text())["screens"]]
        urls = [f"{rig.base}/f/{fc}/{n}" for n in names]
        show_screens(page, urls)
        shows = statistics.median(show_screens(page, urls) for _ in range(repeats))
    reloads, live = [], 0
    with view(pw, f"{rig.base}/c/{fc}") as page:
        page.wait_for_selector(FRAMES, state="attached", timeout=60000)
        time.sleep(3)
        for k in range(repeats if css else 0):
            r, live = reload_seconds(page, lambda: css.write_text(css.read_text() + f"\nh1{{color:rgb({k + 1},2,3)!important}}\n"), f"rgb({k + 1}, 2, 3)")
            reloads.append(r)
    reload_s = None if None in reloads else statistics.median(reloads)
    flow = {"artboard_html_bytes": htmls, "login_failure_html_bytes": htmls.get("login"), "total_html_bytes": sum(htmls.values()),
            "folder_bytes": tree_size(f0), "shared_bytes": tree_size(f0 / "shared"), "anyc_bytes": export_bytes(rig, fc),
            "import_seconds": [round(x, 2) for x in flow_t], "import_seconds_median": round(statistics.median(flow_t), 2),
            "canvas_shows_screens_seconds": round(shows, 2),
            "shared_write_to_live_screens_reload_seconds": None if reload_s is None else round(reload_s, 2), "live_frames_on_canvas": live}
    if rig.has_verb("flow-add-screen"):
        flow.update(second_screen(rig))
    return flow, folders


def main() -> None:
    """Serve a 10-page app (shared header and menu, a 3 MB app.css, a small stylesheet of each page, 1 MB of fonts, one page
    without a table: the login failure),
    import it into AnyFeedback both as loose artboards (publish-many) and as a flow folder (flow-import when the binary has it,
    else snapshot --css-dir per page), and print one JSON object with, for each path, the bytes of each HTML, of the folder and
    of the .anyc, the median of 3 import times, the seconds until the canvas shows the 10 screens and, for the flow, the seconds
    from a write in shared/ until the 10 screens reload, and how many bytes a second screen adds to a flow of one. With --stress N, also fire N simultaneous `publish --url` with a flow
    canvas open and report the failures, the peak summed RSS of anyfeedback, node and chrome and the most node processes alive.
    The binary is ANYFEEDBACK_BIN; the home and port are temporary, and everything the run starts ends before it exits."""
    ap = argparse.ArgumentParser()
    ap.add_argument("--stress", type=int, default=0)
    ap.add_argument("--repeats", type=int, default=3)
    a = ap.parse_args()
    binary = os.environ.get("ANYFEEDBACK_BIN") or shutil.which("anyfeedback")
    if not binary:
        raise SystemExit("set ANYFEEDBACK_BIN to the anyfeedback binary")
    from playwright.sync_api import sync_playwright
    tmp = Path(tempfile.mkdtemp(prefix="bench-snap-"))
    app_port = free_port()
    app = serve_app(app_port)
    rig = Rig(binary, tmp, app_port)
    result: dict = {"binary": binary, "has_flow_import": rig.has_verb("flow-import"), "pages": PAGES}
    try:
        with sync_playwright() as pw:
            loose_t, loose = [], {}
            for i in range(a.repeats + 1):
                c, secs = loose_import(rig, f"loose-{i}")
                if i:
                    loose_t.append(secs)
                if i == 0:
                    boards = db_artboards(tmp / "home", c["id"])
                    sizes = {label: n for _, label, n in boards}
                    with view(pw, f"{rig.base}/api/health") as page:
                        urls = [f"{rig.base}/a/{b[0]}" for b in boards]
                        show_screens(page, urls)
                        shows = statistics.median(show_screens(page, urls) for _ in range(a.repeats))
                    loose = {"artboard_html_bytes": sizes, "login_failure_html_bytes": sizes.get(FAIL_LABEL),
                             "total_html_bytes": sum(sizes.values()), "anyc_bytes": export_bytes(rig, c["id"]),
                             "canvas_shows_screens_seconds": round(shows, 2)}
            loose.update(import_seconds=[round(x, 2) for x in loose_t], import_seconds_median=round(statistics.median(loose_t), 2))
            if rig.has_verb("flow-import"):
                flow, folders = flow_run(rig, pw, tmp, a.repeats)
                result.update(loose=loose, flow=flow)
                stress_url = f"{rig.base}/c/{cid(rig.json('open', '--flow', str(folders[-1]), '--chat', 'bench', '--label', 'stress'))}"
            else:
                print("warning: this binary has no flow-import; the flow path is skipped and the stress runs on the loose canvas", file=sys.stderr)
                result.update(loose=loose, flow={"skipped": "the binary has no flow-import"})
                stress_url = f"{rig.base}/c/{c['id']}"
            if a.stress:
                result["stress"] = stress(rig, a.stress, stress_url, pw)
    finally:
        rig.close()
        app.shutdown()
        shutil.rmtree(tmp, ignore_errors=True)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
