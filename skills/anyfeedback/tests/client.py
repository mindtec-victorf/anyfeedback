import base64
import json
import sqlite3
import urllib.error
import urllib.parse
import urllib.request
from contextlib import closing
from pathlib import Path


class Conflict(Exception):
    """The server answered 409."""


def loosen(home: Path, canvas: str) -> None:
    """Turn the new, empty flow canvas `canvas` of the server that keeps its state in `home` into one of loose artboards, as versions up
    to 2.11.2 created and people still have."""
    with closing(sqlite3.connect(home / "anyfeedback.db", timeout=10)) as db, db:
        db.execute("UPDATE canvases SET flow_dir=NULL WHERE id=?", (canvas,))
        db.execute("DELETE FROM flow_files WHERE canvas_id=?", (canvas,))
        db.execute("DELETE FROM flow_data WHERE sha NOT IN (SELECT sha FROM flow_files)")


class Client:
    def __init__(self, base: str, home: Path) -> None:
        """Talk to the server at `base`, which keeps its state in `home`. Every method raises ValueError for an answer 400, KeyError
        for 404 and Conflict for 409."""
        self.base, self.home = base, home

    def call(self, method: str, path: str, body: dict | None = None) -> bytes:
        """Return the body of the answer to `method` on `path` with `body` as JSON."""
        req = urllib.request.Request(self.base + path, method=method, headers={"Content-Type": "application/json"},
                                     data=None if body is None else json.dumps(body).encode())
        try:
            with urllib.request.urlopen(req, timeout=10) as r:
                return r.read()
        except urllib.error.HTTPError as e:
            kind = {400: ValueError, 404: KeyError, 409: Conflict}.get(e.code)
            if kind is None:
                raise
            raise kind(e.read().decode()) from e

    def get(self, path: str) -> dict | list:
        """Return the JSON answer to a GET of `path`."""
        return json.loads(self.call("GET", path))

    def post(self, path: str, **body: object) -> dict | list:
        """Return the JSON answer to a POST of the fields `body` to `path`."""
        return json.loads(self.call("POST", path, body))

    def age(self, seconds: float) -> None:
        """Make everything the server keeps `seconds` older: take them from every time above zero in its database."""
        with closing(sqlite3.connect(self.home / "anyfeedback.db", timeout=10)) as db, db:
            for table, in db.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall():
                for c in db.execute(f"PRAGMA table_info({table})").fetchall():
                    if c[1].endswith(("_at", "_until")):
                        db.execute(f"UPDATE {table} SET {c[1]}={c[1]}-? WHERE {c[1]}>0", (seconds,))

    def create_canvas(self, title: str, chat: str, label: str, file: str = "") -> dict:
        """Return a new canvas of loose artboards (see `loosen`)."""
        c = self.post("/api/canvas", title=title, chat_id=chat, chat_label=label, file=file)
        loosen(self.home, c["id"])
        return c

    def get_canvas(self, c: str) -> dict:
        return self.get(f"/api/canvas/{c}")

    def publish(self, c: str, label: str, html: str | None, **more: object) -> dict:
        return self.post(f"/api/canvas/{c}/artboards", label=label, html=html, **more)

    def artboard_html(self, a: str) -> str:
        return self.call("GET", f"/a/{a}").decode()

    def add_comment(self, c: str, a: str | None, anchor: dict, text: str, author: str, **more: object) -> dict:
        return self.post(f"/api/canvas/{c}/comments", artboard_id=a, anchor=anchor, text=text, author=author, **more)

    def inbox(self, chat: str, since: int = 0, mark: bool = False) -> list:
        return self.get(f"/api/inbox?chat={chat}&since={since}" + "&mark=1" * mark)

    def claim(self, n: int, chat: str) -> dict:
        return self.post(f"/api/comments/{n}/claim", chat_id=chat)

    def reply(self, n: int, text: str, files: list[str]) -> dict:
        return self.post(f"/api/comments/{n}/reply", text=text, files=files)

    def resolve(self, n: int) -> dict:
        return self.post(f"/api/comments/{n}/resolve")

    def answer(self, n: int, text: str, author: str) -> dict:
        return self.post(f"/api/comments/{n}/answer", text=text, author=author)

    def link(self, c: str, key: str, pairs: list[tuple[str, str]]) -> dict:
        return self.post(f"/api/canvas/{c}/links", key=key, pairs=[{"artboard": a, "selector": s} for a, s in pairs])

    def adopt(self, c: str, chat: str, label: str) -> dict:
        return self.post(f"/api/canvas/{c}/adopt", chat_id=chat, chat_label=label)

    def release(self, c: str, artboard_id: str | None = None) -> int:
        return self.post(f"/api/canvas/{c}/release", artboard_id=artboard_id)["released"]

    def set_status(self, c: str, text: str, artboards: list[str], ttl: int) -> dict:
        return self.post(f"/api/canvas/{c}/status", text=text, artboards=artboards, ttl=ttl)

    def agents(self) -> list:
        return self.get("/api/agents")

    def list_files(self, q: str = "", trash: bool = False) -> list:
        return self.get(f"/api/files?q={urllib.parse.quote(q)}" + "&trash=1" * trash)

    def get_file(self, f: str) -> dict:
        return self.get(f"/api/files/{f}")

    def rename_file(self, f: str, title: str) -> dict:
        return self.post(f"/api/files/{f}/rename", title=title)

    def export_file(self, f: str) -> tuple[str, bytes]:
        return self.get_file(f)["title"], self.call("GET", f"/api/files/{f}/download")

    def import_file(self, data: bytes, title: str = "") -> dict:
        return self.post("/api/files/import", data=base64.b64encode(data).decode(), title=title)

    def trash_file(self, f: str) -> dict:
        return self.post(f"/api/files/{f}/trash")

    def restore_file(self, f: str) -> dict:
        return self.post(f"/api/files/{f}/restore")

    def purge_file(self, f: str) -> dict:
        return self.post(f"/api/files/{f}/purge")

    def open_flow(self, folder: str, chat: str, label: str) -> dict:
        return self.post("/api/flows", dir=folder, chat_id=chat, chat_label=label)

    def rename_canvas(self, c: str, title: str) -> dict:
        return self.post(f"/api/canvas/{c}/rename", title=title)

    def move_canvas(self, c: str, file: str = "", position: int | None = None) -> dict:
        return self.post(f"/api/canvas/{c}/move", file=file, position=position)

    def trash_canvas(self, c: str) -> dict:
        return self.post(f"/api/canvas/{c}/trash")

    def restore_canvas(self, c: str) -> dict:
        return self.post(f"/api/canvas/{c}/restore")

    def purge_canvas(self, c: str) -> dict:
        return self.post(f"/api/canvas/{c}/purge")

    def trashed_canvases(self) -> list:
        return self.get("/api/canvases/trash")
