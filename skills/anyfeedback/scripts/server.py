import base64
import hashlib
import json
import mimetypes
import os
import queue
import re
import sys
import threading
import time
import urllib.request
import socketserver
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, quote, unquote, urlparse

sys.path.insert(0, str(Path(__file__).resolve().parent))
import flow
import freeze
import shot
from store import Conflict, Store, home

ASSETS = Path(__file__).resolve().parents[1] / "assets"
MAX_HTML = 20 * 1024 * 1024
MAX_BODY = 22 * 1024 * 1024
MAX_IMPORT = 270 * 1024 * 1024
DEFAULT_PORT = 4780
PRESENCE_TTL = 30
LISTEN_TTL = 40.0
VIEW_H = 900.0
AGENT_COLORS = ["#7c5cff", "#ff7a1a", "#ff4d8d", "#12b5cb", "#2f7bf5", "#e5484d", "#f2b705", "#0bb37a"]


def agent_color(name: str) -> str:
    """Return the stable cursor color of an agent name, picked from AGENT_COLORS."""
    return AGENT_COLORS[sum(map(ord, name)) % len(AGENT_COLORS)]


class Hub:

    def __init__(self) -> None:
        """Create the in-memory fan-out of live events: SSE queues per canvas and a wake-up condition per chat."""
        self.lock = threading.Lock()
        self.subs: dict[str, list[queue.Queue]] = {}
        self.chat = threading.Condition()

    def subscribe(self, canvas_id: str) -> queue.Queue:
        """Register and return a new event queue for the canvas `canvas_id`."""
        q: queue.Queue = queue.Queue()
        with self.lock:
            self.subs.setdefault(canvas_id, []).append(q)
        return q

    def unsubscribe(self, canvas_id: str, q: queue.Queue) -> None:
        """Remove the event queue `q` from the canvas `canvas_id`."""
        with self.lock:
            if q in self.subs.get(canvas_id, []):
                self.subs[canvas_id].remove(q)

    def emit(self, canvas_id: str, event: str) -> None:
        """Send `event` to every SSE subscriber of `canvas_id` and wake every inbox long-poll."""
        with self.lock:
            targets = list(self.subs.get(canvas_id, []))
        for q in targets:
            q.put(event)
        with self.chat:
            self.chat.notify_all()


def _num(value: object) -> float | None:
    """Return `value` as a finite number, or None when it is missing; raise ValueError when it is anything else."""
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)) or value != value or value in (float("inf"), float("-inf")):
        raise ValueError(f"not a number: {value!r}")
    return value


CSS_TOKEN = re.compile(r'''(?is)/\*.*?(?:\*/|$)|"(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?|&quot;.*?(?:&quot;|$)|url\(\s*(?:"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')?(?:\\.|[^)\\])*\)?|(?:--|#|-?(?:[a-z_]|[^\x00-\x7f]|\\.))(?:[\w-]|[^\x00-\x7f]|\\.)*|(-?\d*\.?\d+(?:e[+-]?\d+)?)(%|-{0,2}[a-z_][\w-]*)?|[{};]''')


def fixed_vh(css: str, view_h: float = VIEW_H) -> str:
    """Return the CSS text `css` (a stylesheet or the declarations of a style attribute) with every viewport-height length (`vh`,
    `dvh`, `svh`, `lvh`) of its declarations written as pixels of a `view_h`-pixel viewport, so a screen keeps the layout of a
    browser window however tall its frame on the canvas grows. What comes before a `{` (selectors, whose class names may hold `vh`,
    and the conditions of at-rules), names, strings, `url()` and comments stay as they are; `view_h` 0 returns `css` as it is."""
    if view_h <= 0:
        return css
    out, part, start, last = [], "", 0, 0
    for m in CSS_TOKEN.finditer(css):
        if (m[2] or "").lower() in ("vh", "dvh", "svh", "lvh"):
            part += css[last:m.start()] + f"{round(float(m[1]) * view_h / 100, 2):g}px"
        elif m[0] in ("{", "}", ";"):
            out.append(css[start:m.end()] if m[0] == "{" else part + css[last:m.end()])
            part, start = "", m.end()
        else:
            continue
        last = m.end()
    return "".join(out) + part + css[last:]


