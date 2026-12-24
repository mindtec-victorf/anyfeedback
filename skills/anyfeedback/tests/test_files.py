import base64
import json
import sqlite3
import urllib.error
import urllib.request

import pytest

import anyc
from conftest import api
from store import Conflict, Store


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


def test_file_cover_carries_the_revision_of_its_artboard_and_the_list_follows_every_change(base):
    c = api(base, "POST", "/api/canvas", {"title": "Cover", "chat_id": "chat-cv", "chat_label": "Cover"})
    a = api(base, "POST", f"/api/canvas/{c['id']}/artboards", {"label": "List", "html": "<p>x</p>", "width": 800, "height": 500})["id"]
    mine = lambda: next(f for f in api(base, "GET", "/api/files") if f["id"] == c["file_id"])
    assert mine()["cover"] == {"src": f"/a/{a}", "width": 800, "height": 500, "rev": "1"}
    api(base, "POST", f"/api/canvas/{c['id']}/artboards", {"label": "List", "html": "<p>y</p>", "artboard_id": a})
    api(base, "POST", f"/api/files/{c['file_id']}/rename", {"title": "Cover 2"})
    f = mine()
    assert (f["cover"]["rev"], f["title"]) == ("2", "Cover 2")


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


def test_a_release_covers_what_its_plan_named_and_reaches_the_agent_once(store):
    a = store.create_canvas("A", "chat-x", "crm")["id"]
    b = store.create_canvas("B", "chat-x", "crm")["id"]
    lst, order, old = (store.publish(a, n, "<p>x</p>")["id"] for n in ("List", "Order", "Old"))
    stock = store.publish(b, "Stock", "<p>x</p>")["id"]
    store.set_artboard_state(lst, "approved")
    store.set_artboard_state(old, "rejected")

    def split(plan):
        return [x["id"] for p in plan["pages"] for x in p["artboards"]], {x["id"]: x["why"] for p in plan["pages"] for x in p["skipped"]}

    approved, page, whole = (store.handover_plan(a, s) for s in ("approved", "page", "file"))
    assert split(approved) == ([lst], {order: "unapproved", old: "rejected"})
    assert split(page) == ([lst, order], {old: "rejected"})
    assert split(whole) == ([lst, order, stock], {old: "rejected"})
    assert (whole["total"], whole["approves"]) == (3, 2)
    with pytest.raises(Conflict):
        store.hand_over(a, "file", approved["pages"], "go", "Ana")
    assert store.inbox("chat-x", 0) == []
    m = store.hand_over(a, "file", whole["pages"], "go", "Ana")
    assert [x["id"] for x in store.inbox("chat-x", 0)] == [m["id"]]
    assert m["anchor"] == {"kind": "release", "scope": "file", "artboards": [lst, order], "pages": [
        {"canvas_id": a, "title": "A", "artboards": [lst, order]}, {"canvas_id": b, "title": "B", "artboards": [stock]}]}
    assert [x["state"] for x in store.get_canvas(b)["artboards"]] == ["approved"]
    again = store.handover_plan(b, "file")
    assert again["total"] == 0 and split(again)[1][stock] == "developing"
    with pytest.raises(ValueError):
        store.hand_over(a, "file", again["pages"], "go", "Ana")
    r = store.get_canvas(b)["releases"][-1]
    assert (r["id"], r["total"], r["done"]) == (m["id"], 3, 0)
    store.resolve(m["id"])
    assert store.get_canvas(b)["releases"][-1]["done"] == 3
    assert split(store.handover_plan(b, "page")) == ([], {stock: "delivered"})
    store.add_comment(b, stock, {}, "one more thing", "Ana")
    assert split(store.handover_plan(b, "page"))[0] == [stock]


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


def test_canvases_of_a_file_go_by_natural_title_until_one_is_moved(store):
    ids = {t: store.create_canvas(t, "chat-x", "crm")["id"] for t in ("10 · Billing", "2 · Plans", "1 · Sign up")}
    fid = store.get_canvas(ids["2 · Plans"])["file_id"]
    titles = lambda: [c["title"] for c in store.get_file(fid)["canvases"]]
    assert titles() == ["1 · Sign up", "2 · Plans", "10 · Billing"]
    assert store.move_canvas(ids["10 · Billing"], position=1) == {"id": ids["10 · Billing"], "file_id": fid, "position": 1}
    assert titles() == ["10 · Billing", "1 · Sign up", "2 · Plans"]
    late = store.create_canvas("0 · Late", "chat-x", "crm")["id"]
    assert titles()[-1] == "0 · Late"
    assert store.list_files()[0]["first_canvas"] == ids["10 · Billing"]
    other = store.create_canvas("Elsewhere", "chat-y", "shop")
    assert store.move_canvas(late, file=other["file_id"])["position"] == 2
    assert [c["id"] for c in store.get_file(other["file_id"])["canvases"]] == [other["id"], late]


