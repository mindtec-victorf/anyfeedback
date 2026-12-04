import base64
import json
import sqlite3
import urllib.error
import urllib.request

import pytest

import anyc
from conftest import api
from store import Store


@pytest.fixture
def store(tmp_path, clock):
    return Store(tmp_path / "t.db", now=clock)


def test_a_chat_keeps_its_canvases_in_one_file_and_file_picks_another(store):
    a = store.create_canvas("Customers", "chat-x", "crm")
    b = store.create_canvas("Orders", "chat-x", "crm")
    c = store.create_canvas("Other", "chat-y", "shop")
    d = store.create_canvas("Checkout", "chat-x", "crm", file="Checkout ideas")
    e = store.create_canvas("Checkout 2", "chat-y", "shop", file="checkout IDEAS")
    assert a["file_id"] == b["file_id"] != c["file_id"]
    assert d["file_id"] == e["file_id"] not in (a["file_id"], c["file_id"])
    f = store.get_file(a["file_id"])
    assert f["title"] == "crm" and [x["title"] for x in f["canvases"]] == ["Customers", "Orders"]
    assert store.get_canvas(a["id"])["file_title"] == "crm"


def test_files_list_counts_covers_and_search(store, clock):
    a = store.create_canvas("Customers", "chat-x", "crm")["id"]
    store.publish(a, "List", "<p>hi</p>", width=1440, height=900)
    store.add_comment(a, None, {"kind": "canvas", "x": 0, "y": 0}, "Make the export button bigger", "Ana")
    clock.advance(10)
    b = store.create_canvas("Orders", "chat-y", "shop")["id"]
    files = store.list_files()
    assert [f["title"] for f in files] == ["shop", "crm"]
    crm = files[1]
    assert crm["open"] == 1 and crm["asking"] == 0 and crm["canvases"] == 1 and crm["first_canvas"] == a
    assert crm["cover"]["src"].startswith("/a/") and crm["cover"]["width"] == 1440
    assert files[0]["cover"] is None and files[0]["first_canvas"] == b
    assert [f["title"] for f in store.list_files("EXPORT")] == ["crm"]
    assert [f["title"] for f in store.list_files("list")] == ["crm"]
    assert store.list_files("100%") == []


def test_rename_file(store):
    f = store.create_canvas("Customers", "chat-x", "crm")["file_id"]
    assert store.rename_file(f, "  CRM v2 ")["title"] == "CRM v2"
    with pytest.raises(ValueError):
        store.rename_file(f, " ")
    with pytest.raises(KeyError):
        store.rename_file("nope", "x")


def test_export_then_import_keeps_screens_links_and_threads(store):
    c = store.create_canvas("Customers", "chat-x", "crm")
    a1 = store.publish(c["id"], "List", "<p>list</p>")["id"]
    a2 = store.publish(c["id"], "Form", "<p>form</p>")["id"]
    store.link(c["id"], "A", [(a1, "nav"), (a2, "nav")])
    top = store.add_comment(c["id"], a1, {"selector": "p"}, "bigger", "Ana")
    store.reply(top["id"], "done", ["list.html"])
    store.claim(store.add_comment(c["id"], a2, {"selector": "p"}, "red", "Ana")["id"], "chat-x")
    title, data = store.export_file(c["file_id"])
    assert title == "crm" and data[:16] == b"SQLite format 3\x00"
    out = store.import_file(data, title="crm copy")
    assert out["canvases"] == 1 and out["title"] == "crm copy"
    f = store.get_file(out["id"])
    got = store.get_canvas(f["canvases"][0]["id"])
    assert [a["label"] for a in got["artboards"]] == ["List", "Form"] and got["chat_id"] == ""
    new_ids = [a["id"] for a in got["artboards"]]
    assert set(new_ids).isdisjoint({a1, a2})
    assert store.artboard_html(new_ids[0]) == "<p>list</p>"
    assert got["links"]["A"] == [{"artboard": new_ids[0], "selector": "nav"}, {"artboard": new_ids[1], "selector": "nav"}]
    first, second = got["comments"]
    assert first["artboard_id"] == new_ids[0] and [r["text"] for r in first["replies"]] == ["done"] and first["replies"][0]["files"] == ["list.html"]
    assert second["state"] == "open"


def test_anyc_is_marked_and_dedups_html(store):
    c = store.create_canvas("Customers", "chat-x", "crm")
    for _ in range(3):
        store.publish(c["id"], "Same", "<p>" + "x" * 5000 + "</p>")
    _, data = store.export_file(c["file_id"])
    db = sqlite3.connect(":memory:")
    db.deserialize(data)
    assert db.execute("PRAGMA application_id").fetchone()[0] == anyc.APP_ID
    assert db.execute("SELECT COUNT(*) FROM blobs").fetchone()[0] == 1
    assert db.execute("SELECT COUNT(*) FROM artboards").fetchone()[0] == 3


@pytest.mark.parametrize("data", [b"not sqlite at all", b""])
def test_import_refuses_what_is_not_anyc(store, data):
    with pytest.raises(ValueError):
        store.import_file(data)


def test_import_refuses_a_plain_sqlite_file(store, tmp_path):
    db = sqlite3.connect(":memory:")
    db.execute("CREATE TABLE t (x)")
    with pytest.raises(ValueError, match="not an .anyc"):
        store.import_file(db.serialize())