OVERSCROLL_AUTO = "<script>document.documentElement.style.setProperty('overscroll-behavior','auto','important')</script>"


def at_height(html: str, view_h: float = VIEW_H) -> str:
    """Return the page `html` as a viewport `view_h` px tall shows it: fixed_vh applied to the content of its <style> elements and
    to its style attributes."""
    return re.sub(r"""(?is)(<style\b[^>]*>)(.*?)(</style>)|(\sstyle\s*=\s*)("[^"]*"|'[^']*')""",
                  lambda m: m[1] + fixed_vh(m[2], view_h) + m[3] if m[1] else m[4] + m[5][0] + fixed_vh(m[5][1:-1], view_h) + m[5][0], html)


def _inject(html: str, artboard_id: str, view_h: float = VIEW_H) -> str:
    """Return `html` with `at_height` at viewport height `view_h` applied, OVERSCROLL_AUTO placed right after its leading doctype, <html> and <head> tags (at the start when it has none), so
    the root has `overscroll-behavior: auto` before the first paint (in Chromium any other value can send the renderer into an
    endless loop before the bridge arrives), and the bridge script tag for `artboard_id` placed before the last </body>, or appended."""
    html = at_height(html, view_h)
    at = re.match(r"(?is)(\s*<!doctype[^>]*>)?(\s*<html\b[^>]*>)?(\s*<head\b[^>]*>)?", html).end()
    html = html[:at] + OVERSCROLL_AUTO + html[at:]
    tag = f'<script src="/bridge.js" data-artboard="{artboard_id}"></script>'
    i = html.lower().rfind("</body>")
    return html[:i] + tag + html[i:] if i >= 0 else html + tag



class LocalServer(ThreadingHTTPServer):
    def server_bind(self) -> None:
        """Bind the socket and set the server name to 127.0.0.1 without the reverse DNS lookup HTTPServer does, which can hang on machines with slow DNS."""
        socketserver.TCPServer.server_bind(self)
        self.server_name = "127.0.0.1"
        self.server_port = self.server_address[1]


