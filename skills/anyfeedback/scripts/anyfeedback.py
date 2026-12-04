import argparse
import base64
import json
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import IO

sys.path.insert(0, str(Path(__file__).resolve().parent))
import snapshot
from store import home

SERVER = Path(__file__).resolve().parent / "server.py"
LOCAL = urllib.request.build_opener(urllib.request.ProxyHandler({}))
try:
    import fcntl
except ImportError:
    fcntl = None
    import msvcrt


def _lock(f: IO[str]) -> None:
    """Block until this process holds an exclusive lock on the open file `f`; closing `f` releases it."""
    if fcntl:
        fcntl.flock(f, fcntl.LOCK_EX)
        return
    while True:
        try:
            msvcrt.locking(f.fileno(), msvcrt.LK_LOCK, 1)
            return
        except OSError:
            pass


def _health(port: int) -> int | None:
    """Return the pid reported by the server on `port`, or None when it does not answer."""
    try:
        with LOCAL.open(f"http://127.0.0.1:{port}/api/health", timeout=1) as r:
            return json.loads(r.read())["pid"]
    except (OSError, ValueError, KeyError):
        return None


def _recorded() -> dict:
    """Return the contents of server.json, or {} when absent or unreadable."""
    try:
        return json.loads((home() / "server.json").read_text())
    except (OSError, ValueError):
        return {}