def test_renaming_a_canvas_and_a_flow_title_change_show_in_its_file(store, tmp_path):
    a = store.create_canvas("Old", "chat-x", "crm")["id"]
    assert store.rename_canvas(a, "  New  ") == {"id": a, "title": "New"}
    with pytest.raises(ValueError):
        store.rename_canvas(a, " ")
    (tmp_path / "f").mkdir()
    (tmp_path / "f" / "s.html").write_text("<p>s</p>", encoding="utf-8")
    (tmp_path / "f" / "flow.json").write_text(json.dumps({"version": 1, "title": "1 · Start", "screens": [{"id": "s", "file": "s.html"}]}), encoding="utf-8")
    c = store.open_flow(str(tmp_path / "f"), "chat-x", "crm")["id"]
    (tmp_path / "f" / "flow.json").write_text(json.dumps({"version": 1, "title": "2 · Sign up", "screens": [{"id": "s", "file": "s.html"}]}), encoding="utf-8")
    assert store.open_flow(str(tmp_path / "f"), "chat-x", "crm")["title"] == "2 · Sign up"
    store.rename_canvas(c, "3 · Pay")
    assert json.loads((tmp_path / "f" / "flow.json").read_text(encoding="utf-8"))["title"] == "3 · Pay"
    assert store.get_canvas(c)["title"] == "3 · Pay"


def test_a_trashed_canvas_leaves_its_file_comes_back_and_is_purged_after_14_days(store, clock):
    a = store.create_canvas("A", "chat-x", "crm")["id"]
    b = store.create_canvas("B", "chat-x", "crm")["id"]
    store.add_comment(b, None, {"kind": "canvas"}, "hi", "V")
    fid = store.get_canvas(a)["file_id"]
    store.trash_canvas(b)
    assert [c["id"] for c in store.get_file(fid)["canvases"]] == [a]
    assert store.list_files()[0]["canvases"] == 1 and store.agents()[0]["pending"] == []
    assert [c["id"] for c in store.trashed_canvases()] == [b]
    with pytest.raises(ValueError):
        store.purge_canvas(a)
    store.restore_canvas(b)
    assert [c["id"] for c in store.get_file(fid)["canvases"]] == [a, b]
    store.trash_canvas(b)
    clock.t += 15 * 86400
    store.list_files()
    with pytest.raises(KeyError):
        store.get_canvas(b)
    assert store.trashed_canvases() == []


def test_canvas_routes_rename_move_and_trash(base):
    a = api(base, "POST", "/api/canvas", {"title": "B", "chat_id": "chat-r", "chat_label": "r"})["id"]
    b = api(base, "POST", "/api/canvas", {"title": "A", "chat_id": "chat-r", "chat_label": "r"})["id"]
    fid = api(base, "GET", f"/api/canvas/{a}")["file_id"]
    assert [c["id"] for c in api(base, "GET", f"/api/files/{fid}")["canvases"]] == [b, a]
    api(base, "POST", f"/api/canvas/{a}/move", {"position": 1})
    api(base, "POST", f"/api/canvas/{b}/rename", {"title": "Z"})
    assert [(c["id"], c["title"]) for c in api(base, "GET", f"/api/files/{fid}")["canvases"]] == [(a, "B"), (b, "Z")]
    api(base, "POST", f"/api/canvas/{b}/trash", {})
    assert [c["id"] for c in api(base, "GET", "/api/canvases/trash")] == [b]
    api(base, "POST", f"/api/canvas/{b}/restore", {})
    assert api(base, "GET", "/api/canvases/trash") == []


def test_file_lists_canvases_by_natural_title_and_a_flow_title_follows_flow_json(base, tmp_path):
    ids = [api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-n", "chat_label": "n"})["id"] for t in ("10 · Ten", "2 · Two")]
    (tmp_path / "s.html").write_text("<p>s</p>", encoding="utf-8")
    (tmp_path / "flow.json").write_text(json.dumps({"version": 1, "title": "1 · One", "screens": [{"id": "s", "file": "s.html"}]}), encoding="utf-8")
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "chat-n", "chat_label": "n"})["id"]
    fid = api(base, "GET", f"/api/canvas/{c}")["file_id"]
    assert [x["title"] for x in api(base, "GET", f"/api/files/{fid}")["canvases"]] == ["1 · One", "2 · Two", "10 · Ten"]
    (tmp_path / "flow.json").write_text(json.dumps({"version": 1, "title": "3 · Three", "screens": [{"id": "s", "file": "s.html"}]}), encoding="utf-8")
    assert api(base, "GET", f"/api/canvas/{c}")["title"] == "3 · Three"
    assert [x["title"] for x in api(base, "GET", f"/api/files/{fid}")["canvases"]] == ["2 · Two", "3 · Three", "10 · Ten"]
    api(base, "POST", f"/api/canvas/{c}/rename", {"title": "4 · Four"})
    assert json.loads((tmp_path / "flow.json").read_text(encoding="utf-8"))["title"] == "4 · Four"


