import hashlib
import sqlite3

APP_ID = 0x414E5943
VERSION = 1
MAX_ANYC = 200 * 1024 * 1024
SCHEMA = """
CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE canvases (id TEXT PRIMARY KEY, title TEXT, chat_label TEXT, created_at REAL, flow_dir TEXT, next_number INTEGER);
CREATE TABLE blobs (sha TEXT PRIMARY KEY, data BLOB);
CREATE TABLE artboards (id TEXT PRIMARY KEY, canvas_id TEXT, label TEXT, state TEXT, rev INTEGER, width INTEGER, height INTEGER,
  pos INTEGER, x REAL, y REAL, updated_at REAL, html_sha TEXT);
CREATE TABLE links (canvas_id TEXT, key TEXT, artboard_id TEXT, selector TEXT);
CREATE TABLE comments (id INTEGER PRIMARY KEY, canvas_id TEXT, artboard_id TEXT, parent_id INTEGER, number INTEGER, anchor TEXT,
  text TEXT, author TEXT, files TEXT, state TEXT, reason TEXT, created_at REAL, meta TEXT);
"""
COLUMNS = {
    "canvases": ("id", "title", "chat_label", "created_at", "flow_dir", "next_number"),
    "artboards": ("id", "canvas_id", "label", "state", "rev", "width", "height", "pos", "x", "y", "updated_at"),
    "links": ("canvas_id", "key", "artboard_id", "selector"),
    "comments": ("id", "canvas_id", "artboard_id", "parent_id", "number", "anchor", "text", "author", "files", "state", "reason",
                 "created_at", "meta"),
}


def pack(meta: dict[str, str], canvases: list[dict], artboards: list[dict], links: list[dict], comments: list[dict]) -> bytes:
    """Return the bytes of an .anyc file: an SQLite database marked with application_id APP_ID ("ANYC") and user_version VERSION
    holding `meta` as key/value text, the rows of `canvases`, `artboards`, `links` and `comments` (each dict carrying the keys of
    COLUMNS for its table) and, for each artboard, its `html` stored once per distinct content in `blobs` by SHA-256."""
    db = sqlite3.connect(":memory:")
    try:
        db.execute(f"PRAGMA application_id={APP_ID}")
        db.execute(f"PRAGMA user_version={VERSION}")
        db.executescript(SCHEMA)
        db.executemany("INSERT INTO meta VALUES (?,?)", [(k, str(v)) for k, v in meta.items()])
        for table, rows in (("canvases", canvases), ("links", links), ("comments", comments)):
            cols = COLUMNS[table]
            db.executemany(f"INSERT INTO {table} ({','.join(cols)}) VALUES ({','.join('?' * len(cols))})", [tuple(r.get(c) for c in cols) for r in rows])
        for a in artboards:
            data = (a.get("html") or "").encode("utf-8")
            sha = hashlib.sha256(data).hexdigest()
            db.execute("INSERT OR IGNORE INTO blobs VALUES (?,?)", (sha, data))
            cols = COLUMNS["artboards"]
            db.execute(f"INSERT INTO artboards ({','.join(cols)}, html_sha) VALUES ({','.join('?' * (len(cols) + 1))})", (*[a.get(c) for c in cols], sha))
        db.commit()
        return db.serialize()
    finally:
        db.close()


def unpack(data: bytes) -> dict:
    """Read the bytes of an .anyc file and return {"meta", "canvases", "artboards", "links", "comments"}: `meta` as a dict of text,
    the other tables as lists of dicts with the keys of COLUMNS, each artboard with its `html` text; raise ValueError when `data` is
    larger than MAX_ANYC, does not start with the SQLite header or is not a readable SQLite database, lacks the application_id APP_ID or has a user_version other than VERSION."""
    if len(data) > MAX_ANYC:
        raise ValueError("file larger than 200 MB")
    if len(data) < 100 or not data.startswith(b"SQLite format 3\x00"):
        raise ValueError("not an .anyc file")
    db = sqlite3.connect(":memory:")
    try:
        try:
            db.deserialize(data)
            app, ver = db.execute("PRAGMA application_id").fetchone()[0], db.execute("PRAGMA user_version").fetchone()[0]
        except sqlite3.DatabaseError as e:
            raise ValueError(f"not an .anyc file: {e}") from e
        if app != APP_ID:
            raise ValueError("not an .anyc file")
        if ver != VERSION:
            raise ValueError(f".anyc version {ver} is not supported (expected {VERSION})")
        db.row_factory = sqlite3.Row
        out: dict = {"meta": {r["k"]: r["v"] for r in db.execute("SELECT k, v FROM meta")}}
        for table in ("canvases", "links", "comments"):
            order = "rowid" if table != "comments" else "id"
            out[table] = [dict(r) for r in db.execute(f"SELECT {','.join(COLUMNS[table])} FROM {table} ORDER BY {order}")]
        out["artboards"] = [dict(r, html=(r["data"] or b"").decode("utf-8")) for r in db.execute(
            f"SELECT {','.join('a.' + c for c in COLUMNS['artboards'])}, b.data FROM artboards a LEFT JOIN blobs b ON b.sha=a.html_sha ORDER BY a.pos, a.rowid")]
        for a in out["artboards"]:
            a.pop("data", None)
        return out
    finally:
        db.close()