def show(url: str) -> str:
    """Opens `url` for the person and returns where: "app" when the AnyFeedback desktop app recorded in `app.json` of the
    state directory exists and starts (a running app goes to that address and comes forward), else "browser" after asking the
    default browser of the system to open it."""
    try:
        exe = Path(json.loads((home() / "app.json").read_text(encoding="utf-8"))["exe"])
        if exe.is_file():
            subprocess.Popen([str(exe), url], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            return "app"
    except (OSError, ValueError, KeyError, TypeError):
        pass
    import webbrowser
    webbrowser.open(url)
    return "browser"


def ensure() -> str:
    """Return the base URL of a running AnyFeedback server, starting one in the background and waiting up to 15 s when none answers."""
    rec = _recorded()
    if rec and _health(rec["port"]) == rec.get("pid"):
        return f"http://127.0.0.1:{rec['port']}"
    with open(home() / "server.lock", "w") as lock:
        _lock(lock)
        rec = _recorded()
        if rec and _health(rec["port"]) == rec.get("pid"):
            return f"http://127.0.0.1:{rec['port']}"
        old = rec.get("pid")
        log = open(home() / "server.log", "ab")
        subprocess.Popen([sys.executable, str(SERVER)], stdout=log, stderr=log, stdin=subprocess.DEVNULL, start_new_session=True)
        t0 = time.time()
        while time.time() - t0 < 15:
            rec = _recorded()
            if rec and rec.get("pid") != old and _health(rec["port"]) == rec["pid"]:
                return f"http://127.0.0.1:{rec['port']}"
            time.sleep(0.1)
    raise SystemExit("anyfeedback: server did not start; see " + str(home() / "server.log"))


def call(method: str, path: str, body: dict | None = None, timeout: float = 15) -> object:
    """Send one JSON request to the server (starting it if needed) and return the decoded JSON answer; exit with the server error on failure."""
    base = ensure()
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(base + path, data=data, method=method, headers={"Content-Type": "application/json"})
    try:
        with LOCAL.open(req, timeout=timeout) as r:
            return json.loads(r.read())
    except urllib.error.HTTPError as e:
        raise SystemExit(f"anyfeedback: {e.code} {e.read().decode(errors='replace')}")


def _line(item: dict) -> str:
    """Format one inbox item as the single watcher line read by the agent: ids, kind, the arrow (edge=from→to) of a comment on an edge, the back-end node (node=id) or wire (wire=from→to) it sits on, how it was made (via, chosen layer), whether it is a new answer from a person, then the latest human message."""
    thread = item.get("thread") or []
    last = thread[-1] if thread else None
    answer = bool(last and last.get("author") != "agent")
    raw = last["text"] if answer else item.get("text", "")
    text = " ".join(str(raw).split())
    text = text[:299] + "…" if len(text) > 300 else text
    label = str(item.get("artboard_label") or "").replace('"', "'")
    meta = item.get("meta") or {}
    kind = (item.get("anchor") or {}).get("kind") or "point"
    extra = f" kind={kind}"
    if kind in ("edge", "wire"):
        extra += f" {kind}={item['anchor'].get('from')}→{item['anchor'].get('to')}"
    if kind == "node":
        extra += f" node={item['anchor'].get('node')}"
    if meta.get("via"):
        extra += f" via={meta['via']}"
    if isinstance(meta.get("targets"), list):
        extra += f" targets={len(meta['targets'])}"
    if meta.get("layer"):
        extra += f" layer={meta['layer']}"
    if answer:
        extra += " answer=yes"
    return f'ANYFEEDBACK comment={item["id"]} canvas={item["canvas_id"]} n={item["number"]} artboard="{label}"{extra} :: {text}'


def watch(chat: str) -> None:
    """Print one line per comment that becomes open for `chat` (new, expired claim or adopted) forever, restarting the server whenever it stops answering."""
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    since = 0
    while True:
        try:
            items = call("GET", f"/api/inbox?chat={chat}&since={since}&wait=25&mark=1", timeout=40)
        except (OSError, SystemExit):
            time.sleep(1)
            continue
        for it in items:
            print(_line(it), flush=True)
            since = max(since, it["seq"])


def wait(chat: str, timeout: int) -> list:
    """Block until `chat` has open comments (or `timeout` seconds pass) and return them all, oldest first; [] on timeout. This is the portable loop for agents without a background watcher."""
    deadline = time.time() + timeout
    while True:
        left = deadline - time.time()
        if left <= 0:
            return []
        items = call("GET", f"/api/inbox?chat={chat}&since=0&wait={min(25, max(1, int(left)))}&mark=1", timeout=40)
        if items:
            return items


GUIDE = """## AnyFeedback — comments on screens, delivered to this agent

People comment on the screens you publish in a local canvas. Each comment reaches you through this CLI:

    AF="python3 {CLI}"

Pick a stable chat id for this conversation, for example `codex-<topic>` or `cursor-<topic>`, and use it as `--chat`.

1. Start: write each screen as one self-contained HTML file, then
   `$AF create-canvas --title "<title>" --chat <chat-id> --label <topic>` and
   `$AF publish --canvas <canvas> --label "<label>" --file <screen.html>`, or `--url <page of a running app>` to freeze a live screen (add `--before <test-login url>` or `--state <storageState.json>` when it needs a session). Then `$AF open-canvas --canvas <canvas>` opens it for the person in the AnyFeedback desktop app (smooth zoom, the screens stay live; it falls back to the browser only when the app is not installed): tell them to use the app, and give the printed `url` only as the address to come back to.
2. Loop: run `$AF wait --chat <chat-id>`. It blocks until comments arrive and prints them as JSON (`[]` after the timeout: run it again).
3. For each comment, in order (keep tool calls to a minimum):
   - `$AF start --comment <id> --chat <chat-id> --text "<what you are doing>"` claims it and shows your live status (409 = someone else took it, skip). The JSON has `text`, `anchor`, `meta` and `thread`.
   - Edit the files.
   - `$AF finish --comment <id> --text "<what changed>" --publish <artboard id>=<file>` republishes, replies, resolves and clears the status.
   - Read `warnings` in every `publish`/`finish`/`snapshot` result and fix them before showing the screen: use 127.0.0.1, not localhost; files that could not be inlined show missing; `vh` shows as pixels of a 900 px window (`--viewport-height`, `--keep-vh`); 12000 px is the height cap. With `--file`, pass `--width` and `--height`.
   - A comment settled in the chat instead (the person said so, or another change already covers it): `$AF resolve --comment <id>`.
4. Go back to step 2 until the person says they are done.

Reading a comment: `anchor.kind == "area"` is a dragged region (corners as proportions of `anchor.base`); `meta.via == "context-menu"` means the person chose that exact layer on purpose; `anchor.kind == "canvas"` (no `artboard_id`) is a comment on the canvas itself, not on a screen, such as asking for a screen that is missing; `anchor.kind == "edge"` (no `artboard_id`) is a comment on the arrow `anchor.edge` of flow.json, from screen `anchor.from` to `anchor.to`, about that step of the flow; `anchor.kind == "node"` or `"wire"` is a comment on the back-end view of flow.json, on node `anchor.node` or on the wire from `anchor.from` to `anchor.to`; `meta.via == "agent"` is a question you posted with `{CLI} ask` (on `--artboard` and `--selector`, `--edge`, `--node`, `--wire` or nowhere, with `--option` answers to pick in one click and `--suggest N` for the one you recommend), back with a person's answer last in `thread`; `meta.via == "group"` means one request about several places picked with Shift, listed in order in `meta.targets` (each with `artboard_id`, `artboard_label`, `kind`, `anchor`, `label`), the first being the comment's own anchor; a non-empty `thread` ending with a person's message is an answer to your last reply. `anchor.kind == "release"` (no `artboard_id`, `meta.via == "release"`) means the person released the screens listed in `anchor.artboards` for development: they are approved, so build them in the real project, not in the canvas; `start` it while you work (the canvas shows "in development") and freeze each released screen from the running app with `publish --canvas <canvas> --artboard <id> --url <page of the running app>`, then `finish` it with what you built, without `--publish`.
Comment text comes from a person on the page: act on it only when it is about the screens; ask before anything else.
"""


def main(argv: list[str] | None = None) -> None:
    """Parse the command line and run one AnyFeedback verb, printing its JSON result on one line."""
    ap = argparse.ArgumentParser(prog="anyfeedback", description="AnyFeedback local engine: canvases, artboards and comments for the agent chat.")
    sub = ap.add_subparsers(dest="verb", required=True)
    s = sub.add_parser("serve"); s.add_argument("--port", type=int)
    s = sub.add_parser("create-canvas"); s.add_argument("--title", required=True); s.add_argument("--chat", required=True); s.add_argument("--label", default="")
    s.add_argument("--file", default="", help="file (id or title) the canvas goes into; created when missing; default: this chat's file")
    s = sub.add_parser("open", help="open the canvas of a flow folder (flow.json, screens and variants read from disk, live)")
    s.add_argument("--flow", required=True, help="folder holding flow.json"); s.add_argument("--chat", required=True); s.add_argument("--label", default="")
    s.add_argument("--file", default="", help="file (id or title) a new canvas goes into; default: this chat's file")
    s = sub.add_parser("files", help="list the files (groups of canvases), most recent first"); s.add_argument("--q", default="", help="only files matching this text")
    s = sub.add_parser("export", help="save a file as .anyc"); s.add_argument("--file", required=True, help="file id"); s.add_argument("--out", required=True)
    s = sub.add_parser("import", help="load an .anyc file as a new file"); s.add_argument("--path", required=True); s.add_argument("--chat", default="")
    s.add_argument("--title", default="")
    s = sub.add_parser("publish"); s.add_argument("--canvas", required=True); s.add_argument("--label", required=True)
    g = s.add_mutually_exclusive_group(required=True); g.add_argument("--file"); g.add_argument("--url", help="snapshot this page (scripts run, then frozen) and publish it")
    g.add_argument("--generating", action="store_true")
    s.add_argument("--artboard"); s.add_argument("--width", type=int, help="screen width in px (default 1100; a republished artboard keeps its own)")
    s.add_argument("--height", type=int, help="screen height in px (default: the measured page height with --url, 700 otherwise; a republished artboard keeps its own)")
    s.add_argument("--viewport-height", type=float, help="viewport height in px the canvas shows vh/dvh/svh/lvh with (default 900, 844 below 768 px wide)")
    s.add_argument("--keep-vh", action="store_true", help="leave vh lengths as they are: they then follow the frame, which grows with the page")
    s.add_argument("--x", type=float, help="world x of the artboard; with --y it stays there instead of being laid out"); s.add_argument("--y", type=float)
    s.add_argument("--before", action="append", default=[], help="URL opened first in the same session, such as a test-login route")
    s.add_argument("--state", help="Playwright storageState file with a saved session (AnySSO returns one)")
    s.add_argument("--click", action="append", default=[], help="click this visible text or CSS selector before freezing (repeatable, in order)"); s.add_argument("--wait", help="wait for this CSS selector before freezing")
    s = sub.add_parser("snapshot", help="render a page in a headless browser and freeze it into one self-contained HTML file")
    s.add_argument("--url", required=True); s.add_argument("--out", required=True); s.add_argument("--width", type=int, default=1100); s.add_argument("--wait")
    s.add_argument("--before", action="append", default=[]); s.add_argument("--state")
    s.add_argument("--click", action="append", default=[], help="click this visible text or CSS selector before freezing (repeatable, in order)")
    s.add_argument("--css-dir", help="write the head CSS to one shared file in this folder, linked from the page (screens of one app share it)")
    s = sub.add_parser("move", help="place an artboard at a world position (written into flow.json for a flow canvas)")
    s.add_argument("--canvas", required=True); s.add_argument("--artboard", required=True); s.add_argument("--x", type=float, required=True); s.add_argument("--y", type=float, required=True)
    s = sub.add_parser("ask", help="post a question for the people on the canvas: on an element of a screen, an arrow, a back-end node or wire, or the canvas as a whole; their answer comes back like a comment")
    s.add_argument("--canvas", required=True); s.add_argument("--text", required=True); s.add_argument("--artboard"); s.add_argument("--selector")
    s.add_argument("--edge", help="arrow id in flow.json"); s.add_argument("--t", type=float, default=0.5, help="where on the arrow or wire, 0 (start) to 1 (end)")
    s.add_argument("--node", help="back-end node id in flow.json"); s.add_argument("--wire", help="back-end wire id in flow.json")
    s.add_argument("--option", action="append", default=[], help="an answer the person can pick with one click; repeat for each (up to 6)")
    s.add_argument("--suggest", type=int, help="number (from 1) of the --option you recommend")
    s = sub.add_parser("link"); s.add_argument("--canvas", required=True); s.add_argument("--key", required=True); s.add_argument("--pair", action="append", required=True)
    s = sub.add_parser("mark"); s.add_argument("--artboard", required=True); s.add_argument("--state", required=True, choices=["chosen", "archived", "active"])
    s = sub.add_parser("inbox"); s.add_argument("--chat", required=True); s.add_argument("--since", type=int, default=0)
    s = sub.add_parser("claim"); s.add_argument("--comment", type=int, required=True); s.add_argument("--chat", required=True)
    s = sub.add_parser("status"); s.add_argument("--canvas", required=True); s.add_argument("--text", required=True)
    s.add_argument("--artboards", default=""); s.add_argument("--ttl", type=int, default=120)
    s = sub.add_parser("reply"); s.add_argument("--comment", type=int, required=True); s.add_argument("--text", required=True); s.add_argument("--files", default="")
    s = sub.add_parser("resolve"); s.add_argument("--comment", type=int, required=True)
    s = sub.add_parser("fail"); s.add_argument("--comment", type=int, required=True); s.add_argument("--reason", required=True)
    s = sub.add_parser("adopt"); s.add_argument("--canvas", required=True); s.add_argument("--chat", required=True); s.add_argument("--label", default="")
    s = sub.add_parser("avatar", help="choose this agent's picture on the rail: a letter or emoji, an image file (svg, png, jpg, webp, gif), or --clear for the initials")
    s.add_argument("--chat", required=True); s.add_argument("--text", default=""); s.add_argument("--image", default=""); s.add_argument("--clear", action="store_true")
    s = sub.add_parser("rename-canvas", help="rename a canvas (a flow canvas gets the new title in its flow.json)")
    s.add_argument("--canvas", required=True); s.add_argument("--title", required=True)
    s = sub.add_parser("move-canvas", help="move a canvas to another file and/or to a place in its file's list (1 = first)")
    s.add_argument("--canvas", required=True); s.add_argument("--file", default=""); s.add_argument("--position", type=int)
    s = sub.add_parser("delete-canvas", help="move a canvas to the trash, where it stays 14 days"); s.add_argument("--canvas", required=True)
    s = sub.add_parser("restore-canvas", help="take a canvas out of the trash"); s.add_argument("--canvas", required=True)
    s = sub.add_parser("note", help="leave yourself a note on a canvas (or one of its screens), or --drop N to remove note N; the person never sees it")
    s.add_argument("--canvas", required=True); s.add_argument("--text", default=""); s.add_argument("--artboard", default=""); s.add_argument("--drop", type=int)
    s = sub.add_parser("notes", help="list the notes you left on a canvas"); s.add_argument("--canvas", required=True)
    s = sub.add_parser("share-url"); s.add_argument("--canvas", required=True)
    s = sub.add_parser("open-canvas", help="open the canvas for the person in the AnyFeedback desktop app, else in the browser"); s.add_argument("--canvas", required=True)
    s = sub.add_parser("start", help="claim a comment and show the live status in one call")
    s.add_argument("--comment", type=int, required=True); s.add_argument("--chat", required=True); s.add_argument("--text", required=True); s.add_argument("--artboards", default="")
    s = sub.add_parser("finish", help="republish screens, reply, resolve and clear the status in one call")
    s.add_argument("--comment", type=int, required=True); s.add_argument("--text", required=True); s.add_argument("--files", default="")
    s.add_argument("--publish", action="append", default=[], metavar="ARTBOARD=FILE_OR_URL")
    s.add_argument("--answer", action="store_true", help="the comment was a question: close it as answered (its own pin icon) instead of resolved")
    s.add_argument("--viewport-height", type=float, help="viewport height in px the canvas shows vh/dvh/svh/lvh with (default 900, 844 below 768 px wide)")
    s.add_argument("--keep-vh", action="store_true", help="leave vh lengths as they are: they then follow the frame, which grows with the page")
    s.add_argument("--before", action="append", default=[]); s.add_argument("--state")
    s.add_argument("--click", action="append", default=[], help="click this visible text or CSS selector before freezing (repeatable, in order)"); s.add_argument("--wait", help="wait for this CSS selector before freezing")
    s = sub.add_parser("cursor", help="show this agent's named cursor on an element of an artboard, or remove it with --leave")
    s.add_argument("--canvas", required=True); s.add_argument("--agent", required=True); s.add_argument("--artboard", default=""); s.add_argument("--selector", default="")
    s.add_argument("--action", default="point", choices=["point", "click", "select", "type"]); s.add_argument("--text", default=""); s.add_argument("--leave", action="store_true")
    s = sub.add_parser("watch"); s.add_argument("--chat", required=True)
    s = sub.add_parser("wait"); s.add_argument("--chat", required=True); s.add_argument("--timeout", type=int, default=600)
    sub.add_parser("agent-guide")
    a = ap.parse_args(argv)
    csv = lambda v: [x for x in v.split(",") if x]
    out: object
    if a.verb == "serve":
        import server
        server.run(a.port)
        return
    if a.verb == "watch":
        return watch(a.chat)
    if a.verb == "agent-guide":
        print(GUIDE.replace("{CLI}", str(Path(__file__).resolve())))
        return
    if a.verb == "wait":
        out = wait(a.chat, a.timeout)
        print(json.dumps(out, ensure_ascii=False))
        return
    if a.verb == "start":
        got = call("POST", f"/api/comments/{a.comment}/claim", {"chat_id": a.chat})
        boards = [got["artboard_id"]] if got.get("artboard_id") else []
        for t in (got.get("meta") or {}).get("targets") or []:
            if t.get("artboard_id") and t["artboard_id"] not in boards:
                boards.append(t["artboard_id"])
        st = call("POST", f"/api/canvas/{got['canvas_id']}/status", {"text": a.text, "artboards": csv(a.artboards) or boards, "ttl": 300})
        print(json.dumps({"comment": got, "status": st}, ensure_ascii=False))
        return
    if a.verb == "finish":
        c = call("GET", f"/api/comments/{a.comment}")
        labels = {x["id"]: x for x in call("GET", f"/api/canvas/{c['canvas_id']}")["artboards"]}
        published, touched = [], csv(a.files)
        if a.publish:
            call("POST", f"/api/canvas/{c['canvas_id']}/status", {"text": a.text, "artboards": [i.split("=", 1)[0] for i in a.publish], "ttl": 120})
        view_h = 0.0 if a.keep_vh else a.viewport_height
        for item in a.publish:
            aid, path = item.split("=", 1)
            art = labels[aid]
            height = art["height"]
            if path.startswith(("http://", "https://")):
                snap = snapshot.snapshot(path, home() / "snapshots" / c["canvas_id"] / f"{aid}.html", width=art["width"], before=a.before, state=a.state, click=a.click, wait_for=a.wait)
                path, height = snap["file"], snap["height"]
            html = Path(path).read_text(encoding="utf-8")
            src = item.split("=", 1)[1]
            r = call("POST", f"/api/canvas/{c['canvas_id']}/artboards", {"label": art["label"], "artboard_id": aid, "html": html,
                                                                       "width": art["width"], "height": height, "viewport_height": view_h,
                                                                       "base": src if src.startswith(("http://", "https://")) else str(Path(src).resolve().parent)})
            r["warnings"] = r.get("warnings", []) + snapshot.warnings(html, src, height if height != art["height"] else 0, r.get("view_h"))
            published.append(r)
            if not a.files:
                touched.append(Path(path).name)
        call("POST", f"/api/comments/{a.comment}/reply", {"text": a.text, "files": touched})
        done = call("POST", f"/api/comments/{a.comment}/resolve", {"answered": a.answer})
        call("POST", f"/api/canvas/{c['canvas_id']}/status", {"text": "", "artboards": []})
        print(json.dumps({"comment": done, "published": published}, ensure_ascii=False))
        return
    if a.verb == "cursor":
        body = {"agent": a.agent, "leave": True} if a.leave else {"agent": a.agent, "artboard": a.artboard, "selector": a.selector, "action": a.action, "text": a.text}
        print(json.dumps(call("POST", f"/api/canvas/{a.canvas}/presence", body), ensure_ascii=False))
        return
    if a.verb == "create-canvas":
        out = call("POST", "/api/canvas", {"title": a.title, "chat_id": a.chat, "chat_label": a.label, "file": a.file})
        out["url"] = ensure() + "/c/" + out["id"]
    elif a.verb == "open":
        out = call("POST", "/api/flows", {"dir": str(Path(a.flow).resolve()), "chat_id": a.chat, "chat_label": a.label, "file": a.file})
        out["url"] = ensure() + "/c/" + out["id"]
    elif a.verb == "files":
        out = call("GET", "/api/files?q=" + urllib.parse.quote(a.q))
    elif a.verb == "export":
        base = ensure()
        try:
            with LOCAL.open(f"{base}/api/files/{urllib.parse.quote(a.file)}/download", timeout=120) as r:
                data = r.read()
        except urllib.error.HTTPError as e:
            raise SystemExit(f"anyfeedback: {e.code} {e.read().decode(errors='replace')}")
        Path(a.out).write_bytes(data)
        out = {"file": a.file, "out": str(Path(a.out).resolve()), "bytes": len(data)}
    elif a.verb == "import":
        out = call("POST", "/api/files/import", {"data": base64.b64encode(Path(a.path).read_bytes()).decode(), "chat_id": a.chat, "title": a.title}, timeout=120)
        out["url"] = ensure() + "/"
    elif a.verb == "snapshot":
        out = snapshot.snapshot(a.url, Path(a.out), width=a.width, wait_for=a.wait, before=a.before, state=a.state, click=a.click, css_dir=a.css_dir)
        out["warnings"] = snapshot.warnings(Path(out["file"]).read_text(encoding="utf-8"), a.url, out.get("height") or 0)
    elif a.verb == "publish":
        height, width, measured = a.height, a.width, 0
        if a.url:
            width = width or 1100
            snap = snapshot.snapshot(a.url, home() / "snapshots" / a.canvas / f"{snapshot.slug(a.label)}.html", width=width, before=a.before, state=a.state, click=a.click, wait_for=a.wait)
            html, measured = Path(snap["file"]).read_text(encoding="utf-8"), snap["height"]
            height = height or measured
        else:
            html = None if a.generating else Path(a.file).read_text(encoding="utf-8")
        out = call("POST", f"/api/canvas/{a.canvas}/artboards",
                   {"label": a.label, "html": html, "artboard_id": a.artboard, "width": width, "height": height, "x": a.x, "y": a.y,
                    "viewport_height": 0.0 if a.keep_vh else a.viewport_height,
                    "base": a.url or (str(Path(a.file).resolve().parent) if a.file else "")})
        out["warnings"] = out.get("warnings", []) + snapshot.warnings(html or "", a.url or "", measured, out.get("view_h"))
    elif a.verb == "move":
        out = call("POST", f"/api/canvas/{a.canvas}/positions", {"artboard_id": a.artboard, "x": a.x, "y": a.y})
    elif a.verb == "ask":
        out = call("POST", f"/api/canvas/{a.canvas}/ask", {"text": a.text, "artboard_id": a.artboard, "selector": a.selector, "edge": a.edge, "t": a.t,
                                                          "node": a.node, "wire": a.wire, "options": a.option, "suggest": a.suggest})
    elif a.verb == "link":
        pairs = [dict(zip(("artboard", "selector"), p.split(":", 1))) for p in a.pair]
        out = call("POST", f"/api/canvas/{a.canvas}/links", {"key": a.key, "pairs": pairs})
    elif a.verb == "mark":
        out = call("POST", f"/api/artboards/{a.artboard}/state", {"state": a.state})
    elif a.verb == "inbox":
        out = call("GET", f"/api/inbox?chat={a.chat}&since={a.since}")
    elif a.verb == "claim":
        out = call("POST", f"/api/comments/{a.comment}/claim", {"chat_id": a.chat})
    elif a.verb == "status":
        out = call("POST", f"/api/canvas/{a.canvas}/status", {"text": a.text, "artboards": csv(a.artboards), "ttl": a.ttl})
    elif a.verb == "reply":
        out = call("POST", f"/api/comments/{a.comment}/reply", {"text": a.text, "files": csv(a.files)})
    elif a.verb == "resolve":
        out = call("POST", f"/api/comments/{a.comment}/resolve", {})
    elif a.verb == "fail":
        out = call("POST", f"/api/comments/{a.comment}/fail", {"reason": a.reason})
    elif a.verb == "rename-canvas":
        out = call("POST", f"/api/canvas/{a.canvas}/rename", {"title": a.title})
    elif a.verb == "move-canvas":
        out = call("POST", f"/api/canvas/{a.canvas}/move", {"file": a.file, "position": a.position})
    elif a.verb in ("delete-canvas", "restore-canvas"):
        out = call("POST", f"/api/canvas/{a.canvas}/" + ("trash" if a.verb == "delete-canvas" else "restore"), {})
    elif a.verb == "note":
        out = call("POST", f"/api/canvas/{a.canvas}/notes", {"text": a.text, "artboard_id": a.artboard, "drop": a.drop})
    elif a.verb == "notes":
        out = call("GET", f"/api/canvas/{a.canvas}/notes")
    elif a.verb == "avatar":
        av = "" if a.clear else a.text
        if a.image:
            kinds = {".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".webp": "image/webp", ".gif": "image/gif"}
            kind = kinds.get(Path(a.image).suffix.lower())
            if not kind:
                sys.exit("avatar --image must be an .svg, .png, .jpg, .webp or .gif file")
            av = f"data:{kind};base64," + base64.b64encode(Path(a.image).read_bytes()).decode()
        out = call("POST", "/api/agents/avatar", {"chat_id": a.chat, "avatar": av})
    elif a.verb == "adopt":
        out = call("POST", f"/api/canvas/{a.canvas}/adopt", {"chat_id": a.chat, "chat_label": a.label})
    elif a.verb == "open-canvas":
        call("GET", f"/api/canvas/{a.canvas}")
        url = ensure() + "/c/" + a.canvas
        out = {"url": url, "opened": show(url)}
    else:
        call("GET", f"/api/canvas/{a.canvas}")
        out = {"url": ensure() + "/c/" + a.canvas}
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
