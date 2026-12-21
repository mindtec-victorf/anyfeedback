import argparse
import base64
import json
import mimetypes
import os
import pathlib
import re
import sqlite3
import urllib.error
import urllib.request

HOME = pathlib.Path(os.environ.get("ANYFEEDBACK_HOME") or pathlib.Path.home() / ".anyfeedback")
MAGIC = {b"wOF2": ".woff2", b"wOFF": ".woff", b"OTTO": ".otf", b"\0\1\0\0": ".ttf"}
KEEP = ("chosen", "archived", "approved", "rejected", "developing", "delivered")


def ask(path: str, body: dict | None = None) -> bytes:
    """Return the body of the answer of the running server to a GET of `path`, or to a POST of `body` as JSON; raise RuntimeError
    with the server's message when it refuses."""
    port = json.loads((HOME / "server.json").read_text(encoding="utf-8"))["port"]
    data = None if body is None else json.dumps(body).encode("utf-8")
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=data, headers={"Content-Type": "application/json"})
    try:
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=300) as r:
            return r.read()
    except urllib.error.HTTPError as e:
        raise RuntimeError(json.loads(e.read()).get("error", str(e))) from e


def rows(db: sqlite3.Connection, sql: str, *args: str) -> list[dict]:
    """Return the rows of the query `sql` with `args` on `db` as dicts keyed by column name."""
    cur = db.execute(sql, args)
    names = [c[0] for c in cur.description]
    return [dict(zip(names, r)) for r in cur.fetchall()]


def flow_of(db: sqlite3.Connection, canvas: dict) -> dict[str, bytes]:
    """Return the files of the flow of `canvas`, a row of the .anyc `db`, as {path: bytes}: the flow folder it was shown from, or a
    new flow with one screen per loose artboard, in canvas order, with its id, label, size, viewport height, place, state, brief,
    links and the page it was frozen from; embedded files become shared/assets/<sha>.<ext>. Empty for a canvas with neither. Raise
    RuntimeError when an artboard is still generating."""
    kept = rows(db, "SELECT f.path, a.data FROM flow_files f JOIN assets a ON a.sha=f.sha WHERE f.canvas_id=?", canvas["id"])
    if kept:
        return {f["path"]: bytes(f["data"]) for f in kept}
    meta = db.execute("SELECT v FROM meta WHERE k='briefs'").fetchone()
    briefs = (json.loads(meta[0]) if meta else {}).get("artboards", {})
    files, screens = {}, []
    for a in rows(db, "SELECT a.*, b.data html FROM artboards a JOIN blobs b ON b.sha=a.html_sha WHERE a.canvas_id=? ORDER BY a.pos", canvas["id"]):
        if a["state"] == "generating":
            raise RuntimeError(f"artboard {a['id']} is still generating")
        html = bytes(a["html"]).decode("utf-8")
        for sha in sorted(set(re.findall(r"/b/([0-9a-f]{64})", html))):
            mime, data = db.execute("SELECT mime, data FROM assets WHERE sha=?", (sha,)).fetchone()
            name = f"shared/assets/{sha}{MAGIC.get(bytes(data[:4])) or mimetypes.guess_extension(mime) or '.bin'}"
            files[name] = bytes(data)
            html = html.replace(f"/b/{sha}", f"../{name}")
        files[f"screens/{a['id']}.html"] = html.encode("utf-8")
        screen = {"id": a["id"], "label": a["label"], "file": f"screens/{a['id']}.html", "width": a["width"], "height": a["height"], **briefs.get(a["id"], {})}
        screen.update({k: a[k] for k in ("x", "y") if a[k] is not None})
        if a.get("view_h") is not None:
            screen["viewport_height"] = a["view_h"]
        if a["state"] in KEEP:
            screen["state"] = a["state"]
        src = json.loads(ask(f"/api/artboards/{a['id']}/source"))["source"]
        if src:
            screen["source"] = {k: src[k] for k in ("url", "width", "before", "steps", "click", "wait", "state") if src.get(k)}
        screens.append(screen)
    if screens:
        files["flow.json"] = json.dumps({"version": 1, "title": canvas["title"], "screens": screens, "edges": []}, ensure_ascii=False, indent=2).encode("utf-8")
    return files


def main() -> None:
    """Turn the canvases of one file, each made of loose artboards or shown from a flow folder, into flows kept in the app:
    python into_app.py --file <file id> --backup <folder> [--dry-run]. It asks the running AnyFeedback server for the file as an
    .anyc, saves it in the backup folder and sends each canvas back as a flow. Artboards keep their ids, so comments stay on
    them. Print one JSON line per canvas, {canvas, title, artboards, files}, with `skipped` and the reason when it was left as
    it is, then {file, backup, converted, skipped, dry_run}; --dry-run changes nothing. End with an error when the backup folder
    already holds that file."""
    p = argparse.ArgumentParser(description=main.__doc__)
    p.add_argument("--file", required=True)
    p.add_argument("--backup", required=True, type=pathlib.Path)
    p.add_argument("--dry-run", action="store_true")
    a = p.parse_args()
    a.backup.mkdir(parents=True, exist_ok=True)
    saved = a.backup / f"{a.file}.anyc"
    if saved.exists():
        raise SystemExit(f"{saved} already exists: give another --backup")
    saved.write_bytes(ask(f"/api/files/{a.file}/download"))
    db = sqlite3.connect(saved)
    done = left = 0
    for c in rows(db, "SELECT id, title FROM canvases"):
        out = {"canvas": c["id"], "title": c["title"]}
        try:
            files = flow_of(db, c)
            if not files:
                raise RuntimeError("no artboards")
            out.update(artboards=sum(1 + len(s.get("variants", [])) for s in json.loads(files["flow.json"])["screens"]), files=len(files))
            if not a.dry_run:
                ask(f"/api/canvas/{c['id']}/files", {"app": True, "files": {k: base64.b64encode(v).decode("ascii") for k, v in files.items()}})
            done += 1
        except RuntimeError as e:
            out["skipped"] = str(e)
            left += 1
        print(json.dumps(out, ensure_ascii=False))
    db.close()
    print(json.dumps({"file": a.file, "backup": str(saved), "converted": 0 if a.dry_run else done, "skipped": left, "dry_run": a.dry_run}))


if __name__ == "__main__":
    main()