def test_agent_notes_stay_on_the_canvas_and_out_of_the_inbox(base):
    c = api(base, "POST", "/api/canvas", {"title": "N", "chat_id": "chat-notes", "chat_label": "p"})["id"]
    assert api(base, "GET", f"/api/canvas/{c}/notes") == []
    api(base, "POST", f"/api/canvas/{c}/notes", {"text": "  header uses tokens.css  "})
    out = api(base, "POST", f"/api/canvas/{c}/notes", {"text": "B is the chosen one", "artboard_id": "abc"})
    assert [(n["id"], n["artboard_id"], n["text"]) for n in out] == [(1, "", "header uses tokens.css"), (2, "abc", "B is the chosen one")]
    assert api(base, "POST", f"/api/canvas/{c}/notes", {"drop": 1}) == out[1:]
    assert api(base, "GET", f"/api/canvas/{c}/notes") == out[1:]
    for bad in ({"text": " "}, {"text": "x" * 2001}):
        with pytest.raises(urllib.error.HTTPError) as e:
            api(base, "POST", f"/api/canvas/{c}/notes", bad)
        assert e.value.code == 400
    with pytest.raises(urllib.error.HTTPError) as e:
        api(base, "GET", "/api/canvas/nope000/notes")
    assert e.value.code == 404


def test_folders_hold_files_and_deleting_one_sends_its_files_back_to_drafts(base):
    a = api(base, "POST", "/api/canvas", {"title": "A", "chat_id": "chat-f1", "chat_label": "one"})["file_id"]
    b = api(base, "POST", "/api/canvas", {"title": "B", "chat_id": "chat-f2", "chat_label": "two"})["file_id"]
    assert api(base, "GET", "/api/folders") == []
    p = api(base, "POST", "/api/folders", {"name": "  Project X  "})
    assert p["name"] == "Project X"
    q = api(base, "POST", "/api/folders", {"name": "Archive"})
    assert [x["name"] for x in api(base, "GET", "/api/folders")] == ["Archive", "Project X"]
    api(base, "POST", f"/api/files/{a}/move", {"folder_id": p["id"]})
    folder = {f["id"]: f["folder_id"] for f in api(base, "GET", "/api/files")}
    assert folder == {a: p["id"], b: None}
    assert api(base, "POST", f"/api/folders/{p['id']}/rename", {"name": "Project Y"})["name"] == "Project Y"
    for path, body in ((f"/api/files/{a}/move", {"folder_id": "nope"}), ("/api/folders", {"name": " "}), ("/api/folders/nope/rename", {"name": "Z"})):
        with pytest.raises(urllib.error.HTTPError) as e:
            api(base, "POST", path, body)
        assert e.value.code in (400, 404)
    api(base, "POST", f"/api/files/{b}/move", {"folder_id": q["id"]})
    api(base, "POST", f"/api/files/{b}/move", {"folder_id": None})
    api(base, "POST", f"/api/folders/{p['id']}/delete", {})
    assert [x["id"] for x in api(base, "GET", "/api/folders")] == [q["id"]]
    assert {f["id"]: f["folder_id"] for f in api(base, "GET", "/api/files")} == {a: None, b: None}


def test_a_new_file_goes_into_the_folder_the_agent_names_and_a_filed_one_stays(base):
    a = api(base, "POST", "/api/canvas", {"title": "A", "chat_id": "chat-g", "chat_label": "g", "folder": "Client Y"})
    folders = api(base, "GET", "/api/folders")
    assert [x["name"] for x in folders] == ["Client Y"] and a["folder_id"] == folders[0]["id"]
    b = api(base, "POST", "/api/canvas", {"title": "B", "chat_id": "chat-h", "chat_label": "h", "folder": "client y"})
    assert b["folder_id"] == a["folder_id"] and len(api(base, "GET", "/api/folders")) == 1
    other = api(base, "POST", "/api/folders", {"name": "Mine"})
    api(base, "POST", f"/api/files/{a['file_id']}/move", {"folder_id": other["id"]})
    again = api(base, "POST", "/api/canvas", {"title": "C", "chat_id": "chat-g", "chat_label": "g", "folder": "Client Y"})
    assert again["file_id"] == a["file_id"] and again["folder_id"] == other["id"]
    assert api(base, "POST", "/api/canvas", {"title": "D", "chat_id": "chat-i", "chat_label": "i"})["folder_id"] is None