def test_old_database_gets_one_file_per_chat(tmp_path, clock):
    path = tmp_path / "old.db"
    db = sqlite3.connect(path)
    db.executescript("""CREATE TABLE canvases (id TEXT PRIMARY KEY, title TEXT, chat_id TEXT, chat_label TEXT, status_text TEXT DEFAULT '',
      status_artboards TEXT DEFAULT '[]', status_until REAL DEFAULT 0, next_number INTEGER DEFAULT 1, created_at REAL, flow_dir TEXT);
      INSERT INTO canvases (id, title, chat_id, chat_label, created_at) VALUES ('c1', 'A', 'chat-x', 'crm', 1), ('c2', 'B', 'chat-x', 'crm', 2), ('c3', 'C', 'chat-y', 'shop', 3);""")
    db.commit()
    db.close()
    s = Store(path, now=clock)
    files = {f["title"]: f["canvases"] for f in s.list_files()}
    assert files == {"crm": 2, "shop": 1}


def test_http_download_import_and_home(base):
    c = api(base, "POST", "/api/canvas", {"title": "Customers", "chat_id": "chat-x", "chat_label": "Clientes CRM"})
    api(base, "POST", f"/api/canvas/{c['id']}/artboards", {"label": "List", "html": "<p>x</p>"})
    with urllib.request.urlopen(f"{base}/api/files/{c['file_id']}/download", timeout=10) as r:
        data = r.read()
        assert "Clientes%20CRM.anyc" in r.headers["Content-Disposition"]
    out = api(base, "POST", "/api/files/import", {"data": base64.b64encode(data).decode()})
    assert out["title"] == "Clientes CRM" and len(api(base, "GET", "/api/files")) == 2
    assert api(base, "POST", f"/api/files/{out['id']}/rename", {"title": "Copy"})["title"] == "Copy"
    with pytest.raises(urllib.error.HTTPError) as e:
        api(base, "POST", "/api/files/import", {"data": base64.b64encode(b"nope").decode()})
    assert e.value.code == 400
    with urllib.request.urlopen(f"{base}/", timeout=10) as r:
        assert b"AnyFeedback" in r.read()
    assert json.loads(urllib.request.urlopen(f"{base}/api/canvas/{c['id']}", timeout=10).read())["file_title"] == "Clientes CRM"


def test_trashed_file_leaves_the_list_comes_back_and_is_purged_after_14_days(store, clock):
    a = store.create_canvas("Customers", "chat-x", "crm")
    store.add_comment(a["id"], None, {"kind": "canvas"}, "hi", "Ana")
    b = store.create_canvas("Orders", "chat-y", "shop")
    store.trash_file(a["file_id"])
    assert [f["title"] for f in store.list_files()] == ["shop"]
    assert [(f["title"], f["deleted_at"]) for f in store.list_files(trash=True)] == [("crm", clock())]
    assert [x["chat_id"] for x in store.agents()] == ["chat-y"]
    assert store.create_canvas("New", "chat-x", "crm")["file_id"] != a["file_id"]
    with pytest.raises(ValueError):
        store.purge_file(b["file_id"])
    store.restore_file(a["file_id"])
    assert store.list_files(trash=True) == []
    store.trash_file(a["file_id"])
    clock.advance(13 * 86400)
    assert len(store.list_files(trash=True)) == 1
    clock.advance(2 * 86400)
    assert store.list_files(trash=True) == []
    with pytest.raises(KeyError):
        store.get_canvas(a["id"])
    assert store.get_canvas(b["id"])["title"] == "Orders"


def test_trash_routes(base):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-t", "chat_label": "t"})
    fid = c["file_id"]
    assert api(base, "POST", f"/api/files/{fid}/trash", {})["deleted_at"] > 0
    assert [f["id"] for f in api(base, "GET", "/api/files")] == []
    assert [f["id"] for f in api(base, "GET", "/api/files?trash=1")] == [fid]
    api(base, "POST", f"/api/files/{fid}/restore", {})
    assert [f["id"] for f in api(base, "GET", "/api/files")] == [fid]
    with pytest.raises(urllib.error.HTTPError) as e:
        api(base, "POST", f"/api/files/{fid}/purge", {})
    assert e.value.code == 400
    api(base, "POST", f"/api/files/{fid}/trash", {})
    api(base, "POST", f"/api/files/{fid}/purge", {})
    assert api(base, "GET", "/api/files?trash=1") == []


def test_send_releases_the_held_comments_of_every_canvas_in_the_file(store):
    a = store.create_canvas("A", "chat-x", "crm")["id"]
    b = store.create_canvas("B", "chat-x", "crm")["id"]
    other = store.create_canvas("C", "chat-y", "shop")["id"]
    for c in (a, b, other):
        store.add_comment(c, None, {"kind": "canvas"}, "held", "V", held=True)
    assert store.get_canvas(a)["file_held"] == 2
    assert store.release(b) == 2
    assert store.get_canvas(a)["file_held"] == 0
    assert store.get_canvas(other)["file_held"] == 1
    assert sorted(store.siblings(a)) == sorted([a, b])


def test_agent_avatar_is_a_letter_emoji_or_image_and_nothing_else(base):
    api(base, "POST", "/api/canvas", {"title": "A", "chat_id": "chat-av", "chat_label": "proto"})
    pic = "data:image/svg+xml;base64,PHN2Zy8+"
    for av in ("Z", "\U0001F98A", pic):
        api(base, "POST", "/api/agents/avatar", {"chat_id": "chat-av", "avatar": av})
        assert [a["avatar"] for a in api(base, "GET", "/api/agents") if a["chat_id"] == "chat-av"] == [av]
    for bad in ("<svg onload=x>", "data:text/html;base64,PGI+", "x" * 17):
        with pytest.raises(urllib.error.HTTPError) as e:
            api(base, "POST", "/api/agents/avatar", {"chat_id": "chat-av", "avatar": bad})
        assert e.value.code == 400
    api(base, "POST", "/api/agents/avatar", {"chat_id": "chat-av", "avatar": ""})
    assert [a["avatar"] for a in api(base, "GET", "/api/agents") if a["chat_id"] == "chat-av"] == [""]
