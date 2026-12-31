import json
import os
import re
import secrets
import sqlite3
import string
import threading
import time
from pathlib import Path
from typing import Callable, Literal

import anyc
import flow

CLAIM_TTL = 900
AVATAR_IMG = re.compile(r"data:image/(?:svg\+xml|png|jpeg|webp|gif);base64,[A-Za-z0-9+/=]+")
TRASH_TTL = 14 * 86400
SCHEMA = """
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE IF NOT EXISTS canvases (
  id TEXT PRIMARY KEY, title TEXT, chat_id TEXT, chat_label TEXT,
  status_text TEXT DEFAULT '', status_artboards TEXT DEFAULT '[]', status_until REAL DEFAULT 0,
  next_number INTEGER DEFAULT 1, created_at REAL, flow_dir TEXT);
CREATE TABLE IF NOT EXISTS artboards (
  id TEXT PRIMARY KEY, canvas_id TEXT, label TEXT, html TEXT, state TEXT, rev INTEGER,
  width INTEGER, height INTEGER, pos INTEGER, updated_at REAL, x REAL, y REAL);
CREATE TABLE IF NOT EXISTS links (canvas_id TEXT, key TEXT, artboard_id TEXT, selector TEXT);
CREATE TABLE IF NOT EXISTS comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT, canvas_id TEXT, artboard_id TEXT, parent_id INTEGER,
  number INTEGER, anchor TEXT, text TEXT, author TEXT, files TEXT DEFAULT '[]',
  state TEXT, claimed_by TEXT, claimed_at REAL, reason TEXT, created_at REAL, seq INTEGER DEFAULT 0, meta TEXT DEFAULT '{}', delivered_at REAL);
CREATE INDEX IF NOT EXISTS comments_canvas ON comments(canvas_id);
CREATE TABLE IF NOT EXISTS files (id TEXT PRIMARY KEY, title TEXT, chat_id TEXT, created_at REAL);
CREATE TABLE IF NOT EXISTS folders (id TEXT PRIMARY KEY, name TEXT, created_at REAL);
"""


class Conflict(Exception):
    pass


def _next_seq(db: sqlite3.Connection) -> int:
    """Advance and return the global inbox sequence inside the caller's open transaction."""
    db.execute("INSERT OR IGNORE INTO meta VALUES ('seq', '0')")
    db.execute("UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k='seq'")
    return int(db.execute("SELECT v FROM meta WHERE k='seq'").fetchone()[0])


def _named(pages: object) -> list[tuple[str, str]]:
    """Return (canvas id, artboard id) of every artboard in `pages` of a release or of `Store.handover_plan`, sorted; raise ValueError when it is not a list of pages."""
    try:
        return sorted((str(p["canvas_id"]), str(a["id"] if isinstance(a, dict) else a)) for p in pages for a in p["artboards"])
    except (KeyError, TypeError) as e:
        raise ValueError("pages must list {canvas_id, artboards}") from e


def home() -> Path:
    """Return the AnyFeedback state directory (ANYFEEDBACK_HOME or ~/.anyfeedback), creating it if missing."""
    p = Path(os.environ.get("ANYFEEDBACK_HOME") or Path.home() / ".anyfeedback")
    p.mkdir(parents=True, exist_ok=True)
    return p


def _id(n: int = 8) -> str:
    """Return a random lowercase alphanumeric id of length `n`."""
    return "".join(secrets.choice(string.ascii_lowercase + string.digits) for _ in range(n))