def test_briefs_chain_from_the_artboard_up_to_the_file_and_reach_the_inbox(store):
    c = store.create_canvas("Customers", "chat-x", "crm")
    a = store.publish(c["id"], "List", "<p>hi</p>")["id"]
    assert store.briefs("artboard", a) == {"artboard": "", "page": "", "file": ""}
    store.set_brief("file", c["file_id"], "CRM for a small sales team")
    store.set_brief("page", c["id"], "customer list, dense")
    assert store.set_brief("artboard", a, "the list on desktop") == {"artboard": "the list on desktop", "page": "customer list, dense", "file": "CRM for a small sales team"}
    assert store.briefs("page", c["id"]) == {"page": "customer list, dense", "file": "CRM for a small sales team"}
    store.add_comment(c["id"], a, {"kind": "canvas", "x": 0, "y": 0}, "bigger", "Ana")
    store.add_comment(c["id"], None, {"kind": "canvas", "x": 0, "y": 0}, "whole page", "Ana")
    got = [i["briefs"] for i in store.inbox("chat-x")]
    assert got == [store.briefs("artboard", a), store.briefs("page", c["id"])]
    with pytest.raises(ValueError):
        store.set_brief("folder", c["file_id"], "x")
    with pytest.raises(KeyError):
        store.set_brief("artboard", "nope", "x")

def test_developing_and_delivered_keep_the_approval_and_the_html_and_verifies_are_read_back(store):
    c = store.create_canvas("t", "chat-d", "d")
    a = store.publish(c["id"], "List", "<p>x</p>")["id"]
    assert store.set_artboard_state(a, "developing")["approved"] is False
    store.set_artboard_state(a, "approved")
    assert store.set_artboard_state(a, "developing")["approved"] is True
    assert store.last_verify(a) is None
    store.record_verify(a, {"delivered_artboard": "b", "diff": 0.0, "ok": True, "at": "t0"})
    d = store.set_artboard_state(a, "delivered")
    assert (d["state"], d["approved"]) == ("delivered", True)
    assert store.artboard_html(a) == "<p>x</p>" and store.approved(a)
    assert store.set_artboard_state(a, "active")["approved"] is False
    store.record_verify(a, {"delivered_artboard": "b", "diff": 0.5, "ok": False, "at": "t1"})
    store.record_verify(a, {"delivered_artboard": "b", "diff": 0.0, "ok": True, "at": "t2"})
    assert store.last_verify(a)["at"] == "t2"
    assert "warning" in store.set_brief("artboard", a, "x" * 801)
    assert "warning" not in store.set_brief("artboard", a, "short")
    q = store.diverge(c["id"], a, "Header: the real logo is wider")
    assert (q["state"], q["artboard_id"], q["meta"]["kind"], q["meta"]["via"], q["meta"]["options"]) == ("asking", a, "divergence", "agent", ["Accept", "Refuse"])
    with pytest.raises(ValueError):
        store.diverge(c["id"], a, "no reason")


def test_a_closed_comment_reopens_into_the_inbox_with_the_agent_reason(store):
    c = store.create_canvas("t", "chat-r", "r")
    i = store.add_comment(c["id"], None, {}, "bigger", "p")["id"]
    with pytest.raises(ValueError):
        store.reopen_comment(i, "")
    store.resolve(i)
    assert store.reopen_comment(i, "not done yet")["state"] == "open"
    assert [x["id"] for x in store.inbox("chat-r", 0)] == [i]
    assert store.get_canvas(c["id"])["comments"][0]["replies"][0]["text"] == "not done yet"
    store.fail(i, "x")
    assert store.reopen_comment(i, "")["state"] == "open"


def test_each_page_of_a_file_says_what_the_agent_works_on_what_waits_for_it_and_what_waits_for_the_person(store):
    a = store.create_canvas("Shell", "chat-x", "ds")["id"]
    first = store.add_comment(a, None, {"kind": "canvas", "x": 0, "y": 0}, "bigger", "Ana")
    store.add_comment(a, None, {"kind": "canvas", "x": 0, "y": 0}, "smaller", "Ana")
    store.claim(first["id"], "chat-x")
    store.ask(a, "Keep the serif?")
    page = store.get_file(store.get_canvas(a)["file_id"])["canvases"][0]
    assert (page["working"], page["open"], page["asking"]) == (1, 1, 1)