def make_server(store: Store, port: int, tick: float = 5.0, watch: float = 1.0) -> ThreadingHTTPServer:
    """Build (without starting) the AnyFeedback HTTP server on 127.0.0.1:`port` backed by `store`; every `tick` seconds expired claims reopen and their canvases get a live comment event, and every `watch` seconds each canvas whose flow folder changed gets a live artboard event."""
    hub = Hub()
    presence: dict[str, dict[str, dict]] = {}
    plock = threading.Lock()
    heard: dict[str, float] = {}
    watchers: dict[str, tuple[int, int]] = {}

    def emit_release(canvas_id: str) -> None:
        """Send an "artboard" event to every other canvas in the latest release for development that covers `canvas_id`, or was made on it, whose pages show how much of that release is delivered."""
        for r in store.releases(canvas_id)[-1:]:
            on = {r["canvas_id"], *(p["canvas_id"] for p in r["pages"])}
            for c in on - {canvas_id} if canvas_id in on else ():
                hub.emit(c, "artboard")

    def current_watch(chat: str, watcher: tuple[int, int]) -> bool:
        """Return False when a watch of `chat` newer than `watcher` (start time in nanoseconds, process id) has polled the inbox; otherwise record `watcher` as the newest watch of `chat`, waking every inbox long-poll when it replaces an older one, and return True."""
        with hub.chat:
            newest = watchers.setdefault(chat, watcher)
            if watcher < newest:
                return False
            if watcher > newest:
                watchers[chat] = watcher
                hub.chat.notify_all()
            return True

    def listening(chat: str) -> bool:
        """Return True when the chat `chat` waited for comments in the last LISTEN_TTL seconds, that is, an agent of that chat runs `watch` (or `wait`) now."""
        return time.time() - heard.get(chat, 0.0) <= LISTEN_TTL

    def live_presence(canvas_id: str) -> list[dict]:
        """Return the agent cursors of a canvas reported in the last PRESENCE_TTL seconds, oldest first."""
        now = time.time()
        with plock:
            room = presence.get(canvas_id, {})
            for k in [k for k, v in room.items() if now - v["at"] > PRESENCE_TTL]:
                del room[k]
            return sorted(room.values(), key=lambda v: v["since"])

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, fmt: str, *args: object) -> None:
            """Discard per-request logging."""

        def _send(self, code: int, body: bytes, ctype: str, csp: str | None = None, keep: bool = False, tag: bool = False, font: bool = False) -> None:
            """Write a complete response with status `code`, content type `ctype`, optional Content-Security-Policy `csp` and `body`;
            `keep` lets the browser keep it for a year (`private, max-age=31536000, immutable`); `tag` makes it `no-cache` with an
            ETag of the SHA-256 of `body`, answered with an empty 304 when the request's If-None-Match names it; otherwise it is
            `no-store`; `font` lets pages of any origin read it (`Access-Control-Allow-Origin: *`), as the sandboxed screens need."""
            etag = '"' + hashlib.sha256(body).hexdigest()[:16] + '"' if tag else ""
            if etag and self.headers.get("If-None-Match") == etag:
                self.send_response(304)
                self.send_header("ETag", etag)
                self.send_header("Cache-Control", "no-cache")
                if font:
                    self.send_header("Access-Control-Allow-Origin", "*")
                self.end_headers()
                return
            self.send_response(code)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "private, max-age=31536000, immutable" if keep else "no-cache" if etag else "no-store")
            if etag:
                self.send_header("ETag", etag)
            if csp:
                self.send_header("Content-Security-Policy", csp)
            if font:
                self.send_header("Access-Control-Allow-Origin", "*")
            self.end_headers()
            self.wfile.write(body)

        def _allowed(self) -> set[str]:
            """Return the Host values this server answers to: 127.0.0.1 and localhost on its own port."""
            port = self.server.server_address[1]
            return {f"127.0.0.1:{port}", f"localhost:{port}"}

        def _reject(self, code: int, error: str) -> None:
            """Read and discard a request body of up to MAX_BODY bytes, then answer status `code` with the JSON object {"error": error}."""
            n = int(self.headers.get("Content-Length") or 0)
            if 0 < n <= MAX_BODY:
                self.rfile.read(n)
            self._json(code, {"error": error})

        def _guard(self, write: bool) -> bool:
            """Answer 403 for a foreign Host, 403 for a write from another Origin (including the opaque 'null') unless that origin is listed exactly in ANYFEEDBACK_ORIGINS (comma-separated, empty unless set), 415 for a non-JSON write; return True when the request may proceed."""
            if self.headers.get("Host") not in self._allowed():
                self._reject(403, "bad host")
                return False
            if not write:
                return True
            origin = self.headers.get("Origin")
            extra = {x.strip() for x in os.environ.get("ANYFEEDBACK_ORIGINS", "").split(",") if x.strip()}
            if origin is not None and urlparse(origin).netloc not in self._allowed() and origin not in extra:
                self._reject(403, "bad origin")
                return False
            if not (self.headers.get("Content-Type") or "").startswith("application/json"):
                self._reject(415, "application/json required")
                return False
            return True

        def _json(self, code: int, data: object) -> None:
            """Write `data` as a JSON response with status `code`."""
            self._send(code, json.dumps(data, ensure_ascii=False).encode(), "application/json; charset=utf-8")

        def _body(self, limit: int = MAX_BODY) -> dict:
            """Read and decode the JSON request body; raise OverflowError when it exceeds `limit` bytes."""
            n = int(self.headers.get("Content-Length") or 0)
            if n > limit:
                raise OverflowError
            raw = self.rfile.read(n) if n else b"{}"
            return json.loads(raw or b"{}")

        def _file(self, path: Path, ctype: str, csp: str | None = None) -> None:
            """Serve a static asset, revalidated by ETag (see `_send`), with an optional Content-Security-Policy, or 404 when it does not exist."""
            if not path.exists():
                return self._json(404, {"error": "not found"})
            self._send(200, path.read_bytes(), ctype, csp=csp, tag=True)

        def _sse(self, canvas_id: str) -> None:
            """Stream live events of `canvas_id` as Server-Sent Events, with a ping comment every 15 s."""
            store.get_canvas(canvas_id)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            self.close_connection = True
            q = hub.subscribe(canvas_id)
            try:
                self.wfile.write(b": ok\n\n")
                self.wfile.flush()
                while True:
                    try:
                        ev = q.get(timeout=15)
                        msg = f"event: {ev}\ndata: {json.dumps({'canvas': canvas_id})}\n\n"
                    except queue.Empty:
                        msg = ": ping\n\n"
                    self.wfile.write(msg.encode())
                    self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError, OSError):
                pass
            finally:
                hub.unsubscribe(canvas_id, q)

        def _inbox(self, qs: dict) -> None:
            """Answer the inbox long-poll: return as soon as `chat` has open comments after `since`, or [] after `wait` seconds (max 30); with mark=1 the returned comments are marked as received by the agent. With `watcher=<start time in nanoseconds>-<process id>` the poll belongs to that watch process: the newest watcher seen for the chat wins, and a poll of an older one (waiting or new) is answered at once with 410 {error, superseded: true} and marks nothing."""
            chat = qs.get("chat", [""])[0]
            t, _, pid = qs.get("watcher", [""])[0].partition("-")
            watcher = (int(t), int(pid)) if t.isdigit() and pid.isdigit() else None
            since = int(qs.get("since", ["0"])[0] or 0)
            wait = min(float(qs.get("wait", ["0"])[0] or 0), 30)
            if wait > 0 and chat:
                heard[chat] = time.time()
            deadline = time.time() + wait
            while True:
                items = store.inbox(chat, since)
                if watcher and not current_watch(chat, watcher):
                    return self._json(410, {"error": f"a newer watch of chat {chat} took over", "superseded": True})
                left = deadline - time.time()
                if items or left <= 0:
                    if items and qs.get("mark", ["0"])[0] == "1":
                        for cid in store.deliver([i["id"] for i in items]):
                            hub.emit(cid, "comment")
                    return self._json(200, items)
                with hub.chat:
                    hub.chat.wait(min(left, 1.0))

        def do_GET(self) -> None:
            """Route GET requests: home page of files, canvas page, bridge, canvas and interface scripts, style sheet, artboard HTML, files of a flow folder (screens get the bridge), canvas JSON, the list of canvases, SSE, inbox, health, config."""
            if not self._guard(write=False):
                return
            u = urlparse(self.path)
            p, qs = u.path, parse_qs(u.query)
            try:
                if p == "/":
                    return self._file(ASSETS / "home.html", "text/html; charset=utf-8", csp="frame-ancestors 'self'")
                if m := re.fullmatch(r"/api/artboards/([a-z0-9]+)/verify", p):
                    return self._json(200, {"approved": store.approved(m[1]), "latest": store.last_verify(m[1])})
                if m := re.fullmatch(r"/api/artboards/([a-z0-9]+)/source", p):
                    return self._json(200, {"source": store.source(m[1])})
                if m := re.fullmatch(r"/api/(files|canvas|artboards)/([a-z0-9]+)/brief", p):
                    return self._json(200, store.briefs({"files": "file", "canvas": "page", "artboards": "artboard"}[m[1]], m[2]))
                if p == "/api/files":
                    return self._json(200, store.list_files(qs.get("q", [""])[0], qs.get("trash", [""])[0] == "1"))
                if p == "/api/canvases/trash":
                    return self._json(200, store.trashed_canvases())
                if p == "/api/folders":
                    return self._json(200, store.list_folders())
                if p == "/api/agents":
                    return self._json(200, [{**a, "color": agent_color(a["chat_id"]), "listening": listening(a["chat_id"]), "avatar": store.avatar(a["chat_id"])}
                                            for a in store.agents()])
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)", p):
                    return self._json(200, store.get_file(m[1]))
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)/download", p):
                    title, data = store.export_file(m[1])
                    name = (re.sub(r'[\\/:*?"<>|\x00-\x1f]+', " ", title).strip() or "file") + ".anyc"
                    self.send_response(200)
                    self.send_header("Content-Type", "application/vnd.anyfeedback.anyc")
                    self.send_header("Content-Disposition", f"attachment; filename=\"file.anyc\"; filename*=UTF-8''{quote(name)}")
                    self.send_header("Content-Length", str(len(data)))
                    self.send_header("Cache-Control", "no-store")
                    self.end_headers()
                    self.wfile.write(data)
                    return
                if m := re.fullmatch(r"/c/([a-z0-9]+)", p):
                    return self._file(ASSETS / "canvas.html", "text/html; charset=utf-8", csp="frame-ancestors 'self' http://127.0.0.1:* http://localhost:*")
                if p == "/bridge.js":
                    return self._file(ASSETS / "anyfeedback-bridge.js", "text/javascript; charset=utf-8")
                if p == "/anycanvas.js":
                    return self._file(ASSETS / "anycanvas.js", "text/javascript; charset=utf-8")
                if p == "/ui.js":
                    return self._file(ASSETS / "ui.js", "text/javascript; charset=utf-8")
                if p == "/send.js":
                    return self._file(ASSETS / "send.js", "text/javascript; charset=utf-8")
                if p == "/motion.js":
                    return self._file(ASSETS / "motion.js", "text/javascript; charset=utf-8")
                if p == "/compare.js":
                    return self._file(ASSETS / "compare.js", "text/javascript; charset=utf-8")
                if p == "/checks.js":
                    return self._file(ASSETS / "checks.js", "text/javascript; charset=utf-8")
                if p == "/waves.js":
                    return self._file(ASSETS / "waves.js", "text/javascript; charset=utf-8")
                if p == "/style.css":
                    return self._file(ASSETS / "style.css", "text/css; charset=utf-8")
                if m := re.fullmatch(r"/a/([a-z0-9]+)", p):
                    return self._send(200, _inject(store.artboard_html(m[1]), m[1], store.view_height(m[1])).encode(), "text/html; charset=utf-8",
                                      csp="sandbox allow-scripts", keep=bool(qs.get("r", [""])[0]))
                if m := re.fullmatch(r"/f/([a-z0-9]+)/(.+)", p):
                    path, screen = store.flow_file(m[1], unquote(m[2]))
                    ctype = mimetypes.guess_type(path.name)[0] or "application/octet-stream"
                    if screen:
                        return self._send(200, _inject(path.read_text(encoding="utf-8"), screen).encode(), "text/html; charset=utf-8",
                                          csp="sandbox allow-scripts", keep=bool(qs.get("r", [""])[0]))
                    body = fixed_vh(path.read_text(encoding="utf-8")).encode() if ctype == "text/css" else path.read_bytes()
                    return self._send(200, body, ctype + ("; charset=utf-8" if ctype.startswith("text/") else ""),
                                      csp="sandbox allow-scripts", tag=True, font=path.suffix.lower() in (".woff2", ".woff", ".ttf", ".otf"))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)", p):
                    c = store.get_canvas(m[1])
                    return self._json(200, {**c, "listening": listening(c["chat_id"])})
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/notes", p):
                    return self._json(200, store.notes(m[1]))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/handover", p):
                    return self._json(200, {s: store.handover_plan(m[1], s) for s in ("approved", "page", "file")})
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/presence", p):
                    return self._json(200, live_presence(m[1]))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/events", p):
                    return self._sse(m[1])
                if m := re.fullmatch(r"/api/comments/(\d+)", p):
                    return self._json(200, store.comment(int(m[1])))
                if p == "/api/inbox":
                    return self._inbox(qs)
                if p == "/api/shot":
                    one = lambda k, d="": qs.get(k, [d])[0]
                    try:
                        png = shot.cached(home(), self.server.server_address[1], one("src"), one("r"), int(one("w", "1280")), int(one("h", "800")), only=one("only") == "1")
                    except FileNotFoundError as e:
                        return self._json(404, {"error": f"not found: {e}"})
                    except RuntimeError as e:
                        return self._json(500, {"error": str(e)})
                    return self._send(200, png.read_bytes(), "image/png", tag=True)
                if p == "/api/health":
                    return self._json(200, {"ok": True, "pid": os.getpid()})
                if p == "/api/openapi.json":
                    return self._file(ASSETS / "openapi.json", "application/json")
                if p == "/api/config":
                    return self._json(200, {"lang": store.lang() or os.environ.get("ANYFEEDBACK_LANG", "en"), "dither": os.environ.get("ANYFEEDBACK_DITHER", "scan")})
                self._json(404, {"error": "not found"})
            except KeyError as e:
                self._json(404, {"error": f"not found: {e}"})
            except ValueError as e:
                self._json(400, {"error": str(e)})

        def do_POST(self) -> None:
            """Route POST requests that change state, emitting the matching live event after each write."""
            if not self._guard(write=True):
                return
            p = urlparse(self.path).path
            try:
                b = self._body(MAX_IMPORT if p == "/api/files/import" else MAX_BODY)
                if m := re.fullmatch(r"/api/artboards/([a-z0-9]+)/source", p):
                    return self._json(200, store.set_source(m[1], b))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/artboards/([a-z0-9]+)/check", p):
                    r = store.record_check(m[2], b)
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/artboards/([a-z0-9]+)/verify", p):
                    store.approved(m[1])
                    return self._json(200, store.record_verify(m[1], b))
                if m := re.fullmatch(r"/api/(files|canvas|artboards)/([a-z0-9]+)/brief", p):
                    return self._json(200, store.set_brief({"files": "file", "canvas": "page", "artboards": "artboard"}[m[1]], m[2], str(b.get("brief") or "")))
                if p == "/api/config":
                    if b.get("lang") not in ("en", "pt-BR"):
                        raise ValueError("lang must be en or pt-BR")
                    store.set_lang(b["lang"])
                    return self._json(200, {"lang": b["lang"]})
                if p == "/mcp":
                    import anyfeedback
                    reply = anyfeedback.mcp_answer(anyfeedback.parser()[1], b)
                    return self._json(200, reply) if reply is not None else self._send(202, b"", "application/json")
                if p in ("/api/canvas", "/api/flows"):
                    if p == "/api/canvas":
                        r = store.create_canvas(b["title"], b["chat_id"], b.get("chat_label", ""), str(b.get("file") or ""), b.get("new_file") is True)
                    else:
                        r = store.open_flow(str(b["dir"]), b["chat_id"], b.get("chat_label", ""), str(b.get("file") or ""), b.get("new_file") is True)
                    r["folder_id"] = store.file_to_folder(r["file_id"], str(b.get("folder") or ""))
                    return self._json(200, r)
                if p == "/api/files/import":
                    try:
                        data = base64.b64decode(str(b["data"]), validate=True)
                    except ValueError as e:
                        raise ValueError(f"data is not base64: {e}") from e
                    return self._json(200, store.import_file(data, str(b.get("chat_id") or ""), str(b.get("title") or "")))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/notes", p):
                    return self._json(200, store.note(m[1], str(b.get("text") or ""), str(b.get("artboard_id") or ""),
                                                      int(b["drop"]) if b.get("drop") is not None else None))
                if p == "/api/agents/avatar":
                    return self._json(200, store.set_avatar(str(b["chat_id"]), str(b.get("avatar") or "")))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/(rename|move|trash|restore|purge)", p):
                    if m[2] == "rename":
                        r = store.rename_canvas(m[1], str(b["title"]))
                    elif m[2] == "move":
                        r = store.move_canvas(m[1], str(b.get("file") or ""), int(b["position"]) if b.get("position") is not None else None)
                    else:
                        r = {"trash": store.trash_canvas, "restore": store.restore_canvas, "purge": store.purge_canvas}[m[2]](m[1])
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)/rename", p):
                    return self._json(200, store.rename_file(m[1], str(b["title"])))
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)/status", p):
                    return self._json(200, store.set_file_status(m[1], str(b.get("status") or "")))
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)/move", p):
                    return self._json(200, store.move_file(m[1], str(b.get("folder_id") or "")))
                if p == "/api/folders":
                    return self._json(200, store.create_folder(str(b.get("name") or "")))
                if m := re.fullmatch(r"/api/folders/([a-z0-9]+)/(rename|delete)", p):
                    return self._json(200, store.rename_folder(m[1], str(b.get("name") or "")) if m[2] == "rename" else store.delete_folder(m[1]))
                if m := re.fullmatch(r"/api/files/([a-z0-9]+)/(trash|restore|purge)", p):
                    return self._json(200, {"trash": store.trash_file, "restore": store.restore_file, "purge": store.purge_file}[m[2]](m[1]))
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/artboards", p):
                    html, warns = b.get("html"), []
                    if html is not None:
                        html, warns = freeze.freeze(html, str(b.get("base") or ""))
                    if html is not None and len(html.encode()) > MAX_HTML:
                        return self._json(413, {"error": "artboard html larger than 20 MB"})
                    r = store.publish(m[1], b["label"], html, b.get("artboard_id"), int(b["width"]) if b.get("width") else None,
                                      int(b["height"]) if b.get("height") else None, _num(b.get("x")), _num(b.get("y")),
                                      _num(b.get("viewport_height")))
                    hub.emit(m[1], "artboard")
                    return self._json(200, {**r, "warnings": warns})
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/positions", p):
                    x, y = _num(b["x"]), _num(b["y"])
                    if x is None or y is None:
                        raise ValueError("x and y are required")
                    r = store.move(m[1], str(b["artboard_id"]), x, y)
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/arrange", p):
                    r = store.arrange(m[1])
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/width", p):
                    r = store.resize(m[1], str(b["artboard_id"]), b["width"])
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/choose", p):
                    r = store.choose(m[1], str(b["artboard_id"]))
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/layout", p):
                    r = store.layout(m[1], str(b["artboard_id"]), str(b["layout"]))
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/duplicate", p):
                    r = store.duplicate_artboard(m[1], str(b["artboard_id"]), b.get("x"), b.get("y"))
                    hub.emit(m[1], "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/artboards/([a-z0-9]+)/state", p):
                    r = store.set_artboard_state(m[1], b["state"])
                    hub.emit(r["canvas_id"], "artboard")
                    emit_release(r["canvas_id"])
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/links", p):
                    r = store.link(m[1], b["key"], [(x["artboard"], x["selector"]) for x in b["pairs"]])
                    hub.emit(m[1], "link")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/diverge", p):
                    r = store.diverge(m[1], str(b["artboard_id"]), str(b["text"]))
                    hub.emit(m[1], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/ask", p):
                    opts = b.get("options") if isinstance(b.get("options"), list) else []
                    sug = b.get("suggest")
                    r = store.ask(m[1], str(b["text"]), b.get("artboard_id"), b.get("selector"), b.get("edge"), _num(b.get("t")) or 0.5,
                                  b.get("node"), b.get("wire"), [str(o) for o in opts], int(sug) if sug is not None else None)
                    hub.emit(m[1], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/comments", p):
                    meta = b.get("meta") if isinstance(b.get("meta"), dict) else {}
                    r = store.add_comment(m[1], b.get("artboard_id"), b.get("anchor") or {}, str(b["text"]), str(b.get("author") or "")[:80],
                                          held=bool(b.get("held")), meta=meta, key=b.get("key") or None)
                    hub.emit(m[1], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/presence", p):
                    agent = str(b["agent"])[:40]
                    with plock:
                        room = presence.setdefault(m[1], {})
                        if b.get("leave"):
                            room.pop(agent, None)
                            r = {"agent": agent, "left": True}
                        else:
                            prev = room.get(agent, {})
                            r = {"agent": agent, "color": agent_color(agent), "artboard": str(b.get("artboard") or ""), "selector": str(b.get("selector") or ""),
                                 "action": str(b.get("action") or "point"), "text": str(b.get("text") or "")[:120], "at": time.time(), "since": prev.get("since", time.time())}
                            room[agent] = r
                    hub.emit(m[1], "presence")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/release", p):
                    n = store.release(m[1], b.get("artboard_id") or None)
                    for c in store.siblings(m[1]):
                        hub.emit(c, "comment")
                    return self._json(200, {"released": n})
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/handover", p):
                    r = store.hand_over(m[1], str(b["scope"]), b.get("pages") or [], str(b["text"]), str(b.get("author") or "")[:80])
                    for c in store.siblings(m[1]):
                        hub.emit(c, "comment" if c == m[1] else "artboard")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/comments/(\d+)/answer", p):
                    r = store.answer(int(m[1]), str(b["text"]), str(b.get("author") or "")[:80], b.get("key") or None)
                    hub.emit(r["canvas_id"], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/comments/(\d+)/state", p):
                    r = store.set_comment_state(int(m[1]), str(b.get("state") or ""), str(b.get("text") or ""))
                    hub.emit(r["canvas_id"], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/comments/(\d+)/reopen", p):
                    r = store.reopen_comment(int(m[1]), str(b.get("text") or ""))
                    hub.emit(r["canvas_id"], "comment")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/comments/(\d+)/(claim|reply|resolve|fail|delete)", p):
                    cid, verb = int(m[1]), m[2]
                    if verb == "claim":
                        r = store.claim(cid, b.get("chat_id", ""))
                    elif verb == "reply":
                        r = store.reply(cid, str(b["text"]), list(b.get("files") or []))
                    elif verb == "resolve":
                        r = store.resolve(cid, answered=bool(b.get("answered")))
                    elif verb == "delete":
                        r = store.delete(cid)
                    else:
                        r = store.fail(cid, str(b.get("reason", "")))
                    hub.emit(r["canvas_id"], "comment")
                    if isinstance(r.get("anchor"), dict) and r["anchor"].get("kind") == "release":
                        emit_release(r["canvas_id"])
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/status", p):
                    store.get_canvas(m[1])
                    r = store.set_status(m[1], str(b.get("text", "")), list(b.get("artboards") or []), int(b.get("ttl") or 120))
                    hub.emit(m[1], "status")
                    return self._json(200, r)
                if m := re.fullmatch(r"/api/canvas/([a-z0-9]+)/adopt", p):
                    r = store.adopt(m[1], b["chat_id"], b.get("chat_label", ""))
                    hub.emit(m[1], "comment")
                    return self._json(200, r)
                self._json(404, {"error": "not found"})
            except OverflowError:
                self._json(413, {"error": "request body too large"})
            except Conflict as e:
                self._json(409, {"error": str(e)})
            except KeyError as e:
                self._json(404, {"error": f"not found: {e}"})
            except (ValueError, TypeError) as e:
                self._json(400, {"error": str(e)})

    srv = LocalServer(("127.0.0.1", port), Handler)
    srv.daemon_threads = True

    def ticker() -> None:
        """Reopen expired claims every `tick` seconds and notify the canvases that changed."""
        while True:
            time.sleep(tick)
            try:
                for cid in store.expire_claims():
                    hub.emit(cid, "comment")
            except Exception:
                continue

    def watcher() -> None:
        """Compare the signature of every flow folder each `watch` seconds and send an artboard event to each canvas the first time its folder is seen and whenever its folder changed."""
        seen: dict[str, tuple[int, int]] = {}
        while True:
            time.sleep(watch)
            try:
                for cid, folder in store.flow_canvases():
                    sig = flow.signature(folder)
                    if seen.get(cid) != sig:
                        hub.emit(cid, "artboard")
                    seen[cid] = sig
            except Exception:
                continue

    threading.Thread(target=ticker, daemon=True).start()
    threading.Thread(target=watcher, daemon=True).start()
    return srv


def run(port: int | None = None) -> int:
    """Serve AnyFeedback on 127.0.0.1 forever, trying `port` (or ANYFEEDBACK_PORT or 4780) and the next 20 ports, and record server.json; when a AnyFeedback server already answers on the first port, record it and return without starting another."""
    start = port or int(os.environ.get("ANYFEEDBACK_PORT") or DEFAULT_PORT)
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"http://127.0.0.1:{start}/api/health", timeout=1) as r:
            running = json.loads(r.read())
        (home() / "server.json").write_text(json.dumps({"port": start, "pid": running["pid"]}))
        return start
    except (OSError, ValueError, KeyError):
        pass
    store = Store(home() / "anyfeedback.db")
    for p in range(start, start + 21):
        try:
            srv = make_server(store, p)
            break
        except OSError:
            continue
    else:
        raise OSError(f"no free port from {start}")
    real = srv.server_address[1]
    (home() / "server.json").write_text(json.dumps({"port": real, "pid": os.getpid()}))
    try:
        srv.serve_forever()
    finally:
        srv.server_close()
    return real


if __name__ == "__main__":
    run(int(sys.argv[1]) if len(sys.argv) > 1 else None)
