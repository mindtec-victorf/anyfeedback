import json
import os
import secrets
import sqlite3
import string
import time
from pathlib import Path
from typing import Callable, Literal

import flow

CLAIM_TTL = 900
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
"""


class Conflict(Exception):
    pass


def _next_seq(db: sqlite3.Connection) -> int:
    """Advance and return the global inbox sequence inside the caller's open transaction."""
    db.execute("INSERT OR IGNORE INTO meta VALUES ('seq', '0')")
    db.execute("UPDATE meta SET v = CAST(v AS INTEGER) + 1 WHERE k='seq'")
    return int(db.execute("SELECT v FROM meta WHERE k='seq'").fetchone()[0])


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
        """Open (and create if needed) the SQLite state database at `path`, shareable between processes; `now` supplies the current time in seconds."""
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.now = now
        self._flows: dict[str, dict] = {}
        db = self._db()
        try:
            db.executescript(SCHEMA)
            if "flow_dir" not in [r[1] for r in db.execute("PRAGMA table_info(canvases)")]:
                db.execute("ALTER TABLE canvases ADD COLUMN flow_dir TEXT")
            if "x" not in [r[1] for r in db.execute("PRAGMA table_info(artboards)")]:
                db.execute("ALTER TABLE artboards ADD COLUMN x REAL")
                db.execute("ALTER TABLE artboards ADD COLUMN y REAL")
            db.execute("INSERT OR IGNORE INTO meta VALUES ('schema', '1')")
        finally:
            db.close()

    def _db(self) -> sqlite3.Connection:
        """Return a new autocommit connection with row access by column name."""
        db = sqlite3.connect(self.path, isolation_level=None, timeout=10)
        db.row_factory = sqlite3.Row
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

    def create_canvas(self, title: str, chat_id: str, chat_label: str) -> dict:
        """Create a canvas bound to the chat `chat_id` and return {id, title, chat_id, chat_label}."""
        cid = _id()
        self._write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at) VALUES (?,?,?,?,?)",
                    (cid, title, chat_id, chat_label, self.now()))
        return {"id": cid, "title": title, "chat_id": chat_id, "chat_label": chat_label}

    def open_flow(self, folder: str, chat_id: str, chat_label: str) -> dict:
        """Return the canvas bound to the flow folder `folder` (by its resolved path), creating it with the flow's title when none exists
        and binding it to `chat_id` when it belongs to another chat; return {id, title, chat_id, chat_label, flow_dir}; raise ValueError
        when the folder holds no valid flow.json."""
        root = str(Path(folder).resolve())
        fl = flow.load(root)
        rows = self._all("SELECT id, chat_id FROM canvases WHERE flow_dir=?", (root,))
        if rows:
            cid = rows[0]["id"]
            if rows[0]["chat_id"] != chat_id:
                self.adopt(cid, chat_id, chat_label)
        else:
            cid = _id()
            self._write("INSERT INTO canvases (id, title, chat_id, chat_label, created_at, flow_dir) VALUES (?,?,?,?,?,?)",
                        (cid, fl["title"], chat_id, chat_label, self.now(), root))
        self._flows[cid] = fl
        c = self._one("SELECT id, title, chat_id, chat_label, flow_dir FROM canvases WHERE id=?", (cid,))
        return dict(c)

    def _flow(self, canvas_id: str, folder: str) -> tuple[dict | None, str]:
        """Return (flow, error) for the flow canvas `canvas_id`: the flow read now from `folder` and "", or, when it is invalid, the last
        valid flow read by this store (None when there is none) and the error message."""
        try:
            self._flows[canvas_id] = flow.load(folder)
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
        r = self._one("SELECT id, canvas_id, label, state, rev, width, height, pos, x, y FROM artboards WHERE id=?", (aid,))
        return dict(r)

    def artboard_html(self, aid: str) -> str:
        """Return the published HTML of artboard `aid` (empty while generating)."""
        return self._one("SELECT html FROM artboards WHERE id=?", (aid,))["html"] or ""

    def _comment(self, row: sqlite3.Row) -> dict:
        """Convert a comments row into a dict with decoded anchor and files."""
        d = dict(row)
        d["anchor"] = json.loads(d["anchor"] or "{}")
        d["files"] = json.loads(d["files"] or "[]")
        d["meta"] = json.loads(d.get("meta") or "{}")
        return d

    def get_canvas(self, canvas_id: str) -> dict:
        """Return the canvas with its artboards (each with the `src` its page loads from), edges, links {key: [{artboard, selector}]},
        comments (each with replies), live status and flow error. A canvas bound to a flow folder takes its artboards (with `group`) and
        edges from flow.json, or from its last valid flow.json while the file is invalid, and `flow_error` names the problem; other
        canvases have their published artboards, no edges and an empty `flow_error`."""
        self._expire_claims()
        c = dict(self._one("SELECT * FROM canvases WHERE id=?", (canvas_id,)))
        edges, flow_error = [], ""
        if c["flow_dir"]:
            fl, flow_error = self._flow(canvas_id, c["flow_dir"])
            arts = [dict(s, canvas_id=canvas_id, pos=i, src=f"/f/{canvas_id}/{s['path']}") for i, s in enumerate(fl["screens"] if fl else [])]
            edges = fl["edges"] if fl else []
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
        return {
            "id": c["id"], "title": c["title"], "chat_id": c["chat_id"], "chat_label": c["chat_label"],
            "artboards": arts, "edges": edges, "flow_error": flow_error, "links": links, "comments": top,
            "status": {"text": c["status_text"] if active else "", "artboards": json.loads(c["status_artboards"]) if active else []},
        }

    def publish(self, canvas_id: str, label: str, html: str | None, artboard_id: str | None = None,
                width: int = 1100, height: int = 700, x: float | None = None, y: float | None = None) -> dict:
        """Create or republish an artboard; html=None marks it as generating, otherwise it becomes active and rev grows by 1; `x` and
        `y` place it in the world, and when they are None a new artboard is laid out by the canvas and a republished one keeps its place."""
        self._one("SELECT id FROM canvases WHERE id=?", (canvas_id,))
        state = "generating" if html is None else "active"
        if artboard_id:
            self._one("SELECT id FROM artboards WHERE id=? AND canvas_id=?", (artboard_id, canvas_id))
            self._write("UPDATE artboards SET label=?, html=COALESCE(?, html), state=?, rev=rev+1, width=?, height=?, updated_at=?, "
                        "x=COALESCE(?, x), y=COALESCE(?, y) WHERE id=?",
                        (label, html, state, width, height, self.now(), x, y, artboard_id))
            return self._artboard(artboard_id)
        aid = _id()
        pos = self._one("SELECT COUNT(*) n FROM artboards WHERE canvas_id=?", (canvas_id,))["n"]
        self._write("INSERT INTO artboards VALUES (?,?,?,?,?,1,?,?,?,?,?,?)",
                    (aid, canvas_id, label, html or "", state, width, height, pos, self.now(), x, y))
        return self._artboard(aid)

    def move(self, canvas_id: str, artboard_id: str, x: float, y: float) -> dict:
        """Place artboard `artboard_id` of canvas `canvas_id` at world position (`x`, `y`) and return {id, x, y}: written into flow.json
        for a flow canvas, kept in the database otherwise; raise KeyError when the canvas has no such artboard."""
        c = self._one("SELECT flow_dir FROM canvases WHERE id=?", (canvas_id,))
        if c["flow_dir"]:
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

    def set_artboard_state(self, artboard_id: str, state: Literal["active", "chosen", "archived", "generating"]) -> dict:
        """Set the display state of artboard `artboard_id` and return it; raise ValueError for an unknown state."""
        if state not in ("active", "chosen", "archived", "generating"):
            raise ValueError(state)
        self._write("UPDATE artboards SET state=? WHERE id=?", (state, artboard_id))
        return self._artboard(artboard_id)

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
                    held: bool = False, meta: dict | None = None) -> dict:
        """Add a top-level comment and return it: open (delivered to the chat inbox) or held (kept until release); `meta` records how it was made (for example via=context-menu for an explicit layer choice); `number` counts from 1 within the canvas; raise KeyError for an unknown canvas."""
        db = self._db()
        try:
            db.execute("BEGIN IMMEDIATE")
            row = db.execute("SELECT next_number FROM canvases WHERE id=?", (canvas_id,)).fetchone()
            if row is None:
                db.execute("ROLLBACK")
                raise KeyError(canvas_id)
            n = row["next_number"]
            db.execute("UPDATE canvases SET next_number=? WHERE id=?", (n + 1, canvas_id))
            cur = db.execute("INSERT INTO comments (canvas_id, artboard_id, number, anchor, text, author, state, created_at, seq, meta) VALUES (?,?,?,?,?,?,?,?,?,?)",
                             (canvas_id, artboard_id, n, json.dumps(anchor, ensure_ascii=False), text, author, "held" if held else "open",
                              self.now(), _next_seq(db), json.dumps(meta or {}, ensure_ascii=False)))
            db.execute("COMMIT")
            cid = cur.lastrowid
        finally:
            db.close()
        return self.comment(cid)

    def ask(self, canvas_id: str, text: str, artboard_id: str | None = None, selector: str | None = None,
            edge: str | None = None, t: float = 0.5) -> dict:
        """Pin a question from the agent on the element `selector` of artboard `artboard_id`, or at `t` (0 to 1) along the arrow `edge`
        of a flow canvas, and return it: a top-level comment by "agent" in state "asking", kept out of the chat inbox until a person
        answers it, which sends it to the chat with that answer; raise ValueError without a selector on an artboard or an edge, and
        KeyError for an unknown canvas, artboard or edge."""
        c = self.get_canvas(canvas_id)
        if edge:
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
        q = self.add_comment(canvas_id, artboard_id, anchor, text, "agent", meta={"via": "agent"})
        self._write("UPDATE comments SET state='asking' WHERE id=?", (q["id"],))
        return self.comment(q["id"])

    def comment(self, comment_id: int) -> dict:
        """Return the comment `comment_id` with the chat_id of its canvas; raise KeyError when missing."""
        r = self._one("SELECT c.*, v.chat_id FROM comments c JOIN canvases v ON v.id=c.canvas_id WHERE c.id=?", (comment_id,))
        return self._comment(r)

    def inbox(self, chat_id: str, since: int = 0) -> list[dict]:
        """Return the open top-level comments whose inbox sequence is > since from every canvas bound to `chat_id`, in sequence order, each with its artboard label."""
        self._expire_claims()
        rows = self._all(
            "SELECT c.*, v.chat_id, a.label artboard_label FROM comments c JOIN canvases v ON v.id=c.canvas_id "
            "LEFT JOIN artboards a ON a.id=c.artboard_id "
            "WHERE v.chat_id=? AND c.parent_id IS NULL AND c.state='open' AND c.seq>? ORDER BY c.seq", (chat_id, since))
        items = [self._comment(r) for r in rows]
        for it in items:
            it["thread"] = self._thread(it["id"])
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
        """Deliver the held comments of the canvas (only those on `artboard_id` when given) to its chat inbox at once and return how many were released."""
        if artboard_id:
            return len(self._reopen_ids("canvas_id=? AND artboard_id=? AND state='held'", (canvas_id, artboard_id)))
        return len(self._reopen_ids("canvas_id=? AND state='held'", (canvas_id,)))

    def answer(self, comment_id: int, text: str, author: str) -> dict:
        """Add a reply from a person to the top-level comment `comment_id` and send the comment back to the chat inbox with its whole thread (a held comment stays held); return the reply; raise ValueError when `comment_id` is itself a reply."""
        parent = self.comment(comment_id)
        if parent["parent_id"] is not None:
            raise ValueError(f"comment {comment_id} is a reply; answer comment {parent['parent_id']}")
        cur = self._write("INSERT INTO comments (canvas_id, artboard_id, parent_id, number, anchor, text, author, state, created_at) "
                          "VALUES (?,?,?,?,'{}',?,?,'reply',?)",
                          (parent["canvas_id"], parent["artboard_id"], comment_id, parent["number"], text, author, self.now()))
        if parent["state"] != "held":
            self._reopen("id=?", (comment_id,))
        return self.comment(cur.lastrowid)

    def claim(self, comment_id: int, chat_id: str) -> dict:
        """Claim the open top-level comment `comment_id` for `chat_id` and return it; raise Conflict when it is not open or its canvas belongs to another chat."""
        self.comment(comment_id)
        cur = self._write("UPDATE comments SET state='claimed', claimed_by=?, claimed_at=? WHERE id=? AND parent_id IS NULL AND state='open' "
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

    def list_canvases(self, chat_id: str) -> list[dict]:
        """Return the canvases bound to `chat_id`, oldest first, as {id, title, chat_label, flow, pending}: `flow` is true for a canvas
        bound to a flow folder and `pending` counts its open top-level comments."""
        self._expire_claims()
        rows = self._all(
            "SELECT v.id, v.title, v.chat_label, v.flow_dir IS NOT NULL flow, (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id "
            "AND c.parent_id IS NULL AND c.state='open') pending FROM canvases v WHERE v.chat_id=? ORDER BY v.created_at", (chat_id,))
        return [dict(r, flow=bool(r["flow"])) for r in rows]

    def canvases_for_chat(self, chat_id: str) -> list[dict]:
        """Return [{id, title, pending}] for every canvas bound to `chat_id`, pending being its open comment count."""
        self._expire_claims()
        rows = self._all(
            "SELECT v.id, v.title, (SELECT COUNT(*) FROM comments c WHERE c.canvas_id=v.id AND c.parent_id IS NULL AND c.state='open') pending "
            "FROM canvases v WHERE v.chat_id=? ORDER BY v.created_at", (chat_id,))
        return [dict(r) for r in rows]