def test_pin_states_doing_delivered_and_review_stay_until_changed_and_count_for_the_page(store):
    a = store.create_canvas("Shell", "chat-x", "ds")["id"]
    c = store.add_comment(a, None, {"kind": "canvas", "x": 0, "y": 0}, "bigger", "Ana")["id"]
    doing = store.set_comment_state(c, "doing", "Making the button bigger")
    assert doing["state"] == "doing" and [r["text"] for r in store._thread(c)] == ["Making the button bigger"]
    page = lambda: store.get_file(store.get_canvas(a)["file_id"])["canvases"][0]
    assert (page()["working"], page()["open"]) == (1, 0)
    with pytest.raises(ValueError):
        store.set_comment_state(c, "delivered", "")
    assert store.set_comment_state(c, "review", "Is 48 px right?")["state"] == "review"
    assert (page()["review"], page()["asking"]) == (1, 0)
    assert store.reopen_comment(c, "")["state"] == "open"
    with pytest.raises(ValueError):
        store.set_comment_state(c, "done", "")


def test_a_delivery_waits_for_an_answer_to_every_difference_of_the_latest_check(store):
    c = store.create_canvas("Shell", "chat-x", "ds")["id"]
    ab = store.publish(c, "Home", "<p>x</p>", width=800, height=600)["id"]
    pin = store.add_comment(c, ab, {"selector": "p"}, "bigger", "Ana")["id"]

    def refused(why):
        with pytest.raises(ValueError, match=why):
            store.set_artboard_state(ab, "delivered")

    check = lambda at, n: store.record_check(ab, {"at": at, "found": {"total": n, "list": [{"t": "gone"} for _ in range(n)]}})
    say = lambda i, answer: store.record_check(ab, {"at": "1", "index": i, "answer": answer})
    store.record_verify(ab, {"ok": True, "at": "1", "delivered_artboard": ab})
    check("1", 3)
    refused("3 of 3 differences")
    with pytest.raises(ValueError, match="3 of 3 differences"):
        store.set_comment_state(pin, "delivered", "")
    say(0, "keep")
    say(1, "fix")
    refused("1 of 3 differences")
    say(2, "keep")
    refused("fix 1 difference:")
    say(1, "keep")
    assert store.set_artboard_state(ab, "delivered")["state"] == "delivered"
    with pytest.raises(ValueError):
        say(3, "keep")
    store.record_check(ab, {"at": "2", "error": "no page"})
    refused("did not open")
    check("3", 0)
    assert store.set_artboard_state(ab, "delivered")["state"] == "delivered"
    check("4", 1)
    store.record_verify(ab, {"ok": True, "at": "5"})
    assert store.set_artboard_state(ab, "delivered")["state"] == "delivered"
    assert "found" not in store.get_canvas(c)["checks"][ab]


def test_a_pin_or_an_artboard_is_delivered_only_with_a_passing_verify_or_an_accepted_divergence(store):
    a = store.create_canvas("Shell", "chat-x", "ds")["id"]
    ab = store.publish(a, "Home", "<p>x</p>", width=800, height=600)["id"]
    c = store.add_comment(a, ab, {"selector": "p"}, "bigger", "Ana")["id"]
    with pytest.raises(ValueError, match="verify"):
        store.set_comment_state(c, "delivered", "looks right")
    with pytest.raises(ValueError, match="verify"):
        store.set_artboard_state(ab, "delivered")
    store.record_verify(ab, {"ok": False, "delivered_artboard": "copy1"})
    with pytest.raises(ValueError):
        store.set_comment_state(c, "delivered", "")
    store.record_verify(ab, {"ok": True, "delivered_artboard": "copy1"})
    assert store.set_comment_state(c, "delivered", "")["state"] == "delivered"
    assert store.set_artboard_state(ab, "delivered")["state"] == "delivered"
    loose = store.add_comment(a, None, {"kind": "canvas", "x": 0, "y": 0}, "add a page", "Ana")["id"]
    with pytest.raises(ValueError):
        store.set_comment_state(loose, "delivered", "done")
    other = store.publish(a, "Other", "<p>y</p>", width=800, height=600)["id"]
    q = store.diverge(a, other, "Title: serif kept on purpose")
    with pytest.raises(ValueError):
        store.set_artboard_state(other, "delivered")
    store.answer(q["id"], "Accept", "Ana")
    assert store.set_artboard_state(other, "delivered")["state"] == "delivered"
