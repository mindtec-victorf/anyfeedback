import sqlite3
from contextlib import closing

from conftest import api, rust_server


def _mode(path):
    """Return the journal mode the database at `path` is stored in."""
    with closing(sqlite3.connect(path)) as db:
        return db.execute("PRAGMA journal_mode").fetchone()[0]


def test_an_older_database_turns_to_wal_and_keeps_every_comment_when_the_server_is_killed(anyfeedback_home):
    path = anyfeedback_home / "anyfeedback.db"
    with rust_server(anyfeedback_home) as url:
        c = api(url, "POST", "/api/canvas", {"title": "Customers", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    (anyfeedback_home / "server.json").unlink()
    with closing(sqlite3.connect(path)) as db:
        assert db.execute("PRAGMA journal_mode=DELETE").fetchone()[0] == "delete"
    assert _mode(path) == "delete"
    sent = []
    for turn in range(3):
        with rust_server(anyfeedback_home) as url:
            assert _mode(path) == "wal"
            for i in range(5):
                text = f"{turn}-{i}"
                api(url, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "anchor": {}, "text": text, "author": "Ana"})
                sent.append(text)
        assert (anyfeedback_home / "anyfeedback.db-wal").stat().st_size > 0
        (anyfeedback_home / "server.json").unlink()
    with closing(sqlite3.connect(path)) as db:
        assert [t for t, in db.execute("SELECT text FROM comments ORDER BY id")] == sent
        assert db.execute("PRAGMA integrity_check").fetchone()[0] == "ok"