class Store:

    def __init__(self, path: Path, now: Callable[[], float] = time.time) -> None:
        """Open (and create if needed) the SQLite state database at `path`, shareable between processes; `now` supplies the current time in seconds.
        The database is kept in WAL mode, and one in another mode is converted here; when that is not possible now (another connection is
        using it, or its disk has no shared memory), it keeps its mode until a later open. One connection stays open with the store, so
        closing the others does not move the log into the database each time. A database of format 2 or later, whose pages the app
        keeps compressed, is refused with `RuntimeError` and left as it is."""
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.now = now
        self._flows: dict[str, dict] = {}
        self._handover = threading.Lock()
        self._wal = False
        self._kept = self._db(check_same_thread=False)
        version = self._kept.execute("PRAGMA user_version").fetchone()[0]
        if version >= 2:
            self._kept.close()
            raise RuntimeError(f"{self.path} was written by a newer AnyFeedback (format {version}); update the app to open it")
        try:
            self._wal = self._kept.execute("PRAGMA journal_mode=WAL").fetchone()[0] == "wal"
        except sqlite3.OperationalError:
            self._wal = False
        db = self._db()
        try:
            db.executescript(SCHEMA)
            if "flow_dir" not in [r[1] for r in db.execute("PRAGMA table_info(canvases)")]:
                db.execute("ALTER TABLE canvases ADD COLUMN flow_dir TEXT")
            if "x" not in [r[1] for r in db.execute("PRAGMA table_info(artboards)")]:
                db.execute("ALTER TABLE artboards ADD COLUMN x REAL")
                db.execute("ALTER TABLE artboards ADD COLUMN y REAL")
            if "file_id" not in [r[1] for r in db.execute("PRAGMA table_info(canvases)")]:
                db.execute("ALTER TABLE canvases ADD COLUMN file_id TEXT")
            if "view_h" not in [r[1] for r in db.execute("PRAGMA table_info(artboards)")]:
                db.execute("ALTER TABLE artboards ADD COLUMN view_h REAL")
            if "deleted_at" not in [r[1] for r in db.execute("PRAGMA table_info(files)")]:
                db.execute("ALTER TABLE files ADD COLUMN deleted_at REAL")
            if "folder_id" not in [r[1] for r in db.execute("PRAGMA table_info(files)")]:
                db.execute("ALTER TABLE files ADD COLUMN folder_id TEXT")
            if "status" not in [r[1] for r in db.execute("PRAGMA table_info(files)")]:
                db.execute("ALTER TABLE files ADD COLUMN status TEXT DEFAULT ''")
            for t in ("files", "canvases", "artboards"):
                if "brief" not in [r[1] for r in db.execute(f"PRAGMA table_info({t})")]:
                    db.execute(f"ALTER TABLE {t} ADD COLUMN brief TEXT DEFAULT ''")
            if "deleted_at" not in [r[1] for r in db.execute("PRAGMA table_info(canvases)")]:
                db.execute("ALTER TABLE canvases ADD COLUMN deleted_at REAL")
                db.execute("ALTER TABLE canvases ADD COLUMN pos REAL")
            if "sent" not in [r[1] for r in db.execute("PRAGMA table_info(comments)")]:
                db.execute("ALTER TABLE comments ADD COLUMN sent TEXT")
            db.execute("CREATE UNIQUE INDEX IF NOT EXISTS comments_sent ON comments(sent) WHERE sent IS NOT NULL")
            for r in db.execute("SELECT chat_id, MAX(chat_label) label, MIN(created_at) at FROM canvases WHERE file_id IS NULL GROUP BY chat_id").fetchall():
                fid = _id()
                db.execute("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", (fid, r[1] or r[0] or "Untitled", r[0], r[2] or self.now()))
                db.execute("UPDATE canvases SET file_id=? WHERE file_id IS NULL AND chat_id IS ?", (fid, r[0]))
            db.execute("INSERT OR IGNORE INTO meta VALUES ('schema', '1')")
            self._kept.execute("SELECT v FROM meta").fetchall()
        finally:
            db.close()

    def _db(self, check_same_thread: bool = True) -> sqlite3.Connection:
        """Return a new autocommit connection with row access by column name, usable from other threads when `check_same_thread` is False.
        In WAL mode it does not wait for the disk at each commit (`synchronous=NORMAL`): a commit survives the end of the process, while a
        power cut can lose the last ones but never corrupts the database."""
        db = sqlite3.connect(self.path, isolation_level=None, timeout=10, check_same_thread=check_same_thread)
        db.row_factory = sqlite3.Row
        if self._wal:
            db.execute("PRAGMA synchronous=NORMAL")
        return db

    def _write(self, sql: str, args: tuple = ()) -> sqlite3.Cursor:
        """Run one write statement inside an immediate transaction and return its cursor."""
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            cur = db.execute(sql, args)
            db.execute("COMMIT")
            return cur
        finally:
            db.close()

    def _one(self, sql: str, args: tuple = ()) -> sqlite3.Row:
        """Return the single row selected by `sql`; raise KeyError when there is none."""
        db = self._db()
        try:
            row = db.execute(sql, args).fetchone()
        finally:
            db.close()
        if row is None:
            raise KeyError(args[0] if args else sql)
        return row

    def _all(self, sql: str, args: tuple = ()) -> list[sqlite3.Row]:
        """Return every row selected by `sql`."""
        db = self._db()
        try:
            return db.execute(sql, args).fetchall()
        finally:
            db.close()

    def _reopen(self, where: str, args: tuple) -> list[str]:
        """Set every top-level comment matching `where` back to open with a fresh inbox sequence, so running watchers see it again; return the ids of the affected canvases."""
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            rows = db.execute(f"SELECT id, canvas_id FROM comments WHERE parent_id IS NULL AND {where} ORDER BY id", args).fetchall()
            for r in rows:
                db.execute("UPDATE comments SET state='open', claimed_by=NULL, claimed_at=NULL, delivered_at=NULL, seq=? WHERE id=?", (_next_seq(db), r["id"]))
            db.execute("COMMIT")
        finally:
            db.close()
        return list(dict.fromkeys(r["canvas_id"] for r in rows))

    def _reopen_ids(self, where: str, args: tuple) -> list[int]:
        """Like _reopen, but return the ids of the comments that were reopened."""
        ids = [r["id"] for r in self._all(f"SELECT id FROM comments WHERE parent_id IS NULL AND {where}", args)]
        if ids:
            self._reopen(f"id IN ({','.join('?' * len(ids))})", tuple(ids))
        return ids

    def expire_claims(self) -> list[str]:
        """Turn claimed comments older than CLAIM_TTL seconds back into open ones and return the ids of the canvases that changed."""
        return self._reopen("state='claimed' AND claimed_at < ?", (self.now() - CLAIM_TTL,))

    def _expire_claims(self) -> None:
        """Apply expire_claims, discarding the list of changed canvases."""
        self.expire_claims()

    def file_for(self, chat_id: str, name: str = "", title: str = "", new_file: bool = False) -> str:
        """Return the id of the file a new canvas of `chat_id` goes into, never one in the trash: with `name`, the file whose id is
        `name` or whose title is `name` (case ignored), created with that title when there is none; without it, a new file titled
        `title` when `new_file` is set, otherwise the oldest file of the chat, created with `title` (or "Untitled") when the chat
        has none."""
        if not name and new_file:
            rows = []
        elif name:
            rows = self._all("SELECT id FROM files WHERE (id=? OR lower(title)=lower(?)) AND deleted_at IS NULL ORDER BY created_at LIMIT 1", (name, name))
            title = name
        else:
            rows = self._all("SELECT id FROM files WHERE chat_id=? AND deleted_at IS NULL ORDER BY created_at LIMIT 1", (chat_id,))
        if rows:
            return rows[0]["id"]
        fid = _id()
        self._write("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", (fid, title or "Untitled", chat_id, self.now()))
        return fid

    def lang(self) -> str | None:
        """Return the interface language chosen in the settings, or None when none was chosen."""
        rows = self._all("SELECT v FROM meta WHERE k='lang'")
        return rows[0]["v"] if rows else None

    def set_lang(self, lang: str) -> None:
        """Keep `lang` as the interface language chosen in the settings."""
        self._write("INSERT OR REPLACE INTO meta VALUES ('lang', ?)", (lang,))

    def create_canvas(self, title: str, chat_id: str, chat_label: str, file: str = "", new_file: bool = False) -> dict:
        """Create a canvas bound to the chat `chat_id` in the file chosen by `file_for(chat_id, file, chat_label or title)` and return
        {id, title, chat_id, chat_label, file_id}."""
        cid, fid = _id(), self.file_for(chat_id, file, title if new_file else chat_label or title, new_file)
        self._write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, file_id) VALUES (?,?,?,?,?,?)",
                    (cid, title, chat_id, chat_label, self.now(), fid))
        return {"id": cid, "title": title, "chat_id": chat_id, "chat_label": chat_label, "file_id": fid}

    def open_flow(self, folder: str, chat_id: str, chat_label: str, file: str = "", new_file: bool = False) -> dict:
        """Return the canvas bound to the flow folder `folder` (by its resolved path, the oldest when several are), with its title set
        to the flow's title, creating it with that title in the file chosen by `file_for(chat_id, file, chat_label or title)` when none exists and binding it to `chat_id`
        when it belongs to another chat; return {id, title, chat_id, chat_label, flow_dir, file_id}; raise ValueError when the folder
        holds no valid flow.json."""
        root = str(Path(folder).resolve())
        fl = flow.load(root)
        rows = self._all("SELECT id, chat_id FROM canvases WHERE flow_dir=? ORDER BY created_at", (root,))
        if rows:
            cid = rows[0]["id"]
            if rows[0]["chat_id"] != chat_id:
                self.adopt(cid, chat_id, chat_label)
            self._write("UPDATE canvases SET title=? WHERE id=?", (fl["title"], cid))
        else:
            cid = _id()
            self._write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, flow_dir, file_id) VALUES (?,?,?,?,?,?,?)",
                        (cid, fl["title"], chat_id, chat_label, self.now(), root, self.file_for(chat_id, file, fl["title"] if new_file else chat_label or fl["title"], new_file)))
        self._flows[cid] = fl
        c = self._one("SELECT id, title, chat_id, chat_label, flow_dir, file_id FROM canvases WHERE id=?", (cid,))
        return dict(c)

    def _flow(self, canvas_id: str, folder: str) -> tuple[dict | None, str]:
        """Return (flow, error) for the flow canvas `canvas_id`: the flow read now from `folder` and "", or, when it is invalid, the last
        valid flow read by this store (None when there is none) and the error message. A valid flow also sets the canvas title to
        the flow's title."""
        try:
            self._flows[canvas_id] = flow.load(folder)
            self._write("UPDATE canvases SET title=? WHERE id=? AND title IS NOT ?", (self._flows[canvas_id]["title"], canvas_id, self._flows[canvas_id]["title"]))
            return self._flows[canvas_id], ""
        except ValueError as e:
            return self._flows.get(canvas_id), str(e)

    def flow_canvases(self) -> list[tuple[str, str]]:
        """Return (canvas id, folder) for every canvas bound to a flow folder."""
        return [(r["id"], r["flow_dir"]) for r in self._all("SELECT id, flow_dir FROM canvases WHERE flow_dir IS NOT NULL")]

    def flow_file(self, canvas_id: str, rel: str) -> tuple[Path, str | None]:
        """Return (path, screen id) for the file `rel` inside the folder of the flow canvas `canvas_id`: the screen or variant id when
        the file is one of its screens in the last valid flow, None for any other file (a shared stylesheet, an image); raise KeyError
        when the canvas has no folder or `rel` is not a file inside it."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if not c["flow_dir"]:
            raise KeyError(canvas_id)
        path = flow.resolve(c["flow_dir"], rel)
        fl, _ = self._flow(canvas_id, c["flow_dir"])
        return path, next((sid for sid, p in (fl or {}).get("files", {}).items() if p == path), None)

    def _artboard(self, aid: str) -> dict:
        """Return the artboard `aid` without its HTML."""
        r = self._one("SELECT id, canvas_id, label, state, rev, width, height, pos, x, y, view_h FROM artboards WHERE id=?", (aid,))
        return dict(r)

    def artboard_html(self, aid: str) -> str:
        """Return the published HTML of artboard `aid` (empty while generating)."""
        return self._one("SELECT html FROM artboards WHERE id=?", (aid,))["html"] or ""

    def view_height(self, aid: str) -> float:
        """Return the viewport height the `vh` lengths of artboard `aid` are shown with: its own `view_h` when set (0 keeps `vh` as it
        is), else 844 for an artboard narrower than 768 px and 900 for the others; raise KeyError when missing."""
        r = self._one("SELECT width, view_h FROM artboards WHERE id=?", (aid,))
        return r["view_h"] if r["view_h"] is not None else 844.0 if (r["width"] or 1100) < 768 else 900.0

    def _comment(self, row: sqlite3.Row) -> dict:
        """Convert a comments row into a dict with decoded anchor and files."""
        d = dict(row)
        d["anchor"] = json.loads(d["anchor"] or "{}")
        d["files"] = json.loads(d["files"] or "[]")
        d["meta"] = json.loads(d.get("meta") or "{}")
        return d

    def get_canvas(self, canvas_id: str) -> dict:
        """Return the canvas with its artboards (each with the `src` its page loads from), edges, links {key: [{artboard, selector}]},
        comments (each with replies), live status, flow error, `checks` (see `_checks`), `releases` (see `releases`), and `file_held`, the number of held comments in every canvas of its file. A canvas bound to a flow folder takes its artboards (with `group`) and
        edges from flow.json, or from its last valid flow.json while the file is invalid, and `flow_error` names the problem; other
        canvases have their published artboards, no edges and an empty `flow_error`. `decisions` lists the decision points of the flow
        (see `flow.load`), empty for other canvases. `backend` is the back-end view of flow.json ({nodes, wires, steps}), or None
        when the flow has none or the canvas is not a flow."""
        self._expire_claims()
        c = dict(self._one("SELECT * FROM canvases WHERE id=?", (canvas_id,)))
        edges, decisions, flow_error, backend = [], [], "", None
        if c["flow_dir"]:
            fl, flow_error = self._flow(canvas_id, c["flow_dir"])
            arts = [dict(s, canvas_id=canvas_id, pos=i, src=f"/f/{canvas_id}/{s['path']}") for i, s in enumerate(fl["screens"] if fl else [])]
            edges = fl["edges"] if fl else []
            decisions = fl.get("decisions", []) if fl else []
            c["title"] = fl["title"] if fl else c["title"]
            backend = fl.get("backend") if fl else None
        else:
            arts = [dict(r, src=f"/a/{r['id']}") for r in self._all(
                "SELECT id, canvas_id, label, state, rev, width, height, pos, x, y FROM artboards WHERE canvas_id=? ORDER BY pos", (canvas_id,))]
        links: dict = {}
        for r in self._all("SELECT key, artboard_id, selector FROM links WHERE canvas_id=? ORDER BY rowid", (canvas_id,)):
            links.setdefault(r["key"], []).append({"artboard": r["artboard_id"], "selector": r["selector"]})
        rows = [self._comment(r) for r in self._all("SELECT * FROM comments WHERE canvas_id=? ORDER BY id", (canvas_id,))]
        top = [r for r in rows if r["parent_id"] is None]
        for t in top:
            t["replies"] = [r for r in rows if r["parent_id"] == t["id"]]
        active = bool(c["status_text"]) and c["status_until"] > self.now()
        f = self._all("SELECT title FROM files WHERE id=?", (c["file_id"],))
        held = self._all("SELECT COUNT(*) n FROM comments WHERE parent_id IS NULL AND state='held' AND canvas_id IN (SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?))", (canvas_id,))[0]["n"]
        return {
            "id": c["id"], "title": c["title"], "chat_id": c["chat_id"], "chat_label": c["chat_label"],
            "file_id": c["file_id"], "file_title": f[0]["title"] if f else "", "file_held": held, "releases": self.releases(canvas_id), "checks": self._checks(arts),
            "artboards": arts, "decisions": decisions, "edges": edges, "backend": backend, "flow_error": flow_error, "links": links, "comments": top,
            "status": {"text": c["status_text"] if active else "", "artboards": json.loads(c["status_artboards"]) if active else []},
        }

    def publish(self, canvas_id: str, label: str, html: str | None, artboard_id: str | None = None, width: int | None = None,
                height: int | None = None, x: float | None = None, y: float | None = None, view_h: float | None = None) -> dict:
        """Create or republish an artboard and return it without its HTML; html=None marks it generating, HTML takes a generating
        artboard to active and keeps any other state of a republished one (approved, chosen, rejected, developing, delivered or
        archived) so a republish with HTML never drops a decision, and rev grows by 1; `x` and `y` place it in the world, and when they are None a new artboard is laid out by the canvas and a
        republished one keeps its place. `width`, `height` and `view_h` (the viewport height its `vh` lengths are shown with, 0 to keep
        them as they are) default to 1100, 700 and None for a new artboard, and a republished one keeps the values that are None."""
        self._one("SELECT id FROM canvases WHERE id=?", (canvas_id,))
        state = "generating" if html is None else "active"
        if artboard_id:
            self._one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", (artboard_id, canvas_id))
            self._write("UPDATE artboards SET label=?, html=COALESCE(?, html), state=CASE WHEN ? THEN 'generating' WHEN state='generating' THEN 'active' ELSE state END, rev=rev+1, width=COALESCE(?, width), "
                        "height=COALESCE(?, height), updated_at=?, x=COALESCE(?, x), y=COALESCE(?, y), view_h=COALESCE(?, view_h) WHERE id=?",
                        (label, html, html is None, width, height, self.now(), x, y, view_h, artboard_id))
            return self._artboard(artboard_id)
        aid = _id()
        pos = self._one("SELECT COUNT(*) n FROM artboards WHERE canvas_id=?", (canvas_id,))["n"]
        self._write("INSERT INTO artboards (id, canvas_id, label, html, state, rev, width, height, pos, updated_at, x, y, view_h) "
                    "VALUES (?,?,?,?,?,1,?,?,?,?,?,?,?)",
                    (aid, canvas_id, label, html or "", state, width or 1100, height or 700, pos, self.now(), x, y, view_h))
        return self._artboard(aid)

    def duplicate_artboard(self, canvas_id: str, artboard_id: str, x: float | None = None, y: float | None = None) -> dict:
        """Copy artboard `artboard_id` of canvas `canvas_id` into a new draft labelled "<label> copy" at (`x`, `y`), with its HTML,
        size, viewport height and brief, and without its comments, approval or release; return it as `publish` does.
        Raise ValueError for a flow canvas or an artboard still generating and KeyError when the canvas has no such artboard."""
        if self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))["flow_dir"]:
            raise ValueError("a screen of a flow cannot be duplicated")
        r = self._one("SELECT label, html, state, width, height, view_h, brief FROM artboards WHERE id=? AND canvas_id=?", (artboard_id, canvas_id))
        if r["state"] == "generating":
            raise ValueError("a generating artboard cannot be duplicated")
        new = self.publish(canvas_id, f"{r['label']} copy", r["html"], None, r["width"], r["height"], x, y, r["view_h"])
        self.set_brief("artboard", new["id"], r["brief"] or "")
        return new

    def move(self, canvas_id: str, artboard_id: str, x: float, y: float) -> dict:
        """Place artboard `artboard_id` of canvas `canvas_id` at world position (`x`, `y`) and return {id, x, y}: written into flow.json
        for a flow canvas, kept in the database otherwise; an id of the form "b:<node>" places that back-end node of the flow instead.
        Raise KeyError when the canvas has no such artboard or node."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if artboard_id.startswith("b:"):
            if not c["flow_dir"]:
                raise KeyError(artboard_id)
            flow.place_node(c["flow_dir"], artboard_id[2:], x, y)
        elif c["flow_dir"]:
            flow.place(c["flow_dir"], artboard_id, x, y)
        elif self._write("UPDATE artboards SET x=?, y=? WHERE id=? AND canvas_id=?", (x, y, artboard_id, canvas_id)).rowcount != 1:
            raise KeyError(artboard_id)
        return {"id": artboard_id, "x": x, "y": y}

    def arrange(self, canvas_id: str) -> dict:
        """Forget every position set on canvas `canvas_id` (removed from flow.json for a flow canvas, cleared in the database
        otherwise), so the canvas lays all its artboards out again, and return {id}; raise KeyError for an unknown canvas."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if c["flow_dir"]:
            flow.unplace(c["flow_dir"])
        else:
            self._write("UPDATE artboards SET x=NULL, y=NULL WHERE canvas_id=?", (canvas_id,))
        return {"id": canvas_id}

    def resize(self, canvas_id: str, artboard_id: str, width: int) -> dict:
        """Set the width in px (320 to 1920) of artboard `artboard_id` of canvas `canvas_id` and return {id, width}: written into
        flow.json for a flow canvas, kept in the database otherwise; raise ValueError for a width outside that range and KeyError
        when the canvas has no such artboard."""
        if isinstance(width, bool) or not isinstance(width, int) or not 320 <= width <= 1920:
            raise ValueError(f"width must be an integer from 320 to 1920: {width!r}")
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if c["flow_dir"]:
            flow.resize(c["flow_dir"], artboard_id, width)
        elif self._write("UPDATE artboards SET width=? WHERE id=? AND canvas_id=?", (width, artboard_id, canvas_id)).rowcount != 1:
            raise KeyError(artboard_id)
        return {"id": artboard_id, "width": width}

    def choose(self, canvas_id: str, artboard_id: str) -> dict:
        """Make version `artboard_id` the chosen one of its screen in the flow canvas `canvas_id`, written into flow.json, and return
        {id}; raise KeyError when the canvas has no folder or the flow has no such version in a screen with variants."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if not c["flow_dir"]:
            raise KeyError(canvas_id)
        flow.choose(c["flow_dir"], artboard_id)
        return {"id": artboard_id}

    def layout(self, canvas_id: str, artboard_id: str, layout: str) -> dict:
        """Stack ("stack") or lay side by side ("side") the versions of the screen holding `artboard_id` in the flow canvas
        `canvas_id`, written into flow.json, and return {id, layout}; raise KeyError when the canvas has no folder or the flow has
        no such version in a screen with variants, and ValueError for another layout."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if not c["flow_dir"]:
            raise KeyError(canvas_id)
        flow.set_layout(c["flow_dir"], artboard_id, layout)
        return {"id": artboard_id, "layout": layout}

    def set_artboard_state(self, artboard_id: str, state: Literal["active", "chosen", "archived", "generating", "approved", "rejected", "developing", "delivered"]) -> dict:
        """Set the display state of artboard `artboard_id` and return it with `approved` (see `approved`); developing and
        delivered keep its HTML on show and keep an approval it had (approved or chosen) while the agent builds it, any other state
        drops that kept approval. Delivered needs a delivery proof and an answer to every difference (see `_require_delivery`).
        Raise ValueError for an unknown state or a delivery without them and KeyError for an unknown artboard."""
        if state not in ("active", "chosen", "archived", "generating", "approved", "rejected", "developing", "delivered"):
            raise ValueError(state)
        was = self._artboard(artboard_id)["state"]
        if state == "delivered":
            self._require_delivery(artboard_id, f"artboard {artboard_id}")
        if state not in ("developing", "delivered"):
            self._write("DELETE FROM meta WHERE k=?", ("approved:" + artboard_id,))
        elif was in ("approved", "chosen"):
            self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("approved:" + artboard_id, was))
        self._write("UPDATE artboards SET state=? WHERE id=?", (state, artboard_id))
        return {**self._artboard(artboard_id), "approved": self.approved(artboard_id)}

    def delivery_proof(self, artboard_id: str) -> dict | None:
        """Return what lets artboard `artboard_id` count as delivered, or None: a passing verify kept for it, either as the
        approved reference or as the artboard that verify republished, else {"divergence": id} for a divergence on it, on its
        reference or on its republished copy that the person accepted (their latest reply is Accept)."""
        runs = [(r["k"][len("verify:"):], json.loads(r["v"])) for r in self._all("SELECT k, v FROM meta WHERE k LIKE 'verify:%'")]
        linked = {artboard_id} | {ref for ref, v in runs if v.get("delivered_artboard") == artboard_id}
        linked |= {v.get("delivered_artboard") for ref, v in runs if ref == artboard_id and v.get("delivered_artboard")}
        for ref, v in runs:
            if v.get("ok") is True and (ref == artboard_id or v.get("delivered_artboard") == artboard_id):
                return v
        marks = ",".join("?" * len(linked))
        for q in self._all(f"SELECT id FROM comments WHERE parent_id IS NULL AND artboard_id IN ({marks}) AND meta LIKE '%\"divergence\"%'", tuple(linked)):
            said = [t["text"] for t in self._thread(q["id"]) if t["author"] != "agent"]
            if said and said[-1].strip().lower() == "accept":
                return {"divergence": q["id"]}
        return None

    def _fresh_check(self, artboard_id: str, at: str | None) -> dict:
        """Return the check `record_check` keeps for artboard `artboard_id`, or an empty one when there is none or a later verify,
        whose time is `at`, came without one."""
        r = self._all("SELECT v FROM meta WHERE k=?", ("check:" + artboard_id,))
        c = json.loads(r[0]["v"]) if r else {}
        return {} if at and c.get("at") and c["at"] < at else c

    def _held_delivery(self, artboard_id: str) -> str:
        """Return why the latest check of artboard `artboard_id`, or of the approved one it is the republished copy of, holds its
        delivery, or an empty string: its page did not open, or differences wait for the person's answer or for the fix they asked
        for. A check with no list of differences holds nothing."""
        runs = {r["k"][len("verify:"):]: json.loads(r["v"]) for r in self._all("SELECT k, v FROM meta WHERE k LIKE 'verify:%'")}
        for ref in [artboard_id] + [k for k, v in runs.items() if k != artboard_id and v.get("delivered_artboard") == artboard_id]:
            c = self._fresh_check(ref, runs.get(ref, {}).get("at"))
            if c.get("error"):
                return "the page did not open in the last check: run verify again"
            said = [d.get("answer") for d in (c.get("found") or {}).get("list", [])]
            count = lambda n: f"{n} difference{'' if n == 1 else 's'}"
            if None in said:
                return f"{said.count(None)} of {count(len(said))} still without the person's answer: they answer each one in Compare, on the canvas"
            if "fix" in said:
                return f"the person asked to fix {count(said.count('fix'))}: fix the page and run verify again"
        return ""

    def _require_delivery(self, artboard_id: str | None, what: str) -> None:
        """Raise ValueError naming `what` unless artboard `artboard_id` has a delivery proof (see `delivery_proof`) and nothing
        holds its delivery (see `_held_delivery`)."""
        if artboard_id and self.delivery_proof(artboard_id) is not None:
            if why := self._held_delivery(artboard_id):
                raise ValueError(f"{what} cannot be delivered yet: {why}")
            return
        ab = self._artboard(artboard_id) if artboard_id else None
        cmd = (f"`anyfeedback verify --canvas {ab['canvas_id']} --artboard {artboard_id if self.approved(artboard_id) else '<approved artboard>'} "
               "--url <page of the running app>`" if ab else "`anyfeedback verify`")
        raise ValueError(f"{what} cannot be delivered without a passing verify against the approved artboard: run {cmd}, or have "
                         "the person accept a divergence (`anyfeedback diverge`); otherwise mark it review")

    def approved(self, artboard_id: str) -> bool:
        """Return whether artboard `artboard_id` is approved: its state is approved or chosen, or it was when it went into
        development (developing or delivered); raise KeyError for an unknown artboard."""
        if self._artboard(artboard_id)["state"] in ("approved", "chosen"):
            return True
        return bool(self._all("SELECT 1 FROM meta WHERE k=?", ("approved:" + artboard_id,)))

    def record_verify(self, artboard_id: str, result: dict) -> dict:
        """Keep `result`, the outcome of a verify against the approved artboard `artboard_id` (delivered_artboard, diff, ok, at
        and the rest), as its latest one, and return it."""
        self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("verify:" + artboard_id, json.dumps(result)))
        return result

    def _checks(self, arts: list[dict]) -> dict:
        """Return the latest check of each artboard of `arts` that has one, by artboard id: the outcome kept by `record_verify`
        with what `record_check` keeps over it. A verify of this engine lists no differences, so the page finds them itself."""
        out = {}
        for a in arts:
            run = self.last_verify(a["id"]) or {}
            if one := run | self._fresh_check(a["id"], run.get("at")):
                out[a["id"]] = one
        return out

    def record_check(self, artboard_id: str, change: dict) -> dict:
        """Change what the person sees of the latest check of artboard `artboard_id` against its page, apart from the outcome that
        `record_verify` keeps, and return it. `change` with `running` (a time) only marks that a check started; with `answer`
        ("fix", "keep" or None) it sets what the person said of difference number `index` of `found.list`; anything else replaces
        it. Raise KeyError for an unknown artboard, Conflict when an answer is for another check than the one kept, whose `at` it
        must repeat, and ValueError for any other answer or for an `index` it does not have."""
        self._artboard(artboard_id)
        kept = self._fresh_check(artboard_id, None)
        if change.get("running") is not None:
            kept["running"] = change["running"]
        elif "answer" in change:
            if not kept.get("at") or kept["at"] != change.get("at"):
                raise Conflict("the page was checked again since")
            if change["answer"] not in (None, "fix", "keep"):
                raise ValueError("answer must be fix, keep or null")
            i, found = change.get("index"), (kept.get("found") or {}).get("list", [])
            if type(i) is not int or not 0 <= i < len(found):
                raise ValueError("no such difference")
            found[i]["answer"] = change["answer"]
        else:
            kept = change
        self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("check:" + artboard_id, json.dumps(kept)))
        return kept

    def set_source(self, artboard_id: str, source: dict) -> dict:
        """Keep `source`, how artboard `artboard_id` was frozen from a running page ({label, url, width, height, viewport_height,
        wait, click, before, state, clip, clip_seconds}), so it can be frozen again by its id alone, and return it."""
        self._artboard(artboard_id)
        self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("source:" + artboard_id, json.dumps(source)))
        return source

    def source(self, artboard_id: str) -> dict | None:
        """Return how artboard `artboard_id` was last frozen from a running page (see `set_source`), or None when it never was."""
        r = self._all("SELECT v FROM meta WHERE k=?", ("source:" + artboard_id,))
        return json.loads(r[0]["v"]) if r else None

    def last_verify(self, artboard_id: str) -> dict | None:
        """Return the latest verify kept for artboard `artboard_id` by `record_verify`, or None when there is none."""
        r = self._all("SELECT v FROM meta WHERE k=?", ("verify:" + artboard_id,))
        return json.loads(r[0]["v"]) if r else None

    def link(self, canvas_id: str, key: str, pairs: list[tuple[str, str]]) -> dict:
        """Replace the shared-component link `key` (one uppercase letter) with the given (artboard_id, selector) pairs."""
        if len(key) != 1 or not key.isupper():
            raise ValueError(key)
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            db.execute("DELETE FROM links WHERE canvas_id=? AND key=?", (canvas_id, key))
            db.executemany("INSERT INTO links VALUES (?,?,?,?)", [(canvas_id, key, a, s) for a, s in pairs])
            db.execute("COMMIT")
        finally:
            db.close()
        return {"key": key, "pairs": [{"artboard": a, "selector": s} for a, s in pairs]}

    def add_comment(self, canvas_id: str, artboard_id: str | None, anchor: dict, text: str, author: str,
                    held: bool = False, meta: dict | None = None, approve: list[tuple[str, str]] | None = None,
                    key: str | None = None) -> dict:
        """Add a top-level comment and return it: open (delivered to the chat inbox) or held (kept until release); `meta` records how it was made (for example via=context-menu for an explicit layer choice); `number` counts from 1 within the canvas; `approve` lists (artboard id, canvas id) of artboards approved in the same transaction; `key` names this sending, and the same one again changes nothing and returns the comment it made the first time; raise KeyError for an unknown canvas."""
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            if key and (was := db.execute("SELECT id FROM comments WHERE sent=?", (key,)).fetchone()):
                db.execute("ROLLBACK")
                return self.comment(was["id"])
            row = db.execute("SELECT next_number FROM canvases WHERE id=?", (canvas_id,)).fetchone()
            if row is None:
                db.execute("ROLLBACK")
                raise KeyError(canvas_id)
            n = row["next_number"]
            db.execute("UPDATE canvases SET next_number=? WHERE id=?", (n + 1, canvas_id))
            cur = db.execute("INSERT INTO comments (canvas_id, artboard_id, number, anchor, text, author, state, created_at, seq, meta, sent) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
                             (canvas_id, artboard_id, n, json.dumps(anchor, ensure_ascii=False), text, author, "held" if held else "open",
                              self.now(), _next_seq(db), json.dumps(meta or {}, ensure_ascii=False), key))
            for art in approve or []:
                db.execute("UPDATE artboards SET state='approved' WHERE id=? AND canvas_id=?", art)
                db.execute("DELETE FROM meta WHERE k=?", ("approved:" + art[0],))
            db.execute("COMMIT")
            cid = cur.lastrowid
        finally:
            db.close()
        return self.comment(cid)

    def ask(self, canvas_id: str, text: str, artboard_id: str | None = None, selector: str | None = None,
            edge: str | None = None, t: float = 0.5, node: str | None = None, wire: str | None = None,
            options: list[str] | None = None, suggest: int | None = None) -> dict:
        """Post a question from the agent and return it: a top-level comment by "agent" in state "asking", kept out of the chat inbox
        until a person answers it, which sends it to the chat with that answer. It is pinned on the element `selector` of artboard
        `artboard_id`, at `t` (0 to 1) along the arrow `edge` of a flow canvas, on the back-end node `node`, at `t` along the back-end
        wire `wire`, or, with none of these, on the canvas as a whole (anchor kind "question", listed in the questions panel only).
        `options` (up to 6, each up to 200 characters, blank ones dropped) are answers the person can pick with one click and
        `suggest` is the 1-based number of the option the agent recommends; both go into `meta`. Raise ValueError for a selector
        without an artboard or the reverse, or a `suggest` outside the options, and KeyError for an unknown canvas, artboard, edge,
        node or wire."""
        c = self.get_canvas(canvas_id)
        opts = [o.strip()[:200] for o in options or [] if o and o.strip()][:6]
        if suggest is not None and not 1 <= suggest <= len(opts):
            raise ValueError(f"suggest must name one of the {len(opts)} options")
        back = c.get("backend") or {"nodes": [], "wires": []}
        if node:
            if not any(n["id"] == node for n in back["nodes"]):
                raise KeyError(node)
            artboard_id, anchor = None, {"kind": "node", "node": node}
        elif wire:
            w = next((x for x in back["wires"] if x["id"] == wire), None)
            if w is None:
                raise KeyError(wire)
            artboard_id, anchor = None, {"kind": "wire", "wire": wire, "t": min(1.0, max(0.0, float(t))), "from": w["from"], "to": w["to"]}
        elif not edge and not artboard_id and not selector:
            anchor = {"kind": "question"}
        elif edge:
            e = next((x for x in c["edges"] if x["id"] == edge), None)
            if e is None:
                raise KeyError(edge)
            artboard_id, anchor = None, {"kind": "edge", "edge": edge, "t": min(1.0, max(0.0, float(t))), "from": e["from"], "to": e["to"]}
        elif artboard_id and selector:
            if not any(a["id"] == artboard_id for a in c["artboards"]):
                raise KeyError(artboard_id)
            anchor = {"selector": selector, "rel": {"x": 0.5, "y": 0.5}}
        else:
            raise ValueError("a question needs an artboard and a selector, or an edge")
        meta: dict = {"via": "agent"}
        if opts:
            meta["options"] = opts
            if suggest is not None:
                meta["suggest"] = suggest
        q = self.add_comment(canvas_id, artboard_id, anchor, text, "agent", meta=meta)
        self._write("UPDATE comments SET state='asking' WHERE id=?", (q["id"],))
        return self.comment(q["id"])

    def diverge(self, canvas_id: str, artboard_id: str, text: str) -> dict:
        """Post on artboard `artboard_id` of `canvas_id` the agent's question asking the person to accept or refuse an intended
        difference between the delivered page and the approved artboard, `text` being "<item>: <reason>", and return it: an `ask`
        on the artboard's body with the options Accept and Refuse and `meta.kind` "divergence". Raise ValueError when `text` has
        no "item: reason" form and KeyError for an unknown canvas or artboard."""
        if ":" not in text or not text.split(":", 1)[1].strip():
            raise ValueError('divergence text must read "<item>: <reason>"')
        q = self.ask(canvas_id, text, artboard_id, "body", options=["Accept", "Refuse"])
        self._write("UPDATE comments SET meta=? WHERE id=?", (json.dumps({**q["meta"], "kind": "divergence"}), q["id"]))
        return self.comment(q["id"])

    def comment(self, comment_id: int) -> dict:
        """Return the comment `comment_id` with the chat_id of its canvas; raise KeyError when missing."""
        r = self._one("SELECT c.*, v.chat_id FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE c.id=?", (comment_id,))
        return self._comment(r)

    def inbox(self, chat_id: str, since: int = 0) -> list[dict]:
        """Return the open top-level comments whose inbox sequence is > since from every canvas bound to `chat_id`, in sequence order, each with its artboard label, `thread` and `briefs` (see `briefs`: of its artboard, or of its page when it is on no stored artboard)."""
        self._expire_claims()
        rows = self._all(
            "SELECT c.*, v.chat_id, a.label artboard_label FROM comments c JOIN canvases v ON v.id=c.canvas_id "
            "LEFT JOIN artboards a ON a.id=c.artboard_id "
            "WHERE v.chat_id=? AND c.parent_id IS NULL AND c.state='open' AND c.seq>? ORDER BY c.seq", (chat_id, since))
        items = [self._comment(r) for r in rows]
        for it in items:
            it["thread"] = self._thread(it["id"])
            try:
                it["briefs"] = self.briefs("artboard", it["artboard_id"] or "")
            except KeyError:
                it["briefs"] = self.briefs("page", it["canvas_id"])
        return items

    def deliver(self, comment_ids: list[int]) -> list[str]:
        """Mark the open comments `comment_ids` as received by the agent now (first delivery only) and return the ids of the canvases that changed."""
        if not comment_ids:
            return []
        q = ",".join("?" * len(comment_ids))
        rows = self._all(f"SELECT DISTINCT canvas_id FROM comments WHERE id IN ({q}) AND delivered_at IS NULL", tuple(comment_ids))
        self._write(f"UPDATE comments SET delivered_at=? WHERE id IN ({q}) AND delivered_at IS NULL", (self.now(), *comment_ids))
        return [r["canvas_id"] for r in rows]

    def release(self, canvas_id: str, artboard_id: str | None = None) -> int:
        """Deliver held comments to the chat inbox at once and return how many were released: those on `artboard_id` of canvas
        `canvas_id` when given, else those of every canvas in the file of `canvas_id`."""
        if artboard_id:
            return len(self._reopen_ids("canvas_id=? AND artboard_id=? AND state='held'", (canvas_id, artboard_id)))
        return len(self._reopen_ids("canvas_id IN (SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?)) AND state='held'", (canvas_id,)))

    def releases(self, canvas_id: str) -> list[dict]:
        """Return the releases for development made on any canvas of the file of `canvas_id` outside the trash, oldest first, each
        {id, canvas_id, state, pages}: the comment that carries it, the canvas and state of that comment, and in `pages` the
        released artboards of each canvas as {canvas_id, artboards: [id]}. The latest one also has `total` and `done`, how many of
        its artboards still exist and how many of those are delivered, all of them once the agent resolved the release."""
        out = []
        for r in self._all("SELECT c.id, c.canvas_id, c.state, c.anchor FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE c.parent_id IS NULL AND v.deleted_at IS NULL "
                           "AND (v.id=? OR v.file_id=(SELECT file_id FROM canvases WHERE id=?)) AND c.anchor LIKE '%\"release\"%' ORDER BY c.id", (canvas_id, canvas_id)):
            anchor = json.loads(r["anchor"] or "{}")
            if anchor.get("kind") == "release":
                pages = anchor.get("pages") or [{"canvas_id": r["canvas_id"], "artboards": anchor.get("artboards") or []}]
                out.append({"id": r["id"], "canvas_id": r["canvas_id"], "state": r["state"],
                            "pages": [{"canvas_id": p["canvas_id"], "artboards": p["artboards"]} for p in pages]})
        if out:
            states = [s for p in out[-1]["pages"] for i, s in self._states(p["canvas_id"]).items() if i in p["artboards"]]
            ended = out[-1]["state"] in ("resolved", "answered", "delivered")
            out[-1].update(total=len(states), done=len(states) if ended else states.count("delivered"))
        return out

    def _states(self, canvas_id: str) -> dict[str, str]:
        """Return the state of each artboard of canvas `canvas_id` by its id; empty for an unknown canvas."""
        row = self._all("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if row and row[0]["flow_dir"]:
            return {s["id"]: s["state"] for s in (self._flow(canvas_id, row[0]["flow_dir"])[0] or {"screens": []})["screens"]}
        return {r["id"]: r["state"] for r in self._all("SELECT id, state FROM artboards WHERE canvas_id=?", (canvas_id,))}

    def handover_plan(self, canvas_id: str, scope: str) -> dict:
        """Return what a release for development of `scope` asked on canvas `canvas_id` covers: "approved", the approved artboards of
        the canvas; "page", every artboard of it; "file", every artboard of every canvas of its file outside the trash. The answer is
        {scope, total, approves, pages}, each page {canvas_id, title, artboards: [{id, label, state, approves}], skipped: [{id, label,
        why}]}, in the order of `ordered`. `approves` is true for an artboard not approved yet, and at the top counts them. `why`
        says what keeps an artboard out: "delivered" (it is, it is the copy a verify republished, or the agent finished its latest
        release and no person commented on it since), "developing" (in a release
        the agent did not end, or marked developing with no release), "generating", "archived", "rejected", "unchosen" (another
        version of its screen was chosen) or, only for "approved", "unapproved". Raise ValueError for another scope and KeyError
        for an unknown canvas."""
        if scope not in ("approved", "page", "file"):
            raise ValueError(f"scope must be approved, page or file: {scope}")
        file_id = self._one("SELECT file_id FROM canvases WHERE id=?", (canvas_id,))["file_id"]
        latest = {art: r for r in self.releases(canvas_id) for art in _named(r["pages"])}
        kept = {r["k"][len("approved:"):] for r in self._all("SELECT k FROM meta WHERE k LIKE 'approved:%'")}
        pages = []
        for cid in self.ordered(file_id) if scope == "file" else [canvas_id]:
            c = self.get_canvas(cid)
            decided = {a["id"] for a in c["artboards"] if a["state"] in ("approved", "chosen") or (a["state"] in ("developing", "delivered") and a["id"] in kept)}
            settled = {a.get("group") or a["id"] for a in c["artboards"] if a["id"] in decided}
            page: dict = {"canvas_id": cid, "title": c["title"], "artboards": [], "skipped": []}
            for a in c["artboards"]:
                ok, release = a["id"] in decided, latest.get((cid, a["id"]))
                finished = release and release["state"] in ("resolved", "answered", "delivered") and not any(
                    m["artboard_id"] == a["id"] and m["id"] > release["id"] and (m.get("meta") or {}).get("via") != "agent" for m in c["comments"])
                if a["state"] in ("delivered", "generating", "archived", "rejected"):
                    why = a["state"]
                elif finished or a["label"].endswith(" · Delivered"):
                    why = "delivered"
                elif (release and release["state"] not in ("resolved", "answered", "delivered", "failed")) or (a["state"] == "developing" and release is None):
                    why = "developing"
                elif not ok and (a.get("group") or a["id"]) in settled:
                    why = "unchosen"
                else:
                    why = "unapproved" if not ok and scope == "approved" else ""
                if why:
                    page["skipped"].append({"id": a["id"], "label": a["label"], "why": why})
                else:
                    page["artboards"].append({"id": a["id"], "label": a["label"], "state": a["state"], "approves": not ok})
            pages.append(page)
        arts = [a for p in pages for a in p["artboards"]]
        return {"scope": scope, "total": len(arts), "approves": sum(a["approves"] for a in arts), "pages": pages}

    def hand_over(self, canvas_id: str, scope: str, seen: list[dict], text: str, author: str) -> dict:
        """Release for development what `handover_plan` gives for `scope` on canvas `canvas_id` and return the one comment that tells
        the agent of that canvas. Every released artboard kept in the database and not approved yet becomes approved in the same
        transaction; a version of a flow folder keeps no state here, so it is released without it. The comment has `text`,
        `author`, no artboard and the anchor {kind: "release", scope, artboards, pages}: `artboards` the released ids of
        `canvas_id`, `pages` each canvas with released artboards as {canvas_id, title, artboards}. `seen`, the `pages` of the plan
        the person saw, must name exactly the artboards of the plan now: raise Conflict otherwise, ValueError when there is nothing
        to release or for another scope, and KeyError for an unknown canvas."""
        with self._handover:
            plan = self.handover_plan(canvas_id, scope)
            if _named(seen) != _named(plan["pages"]):
                raise Conflict("the artboards to release changed since the preview")
            if not plan["total"]:
                raise ValueError("there is no artboard to release")
            pages = [{"canvas_id": p["canvas_id"], "title": p["title"], "artboards": [a["id"] for a in p["artboards"]]} for p in plan["pages"] if p["artboards"]]
            here = next((p["artboards"] for p in pages if p["canvas_id"] == canvas_id), [])
            new = [(a["id"], p["canvas_id"]) for p in plan["pages"] for a in p["artboards"] if a["approves"]]
            return self.add_comment(canvas_id, None, {"kind": "release", "scope": scope, "artboards": here, "pages": pages}, text, author,
                                    meta={"via": "release"}, approve=new)

    def siblings(self, canvas_id: str) -> list[str]:
        """Return the ids of the canvases in the file of canvas `canvas_id`, itself included."""
        return [r["id"] for r in self._all("SELECT id FROM canvases WHERE file_id=(SELECT file_id FROM canvases WHERE id=?) OR id=?", (canvas_id, canvas_id))]

    def answer(self, comment_id: int, text: str, author: str, key: str | None = None) -> dict:
        """Add a reply from a person to the top-level comment `comment_id` and send the comment back to the chat inbox with its whole thread (a held comment stays held); return the reply; `key` names this sending, and the same one again changes nothing and returns the reply it made the first time; raise ValueError when `comment_id` is itself a reply."""
        parent = self.comment(comment_id)
        if parent["parent_id"] is not None:
            raise ValueError(f"comment {comment_id} is a reply; answer comment {parent['parent_id']}")
        if key and (was := self._all("SELECT id FROM comments WHERE sent=?", (key,))):
            return self.comment(was[0]["id"])
        cur = self._write("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, state, created_at, sent) "
                          "VALUES (?,?,?,?,'{}',?,?,'reply',?,?)",
                          (parent["canvas_id"], parent["artboard_id"], comment_id, parent["number"], text, author, self.now(), key))
        if parent["state"] != "held":
            self._reopen("id=?", (comment_id,))
        return self.comment(cur.lastrowid)

    def claim(self, comment_id: int, chat_id: str) -> dict:
        """Claim the open top-level comment `comment_id` for `chat_id` and return it; raise Conflict when it is not open or its canvas belongs to another chat."""
        self.comment(comment_id)
        cur = self._write("UPDATE comments SET state='claimed', claimed_by=?, claimed_at=? WHERE id=? AND parent_id IS NULL AND state IN ('open','doing') "
                          "AND canvas_id IN (SELECT id FROM canvases WHERE chat_id=?)", (chat_id, self.now(), comment_id, chat_id))
        if cur.rowcount != 1:
            raise Conflict(f"comment {comment_id} is not open for chat {chat_id}")
        out = self.comment(comment_id)
        out["thread"] = self._thread(comment_id)
        return out

    def _thread(self, comment_id: int) -> list[dict]:
        """Return the replies under comment `comment_id`, oldest first, as {author, text, files}."""
        return [{"author": t["author"], "text": t["text"], "files": json.loads(t["files"] or "[]")}
                for t in self._all("SELECT author, text, files FROM comments WHERE parent_id=? ORDER BY id", (comment_id,))]

    def reply(self, comment_id: int, text: str, files: list[str]) -> dict:
        """Add an agent reply listing the touched `files` under the top-level comment `comment_id` and return the reply; raise ValueError when `comment_id` is itself a reply."""
        parent = self.comment(comment_id)
        if parent["parent_id"] is not None:
            raise ValueError(f"comment {comment_id} is a reply; reply to comment {parent['parent_id']}")
        cur = self._write("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, created_at) "
                          "VALUES (?,?,?,?,'{}',?,'agent',?,'reply',?)",
                          (parent["canvas_id"], parent["artboard_id"], comment_id, parent["number"], text,
                           json.dumps(files, ensure_ascii=False), self.now()))
        return self.comment(cur.lastrowid)

    def set_comment_state(self, comment_id: int, state: str, text: str = "") -> dict:
        """Put the top-level comment `comment_id` in `state` and return it, after posting `text` as an agent reply when it is not
        empty: "doing" while the agent works on it, "delivered" once its artboard has a delivery proof (see `delivery_proof`),
        "review" when it waits for the person to check it. The state stays until it changes again, the agent reopens it or the
        person replies. Raise ValueError for another state, a reply, or "delivered" without proof (a comment with no artboard
        never has one), and KeyError for an unknown comment."""
        c = self.comment(comment_id)
        if state not in ("doing", "delivered", "review") or c["parent_id"] is not None:
            raise ValueError(f"comment {comment_id}: state must be doing, delivered or review")
        if state == "delivered":
            self._require_delivery(c["artboard_id"], f"comment {comment_id}")
        if text:
            self.reply(comment_id, text, [])
        self._write("UPDATE comments SET state=? WHERE id=?", (state, comment_id))
        return self.comment(comment_id)

    def reopen_comment(self, comment_id: int, text: str = "") -> dict:
        """Send the resolved, answered, failed, delivered or review top-level comment `comment_id` back to open in its chat's inbox, after posting
        `text` as an agent reply when it is not empty, and return it. Raise ValueError for a reply or a comment that is not
        closed and KeyError for an unknown comment."""
        c = self.comment(comment_id)
        if c["parent_id"] is not None or c["state"] not in ("resolved", "answered", "failed", "delivered", "review"):
            raise ValueError(f"comment {comment_id} is not a closed comment")
        if text:
            self.reply(comment_id, text, [])
        self._reopen("id=?", (comment_id,))
        return self.comment(comment_id)

    def resolve(self, comment_id: int, answered: bool = False) -> dict:
        """Close comment `comment_id` and return it, in state "answered" when `answered` is true and "resolved" otherwise; the canvas
        shows an answered comment with its own pin."""
        self._write("UPDATE comments SET state=? WHERE id=?", ("answered" if answered else "resolved", comment_id))
        return self.comment(comment_id)

    def delete(self, comment_id: int) -> dict:
        """Delete the top-level comment `comment_id` with all its replies and return {"id", "canvas_id"}; raise KeyError when there is
        no such comment and ValueError when `comment_id` is a reply."""
        c = self.comment(comment_id)
        if c["parent_id"] is not None:
            raise ValueError(f"comment {comment_id} is a reply; delete comment {c['parent_id']}")
        self._write("DELETE FROM comments WHERE id=? OR parent_id=?", (comment_id, comment_id))
        return {"id": comment_id, "canvas_id": c["canvas_id"]}

    def fail(self, comment_id: int, reason: str) -> dict:
        """Mark comment `comment_id` as failed with `reason` and return it."""
        self._write("UPDATE comments SET state='failed', reason=? WHERE id=?", (reason, comment_id))
        return self.comment(comment_id)

    def set_status(self, canvas_id: str, text: str, artboards: list[str], ttl: int = 120) -> dict:
        """Show `text` as the agent's live status on the canvas for `ttl` seconds, highlighting `artboards`; text='' clears it."""
        self._write("UPDATE canvases SET status_text=?, status_artboards=?, status_until=? WHERE id=?",
                    (text, json.dumps(artboards), self.now() + ttl if text else 0, canvas_id))
        return {"text": text, "artboards": artboards if text else []}

    def adopt(self, canvas_id: str, chat_id: str, chat_label: str) -> dict:
        """Bind canvas `canvas_id` to another chat, which then receives its pending and in-progress comments; return the canvas summary."""
        self._one("SELECT id FROM canvases WHERE id=?", (canvas_id,))
        self._write("UPDATE canvases SET chat_id=?, chat_label=? WHERE id=?", (chat_id, chat_label, canvas_id))
        self._reopen("canvas_id=? AND state IN ('open', 'claimed')", (canvas_id,))
        return {"id": canvas_id, "chat_id": chat_id, "chat_label": chat_label}

    def _cover(self, canvas_id: str, flow_dir: str | None) -> dict | None:
        """Return {src, width, height, rev} of the first artboard of canvas `canvas_id` (the first of its flow folder, or its first
        published artboard), or None when it has none that can be shown; `rev` changes whenever that artboard does (its revision,
        or the modification time of its flow file), so a picture of it can be cached under it."""
        if flow_dir:
            try:
                fl = flow.load(flow_dir)
            except ValueError:
                return None
            s = next(iter(fl["screens"]), None)
            if not s:
                return None
            try:
                rev = str(int(os.path.getmtime(os.path.join(flow_dir, s["path"])) * 1000))
            except OSError:
                rev = ""
            return {"src": f"/f/{canvas_id}/{s['path']}", "width": s["width"], "height": s["height"], "rev": rev}
        rows = self._all("SELECT id, width, height, rev FROM artboards WHERE canvas_id=? AND state!='generating' ORDER BY pos LIMIT 1", (canvas_id,))
        return {"src": f"/a/{rows[0]['id']}", "width": rows[0]["width"], "height": rows[0]["height"], "rev": str(rows[0]["rev"])} if rows else None

    def list_files(self, q: str = "", trash: bool = False) -> list[dict]:
        """Return the files, most recently changed first, as {id, title, chat_id, folder_id, status, chat_label, canvases, first_canvas, open,
        asking, updated_at, cover}: `folder_id` is the folder holding the file (None for Drafts), `status` its situation (see
        `set_file_status`, "" when none was set), `canvases` counts those outside the trash and `first_canvas` is the first of them (see `ordered`); `open` counts the comments waiting for the agent and `asking` the agent's questions waiting for a person,
        `updated_at` is the latest change to the file, its screens or its comments, and `cover` is the first screen of its first canvas (see `ordered`)
        ({src, width, height, rev}, or None). With `q`, only files whose title, a canvas title, a screen label or a comment text contains `q`
        (case ignored) are returned. Files in the trash are left out; with `trash`, only they are returned, each with the `deleted_at`
        time it went there (None for the others). Files in the trash for more than 14 days are first deleted for good."""
        self._expire_claims()
        self.purge_expired()
        where, args = "WHERE f.deleted_at IS " + ("NOT NULL" if trash else "NULL"), ()
        if q.strip():
            like = "%" + q.strip().lower().replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%"
            e = "ESCAPE '\\'"
            where += (f" AND (lower(f.title) LIKE ? {e} OR EXISTS (SELECT 1 FROM canvases v WHERE v.file_id=f.id AND (lower(v.title) LIKE ? {e} "
                     f"OR EXISTS (SELECT 1 FROM artboards a WHERE a.canvas_id=v.id AND lower(a.label) LIKE ? {e}) "
                     f"OR EXISTS (SELECT 1 FROM comments c WHERE c.canvas_id=v.id AND lower(c.text) LIKE ? {e}))))")
            args = (like,) * 4
        rows = self._all(
            "SELECT f.id, f.title, f.chat_id, f.folder_id, f.deleted_at, COALESCE(f.status, '') status, "
            "(SELECT chat_label FROM canvases v WHERE v.file_id=f.id ORDER BY v.created_at DESC LIMIT 1) chat_label, "
            "(SELECT COUNT(*) FROM canvases v WHERE v.file_id=f.id AND v.deleted_at IS NULL) canvases, "
            "(SELECT COUNT(*) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id AND c.parent_id IS NULL AND c.state='open') open, "
            "(SELECT COUNT(*) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id AND c.parent_id IS NULL AND c.state='asking') asking, "
            "MAX(f.created_at, COALESCE((SELECT MAX(v.created_at) FROM canvases v WHERE v.file_id=f.id), 0), "
            "COALESCE((SELECT MAX(a.updated_at) FROM artboards a JOIN canvases v ON v.id=a.canvas_id WHERE v.file_id=f.id), 0), "
            "COALESCE((SELECT MAX(c.created_at) FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE v.file_id=f.id), 0)) updated_at "
            f"FROM files f {where} ORDER BY updated_at DESC", args)
        out = []
        for r in rows:
            order = self.ordered(r["id"])
            first = self._all("SELECT id, flow_dir FROM canvases WHERE id=?", (order[0],)) if order else []
            d = dict(r)
            d["first_canvas"] = first[0]["id"] if first else None
            d["cover"] = self._cover(first[0]["id"], first[0]["flow_dir"]) if first else None
            out.append(d)
        return out

    def set_avatar(self, chat_id: str, avatar: str) -> dict:
        """Set the picture of agent `chat_id` on the canvas and return {chat_id, avatar}: a text of 1 to 16 characters without < or >
        that does not start with "data:" (a letter or an emoji), a base64 data:image URI of an SVG, PNG, JPEG, WebP or GIF of at
        most 128 KB, or "" to go back to the initials of its label; raise ValueError for anything else."""
        a = avatar.strip()
        img = bool(AVATAR_IMG.fullmatch(a))
        if a and not (len(a) <= 131072 if img else len(a) <= 16 and not a.startswith("data:") and "<" not in a and ">" not in a):
            raise ValueError("avatar must be a letter or emoji (up to 16 characters) or a base64 data:image URI of an svg, png, jpeg, webp or gif up to 128 KB")
        if a:
            self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("avatar:" + chat_id, a))
        else:
            self._write("DELETE FROM meta WHERE k=?", ("avatar:" + chat_id,))
        return {"chat_id": chat_id, "avatar": a}

    def notes(self, canvas_id: str) -> list[dict]:
        """Return the notes the agent left on canvas `canvas_id`, oldest first, as {id, artboard_id, text, at}; raise KeyError for
        an unknown canvas."""
        self._one("SELECT id FROM canvases WHERE id=?", (canvas_id,))
        r = self._all("SELECT v FROM meta WHERE k=?", ("notes:" + canvas_id,))
        return json.loads(r[0]["v"]) if r else []

    def note(self, canvas_id: str, text: str = "", artboard_id: str = "", drop: int | None = None) -> list[dict]:
        """Leave the agent a note on canvas `canvas_id` (about artboard `artboard_id` when given), or remove note `drop` when given,
        and return the notes as `notes` does. A note holds 1 to 2000 characters and never reaches the person's inbox or the page.
        Raise KeyError for an unknown canvas and ValueError for an empty or longer text."""
        out = self.notes(canvas_id)
        if drop is not None:
            out = [n for n in out if n["id"] != drop]
        else:
            t = text.strip()
            if not 0 < len(t) <= 2000:
                raise ValueError("a note holds 1 to 2000 characters")
            out.append({"id": max([n["id"] for n in out], default=0) + 1, "artboard_id": artboard_id, "text": t, "at": self.now()})
        self._write("INSERT OR REPLACE INTO meta VALUES (?, ?)", ("notes:" + canvas_id, json.dumps(out)))
        return out

    def avatar(self, chat_id: str) -> str:
        """Return the picture of agent `chat_id` set with `set_avatar`, or "" when it has none."""
        r = self._all("SELECT v FROM meta WHERE k=?", ("avatar:" + chat_id,))
        return r[0]["v"] if r else ""

    def agents(self) -> list[dict]:
        """Return the agents, one per chat that owns a file, as {chat_id, label, active, status, files, questions, pending, updated_at}:
        `label` is the newest non-empty chat label of its canvases, else the title of its newest file; `active` is true while one
        of its canvases shows a live status, one of its comments is claimed, or one of its files changed in the last 120 seconds;
        `status` is the newest live status text, or ""; `files` holds its 8 most recently changed files as {id, title,
        first_canvas}; `questions` its questions waiting for a person, oldest first, as {id, text, canvas_id, artboard_id}; `pending` its first 20
        comments still waiting for it (open or claimed), oldest first, as {id, text, canvas_id, artboard_id, state}.
        Agents with questions come first, then those with pending comments, then active ones, then the most recently changed; at most 30 are returned."""
        t = self.now()
        out: dict[str, dict] = {}
        for f in self.list_files(""):
            chat = f["chat_id"] or ""
            if not chat:
                continue
            a = out.get(chat)
            if a is None:
                live = self._all("SELECT v.status_text FROM canvases v JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND v.status_until > ? "
                                 "ORDER BY v.status_until DESC LIMIT 1", (chat, t))
                claimed = self._all("SELECT COUNT(*) n FROM comments c JOIN canvases v ON v.id=c.canvas_id JOIN files f ON f.id=v.file_id "
                                    "WHERE f.chat_id=? AND c.state='claimed'", (chat,))[0]["n"]
                questions = [dict(r) for r in self._all(
                    "SELECT c.id, c.text, c.canvas_id, c.artboard_id FROM comments c JOIN canvases v ON v.id=c.canvas_id "
                    "JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND f.deleted_at IS NULL AND v.deleted_at IS NULL AND c.parent_id IS NULL AND c.state='asking' ORDER BY c.created_at", (chat,))]
                pending = [dict(r) for r in self._all(
                    "SELECT c.id, c.text, c.canvas_id, c.artboard_id, c.state FROM comments c JOIN canvases v ON v.id=c.canvas_id "
                    "JOIN files f ON f.id=v.file_id WHERE f.chat_id=? AND f.deleted_at IS NULL AND v.deleted_at IS NULL AND c.parent_id IS NULL AND c.state IN ('open','claimed') "
                    "ORDER BY c.created_at LIMIT 20", (chat,))]
                a = out[chat] = {"chat_id": chat, "label": "", "active": bool(live) or claimed > 0 or t - f["updated_at"] < 120,
                                 "status": live[0]["status_text"] if live else "", "files": [], "questions": questions, "pending": pending,
                                 "updated_at": f["updated_at"]}
            label = (f["chat_label"] or "").strip()
            if not a["label"] and label:
                a["label"] = label
            if len(a["files"]) < 8:
                a["files"].append({"id": f["id"], "title": f["title"], "first_canvas": f["first_canvas"]})
        for a in out.values():
            a["label"] = a["label"] or a["files"][0]["title"]
        return sorted(out.values(), key=lambda a: (not a["questions"], not a["pending"], not a["active"], -a["updated_at"]))[:30]

    def get_file(self, file_id: str) -> dict:
        """Return the file `file_id` as {id, title, chat_id, canvases}, each canvas outside the trash as {id, title, chat_label, flow,
        open, working, review, asking} in the order of `ordered`: `open` counts the comments waiting for the agent, `working`
        those the agent holds now or marked doing, `review` those ready for the person to review and `asking` the agent's
        questions waiting for the person; raise KeyError for an unknown file."""
        self._expire_claims()
        f = dict(self._one("SELECT id, title, chat_id FROM files WHERE id=?", (file_id,)))
        rows = {r["id"]: r for r in self._all(
            "SELECT v.id, v.title, v.chat_label, v.flow_dir IS NOT NULL flow, "
            "(SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='open') open, "
            "(SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state IN ('claimed','doing')) working, "
            "(SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='review') review, "
            "(SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='asking') asking "
            "FROM canvases v WHERE v.file_id=? AND v.deleted_at IS NULL", (file_id,))}
        f["canvases"] = [dict(rows[i], flow=bool(rows[i]["flow"])) for i in self.ordered(file_id)]
        return f

    def ordered(self, file_id: str) -> list[str]:
        """Return the ids of the canvases of file `file_id` outside the trash, in the order the file shows them: by the position set
        with `move_canvas` once any canvas of the file has one (canvases without one after, oldest first), else by title in natural
        order, case ignored, with runs of digits compared as numbers ("2 · Plans" before "10 · Billing"), then oldest first."""
        rows = self._all("SELECT id, title, pos, created_at FROM canvases WHERE file_id=? AND deleted_at IS NULL", (file_id,))
        if any(r["pos"] is not None for r in rows):
            key = lambda r: (r["pos"] is None, r["pos"] or 0, r["created_at"])
        else:
            key = lambda r: ([(0, int(t), "") if t.isdigit() else (1, 0, t) for t in re.split(r"(\d+)", (r["title"] or "").lower()) if t], r["created_at"])
        return [r["id"] for r in sorted(rows, key=key)]

    def rename_canvas(self, canvas_id: str, title: str) -> dict:
        """Set the title of canvas `canvas_id` to `title` (stripped, at most 200 characters), written as the `title` of flow.json for
        a flow canvas, and return {id, title}; raise ValueError for an empty title and KeyError for an unknown canvas."""
        title = title.strip()[:200]
        if not title:
            raise ValueError("title is empty")
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if c["flow_dir"]:
            flow.retitle(c["flow_dir"], title)
        self._write("UPDATE canvases SET title=? WHERE id=?", (title, canvas_id))
        return {"id": canvas_id, "title": title}

    def move_canvas(self, canvas_id: str, file: str = "", position: int | None = None) -> dict:
        """Move canvas `canvas_id` into the file whose id is `file` (when given) and to place `position` (1 for the first, past the
        end for the last; when given) among the canvases of its file, which then keep the order of `ordered` from there on; a canvas
        moved to another file without a position goes last. Return {id, file_id, position}; raise KeyError for an unknown canvas or
        file and ValueError for a file in the trash."""
        c = self._one("SELECT file_id FROM canvases WHERE id=?", (canvas_id,))
        fid = c["file_id"]
        if file and file != fid:
            if self._one("SELECT deleted_at FROM files WHERE id=?", (file,))["deleted_at"] is not None:
                raise ValueError(f"file {file} is in the trash")
            fid = file
            self._write("UPDATE canvases SET file_id=?, pos=NULL WHERE id=?", (fid, canvas_id))
            if position is None:
                position = len(self.ordered(fid))
        if position is not None:
            ids = [i for i in self.ordered(fid) if i != canvas_id]
            ids.insert(max(0, min(len(ids), position - 1)), canvas_id)
            db = self._db()
            try:
                db.execute("BEGIN IMMEDIATE")
                db.executemany("UPDATE canvases SET pos=? WHERE id=?", [(i, cid) for i, cid in enumerate(ids)])
                db.execute("COMMIT")
            finally:
                db.close()
        return {"id": canvas_id, "file_id": fid, "position": self.ordered(fid).index(canvas_id) + 1}

    def trash_canvas(self, canvas_id: str) -> dict:
        """Move canvas `canvas_id` to the trash: it leaves its file's list and the agent list, stays reachable by address, and is
        deleted for good by `purge_expired` 14 days later. Return {id, deleted_at}; raise KeyError for an unknown canvas. A canvas
        already in the trash keeps its first `deleted_at`."""
        self._write("UPDATE canvases SET deleted_at=COALESCE(deleted_at, ?) WHERE id=?", (self.now(), canvas_id))
        return dict(self._one("SELECT id, deleted_at FROM canvases WHERE id=?", (canvas_id,)))

    def restore_canvas(self, canvas_id: str) -> dict:
        """Take canvas `canvas_id` out of the trash and return {id}; raise KeyError for an unknown canvas."""
        if self._write("UPDATE canvases SET deleted_at=NULL WHERE id=?", (canvas_id,)).rowcount != 1:
            raise KeyError(canvas_id)
        return {"id": canvas_id}

    def purge_canvas(self, canvas_id: str) -> dict:
        """Delete canvas `canvas_id` for good, with its screens, links and comments, and return {id}; raise KeyError for an unknown
        canvas and ValueError for a canvas that is not in the trash."""
        if self._one("SELECT deleted_at FROM canvases WHERE id=?", (canvas_id,))["deleted_at"] is None:
            raise ValueError(f"canvas {canvas_id} is not in the trash")
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            for t in ("comments", "links", "artboards"):
                db.execute(f"DELETE FROM {t} WHERE canvas_id=?", (canvas_id,))
            db.execute("DELETE FROM canvases WHERE id=?", (canvas_id,))
            db.execute("COMMIT")
        finally:
            db.close()
        return {"id": canvas_id}

    def trashed_canvases(self) -> list[dict]:
        """Return the canvases in the trash whose file is not, most recently trashed first, as {id, title, file_id, file_title,
        deleted_at}."""
        return [dict(r) for r in self._all(
            "SELECT v.id, v.title, v.file_id, f.title file_title, v.deleted_at FROM canvases v JOIN files f ON f.id=v.file_id "
            "WHERE v.deleted_at IS NOT NULL AND f.deleted_at IS NULL ORDER BY v.deleted_at DESC")]

    def trash_file(self, file_id: str) -> dict:
        """Move file `file_id` to the trash: it leaves the file list, the agent list and the choice of `file_for`, keeps its canvases
        reachable by address, and is deleted for good by `purge_expired` 14 days later. Return {id, deleted_at}; raise KeyError for an
        unknown file. A file already in the trash keeps its first `deleted_at`."""
        self._write("UPDATE files SET deleted_at=COALESCE(deleted_at, ?) WHERE id=?", (self.now(), file_id))
        return dict(self._one("SELECT id, deleted_at FROM files WHERE id=?", (file_id,)))

    def restore_file(self, file_id: str) -> dict:
        """Take file `file_id` out of the trash and return {id}; raise KeyError for an unknown file."""
        if self._write("UPDATE files SET deleted_at=NULL WHERE id=?", (file_id,)).rowcount != 1:
            raise KeyError(file_id)
        return {"id": file_id}

    def purge_file(self, file_id: str) -> dict:
        """Delete file `file_id` for good, with its canvases, screens, links and comments, and return {id}; raise KeyError for an
        unknown file and ValueError for a file that is not in the trash."""
        if self._one("SELECT deleted_at FROM files WHERE id=?", (file_id,))["deleted_at"] is None:
            raise ValueError(f"file {file_id} is not in the trash")
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            for t in ("comments", "links", "artboards"):
                db.execute(f"DELETE FROM {t} WHERE canvas_id IN (SELECT id FROM canvases WHERE file_id=?)", (file_id,))
            db.execute("DELETE FROM canvases WHERE file_id=?", (file_id,))
            db.execute("DELETE FROM files WHERE id=?", (file_id,))
            db.execute("COMMIT")
        finally:
            db.close()
        return {"id": file_id}

    def purge_expired(self) -> None:
        """Delete for good, through `purge_file` and `purge_canvas`, every file and canvas in the trash for more than TRASH_TTL
        seconds (14 days)."""
        for r in self._all("SELECT id FROM files WHERE deleted_at < ?", (self.now() - TRASH_TTL,)):
            self.purge_file(r["id"])
        for r in self._all("SELECT id FROM canvases WHERE deleted_at < ?", (self.now() - TRASH_TTL,)):
            self.purge_canvas(r["id"])

    def list_folders(self) -> list[dict]:
        """Return the folders as {id, name}, by name (case ignored)."""
        return [dict(r) for r in self._all("SELECT id, name FROM folders ORDER BY lower(name), created_at")]

    def create_folder(self, name: str) -> dict:
        """Create a folder named `name` (stripped, at most 120 characters) and return {id, name}; raise ValueError for an empty name."""
        name = name.strip()[:120]
        if not name:
            raise ValueError("name is empty")
        fid = _id()
        self._write("INSERT INTO folders (id, name, created_at) VALUES (?,?,?)", (fid, name, self.now()))
        return {"id": fid, "name": name}

    def rename_folder(self, folder_id: str, name: str) -> dict:
        """Name folder `folder_id` `name` (stripped, at most 120 characters) and return {id, name}; raise ValueError for an empty
        name and KeyError for an unknown folder."""
        name = name.strip()[:120]
        if not name:
            raise ValueError("name is empty")
        if self._write("UPDATE folders SET name=? WHERE id=?", (name, folder_id)).rowcount != 1:
            raise KeyError(folder_id)
        return {"id": folder_id, "name": name}

    def delete_folder(self, folder_id: str) -> dict:
        """Delete folder `folder_id`, sending its files back to Drafts, and return {id}; raise KeyError for an unknown folder."""
        if self._write("DELETE FROM folders WHERE id=?", (folder_id,)).rowcount != 1:
            raise KeyError(folder_id)
        self._write("UPDATE files SET folder_id=NULL WHERE folder_id=?", (folder_id,))
        return {"id": folder_id}

    def file_to_folder(self, file_id: str, name: str) -> str | None:
        """Put file `file_id`, when it is in Drafts and `name` is not empty, in the folder named `name` (case ignored), created when
        missing, so an agent can file what it creates; return the folder id the file is in afterwards (None for Drafts). A file
        already in a folder stays there. Raise KeyError for an unknown file."""
        cur = self._one("SELECT folder_id FROM files WHERE id=?", (file_id,))["folder_id"]
        name = name.strip()[:120]
        if cur or not name:
            return cur
        rows = self._all("SELECT id FROM folders WHERE lower(name)=lower(?) ORDER BY created_at LIMIT 1", (name,))
        folder = rows[0]["id"] if rows else self.create_folder(name)["id"]
        self._write("UPDATE files SET folder_id=? WHERE id=?", (folder, file_id))
        return folder

    def move_file(self, file_id: str, folder_id: str | None) -> dict:
        """Put file `file_id` in folder `folder_id`, or in Drafts when it is empty or None, and return {id, folder_id}; raise KeyError
        for an unknown file or folder."""
        folder_id = folder_id or None
        if folder_id is not None:
            self._one("SELECT id FROM folders WHERE id=?", (folder_id,))
        if self._write("UPDATE files SET folder_id=? WHERE id=?", (folder_id, file_id)).rowcount != 1:
            raise KeyError(file_id)
        return {"id": file_id, "folder_id": folder_id}

    def briefs(self, kind: str, item_id: str) -> dict:
        """Return the briefs of the `kind` item `item_id` and of the items that hold it: {artboard, page, file} for an artboard,
        {page, file} for a page (canvas), {file} for a file; a missing brief is "". Raise ValueError for another kind and KeyError
        for an unknown item."""
        if kind == "artboard":
            r = self._one("SELECT a.brief artboard, c.brief page, f.brief file FROM artboards a LEFT JOIN canvases c ON c.id=a.canvas_id "
                          "LEFT JOIN files f ON f.id=c.file_id WHERE a.id=?", (item_id,))
        elif kind == "page":
            r = self._one("SELECT c.brief page, f.brief file FROM canvases c LEFT JOIN files f ON f.id=c.file_id WHERE c.id=?", (item_id,))
        elif kind == "file":
            r = self._one("SELECT brief file FROM files WHERE id=?", (item_id,))
        else:
            raise ValueError("kind must be file, page or artboard")
        return {k: r[k] or "" for k in r.keys()}

    def set_brief(self, kind: str, item_id: str, text: str) -> dict:
        """Replace the brief of the `kind` item `item_id` (file, page or artboard) with `text`, the goal, the person's tastes and
        what matters in about 800 characters or fewer, and return its briefs as `briefs` does, with `warning` when `text` is longer
        than 800 characters (it is kept all the same). Raise ValueError for another kind and
        KeyError for an unknown item."""
        table = {"file": "files", "page": "canvases", "artboard": "artboards"}.get(kind)
        if not table:
            raise ValueError("kind must be file, page or artboard")
        if self._write(f"UPDATE {table} SET brief=? WHERE id=?", (text, item_id)).rowcount != 1:
            raise KeyError(item_id)
        out = self.briefs(kind, item_id)
        if len(text) > 800:
            out["warning"] = "brief is over 800 characters; keep it about 800"
        return out

    def set_file_status(self, file_id: str, status: str) -> dict:
        """Set the situation of file `file_id` to `status`, one of doing, abandoned, rejected, approved and delivered, or "" to
        clear it, and return {id, status}; raise ValueError for any other value and KeyError for an unknown file."""
        if status not in ("", "doing", "abandoned", "rejected", "approved", "delivered"):
            raise ValueError("status must be doing, abandoned, rejected, approved, delivered or empty")
        if self._write("UPDATE files SET status=? WHERE id=?", (status, file_id)).rowcount != 1:
            raise KeyError(file_id)
        return {"id": file_id, "status": status}

    def rename_file(self, file_id: str, title: str) -> dict:
        """Set the title of file `file_id` to `title` (stripped, at most 200 characters) and return {id, title}; raise ValueError for an
        empty title and KeyError for an unknown file."""
        title = title.strip()[:200]
        if not title:
            raise ValueError("title is empty")
        if self._write("UPDATE files SET title=? WHERE id=?", (title, file_id)).rowcount != 1:
            raise KeyError(file_id)
        return {"id": file_id, "title": title}

    def export_file(self, file_id: str) -> tuple[str, bytes]:
        """Return (title, bytes) of file `file_id` packed as .anyc (see anyc.pack): its canvases, their artboards with HTML, links and
        comments with replies; a canvas bound to a flow folder carries the folder path and not its screens; raise KeyError for an
        unknown file."""
        f = self._one("SELECT id, title FROM files WHERE id=?", (file_id,))
        canvases = [dict(r) for r in self._all("SELECT id, title, chat_label, created_at, flow_dir, next_number FROM canvases WHERE file_id=? ORDER BY created_at", (file_id,))]
        ids = tuple(c["id"] for c in canvases)
        q = ",".join("?" * len(ids)) or "''"
        artboards = [dict(r) for r in self._all(f"SELECT id, canvas_id, label, state, rev, width, height, pos, x, y, updated_at, html FROM artboards WHERE canvas_id IN ({q})", ids)]
        links = [dict(r) for r in self._all(f"SELECT canvas_id, key, artboard_id, selector FROM links WHERE canvas_id IN ({q}) ORDER BY rowid", ids)]
        comments = [dict(r) for r in self._all("SELECT id, canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, reason, created_at, meta "
                                               f"FROM comments WHERE canvas_id IN ({q}) ORDER BY id", ids)]
        meta = {"title": f["title"], "exported_at": str(self.now()), "app": "anyfeedback"}
        return f["title"], anyc.pack(meta, canvases, artboards, links, comments)

    def import_file(self, data: bytes, chat_id: str = "", title: str = "") -> dict:
        """Load the .anyc bytes `data` (see anyc.unpack) as a new file with new canvas, artboard and comment ids, bound to `chat_id`
        ("" for none), titled `title` or the title stored in the file, and return {id, title, canvases}; comments claimed when the file
        was saved come back open; raise ValueError when `data` is not a valid .anyc file."""
        d = anyc.unpack(data)
        fid = _id()
        title = (title or d["meta"].get("title") or "Imported").strip()[:200]
        cmap = {c["id"]: _id() for c in d["canvases"]}
        amap = {a["id"]: _id() for a in d["artboards"]}
        mmap: dict[int, int] = {}
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            db.execute("INSERT INTO files (id, title, chat_id, created_at) VALUES (?,?,?,?)", (fid, title, chat_id, self.now()))
            for c in d["canvases"]:
                db.execute("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, flow_dir, next_number, file_id) VALUES (?,?,?,?,?,?,?,?)",
                           (cmap[c["id"]], c["title"], chat_id, c["chat_label"] or "", c["created_at"] or self.now(), c["flow_dir"], c["next_number"] or 1, fid))
            for a in d["artboards"]:
                if a["canvas_id"] in cmap:
                    db.execute("INSERT INTO artboards (id, canvas_id, label, html, state, rev, width, height, pos, updated_at, x, y) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
                               (amap[a["id"]], cmap[a["canvas_id"]], a["label"], a["html"], a["state"], a["rev"] or 1, a["width"], a["height"], a["pos"],
                                a["updated_at"] or self.now(), a["x"], a["y"]))
            for k in d["links"]:
                if k["canvas_id"] in cmap:
                    db.execute("INSERT INTO links VALUES (?,?,?,?)", (cmap[k["canvas_id"]], k["key"], amap.get(k["artboard_id"], k["artboard_id"]), k["selector"]))
            for c in d["comments"]:
                if c["canvas_id"] not in cmap or (c["parent_id"] is not None and c["parent_id"] not in mmap):
                    continue
                cur = db.execute("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, files, state, reason, created_at, seq, meta) "
                                 "VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)",
                                 (cmap[c["canvas_id"]], amap.get(c["artboard_id"], c["artboard_id"]), mmap.get(c["parent_id"]), c["number"], c["anchor"] or "{}",
                                  c["text"], c["author"], c["files"] or "[]", "open" if c["state"] == "claimed" else c["state"], c["reason"],
                                  c["created_at"] or self.now(), _next_seq(db) if c["parent_id"] is None else 0, c["meta"] or "{}"))
                mmap[c["id"]] = cur.lastrowid
            db.execute("COMMIT")
        except BaseException:
            db.execute("ROLLBACK")
            raise
        finally:
            db.close()
        return {"id": fid, "title": title, "canvases": len(cmap)}

    def canvases_for_chat(self, chat_id: str) -> list[dict]:
        """Return [{id, title, pending}] for every canvas bound to `chat_id`, pending being its open comment count."""
        self._expire_claims()
        rows = self._all(
            "SELECT v.id, v.title, (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='open') pending "
            "FROM canvases v WHERE v.chat_id=? ORDER BY v.created_at", (chat_id,))
        return [dict(r) for r in rows]
