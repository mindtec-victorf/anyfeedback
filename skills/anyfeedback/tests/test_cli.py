import json
import os
import signal
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

import pytest

from conftest import free_port

CLI = Path(__file__).resolve().parents[1] / "scripts" / "anyfeedback.py"
CMD = [os.environ["ANYFEEDBACK_BIN"]] if os.environ.get("ANYFEEDBACK_BIN") else [sys.executable, str(CLI)]


def cli(env, *args):
    r = subprocess.run([*CMD, *args], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


def _api(home, method, path, body):
    port = json.loads((home / "server.json").read_text())["port"]
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=json.dumps(body).encode(), method=method,
                                 headers={"Content-Type": "application/json", "Origin": f"http://127.0.0.1:{port}"})
    return json.loads(urllib.request.urlopen(req, timeout=10).read())


def flow_files(home: Path, canvas: str) -> dict[str, str]:
    """Return the files of the flow of `canvas` on the running server of `home` as {path: text}, binary bytes replaced."""
    import base64
    port = json.loads((home / "server.json").read_text())["port"]
    got = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{canvas}/files", timeout=10).read())["files"]
    return {rel: base64.b64decode(b).decode("utf-8", "replace") for rel, b in got.items()}


def put_flow_file(home: Path, canvas: str, rel: str, text: str) -> dict:
    """Write `text` to the file `rel` of the flow of `canvas`, over the version the server holds now, and return its answer."""
    import base64
    import hashlib
    old = flow_files(home, canvas).get(rel)
    return _api(home, "POST", f"/api/canvas/{canvas}/files", {"base": {rel: old and hashlib.sha256(old.encode()).hexdigest()}, "flow": None,
                "files": {rel: base64.b64encode(text.encode()).decode()}})


def _post_comment(env, home, canvas, text="hi"):
    port = json.loads((home / "server.json").read_text())["port"]
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/canvas/{canvas}/comments",
                                 data=json.dumps({"artboard_id": None, "anchor": {}, "text": text, "author": "V"}).encode(),
                                 method="POST", headers={"Content-Type": "application/json"})
    return json.loads(urllib.request.urlopen(req, timeout=5).read())


def test_create_canvas_starts_server_and_writes_session(env, anyfeedback_home):
    out = cli(env, "create-canvas", "--title", "Customers", "--chat", "chat-x", "--label", "proto")
    assert (anyfeedback_home / "server.json").exists()
    assert out["url"].endswith("/c/" + out["id"])
    assert not (anyfeedback_home / "sessions").exists()


def test_server_restart_keeps_data(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    _post_comment(env, anyfeedback_home, c)
    pid = json.loads((anyfeedback_home / "server.json").read_text())["pid"]
    os.kill(pid, signal.SIGTERM)
    time.sleep(0.5)
    items = cli(env, "inbox", "--chat", "chat-x")
    assert [i["text"] for i in items] == ["hi"]
    assert json.loads((anyfeedback_home / "server.json").read_text())["pid"] != pid


def test_watch_prints_line_per_comment(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=env, stdout=subprocess.PIPE, text=True)
    try:
        time.sleep(0.5)
        _post_comment(env, anyfeedback_home, c, "first")
        _post_comment(env, anyfeedback_home, c, "second\nwith a break")
        t0 = time.time()
        lines = []
        while len(lines) < 2 and time.time() - t0 < 5:
            lines.append(p.stdout.readline())
        assert all(line.startswith("ANYFEEDBACK comment=") for line in lines)
        assert "second with a break" in lines[1]
    finally:
        p.kill()


def test_port_in_use_falls_back(env, anyfeedback_home):
    port = int(env["ANYFEEDBACK_PORT"])
    busy = socket.socket()
    busy.bind(("127.0.0.1", port))
    busy.listen()
    try:
        p = subprocess.Popen([*CMD, "serve"], env=env)
        t0 = time.time()
        while not (anyfeedback_home / "server.json").exists() and time.time() - t0 < 5:
            time.sleep(0.1)
        got = json.loads((anyfeedback_home / "server.json").read_text())["port"]
        p.terminate()
        assert got != port
    finally:
        busy.close()


def test_full_cycle_cli(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    m = _post_comment(env, anyfeedback_home, c)
    cli(env, "claim", "--comment", str(m["id"]), "--chat", "chat-x")
    assert cli(env, "status", "--canvas", c, "--text", "Editing")["text"] == "Editing"
    cli(env, "reply", "--comment", str(m["id"]), "--text", "done", "--files", "a.html")
    cli(env, "resolve", "--comment", str(m["id"]))
    assert cli(env, "inbox", "--chat", "chat-x") == []


def test_watch_line_marks_truncation():
    sys.path.insert(0, str(CLI.parent))
    import anyfeedback
    line = anyfeedback._line({"id": 1, "canvas_id": "c", "number": 1, "artboard_label": "A", "text": "x" * 400})
    assert line.endswith("…")
    assert anyfeedback._line({"id": 1, "canvas_id": "c", "number": 1, "artboard_label": "A", "text": "short"}).endswith(":: short")


def test_concurrent_ensure_single_server(env, anyfeedback_home):
    procs = [subprocess.Popen([*CMD, "inbox", "--chat", "x"], env=env, stdout=subprocess.PIPE, text=True) for _ in range(3)]
    outs = [p.communicate(timeout=20)[0] for p in procs]
    assert all(json.loads(o) == [] for o in outs)
    assert json.loads((anyfeedback_home / "server.json").read_text())["port"] == int(env["ANYFEEDBACK_PORT"])
    time.sleep(0.5)
    port = int(env["ANYFEEDBACK_PORT"])
    pids = set()
    for p in range(port, port + 21):
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"http://127.0.0.1:{p}/api/health", timeout=1) as r:
                pids.add(json.loads(r.read())["pid"])
        except OSError:
            continue
    assert len(pids) == 1


def test_watch_survives_non_utf8_stdout(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    e2 = dict(env, PYTHONIOENCODING="ascii")
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=e2, stdout=subprocess.PIPE)
    try:
        time.sleep(0.5)
        _post_comment(env, anyfeedback_home, c, "café 🔗")
        line = p.stdout.readline().decode("utf-8")
        assert "café 🔗" in line
        _post_comment(env, anyfeedback_home, c, "later")
        assert "later" in p.stdout.readline().decode("utf-8")
    finally:
        p.kill()


def test_watch_line_shows_intent_area_and_latest_answer():
    sys.path.insert(0, str(CLI.parent))
    import anyfeedback
    item = {"id": 9, "canvas_id": "c", "number": 4, "artboard_label": "A", "text": "original",
            "anchor": {"kind": "area"}, "meta": {"via": "context-menu", "layer": "table"},
            "thread": [{"author": "agent", "text": "done"}, {"author": "Alice", "text": "almost"}]}
    line = anyfeedback._line(item)
    assert "kind=area" in line and "via=context-menu" in line and "layer=table" in line
    assert "answer=yes" in line and line.endswith(":: almost")


def test_wait_returns_when_comment_arrives(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "codex-x", "--label", "l")["id"]
    p = subprocess.Popen([*CMD, "wait", "--chat", "codex-x", "--timeout", "20"], env=env, stdout=subprocess.PIPE, text=True)
    time.sleep(0.8)
    assert p.poll() is None
    _post_comment(env, anyfeedback_home, c, "hi codex")
    out, _ = p.communicate(timeout=10)
    assert [i["text"] for i in json.loads(out)] == ["hi codex"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the element comes from the Rust engine")
def test_a_sent_comment_arrives_at_once_and_the_pending_ones_together_with_their_elements(env, anyfeedback_home, tmp_path):
    c = cli(env, "open", "--title", "T", "--chat", "codex-g")["id"]
    page = tmp_path / "a.html"
    page.write_text("<body><h1>Orders</h1><button id=save>Save</button></body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))["id"]

    def say(text, sel, held=False):
        return _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": sel}, "text": text, "author": "V", "held": held})

    first = say("bigger", "#save", held=True)
    say("gone?", "#lost", held=True)
    p = subprocess.Popen([*CMD, "wait", "--chat", "codex-g", "--timeout", "20"], env=env, stdout=subprocess.PIPE, text=True)
    time.sleep(1.5)
    assert p.poll() is None
    cli(env, "patch", "--canvas", c, "--artboard", a, "--selector", "#save", "--text", 'Keep "it"')
    sent = time.time()
    _api(anyfeedback_home, "POST", f"/api/canvas/{c}/release", {})
    got = json.loads(p.communicate(timeout=15)[0])
    assert time.time() - sent < 3
    assert [i["text"] for i in got] == ["bigger", "gone?"]
    assert got[0]["element"] == {"selector": "#save", "text": 'Keep "it"'} and got[1]["element"]["gone"] is True
    started = cli(env, "start", "--comment", str(first["id"]), "--chat", "codex-g", "--text", "Resizing")
    assert started["element"]["html"] == '<button id=save>Keep "it"</button>'
    say("while busy", "h1")
    w = subprocess.Popen([*CMD, "watch", "--chat", "codex-g"], env=env, stdout=subprocess.PIPE, text=True)
    try:
        assert "gone?" in w.stdout.readline()
        since = time.time()
        assert "while busy" in w.stdout.readline() and time.time() - since < 0.2
    finally:
        w.kill()


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN") or __import__("shot").browser() is None, reason="cut text is read by the Rust engine in a browser")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_cut_text_reaches_the_watch_once_or_else_the_next_publish(env, tmp_path, start):
    c = cli(env, start, "--title", "T", "--chat", "codex-cut")["id"]
    page, other = tmp_path / "a.html", tmp_path / "b.html"

    def write(text):
        page.write_text(f"<body><h1 id=t style='width:90px;white-space:nowrap;overflow:hidden'>{text}</h1></body>", encoding="utf-8")

    write("Monthly report of orders")
    other.write_text("<p>fine</p>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "List", "--file", str(page))
    assert a["warnings"] == []
    said, told = f'cut-text: artboard {a["id"]} "List": 1440px at="#t" "Monthly report of orders"', []
    for _ in range(12):
        time.sleep(2.5)
        told = cli(env, "publish", "--canvas", c, "--label", "Other", "--file", str(other))["warnings"]
        if told:
            break
    assert told == [said]
    p = subprocess.Popen([*CMD, "watch", "--chat", "codex-cut"], env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    try:
        time.sleep(0.5)
        cli(env, "publish", "--canvas", c, "--artboard", a["id"], "--label", "List", "--file", str(page))
        time.sleep(6)
        write("Yearly report of orders")
        cli(env, "publish", "--canvas", c, "--artboard", a["id"], "--label", "List", "--file", str(page))
        assert p.stdout.readline().strip() == f'ANYFEEDBACK warning=cut-text canvas={c} artboard={a["id"]} label="List" :: 1440px at="#t" "Yearly report of orders"'
    finally:
        p.kill()
    write("Weekly report of orders")
    time.sleep(3)
    cli(env, "publish", "--canvas", c, "--artboard", a["id"], "--label", "List", "--file", str(page))
    time.sleep(6)
    page.write_text("<body><h1 id=t>Fits</h1></body>", encoding="utf-8")
    assert cli(env, "publish", "--canvas", c, "--artboard", a["id"], "--label", "List", "--file", str(page))["warnings"] == []
    assert cli(env, "publish", "--canvas", c, "--label", "Last", "--file", str(other))["warnings"] == []


def test_wait_times_out_with_empty_list(env, anyfeedback_home):
    cli(env, "create-canvas", "--title", "T", "--chat", "cursor-x", "--label", "l")
    assert cli(env, "wait", "--chat", "cursor-x", "--timeout", "1") == []


def test_agent_guide_is_portable(env):
    r = subprocess.run([*CMD, "agent-guide"], env=env, capture_output=True, text=True, timeout=10)
    assert r.returncode == 0
    for word in ("wait --chat", "claim", "publish", "reply", "resolve", os.path.normpath(CMD[-1])):
        assert word in r.stdout


def test_start_and_finish_cover_the_whole_cycle(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    page = tmp_path / "a.html"
    page.write_text("<p>v1</p>")
    a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))["id"]
    m = _post_comment(env, anyfeedback_home, c, "change")
    got = cli(env, "start", "--comment", str(m["id"]), "--chat", "chat-x", "--text", "Changing", "--artboards", a)
    assert got["comment"]["state"] == "claimed" and got["status"]["text"] == "Changing"
    page.write_text("<p>v2</p>")
    out = cli(env, "finish", "--comment", str(m["id"]), "--text", "Done", "--publish", f"{a}={page}")
    assert out["comment"]["state"] == "resolved"
    assert out["published"][0]["rev"] == 2
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    canvas = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=5).read())
    assert canvas["status"]["text"] == ""
    assert canvas["comments"][0]["replies"][0]["files"] == ["a.html"]


def test_cursor_verb(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    out = cli(env, "cursor", "--canvas", c, "--agent", "Grace", "--artboard", "a1", "--selector", ".tbl", "--action", "click", "--text", "Adjusting")
    assert out["agent"] == "Grace" and out["action"] == "click"
    assert cli(env, "cursor", "--canvas", c, "--agent", "Grace", "--leave")["left"] is True


def test_watch_line_counts_group_targets():
    sys.path.insert(0, str(CLI.parent))
    import anyfeedback
    item = {"id": 1, "canvas_id": "c", "number": 1, "artboard_label": "A", "text": "align",
            "meta": {"via": "group", "targets": [{"artboard_id": "a"}, {"artboard_id": "b"}, {"artboard_id": "b"}]}}
    assert " via=group targets=3 " in anyfeedback._line(item)


def test_start_scans_every_screen_of_a_group_and_finish_scans_what_it_republishes(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-g", "--label", "l")["id"]
    page = tmp_path / "a.html"
    page.write_text("<p>v1</p>")
    a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))["id"]
    b = cli(env, "publish", "--canvas", c, "--label", "B", "--file", str(page))["id"]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/canvas/{c}/comments",
                                 data=json.dumps({"artboard_id": a, "anchor": {}, "text": "align", "author": "V",
                                                  "meta": {"via": "group", "targets": [{"artboard_id": a}, {"artboard_id": b}]}}).encode(),
                                 method="POST", headers={"Content-Type": "application/json"})
    m = json.loads(urllib.request.urlopen(req, timeout=5).read())
    got = cli(env, "start", "--comment", str(m["id"]), "--chat", "chat-g", "--text", "Aligning")
    assert sorted(got["status"]["artboards"]) == sorted([a, b])
    seen = []
    import threading
    stop = threading.Event()

    def poll():
        while not stop.is_set():
            st = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=5).read())["status"]
            seen.append(tuple(sorted(st.get("artboards") or [])))
            time.sleep(0.02)

    t = threading.Thread(target=poll)
    t.start()
    page.write_text("<p>v2</p>")
    cli(env, "finish", "--comment", str(m["id"]), "--text", "Done", "--publish", f"{a}={page}", "--publish", f"{b}={page}")
    stop.set()
    t.join()
    assert tuple(sorted([a, b])) in seen


def test_open_flow_prints_the_canvas_url(env, anyfeedback_home, tmp_path):
    from test_flow import write_flow
    write_flow(tmp_path)
    out = cli(env, "open", "--flow", str(tmp_path), "--chat", "chat-x")
    assert out["title"] == "Import" and out["url"].endswith("/c/" + out["id"])
    assert cli(env, "open", "--flow", str(tmp_path), "--chat", "chat-x")["id"] == out["id"]


def test_publish_and_move_place_artboards(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
    f = tmp_path / "s.html"
    f.write_text("<p>s</p>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "S", "--file", str(f), "--x", "100", "--y", "1200")
    assert (a["x"], a["y"]) == (100, 1200)
    assert cli(env, "move", "--canvas", c, "--artboard", a["id"], "--x", "0", "--y", "-900") == {"id": a["id"], "x": 0, "y": -900}


def test_watch_line_names_the_arrow_of_an_edge_comment():
    import anyfeedback
    line = anyfeedback._line({"id": 1, "canvas_id": "c", "number": 1, "artboard_label": None, "text": "why here?",
                              "anchor": {"kind": "edge", "edge": "list-new", "t": 0.5, "from": "list", "to": "new"}, "meta": {"via": "edge"}})
    assert 'artboard="" kind=edge edge=list→new via=edge :: why here?' in line


def test_ask_pins_a_question_that_reaches_the_agent_when_answered(env, anyfeedback_home, tmp_path):
    from test_flow import write_flow
    write_flow(tmp_path)
    c = cli(env, "open", "--flow", str(tmp_path), "--chat", "chat-q")["id"]
    q = cli(env, "ask", "--canvas", c, "--artboard", "list", "--selector", "a.go", "--text", "Only managers see this?")
    assert q["author"] == "agent" and q["state"] == "asking" and q["anchor"]["selector"] == "a.go"
    e = cli(env, "ask", "--canvas", c, "--edge", "list-new", "--t", "0.3", "--text", "Dialog or page?")
    assert e["artboard_id"] is None and e["anchor"] == {"kind": "edge", "edge": "list-new", "t": 0.3, "from": "list", "to": "new"}
    assert cli(env, "inbox", "--chat", "chat-q") == []
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/comments/{q['id']}/answer", method="POST",
                                 data=json.dumps({"text": "yes, managers only", "author": "Ana"}).encode(), headers={"Content-Type": "application/json"})
    urllib.request.urlopen(req, timeout=10).read()
    items = cli(env, "inbox", "--chat", "chat-q", "--json")
    assert [i["id"] for i in items] == [q["id"]] and {**{"images": []}, **items[0]["thread"][-1]} == {"author": "Ana", "text": "yes, managers only", "files": [], "images": []}
    import anyfeedback
    assert "via=agent answer=yes brief=missing:artboard,page,file :: yes, managers only" in anyfeedback._line(items[0])
    r = subprocess.run([*CMD, "ask", "--canvas", c, "--artboard", "list", "--text", "no selector"], env=env, capture_output=True, text=True, timeout=20)
    assert r.returncode != 0


def test_folders_and_move_file_by_folder_name(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-m", "--label", "m")
    assert cli(env, "folders") == []
    moved = cli(env, "move-file", "--file", c["file_id"], "--folder", "Client Z")
    folders = cli(env, "folders")
    assert [f["name"] for f in folders] == ["Client Z"] and moved["folder_id"] == folders[0]["id"]
    assert cli(env, "move-file", "--file", c["file_id"], "--folder", "client z")["folder_id"] == folders[0]["id"]
    assert cli(env, "move-file", "--file", c["file_id"])["folder_id"] is None
    assert len(cli(env, "folders")) == 1


def test_files_export_and_import(env, anyfeedback_home, tmp_path):
    page = tmp_path / "p.html"
    page.write_text("<p>hello</p>", encoding="utf-8")
    c = cli(env, "create-canvas", "--title", "Customers", "--chat", "chat-f", "--label", "crm")
    cli(env, "publish", "--canvas", c["id"], "--label", "List", "--file", str(page))
    other = cli(env, "create-canvas", "--title", "Ideas", "--chat", "chat-f", "--file", "Explorations")
    assert other["file_id"] != c["file_id"]
    assert [f["title"] for f in cli(env, "files", "--q", "custom")] == ["Customers"]
    out = tmp_path / "crm.anyc"
    saved = cli(env, "export", "--file", c["file_id"], "--out", str(out))
    assert saved["bytes"] == out.stat().st_size > 0
    got = cli(env, "import", "--path", str(out), "--title", "crm copy")
    assert got["title"] == "crm copy" and got["canvases"] == 1 and got["url"].endswith("/")
    assert len(cli(env, "files")) == 3


def test_open_canvas_hands_the_address_to_the_recorded_app(env, anyfeedback_home, tmp_path):
    seen = tmp_path / "seen.txt"
    if sys.platform == "win32":
        app = tmp_path / "app.cmd"
        app.write_text(f'@echo %1> "{seen}"\n')
    else:
        app = tmp_path / "app.sh"
        app.write_text(f'#!/bin/sh\necho "$1" > "{seen}"\n')
        app.chmod(0o755)
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    (anyfeedback_home / "app.json").write_text(json.dumps({"exe": str(app)}))
    out = cli(env, "open-canvas", "--canvas", c)
    assert out["opened"] == "app" and out["url"].endswith("/c/" + c)
    t0 = time.time()
    while not seen.exists() and time.time() - t0 < 5:
        time.sleep(0.1)
    assert seen.read_text().strip() == out["url"]


def test_file_status_is_set_by_the_agent_and_listed_with_the_file(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "St", "--chat", "chat-st")
    assert cli(env, "file-status", "--canvas", c["id"], "--status", "approved") == {"id": c["file_id"], "status": "approved"}
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    files = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/files", timeout=10).read())
    assert next(f for f in files if f["id"] == c["file_id"])["status"] == "approved"
    r = subprocess.run([*CMD, "file-status", "--canvas", c["id"], "--status", "shipped"], env=env, capture_output=True, text=True)
    assert r.returncode != 0


def test_publish_url_keeps_a_viewport_tall_artboard_however_long_the_page(env, tmp_path):
    c = cli(env, "create-canvas", "--title", "Long", "--chat", "chat-v")["id"]
    page = tmp_path / "long.html"
    page.write_text("<body style='margin:0'>" + "<p style='height:100px;margin:0'>r</p>" * 40 + "</body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Long", "--url", page.as_uri(), "--width", "1200")
    b = cli(env, "publish", "--canvas", c, "--label", "Long", "--url", page.as_uri(), "--width", "390", "--height", "700")
    assert (a["width"], a["height"], b["height"]) == (1200, 900, 700)


def test_publish_file_keeps_the_size_and_warns_about_vh_and_server_stylesheets(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "LP", "--chat", "chat-v")["id"]
    page = tmp_path / "lp.html"
    page.write_text('<html><head><link rel="stylesheet" href="http://localhost:4500/a.css"><style>.hero{min-height:100vh}</style></head>'
                    '<body><div style="height:50dvh">x</div></body></html>', encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "LP", "--file", str(page), "--width", "1440", "--height", "900")
    assert (a["width"], a["height"]) == (1440, 900)
    assert any("could not be inlined (http://localhost:4500/a.css)" in w for w in a["warnings"]) and not any(w.startswith("vh:") for w in a["warnings"])
    b = cli(env, "publish", "--canvas", c, "--label", "LP", "--file", str(page), "--artboard", a["id"], "--viewport-height", "800")
    assert (b["width"], b["height"], b["view_h"]) == (1440, 900, 800)
    assert any("window 800 px tall" in w for w in b["warnings"])
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    html = urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a['id']}", timeout=10).read().decode()
    assert "min-height:800px" in html and "height:400px" in html
    k = cli(env, "publish", "--canvas", c, "--label", "LP", "--file", str(page), "--artboard", a["id"], "--keep-vh")
    assert k["view_h"] == 0 and not any(w.startswith("vh:") for w in k["warnings"])
    html = urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a['id']}", timeout=10).read().decode()
    assert "min-height:100vh" in html



def test_publish_file_inlines_its_stylesheets_scripts_images_and_css_files(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Kit", "--chat", "chat-k")["id"]
    (tmp_path / "css").mkdir()
    (tmp_path / "css" / "base.css").write_text("@import 'more.css'; body{background:url(../dot.png)}", encoding="utf-8")
    (tmp_path / "css" / "more.css").write_text("h1{color:rgb(1,2,3)}", encoding="utf-8")
    (tmp_path / "dot.png").write_bytes(bytes([137]) + b"PNG fake")
    (tmp_path / "app.js").write_text("window.ok = 1;", encoding="utf-8")
    page = tmp_path / "kit.html"
    page.write_text('<html><head><link rel="stylesheet" href="css/base.css"><script src="app.js"></script></head>'
                    "<body><img src=\"dot.png\" alt=\"\"><div style=\"background:url('dot.png')\">x</div></body></html>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Kit", "--file", str(page), "--width", "800", "--height", "600")
    assert a["warnings"] == []
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    html = urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a['id']}", timeout=10).read().decode()
    assert "<link" not in html and "css/base.css" not in html and 'src="app.js"' not in html
    assert "rgb(1,2,3)" in html and "window.ok = 1;" in html and html.count("data:image/png;base64,") == 3


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine fetches the assets")
def test_publish_with_an_https_base_inlines_the_asset_when_the_system_trusts_its_ca(env, anyfeedback_home, tmp_path):
    import ssl, threading, http.server
    ca, cakey, crt, key, csr, ext = (tmp_path / n for n in ("ca.pem", "ca.key", "leaf.pem", "leaf.key", "leaf.csr", "leaf.ext"))
    sh = lambda *a: subprocess.run(["openssl", *a], check=True, capture_output=True)
    sh("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", str(cakey), "-out", str(ca), "-days", "1", "-subj", "/CN=test-ca")
    sh("req", "-newkey", "rsa:2048", "-nodes", "-keyout", str(key), "-out", str(csr), "-subj", "/CN=localhost")
    ext.write_text("subjectAltName=DNS:localhost\nbasicConstraints=CA:FALSE\n")
    sh("x509", "-req", "-in", str(csr), "-CA", str(ca), "-CAkey", str(cakey), "-CAcreateserial", "-out", str(crt), "-days", "1", "-extfile", str(ext))

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200); self.send_header("Content-Type", "text/css"); self.send_header("Content-Length", "20"); self.end_headers(); self.wfile.write(b"h1{color:rgb(7,8,9)}")
        def log_message(self, *a): pass
    srv = http.server.HTTPServer(("127.0.0.1", 0), H)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); ctx.load_cert_chain(crt, key)
    srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        env = {**env, "SSL_CERT_FILE": str(ca)}  # the platform store on Linux; Windows reads its own store
        c = cli(env, "create-canvas", "--title", "Tls", "--chat", "chat-tls")["id"]
        port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
        body = {"label": "T", "width": 400, "height": 300, "base": f"https://localhost:{srv.server_port}/", "html": '<html><head><link rel="stylesheet" href="a.css"></head><body><h1>x</h1></body></html>'}
        req = urllib.request.Request(f"http://127.0.0.1:{port}/api/canvas/{c}/artboards", json.dumps(body).encode(), {"Content-Type": "application/json"})
        a = json.loads(urllib.request.urlopen(req, timeout=30).read())
        assert not any(w.startswith("not-inlined") for w in a["warnings"]), a["warnings"]
        html = urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a['id']}", timeout=10).read().decode()
        assert "rgb(7,8,9)" in html and "a.css" not in html
    finally:
        srv.shutdown()


def test_export_tells_the_size_of_the_anyc_on_the_cli_and_the_mcp(env, tmp_path):
    """`export` prints the .anyc size in bytes and for people (size), both on the CLI and through the MCP tool."""
    page = tmp_path / "p.html"
    page.write_text("<p>" + "x" * 5000 + "</p>", encoding="utf-8")
    c = cli(env, "create-canvas", "--title", "Sized", "--chat", "chat-s", "--label", "s")
    cli(env, "publish", "--canvas", c["id"], "--label", "One", "--file", str(page))
    out = tmp_path / "s.anyc"
    saved = cli(env, "export", "--file", c["file_id"], "--out", str(out))
    kb = out.stat().st_size / 1024
    assert saved["bytes"] == out.stat().st_size and saved["size"] == f"{kb:.1f}".removesuffix(".0") + " KB"
    lines = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "export", "arguments": {"file": c["file_id"], "out": str(tmp_path / "m.anyc")}}},
    ]
    r = subprocess.run([*CMD, "mcp"], env=env, input="\n".join(json.dumps(x) for x in lines) + "\n", capture_output=True, text=True, timeout=60)
    got = json.loads({m["id"]: m for m in map(json.loads, r.stdout.splitlines())}[2]["result"]["content"][0]["text"])
    assert got["bytes"] == (tmp_path / "m.anyc").stat().st_size and got["size"].endswith(" KB")


def test_mcp_lists_the_daily_tools_and_runs_every_verb(env):
    """The list has the daily verbs, `verbs` and `run`; a verb outside it still runs by its own name and through `run`, and a bad line does not end the server."""
    lines = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "create_canvas", "arguments": {"title": "Via MCP", "chat": "mcp-chat", "label": "m"}}},
        {"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "claim", "arguments": {"comment": 999999, "chat": "mcp-chat"}}},
        {"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "serve", "arguments": {}}},
        {"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "run", "arguments": {"verb": "files"}}},
    ]
    sent = b"\xff\n" + "\n".join(json.dumps(x) for x in lines).encode() + b"\nnot json\n"
    r = subprocess.run([*CMD, "mcp"], env=env, input=sent, capture_output=True, timeout=60)
    out = {m["id"]: m for m in map(json.loads, r.stdout.decode().splitlines())}
    assert sorted(out, key=str) == [1, 2, 3, 4, 5, 6, None]
    assert out[1]["result"]["capabilities"] == {"tools": {}} and "start" in out[1]["result"]["instructions"]
    tools = {t["name"]: t for t in out[2]["result"]["tools"]}
    assert {"open", "publish", "wait", "start", "finish", "verbs", "run", "erase"} <= set(tools) and not {"serve", "watch", "mcp", "note"} & set(tools)
    assert [f["title"] for f in json.loads(out[6]["result"]["content"][0]["text"])] == ["Via MCP"]
    assert tools["finish"]["description"] and set(tools["finish"]["inputSchema"]["required"]) == {"comment", "text"}
    assert tools["finish"]["inputSchema"]["properties"]["publish"]["type"] == "array"
    made = json.loads(out[3]["result"]["content"][0]["text"])
    assert out[3]["result"]["isError"] is False and made["id"]
    assert out[4]["result"]["isError"] is True
    assert out[5]["error"]["code"] == -32602 and out[None]["error"]["code"] == -32700


@pytest.mark.skipif(__import__("shot").browser() is None, reason="no Chrome or Edge installed")
def test_shot_takes_a_png_of_a_url_with_the_installed_browser(env: dict, tmp_path: Path) -> None:
    """`shot` writes a PNG of the asked size and prints its path; a browser path that does not exist fails with exit 1."""
    page = tmp_path / "p.html"
    page.write_text("<body style='margin:0;background:#0a0'>hi</body>", encoding="utf-8")
    out = tmp_path / "out" / "p.png"
    assert cli(env, "shot", "--url", page.as_uri(), "--out", str(out), "--width", "300", "--height", "180") == {"file": str(out)}
    png = out.read_bytes()
    assert png[:4] == bytes.fromhex("89504e47") and int.from_bytes(png[16:20], "big") == 300 and int.from_bytes(png[20:24], "big") == 180
    r = subprocess.run([*CMD, "shot", "--url", page.as_uri(), "--out", str(out)], env={**env, "ANYFEEDBACK_CHROME": str(tmp_path / "none.exe")},
                       capture_output=True, text=True, timeout=20)
    assert r.returncode == 1


def _png(path: Path) -> tuple:
    """Return the width, height and a pixel(x, y) -> (r, g, b) reader of the 8-bit RGB or RGBA PNG at `path`."""
    import struct
    import zlib
    data, pos, idat = path.read_bytes(), 8, b""
    while pos < len(data):
        n, kind = struct.unpack(">I4s", data[pos:pos + 8])
        if kind == b"IHDR":
            w, h, _, color = struct.unpack(">IIBB", data[pos + 8:pos + 18])
        if kind == b"IDAT":
            idat += data[pos + 8:pos + 8 + n]
        pos += n + 12
    ch = 4 if color == 6 else 3
    raw, stride, rows, prev = zlib.decompress(idat), w * ch, [], bytearray(w * ch)
    for y in range(h):
        f, row = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride):
            a, b, c = row[i - ch] if i >= ch else 0, prev[i], prev[i - ch] if i >= ch else 0
            p = a + b - c
            row[i] = (row[i] + [0, a, b, (a + b) // 2, a if abs(p - a) <= abs(p - b) and abs(p - a) <= abs(p - c) else b if abs(p - b) <= abs(p - c) else c][f]) & 255
        rows.append(row)
        prev = row
    return w, h, lambda x, y: tuple(rows[y][x * ch:x * ch + 3])


needs_rust_and_chrome = pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN") or __import__("shot").browser() is None,
                                           reason="the shot verb with --canvas, --artboard and --state is the Rust engine's, and needs Chrome or Edge")


@needs_rust_and_chrome
def test_shot_of_an_artboard_is_the_picture_the_canvas_shows_at_its_own_size(env, anyfeedback_home, tmp_path):
    """A 390 px flow screen comes out 390 px wide and as tall as the screen, its part drawn in; a loose artboard still works."""
    from test_flow import write_flow
    flow_dir = tmp_path / "flow"
    data = {"version": 1, "title": "Phone", "screens": [{"id": "s1", "label": "S1", "file": "screens/s1.html", "width": 390, "height": 700}], "edges": []}
    write_flow(flow_dir, data, {"screens/s1.html": '<body style="margin:0;background:#fff"><af-part src="parts/top.html"></af-part></body>'})
    (flow_dir / "parts").mkdir()
    (flow_dir / "parts" / "top.html").write_text('<div style="height:200px;background:#0a0"></div>', encoding="utf-8")
    canvas = cli(env, "open", "--flow", str(flow_dir), "--chat", "chat-x")["id"]
    out = tmp_path / "flow.png"
    assert cli(env, "shot", "--canvas", canvas, "--artboard", "s1", "--out", str(out)) == {"file": str(out), "width": 390, "height": 700}
    w, h, px = _png(out)
    assert (w, h) == (390, 700) and px(195, 100) == (0, 170, 0) and px(195, 600) == (255, 255, 255)

    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
    page = tmp_path / "loose.html"
    page.write_text('<body style="margin:0;background:#00f"></body>', encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "L", "--file", str(page), "--width", "800", "--height", "300")
    out = tmp_path / "loose.png"
    cli(env, "shot", "--canvas", c, "--artboard", a["id"], "--out", str(out))
    w, h, px = _png(out)
    assert (w, h, px(10, 10)) == (800, 300, (0, 0, 255))


@needs_rust_and_chrome
def test_shot_of_a_url_keeps_a_width_below_500_px_with_its_phone_layout(env, tmp_path):
    """`shot --url --width 390` is 390 px wide and the page's @media rule for narrow screens applies."""
    page = tmp_path / "p.html"
    page.write_text("<style>body{margin:0;background:#00f}@media (max-width:500px){body{background:#0a0}}</style>", encoding="utf-8")
    out = tmp_path / "p.png"
    cli(env, "shot", "--url", page.as_uri(), "--out", str(out), "--width", "390", "--height", "600")
    w, h, px = _png(out)
    assert (w, h, px(10, 10)) == (390, 600, (0, 170, 0))


@needs_rust_and_chrome
def test_shot_with_state_sees_the_logged_page_and_leaves_no_cookie_behind(env, anyfeedback_home, tmp_path):
    """`--state` loads the file's cookies for the shot only: the page is logged in, no cookie of another domain is sent,
    the cookie is never printed, and the next shot without `--state` (in the same kept browser), and one after a shot that
    failed, show the login page."""
    import http.server
    import threading
    seen = []

    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            seen.append((self.path, self.headers.get("Cookie") or ""))
            if self.path.startswith("/hang"):
                time.sleep(40)
            logged = "sid=s3cr3t" in (self.headers.get("Cookie") or "")
            body = f"<body style='margin:0;background:{'#0a0' if logged else '#a00'}'>{'home' if logged else 'login'}</body>".encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *a):
            pass

    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    site.daemon_threads = True
    threading.Thread(target=site.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{site.server_address[1]}/"
    state = tmp_path / "state.json"
    state.write_text(json.dumps({"cookies": [
        {"name": "sid", "value": "s3cr3t", "domain": "127.0.0.1", "path": "/", "expires": -1, "httpOnly": True, "secure": False, "sameSite": "Lax"},
        {"name": "other", "value": "elsewhere", "domain": "example.com", "path": "/", "expires": -1, "httpOnly": False, "secure": False, "sameSite": "Lax"},
    ], "origins": []}), encoding="utf-8")
    try:
        c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
        page = tmp_path / "a.html"
        page.write_text("<p>a</p>", encoding="utf-8")
        a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))
        cli(env, "shot", "--canvas", c, "--artboard", a["id"], "--out", str(tmp_path / "a.png"))
        kept = (anyfeedback_home / "chrome-warm" / "DevToolsActivePort").read_text()

        def shot(*extra, ok=True):
            r = subprocess.run([*CMD, "shot", "--url", url + extra[0], "--out", str(tmp_path / "s.png"), "--width", "390", "--height", "300", *extra[1:]],
                               env=env, capture_output=True, text=True, timeout=60)
            assert "s3cr3t" not in r.stdout + r.stderr and (r.returncode == 0) == ok, r.stderr
            return _png(tmp_path / "s.png")[2](200, 200) if ok else json.loads(r.stdout)

        assert shot("me", "--state", str(state)) == (0, 170, 0)
        assert shot("me") == (170, 0, 0)
        assert shot("hang", "--state", str(state), ok=False)["error"] == "failed"
        assert shot("me") == (170, 0, 0)
        assert (anyfeedback_home / "chrome-warm" / "DevToolsActivePort").read_text() == kept
        port = kept.split()[0]
        assert not [t for t in json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/json/list", timeout=5).read()) if "/hang" in t["url"] or "/me" in t["url"]]
        cookies = [ck for p, ck in seen if p == "/me"]
        assert cookies == ["sid=s3cr3t", "", ""] and all("elsewhere" not in ck for _, ck in seen)
        bad = tmp_path / "bad.json"
        bad.write_text("sid=s3cr3t", encoding="utf-8")
        assert shot("me", "--state", str(bad), ok=False)["error"] == "failed"
    finally:
        site.shutdown()


def test_snapshot_warns_about_resources_left_on_the_network(env: dict, tmp_path: Path) -> None:
    """A frozen page whose stylesheet, icon or image still points at an http(s) address gets one warning naming the first;
    canonical and alternate links do not count."""
    page = tmp_path / "net.html"
    page.write_text('<html><head><link rel="canonical" href="https://example.com/x"><link rel="stylesheet" href="http://127.0.0.1:9/a.css">'
                    '<link rel="icon" href="http://127.0.0.1:9/i.png"></head><body><img src="http://127.0.0.1:9/b.png" alt=""></body></html>', encoding="utf-8")
    out = cli(env, "snapshot", "--url", page.as_uri(), "--out", str(tmp_path / "o.html"))
    net = [w for w in out["warnings"] if "from the network" in w]
    assert net == ["network: 3 resource(s) still load from the network (http://127.0.0.1:9/a.css): the screen shows without them when that server is off; freeze again with it reachable"]


def test_each_new_canvas_opens_a_file_of_its_own_unless_file_is_given(env, anyfeedback_home):
    a = cli(env, "create-canvas", "--title", "Login", "--chat", "chat-n", "--label", "l")
    b = cli(env, "create-canvas", "--title", "Billing", "--chat", "chat-n", "--label", "l")
    page = cli(env, "create-canvas", "--title", "Billing · errors", "--chat", "chat-n", "--file", b["file_id"])
    assert a["file_id"] != b["file_id"] and page["file_id"] == b["file_id"]
    assert sorted(f["title"] for f in cli(env, "files") if f["id"] in (a["file_id"], b["file_id"])) == ["Billing", "Login"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="attached images are kept by the Rust engine")
def test_reply_attaches_images_the_inbox_lists_as_files(env, anyfeedback_home, tmp_path):
    import base64
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-i", "--label", "l")["id"]
    m = _post_comment(env, anyfeedback_home, c, "logo?")
    png = tmp_path / "logo.png"
    png.write_bytes(base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="))
    r = cli(env, "reply", "--comment", str(m["id"]), "--text", "this one", "--image", str(png))
    assert r["images"][0]["mime"] == "image/png"
    assert open(r["images"][0]["path"], "rb").read() == png.read_bytes()


def test_brief_is_set_and_read_for_the_file_the_page_and_an_artboard(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Br", "--chat", "chat-br")
    page = tmp_path / "s.html"; page.write_text("<p>x</p>")
    a = cli(env, "publish", "--canvas", c["id"], "--label", "S", "--file", str(page))["id"]
    assert cli(env, "brief", "--canvas", c["id"], "--whole-file", "--text", "CRM") == {"file": "CRM"}
    assert cli(env, "brief", "--canvas", c["id"], "--text", "list") == {"page": "list", "file": "CRM"}
    cli(env, "brief", "--canvas", c["id"], "--artboard", a, "--text", "desktop")
    assert cli(env, "brief", "--canvas", c["id"], "--artboard", a) == {"artboard": "desktop", "page": "list", "file": "CRM"}

def test_reopen_sends_a_resolved_comment_back_to_the_inbox(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "R", "--chat", "chat-ro")["id"]
    i = _post_comment(env, anyfeedback_home, c)["id"]
    cli(env, "resolve", "--comment", str(i))
    assert cli(env, "inbox", "--chat", "chat-ro") == []
    assert cli(env, "reopen", "--comment", str(i), "--text", "the header is still small")["state"] == "open"
    items = cli(env, "inbox", "--chat", "chat-ro")
    assert [x["id"] for x in items] == [i] and items[0]["thread"][-1]["text"] == "the header is still small"


def test_mark_developing_hands_the_work_over_and_delivered_waits_for_a_passing_verify(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Dev", "--chat", "chat-dev")["id"]
    f = tmp_path / "s.html"
    f.write_text("<p>s</p>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "List", "--file", str(f))["id"]
    o = cli(env, "publish", "--canvas", c, "--label", "Other", "--file", str(f))["id"]
    cli(env, "brief", "--canvas", c, "--artboard", a, "--text", "desktop")
    _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"kind": "verdict", "verdict": "approved"}, "text": "Approved", "author": "Ana"})
    d = cli(env, "mark", "--artboard", a, "--state", "developing")
    assert d["state"] == "developing" and d["approved"] is True and "html" not in d
    assert d["briefs"] == {"artboard": "desktop", "page": "", "file": ""} and d["html_url"].endswith(f"/a/{a}")
    assert urllib.request.urlopen(d["html_url"], timeout=10).read().decode().count("<p>s</p>") == 1
    refused = subprocess.run([*CMD, "mark", "--artboard", a, "--state", "delivered"], env=env, capture_output=True, text=True, timeout=20)
    assert refused.returncode != 0 and f"verify --canvas {c} --artboard {a} --url " in refused.stderr
    refused = subprocess.run([*CMD, "mark", "--artboard", o, "--state", "delivered"], env=env, capture_output=True, text=True, timeout=20)
    assert refused.returncode != 0 and "--artboard <approved artboard>" in refused.stderr
    _api(anyfeedback_home, "POST", f"/api/artboards/{a}/verify", {"delivered_artboard": o, "diff": 0.0, "max_diff": 0.02, "ok": True, "at": "t", "approved_version": 1})
    v = cli(env, "mark", "--artboard", a, "--state", "delivered")
    assert v["state"] == "delivered" and v["briefs"]["artboard"] == "desktop"
    assert "warning" in cli(env, "brief", "--canvas", c, "--artboard", a, "--text", "x" * 801)


def test_verify_compares_the_page_inside_the_approved_artboard_and_closes_the_delivery_when_nothing_differs(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Ver", "--chat", "chat-ver")["id"]
    page = tmp_path / "home.html"
    page.write_text("<body style='margin:0;background:#fff'><h1 style='margin:0;height:300px;background:#1a5fff'>Hi</h1></body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Home", "--file", str(page), "--width", "400", "--height", "300")["id"]
    cli(env, "brief", "--canvas", c, "--artboard", a, "--text", "blue header")

    def verify(*extra):
        r = subprocess.run([*CMD, "verify", "--mode", "pixel", "--chat", "checker", "--canvas", c, "--artboard", a, "--url", page.as_uri(), *extra], env=env, capture_output=True, text=True, timeout=180)
        return r.returncode, json.loads(r.stdout.strip().splitlines()[-1])

    code, v = verify("--out", str(tmp_path / "out0"))
    assert code == 1 and v["ok"] is False
    _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"kind": "verdict", "verdict": "approved"}, "text": "Approved", "author": "Ana"})
    code, v = verify("--out", str(tmp_path / "out1"))
    assert code == 0 and v["ok"] is True and v["diff"] <= v["max_diff"] == 0.02, v
    assert v["artboard"] == a and v["brief"] == {"artboard": "blue header", "page": "", "file": ""} and v["divergences"] == []
    assert Path(v["image"]).is_file() and "blue header" in Path(v["report"]).read_text(encoding="utf-8")
    assert v["compare_url"].endswith(f"/c/{c}?compare={a}&mode=diff") and v["delivered_artboard"] == a
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    arts = {x["id"]: x for x in json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"]}
    assert [(x["label"], x["state"]) for x in arts.values()] == [("Home", "delivered")]
    page.write_text("<body style='margin:0;background:#fff'><h1 style='margin:0;height:300px;background:#e11'>Hi</h1></body>", encoding="utf-8")
    code, w = verify()
    assert code == 1 and w["ok"] is False and w["diff"] > 0.5 and w["delivered_artboard"] == v["delivered_artboard"]
    d = cli(env, "diverge", "--canvas", c, "--artboard", a, "--text", "Header: red is the new brand color")
    assert d["meta"]["kind"] == "divergence" and d["state"] == "asking"
    code, x = verify()
    assert code == 1 and x["divergences"] == [{"id": d["id"], "text": "Header: red is the new brand color", "state": "open"}]
    req = urllib.request.Request(f"http://127.0.0.1:{port}/api/comments/{d['id']}/answer", data=json.dumps({"text": "Accept", "author": "Victor"}).encode(),
                                 headers={"Content-Type": "application/json", "Origin": f"http://127.0.0.1:{port}"}, method="POST")
    urllib.request.urlopen(req, timeout=10)
    assert verify()[1]["divergences"][0]["state"] == "accepted"
    last = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/artboards/{a}/verify", timeout=10).read())
    assert last["approved"] is True and last["latest"]["ok"] is False and last["latest"]["delivered_artboard"] == w["delivered_artboard"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the local network access is served by the Rust engine")
def test_phone_turns_the_network_on_once_and_gives_the_canvas_link_with_a_text_qr(env):
    first = cli(env, "phone", "--canvas", "abc")
    assert first["on"] and "/c/abc?k=" in first["url"] and any(c in first["qr"] for c in "█▀▄")
    again = cli(env, "phone", "--canvas", "abc")
    assert again["url"] == first["url"]
    cli(env, "phone", "--off")


def test_a_pin_is_answered_marked_doing_then_started_and_left_for_review(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    page = tmp_path / "a.html"
    page.write_text("<p>v1</p>")
    a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))["id"]
    m = _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "p"}, "text": "change", "author": "V"})["id"]
    assert cli(env, "state", "--comment", str(m), "--state", "doing", "--text", "I will change it")["state"] == "doing"
    assert cli(env, "start", "--comment", str(m), "--chat", "chat-x", "--text", "Changing")["comment"]["state"] == "claimed"
    out = cli(env, "finish", "--comment", str(m), "--text", "Changed", "--publish", f"{a}={page}", "--review")
    assert out["comment"]["state"] == "review"
    _api(anyfeedback_home, "POST", f"/api/artboards/{a}/verify", {"delivered_artboard": a, "diff": 0.0, "max_diff": 0.02, "ok": True, "at": "t"})
    assert cli(env, "state", "--comment", str(m), "--state", "delivered", "--text", "verify ok")["state"] == "delivered"


def test_the_watcher_line_asks_for_the_briefs_that_are_still_empty():
    import anyfeedback
    item = {"id": 3, "canvas_id": "c1", "number": 1, "text": "bigger", "thread": [], "meta": {}, "anchor": {},
            "briefs": {"artboard": "", "page": "Login for the bank", "file": ""}}
    assert " brief=missing:artboard,file :: bigger" in anyfeedback._line(item)
    item["briefs"] = {"page": "Login", "file": "Bank"}
    assert "brief=" not in anyfeedback._line(item)


def test_publish_many_freezes_the_pages_in_one_browser_and_names_the_one_that_failed(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Many", "--chat", "chat-many")["id"]
    pages = []
    for name in ("Home", "List"):
        f = tmp_path / f"{name}.html"
        f.write_text(f"<body style='margin:0'><h1>{name} page</h1></body>", encoding="utf-8")
        pages.append({"label": name, "url": f.as_uri(), "width": 400})
    first = cli(env, "publish", "--canvas", c, "--label", "Old", "--file", str(tmp_path / "Home.html"), "--width", "400", "--height", "300")["id"]
    pages[0]["artboard"] = first
    pages.append({"label": "Gone", "url": (tmp_path / "missing.html").as_uri()})
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps(pages), encoding="utf-8")
    r = subprocess.run([*CMD, "publish-many", "--canvas", c, "--pages", str(spec)], env=env, capture_output=True, text=True, timeout=300)
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert r.returncode == 1 and [x["label"] for x in out] == ["Home", "List", "Gone"]
    assert out[0]["id"] == first and out[1]["id"] != first and "error" not in out[0] and "error" not in out[1]
    assert "missing.html" in out[2]["error"] and "id" not in out[2]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    arts = {a["id"]: a for a in json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"]}
    assert (arts[first]["label"], arts[out[1]["id"]]["label"], len(arts)) == ("Home", "List", 2)


def test_an_artboard_frozen_from_a_url_is_frozen_again_by_its_id_alone(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Again", "--chat", "chat-again")["id"]
    page = tmp_path / "home.html"
    page.write_text("<body style='margin:0'><h1>First</h1></body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Home", "--url", page.as_uri(), "--width", "500")
    page.write_text("<body style='margin:0'><h1>Second</h1></body>", encoding="utf-8")
    b = cli(env, "publish", "--canvas", c, "--artboard", a["id"])
    assert (b["id"], b["rev"]) == (a["id"], a["rev"] + 1)
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    art = next(x for x in json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"] if x["id"] == a["id"])
    assert (art["label"], art["width"]) == ("Home", 500)
    assert "Second" in urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a['id']}", timeout=10).read().decode()
    other = cli(env, "publish", "--canvas", c, "--label", "Hand", "--file", str(page), "--width", "300", "--height", "200")
    r = subprocess.run([*CMD, "publish", "--canvas", c, "--artboard", other["id"]], env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode != 0 and "--url" in r.stderr


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the freeze source is cleared by the Rust engine")
def test_republishing_from_a_file_clears_the_saved_freeze_source(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Clear", "--chat", "chat-clear")["id"]
    page = tmp_path / "live.html"
    page.write_text("<body style='margin:0'><h1>from the page</h1></body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Home", "--url", page.as_uri(), "--width", "400")["id"]
    hand = tmp_path / "hand.html"
    hand.write_text("<body style='margin:0'><h1>handwritten</h1></body>", encoding="utf-8")
    cli(env, "publish", "--canvas", c, "--artboard", a, "--label", "Home", "--file", str(hand))
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    assert "handwritten" in urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{a}", timeout=10).read().decode()
    r = subprocess.run([*CMD, "publish", "--canvas", c, "--artboard", a], env=env, capture_output=True, text=True, timeout=60)
    assert r.returncode != 0 and "not frozen from a page" in r.stderr


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="a folder is published by the Rust engine")
@pytest.mark.parametrize("start", [["create-canvas"], ["open"]])
def test_publishing_a_folder_sends_only_what_changed_and_keeps_canvas_edits(env, tmp_path, start):
    c = cli(env, *start, "--title", "Dir", "--chat", "chat-dir")["id"]
    d = tmp_path / "screens"
    d.mkdir()
    for n in "abc":
        (d / f"{n}.html").write_text(f"<title>Page {n}</title><link rel=stylesheet href=app.css><body><h1>{n} one</h1></body>", encoding="utf-8")
    (d / "app.css").write_text("h1{color:red}", encoding="utf-8")
    (d / "broken.html").write_bytes(b"\xff\xfe\xff")

    def send(code=0):
        r = subprocess.run([*CMD, "publish", "--canvas", c, "--dir", str(d)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=30)
        assert r.returncode == code, r.stderr
        return json.loads(r.stdout)

    first = send(1)
    assert [p["label"] for p in first["published"]] == ["Page a", "Page b", "Page c"]
    assert [f["file"] for f in first["failed"]] == ["broken.html"]
    ids = {p["file"]: p["id"] for p in first["published"]}
    (d / "broken.html").unlink()
    assert send() == {"published": [], "unchanged": 3, "conflicts": [], "failed": []}
    cli(env, "patch", "--canvas", c, "--artboard", ids["a.html"], "--selector", "h1", "--text", "by hand")
    (d / "b.html").write_text((d / "b.html").read_text(encoding="utf-8").replace("one", "two"), encoding="utf-8")
    again = send()
    assert ([p["id"] for p in again["published"]], again["unchanged"], again["conflicts"]) == ([ids["b.html"]], 2, [])
    (d / "app.css").write_text("h1{color:blue}", encoding="utf-8")
    styled = send()
    assert [p["file"] for p in styled["published"]] == ["b.html", "c.html"]
    assert [(x["file"], x["id"]) for x in styled["conflicts"]] == [("a.html", ids["a.html"])]
    assert "by hand" in cli(env, "get-node", "--canvas", c, "--artboard", ids["a.html"], "--selector", "h1")["html"]
    cli(env, "publish", "--canvas", c, "--artboard", ids["a.html"], "--label", "Page a", "--file", str(d / "a.html"))
    assert send()["unchanged"] == 3


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine names each page's snapshot by its index")
def test_publish_many_names_pages_by_index_so_repeated_labels_keep_their_own_content(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Dup", "--chat", "chat-dup")["id"]
    pages = []
    for i, word in enumerate(("widehome", "narrowhome")):
        f = tmp_path / f"p{i}.html"
        f.write_text(f"<body style='margin:0'><h1>{word}</h1></body>", encoding="utf-8")
        pages.append({"label": "Home", "url": f.as_uri(), "width": 400 + i})
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps(pages), encoding="utf-8")
    r = subprocess.run([*CMD, "publish-many", "--canvas", c, "--pages", str(spec)], env=env, capture_output=True, text=True, timeout=300)
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert r.returncode == 0 and [x["label"] for x in out] == ["Home", "Home"] and out[0]["id"] != out[1]["id"]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    html = lambda i: urllib.request.urlopen(f"http://127.0.0.1:{port}/a/{out[i]['id']}", timeout=10).read().decode()
    assert "widehome" in html(0) and "narrowhome" in html(1)


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine reports a failed publish per page without aborting")
def test_publish_many_reports_a_failed_publish_per_page_without_aborting(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Err", "--chat", "chat-err2")["id"]
    ok = tmp_path / "ok.html"
    ok.write_text("<body style='margin:0'><h1>ok</h1></body>", encoding="utf-8")
    pages = [{"label": "Bad", "url": ok.as_uri(), "artboard": "nosuch", "width": 400},
             {"label": "Good", "url": ok.as_uri(), "width": 400}]
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps(pages), encoding="utf-8")
    r = subprocess.run([*CMD, "publish-many", "--canvas", c, "--pages", str(spec)], env=env, capture_output=True, text=True, timeout=300)
    out = json.loads(r.stdout.strip().splitlines()[-1])
    assert r.returncode == 1 and "error" in out[0] and "id" not in out[0]
    assert out[1]["label"] == "Good" and "error" not in out[1]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    arts = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"]
    assert [x["label"] for x in arts] == ["Good"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine freezes before publishing the delivered artboard")
def test_verify_leaves_the_canvas_as_it_was_when_the_page_cannot_be_frozen(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "VErr", "--chat", "chat-verr")["id"]
    page = tmp_path / "ref.html"
    page.write_text("<body style='margin:0'><h1>ref</h1></body>", encoding="utf-8")
    a = cli(env, "publish", "--canvas", c, "--label", "Ref", "--file", str(page), "--width", "400", "--height", "300")["id"]
    bad = (tmp_path / "missing.html").as_uri()
    r = subprocess.run([*CMD, "verify", "--canvas", c, "--artboard", a, "--url", bad, "--mode", "pixel", "--out", str(tmp_path / "out")], env=env, capture_output=True, text=True, timeout=120)
    assert r.returncode != 0
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    arts = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"]
    assert [x["label"] for x in arts] == ["Ref"]


OLD_SERVER = """
import http.server, json, os, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"ok": True, "pid": os.getpid()}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
"""


def _old_server(port):
    p = subprocess.Popen([sys.executable, "-c", OLD_SERVER, str(port)])
    t0 = time.time()
    while time.time() - t0 < 5:
        try:
            urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"http://127.0.0.1:{port}/api/health", timeout=1)
            return p
        except OSError:
            time.sleep(0.1)
    p.kill()
    raise AssertionError("the stand-in old server did not start")


def _health(port):
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"http://127.0.0.1:{port}/api/health", timeout=2) as r:
        return json.loads(r.read())


rust_only = pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="version check lives in the native binary")


@rust_only
def test_recorded_server_of_another_version_is_stopped(env, anyfeedback_home):
    port = int(env["ANYFEEDBACK_PORT"])
    old = _old_server(port)
    try:
        anyfeedback_home.mkdir(parents=True, exist_ok=True)
        (anyfeedback_home / "server.json").write_text(json.dumps({"port": port, "pid": old.pid}))
        assert cli(env, "inbox", "--chat", "x") == []
        assert old.wait(timeout=5) is not None
        rec = json.loads((anyfeedback_home / "server.json").read_text())
        assert rec["pid"] != old.pid and _health(rec["port"])["version"]
    finally:
        old.kill()


@rust_only
def test_server_of_this_version_is_reused(env, anyfeedback_home):
    cli(env, "inbox", "--chat", "x")
    pid = json.loads((anyfeedback_home / "server.json").read_text())["pid"]
    cli(env, "inbox", "--chat", "x")
    assert json.loads((anyfeedback_home / "server.json").read_text())["pid"] == pid


@rust_only
def test_two_opens_of_a_flow_at_once_succeed_with_the_state_directory_inside_it(env, anyfeedback_home, tmp_path):
    from test_flow import write_flow
    write_flow(tmp_path)
    assert anyfeedback_home.parent == tmp_path
    cli(env, "inbox", "--chat", "x")
    run = [subprocess.Popen([*CMD, "open", "--flow", str(tmp_path), "--chat", "chat-x"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for _ in range(2)]
    got = [(p.communicate(timeout=60), p.returncode) for p in run]
    assert all(code == 0 for _, code in got), got


@rust_only
def test_unrecorded_server_of_another_version_is_left_running(env, anyfeedback_home):
    port = int(env["ANYFEEDBACK_PORT"])
    old = _old_server(port)
    try:
        assert cli(env, "inbox", "--chat", "x") == []
        assert old.poll() is None
        assert json.loads((anyfeedback_home / "server.json").read_text())["port"] != port
    finally:
        old.kill()


@rust_only
def test_watch_outlives_a_killed_server_and_prints_only_the_new_pin(env: dict, anyfeedback_home: Path) -> None:
    """Kill the server under a running watch and keep a new one from starting for 20 s (the database path is a folder): the
    watch stays alive through the failed starts, prints the pin made once a server runs again and never repeats the one it
    already printed."""
    import queue
    import threading
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    lines: queue.Queue = queue.Queue()
    threading.Thread(target=lambda: [lines.put(x) for x in p.stdout], daemon=True).start()
    db = anyfeedback_home / "anyfeedback.db"
    try:
        time.sleep(0.5)
        _post_comment(env, anyfeedback_home, c, "before the kill")
        assert "before the kill" in lines.get(timeout=10)
        pid = json.loads((anyfeedback_home / "server.json").read_text())["pid"]
        os.kill(pid, getattr(signal, "SIGKILL", signal.SIGTERM))
        for _ in range(50):
            try:
                db.rename(db.with_suffix(".kept"))
                break
            except PermissionError:
                time.sleep(0.2)
        else:
            db.rename(db.with_suffix(".kept"))
        db.mkdir()
        time.sleep(20)
        assert p.poll() is None
        db.rmdir()
        db.with_suffix(".kept").rename(db)
        cli(env, "inbox", "--chat", "someone-else")
        _post_comment(env, anyfeedback_home, c, "after the restart")
        assert "after the restart" in lines.get(timeout=60)
        time.sleep(3)
        assert lines.empty() and p.poll() is None
    finally:
        p.kill()


def test_anysnap_runs_with_the_system_ca_unless_the_user_set_it(env, tmp_path):
    dump = tmp_path / "env.txt"
    if os.name == "nt":
        fake = tmp_path / "fake.cmd"
        fake.write_text(f'@echo off\r\n<nul set /p="%NODE_USE_SYSTEM_CA%" >"{dump}"\r\nexit /b 1\r\n')
    else:
        fake = tmp_path / "fake.sh"
        fake.write_text(f'#!/bin/sh\nprintf "%s" "$NODE_USE_SYSTEM_CA" > {dump}\nexit 1\n')
        fake.chmod(0o755)
    env = {**env, "ANYFEEDBACK_ANYSNAP": str(fake)}
    env.pop("NODE_USE_SYSTEM_CA", None)
    subprocess.run([*CMD, "snapshot", "--url", "http://127.0.0.1:9/", "--out", str(tmp_path / "o.html")], env=env, capture_output=True, text=True, timeout=20)
    assert dump.read_text() == "1"
    subprocess.run([*CMD, "snapshot", "--url", "http://127.0.0.1:9/", "--out", str(tmp_path / "o.html")], env={**env, "NODE_USE_SYSTEM_CA": "0"}, capture_output=True, text=True, timeout=20)
    assert dump.read_text() == "0"


@rust_only
def test_every_error_prints_json_on_stdout_and_keeps_the_stderr_line(env, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    cases = [
        (["brief", "--canvas", "no-such-canvas", "--text", "x"], 1),
        (["publish", "--canvas", c, "--label", "A", "--file", str(tmp_path / "missing.html")], 1),
        (["compare", "--canvas", c, "--artboards", "nope1,nope2"], 1),
        (["flow-check", "--flow", str(tmp_path)], 1),
        (["inbox", "--chat", "x", "--no-such-option"], 2),
    ]
    for args, code in cases:
        r = subprocess.run([*CMD, *args], env=env, capture_output=True, text=True, timeout=20)
        assert r.returncode == code, (args, r.stdout, r.stderr)
        out = json.loads(r.stdout)
        assert out["error"] and out["message"], args
        assert (out["error"] == "usage") == (code == 2), out
        if code == 1:
            assert f"anyfeedback: {out['message']}" in r.stderr, (args, r.stderr)


LAUNCHER = Path(__file__).resolve().parents[1] / "scripts" / "anyfeedback.sh"
wsl_only = pytest.mark.skipif(not __import__("shutil").which("wslpath"), reason="the launcher's .exe path runs inside WSL")


def _fake_exe(tmp_path, body):
    home = tmp_path / "h"
    exe = home / ".anyfeedback" / "bin" / "anyfeedback.exe"
    exe.parent.mkdir(parents=True)
    log = tmp_path / "calls.txt"
    exe.write_text(f'#!/bin/sh\nprintf "%s\\n" "$*" >> {log}\nN=$(wc -l < {log})\n{body}\n')
    exe.chmod(0o755)
    return {**os.environ, "HOME": str(home), "WSL_DISTRO_NAME": "test"}, log


def _launch(env, *args):
    return subprocess.run(["sh", str(LAUNCHER), *args], env=env, capture_output=True, text=True, timeout=30)


@wsl_only
def test_launcher_retries_a_wsl_transport_failure_until_the_exe_answers(tmp_path):
    env, log = _fake_exe(tmp_path, '[ "$N" -le 2 ] && { echo "<3>WSL (1) ERROR: UtilAcceptVsock:271: accept4 failed 110" >&2; exit 1; }\necho \'{"ok":true}\'')
    r = _launch(env, "inbox", "--chat", "x")
    assert r.returncode == 0 and json.loads(r.stdout) == {"ok": True}
    assert len(log.read_text().splitlines()) == 3


@wsl_only
def test_launcher_stops_after_three_transport_failures_with_a_json_error(tmp_path):
    env, log = _fake_exe(tmp_path, 'echo "UtilAcceptVsock:271: accept4 failed 110" >&2; exit 1')
    r = _launch(env, "inbox", "--chat", "x")
    assert r.returncode == 1 and json.loads(r.stdout)["error"] == "wsl_transport"
    assert len(log.read_text().splitlines()) == 3


@wsl_only
def test_launcher_never_repeats_a_command_that_wrote_to_stdout(tmp_path):
    env, log = _fake_exe(tmp_path, 'echo \'{"id":"half"}\'; echo "accept4 failed 110" >&2; exit 1')
    r = _launch(env, "publish", "--canvas", "c")
    assert r.returncode == 1 and json.loads(r.stdout) == {"id": "half"}
    assert len(log.read_text().splitlines()) == 1


@wsl_only
def test_launcher_streams_watch_lines_as_they_come(tmp_path):
    env, _ = _fake_exe(tmp_path, 'echo first; sleep 5; echo second')
    t0 = time.time()
    p = subprocess.Popen(["sh", str(LAUNCHER), "watch", "--chat", "x"], env=env, stdout=subprocess.PIPE, text=True)
    try:
        assert p.stdout.readline().strip() == "first" and time.time() - t0 < 3
    finally:
        p.kill()


@wsl_only
def test_launcher_hands_wsl_paths_to_the_exe_as_windows_paths(tmp_path):
    env, log = _fake_exe(tmp_path, 'echo "{}"')
    _launch(env, "flow-import", "--flow", "/home/u/flows/a", "--state=/home/u/s.json", "--pages", "[]")
    args = log.read_text().split()
    assert args[2].startswith("\\\\wsl") and args[2].endswith("\\home\\u\\flows\\a")
    assert args[3].startswith("--state=\\\\wsl") and args[3].endswith("\\home\\u\\s.json")
    assert args[4:] == ["--pages", "[]"]


def _lines(p, seconds):
    import queue
    import threading
    if not hasattr(p, "_q"):
        p._q = queue.Queue()
        threading.Thread(target=lambda: [p._q.put(x) for x in p.stdout], daemon=True).start()
    out, end = [], time.time() + seconds
    while (left := end - time.time()) > 0:
        try:
            out.append(p._q.get(timeout=left))
        except queue.Empty:
            break
    return out


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="claims are kept alive by the Rust engine")
def test_a_watched_claim_never_expires_and_a_new_watch_marks_what_it_already_got(env, anyfeedback_home):
    e = {**env, "ANYFEEDBACK_CLAIM_TTL": "2"}
    c = cli(e, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=e, stdout=subprocess.PIPE, text=True)
    try:
        time.sleep(0.5)
        a = _post_comment(e, anyfeedback_home, c, "first")
        got = _lines(p, 2)
        assert len(got) == 1 and f"comment={a['id']} " in got[0] and "redelivered" not in got[0]
        cli(e, "start", "--comment", str(a["id"]), "--chat", "chat-x", "--text", "Working")
        assert _lines(p, 6) == []
        b = _post_comment(e, anyfeedback_home, c, "second")
        got = _lines(p, 2)
        assert len(got) == 1 and f"comment={b['id']} " in got[0] and "redelivered" not in got[0]
    finally:
        p.kill()
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=e, stdout=subprocess.PIPE, text=True)
    try:
        got = _lines(p, 2)
        assert len(got) == 1 and f"comment={b['id']} " in got[0] and "redelivered=1" in got[0]
        cli(e, "state", "--comment", str(a["id"]), "--state", "doing")
        _api(anyfeedback_home, "POST", f"/api/comments/{a['id']}/answer", {"text": "also blue", "author": "Ana"})
        got = _lines(p, 2)
        assert len(got) == 1 and f"comment={a['id']} " in got[0] and "answer=yes" in got[0] and "redelivered" not in got[0]
    finally:
        p.kill()


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="claims are kept alive by the Rust engine")
def test_a_claim_lives_while_status_is_posted_and_expires_when_the_agent_goes_silent(env, anyfeedback_home):
    e = {**env, "ANYFEEDBACK_CLAIM_TTL": "2"}
    c = cli(e, "create-canvas", "--title", "T", "--chat", "chat-y", "--label", "l")["id"]
    a = _post_comment(e, anyfeedback_home, c, "first")
    cli(e, "start", "--comment", str(a["id"]), "--chat", "chat-y", "--text", "Working")
    for _ in range(5):
        time.sleep(1)
        cli(e, "status", "--comment", str(a["id"]), "--text", "Still working")
    assert cli(e, "inbox", "--chat", "chat-y") == []
    time.sleep(3)
    assert [i["id"] for i in cli(e, "inbox", "--chat", "chat-y")] == [a["id"]]


def test_a_new_watch_of_a_chat_ends_the_older_one(env, anyfeedback_home):
    """A second watch of a chat makes the first print why and exit with 0; the second gets the open comment and later ones,
    and a watch of another chat keeps running."""
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    cli(env, "create-canvas", "--title", "T", "--chat", "chat-o", "--label", "l")
    procs = [subprocess.Popen([*CMD, "watch", "--chat", chat], env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
             for chat in ("chat-o", "chat-x")]
    try:
        other, first = procs
        time.sleep(0.5)
        a = _post_comment(env, anyfeedback_home, c, "first")
        assert any(f"comment={a['id']} " in l for l in _lines(first, 3))
        second = subprocess.Popen([*CMD, "watch", "--chat", "chat-x"], env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        procs.append(second)
        assert any(f"comment={a['id']} " in l for l in _lines(second, 3))
        assert first.wait(timeout=10) == 0
        assert [l.strip() for l in _lines(first, 1)] == ["anyfeedback: a newer watch of chat chat-x took over; this watch ends"]
        b = _post_comment(env, anyfeedback_home, c, "second")
        assert any(f"comment={b['id']} " in l for l in _lines(second, 3))
        assert second.poll() is None and other.poll() is None
    finally:
        for p in procs:
            p.kill()
            p.wait()


FAKE_SNAP_ARGS = r'''
import json, sys
from pathlib import Path
a = sys.argv[1:]
with open(sys.argv[0] + ".args", "a") as f:
    f.write(json.dumps(a) + "\n")
out = a[a.index("--out") + 1]
Path(out).write_text("<html><body><p>frozen</p></body></html>", encoding="utf-8")
print(json.dumps({"file": out, "url": a[0], "width": 1100, "height": 900, "bytes": 40, "replaced": {}}))
'''


def _steps_seen(fake: Path) -> list[list[tuple[str, str]]]:
    """Return the --click, --wait, --fill and --select pairs of each run of the fake AnySnap `fake`, in the order of its arguments."""
    runs = [json.loads(l) for l in Path(f"{fake}.args").read_text().splitlines()]
    return [[(a[i], a[i + 1]) for i in range(len(a) - 1) if a[i] in ("--click", "--wait", "--fill", "--select")] for a in runs]


@rust_only
def test_click_and_wait_reach_anysnap_in_order_and_the_artboard_recipe_keeps_them(env, anyfeedback_home, tmp_path):
    fake = tmp_path / "fakesnap.py"
    fake.write_text(FAKE_SNAP_ARGS, encoding="utf-8")
    env = {**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}"}
    order = [("--click", "A"), ("--wait", "B"), ("--click", "C")]
    cli(env, "snapshot", "--url", "http://127.0.0.1:9/x", "--out", str(tmp_path / "s.html"), "--click", "A", "--wait", "B", "--click", "C")
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    art = cli(env, "publish", "--canvas", c, "--label", "Edit", "--url", "http://127.0.0.1:9/x", "--click", "A", "--wait", "B", "--click", "C")["id"]
    assert _api(anyfeedback_home, "GET", f"/api/artboards/{art}/source", None)["source"]["steps"] == [{"click": "A"}, {"wait": "B"}, {"click": "C"}]
    cli(env, "publish", "--canvas", c, "--artboard", art)
    _api(anyfeedback_home, "POST", f"/api/artboards/{art}/source", {"label": "Edit", "url": "http://127.0.0.1:9/x", "width": 1100, "click": ["A", "C"], "wait": "B"})
    cli(env, "publish", "--canvas", c, "--artboard", art)
    assert _steps_seen(fake) == [order, order, order, [("--click", "A"), ("--click", "C"), ("--wait", "B")]]


@rust_only
@pytest.mark.parametrize("url", ["http://127.0.0.1:9/x", "https://example.com/x"])
def test_snapshot_publish_and_verify_keep_the_data_of_the_page(env, tmp_path, url):
    fake = tmp_path / "fakesnap.py"
    fake.write_text(FAKE_SNAP_ARGS, encoding="utf-8")
    env = {**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}"}
    cli(env, "snapshot", "--url", url, "--out", str(tmp_path / "s.html"))
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "Home", "--url", url, "--width", "400", "--height", "300")["id"]
    r = subprocess.run([*CMD, "verify", "--canvas", c, "--artboard", a, "--url", url, "--mode", "pixel", "--out", str(tmp_path / "out")], env=env, capture_output=True, text=True, timeout=120)
    assert json.loads(r.stdout.strip().splitlines()[-1])["diff"] == 0, r.stderr
    runs = [json.loads(x) for x in Path(f"{fake}.args").read_text().splitlines()]
    assert len(runs) >= 3 and {r[r.index("--data") + 1] for r in runs} == {"keep"}


@rust_only
def test_fill_and_select_reach_anysnap_in_order_and_the_artboard_recipe_keeps_them(env, anyfeedback_home, tmp_path):
    fake = tmp_path / "fakesnap.py"
    fake.write_text(FAKE_SNAP_ARGS, encoding="utf-8")
    env = {**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}"}
    flags = ["--select", "#p=Sim", "--fill", "input[name=cpf]=123", "--click", "Salvar", "--wait", ".msg", "--fill", "input >> nth=1=x=y"]
    order = [("--select", "#p=Sim"), ("--fill", "input[name=cpf]=123"), ("--click", "Salvar"), ("--wait", ".msg"), ("--fill", "input >> nth=1=x=y")]
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    art = cli(env, "publish", "--canvas", c, "--label", "Form", "--url", "http://127.0.0.1:9/x", *flags)["id"]
    assert _api(anyfeedback_home, "GET", f"/api/artboards/{art}/source", None)["source"]["steps"] == [
        {"select": {"selector": "#p", "value": "Sim"}}, {"fill": {"selector": "input[name=cpf]", "value": "123"}}, {"click": "Salvar"},
        {"wait": ".msg"}, {"fill": {"selector": "input >> nth=1", "value": "x=y"}}]
    cli(env, "publish", "--canvas", c, "--artboard", art)
    assert _steps_seen(fake) == [order, order]
    bad = subprocess.run([os.environ["ANYFEEDBACK_BIN"], "snapshot", "--url", "http://127.0.0.1:9/x", "--out", str(tmp_path / "b.html"), "--fill", "no-equals"],
                         env=env, capture_output=True, text=True, check=False)
    assert bad.returncode == 2 and "needs <selector>=<value>" in bad.stdout


@pytest.fixture
def site(tmp_path):
    """A local http server on 127.0.0.1 serving the folder `site/` under tmp_path; an absent path answers 404."""
    import functools
    import http.server
    import threading
    root = tmp_path / "site"
    root.mkdir()
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(root))
    handler.log_message = lambda *a: None
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield root, f"http://127.0.0.1:{srv.server_address[1]}"
    srv.shutdown()
    srv.server_close()


def _run(env, *args):
    r = subprocess.run([*CMD, *args], env=env, capture_output=True, text=True, encoding="utf-8", timeout=300)
    assert r.returncode == 0, r.stdout + r.stderr
    return json.loads(r.stdout.strip().splitlines()[-1])


def _codes(warnings):
    return [w.split(":")[0] for w in warnings]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="warning codes are given by the Rust engine")
def test_ignore_warning_drops_one_code_and_keeps_the_others(env, tmp_path):
    page = tmp_path / "vh.html"
    page.write_text('<html><head><style>.hero{min-height:100vh}</style></head><body><img src="http://127.0.0.1:9/b.png" alt=""></body></html>', encoding="utf-8")
    out = tmp_path / "o.html"
    assert _codes(_run(env, "snapshot", "--url", page.as_uri(), "--out", str(out))["warnings"]) == ["vh", "network"]
    assert _codes(_run(env, "snapshot", "--url", page.as_uri(), "--out", str(out), "--ignore-warning", "vh")["warnings"]) == ["network"]
    assert _run(env, "--ignore-warning", "vh", "--ignore-warning", "network", "snapshot", "--url", page.as_uri(), "--out", str(out))["warnings"] == []


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_flow_import_names_a_warning_shared_by_its_pages_once(env, tmp_path, site):
    root, base = site
    for n in ("a", "b", "c"):
        (root / f"{n}.html").write_text(f'<html><head><style>.hero{{min-height:100vh}}</style></head><body><h1 class="hero">{n}</h1></body></html>', encoding="utf-8")
    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Vh")
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps([{"id": n, "label": n, "url": f"{base}/{n}.html", "height": 700} for n in ("a", "b", "c")]), encoding="utf-8")
    out = _run(env, "flow-import", "--flow", str(flow), "--pages", str(spec))
    assert [e["id"] for e in out["imported"]] == ["a", "b", "c"]
    vh = [w for e in out["imported"] for w in e["warnings"] if w.startswith("vh:")]
    assert len(vh) == 1 and out["imported"][0]["warnings"] == vh and vh[0].endswith("(the same on 2 more)")
    assert "warnings" not in json.loads((flow / "flow.json").read_text())["screens"][0]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_flow_add_screen_warns_about_the_network_and_flow_check_gives_the_same_code(env, tmp_path, site):
    root, base = site
    (root / "net.html").write_text('<html><body><img src="http://127.0.0.1:9/b.png" alt=""><p>net</p></body></html>', encoding="utf-8")
    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Net")
    added = _run(env, "flow-add-screen", "--flow", str(flow), "--id", "net", "--label", "Net", "--url", f"{base}/net.html")
    assert _codes(added["warnings"]) == ["network"]
    assert _run(env, "flow-check", "--flow", str(flow))["warnings"] == ["network: screens/net.html: http://127.0.0.1:9/b.png"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="AnySnap's warnings are joined by the Rust engine")
def test_flow_import_and_publish_show_the_warnings_of_anysnap(env, tmp_path, site):
    root, base = site
    (root / "next.html").write_text('<html><body><p>next</p><script src="/_next/static/chunks/main.js"></script></body></html>', encoding="utf-8")
    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Next")
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps([{"id": "next", "label": "Next", "url": f"{base}/next.html"}]), encoding="utf-8")
    imported = _run(env, "flow-import", "--flow", str(flow), "--pages", str(spec))["imported"][0]
    assert _codes(imported["warnings"]) == ["no-hydration"]
    c = cli(env, "create-canvas", "--title", "Next", "--chat", "chat-next")["id"]
    published = _run(env, "publish", "--canvas", c, "--label", "Next", "--url", f"{base}/next.html")
    assert "no-hydration" in _codes(published["warnings"])


@needs_rust_and_chrome
def test_a_named_state_comes_from_its_recipe_and_refreshes_pixel_for_pixel(env, anyfeedback_home, tmp_path, site):
    root, base = site
    (root / "login.html").write_text(
        '<html><head><style>body{margin:0;font:16px sans-serif;background:#fff}#err{display:none;background:#c00;color:#fff;height:80px}'
        '#err.on{display:block}</style></head><body><form onsubmit="event.preventDefault();'
        "document.getElementById('err').classList.toggle('on',document.getElementById('email').value!=='ok')\">"
        '<div id="err">E-mail ou senha incorretos</div><input id="email"><button id="go">Entrar</button></form></body></html>',
        encoding="utf-8")
    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Login")
    _run(env, "flow-add-screen", "--flow", str(flow), "--id", "login", "--label", "Login", "--url", f"{base}/login.html",
         "--width", "390", "--height", "300")
    added = _run(env, "flow-add-variant", "--flow", str(flow), "--screen", "login", "--id", "login-erro", "--label", "Erro de senha",
                 "--url", f"{base}/login.html", "--width", "390", "--fill", "#email=x", "--click", "#go")
    assert added["source"]["steps"] == [{"fill": {"selector": "#email", "value": "x"}}, {"click": "#go"}]
    canvas = cli(env, "open", "--flow", str(flow), "--chat", "chat-x")["id"]
    shots = []
    for n in range(3):
        if n:
            assert _run(env, "flow-refresh", "--flow", str(flow))["refreshed"] == ["login", "login-erro"]
        out = tmp_path / f"erro{n}.png"
        cli(env, "shot", "--canvas", canvas, "--artboard", "login-erro", "--out", str(out))
        shots.append(out)
    w, h, px = _png(shots[0])
    assert (w, h) == (390, 300) and px(195, 40) == (204, 0, 0)
    grid = [(x, y) for x in range(w) for y in range(h)]
    first = [px(x, y) for x, y in grid]
    for s in shots[1:]:
        sw, sh, spx = _png(s)
        assert (sw, sh) == (w, h) and [spx(x, y) for x, y in grid] == first
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    board = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{canvas}", timeout=10).read())
    assert {a["id"]: a["label"] for a in board["artboards"]}["login-erro"] == "Erro de senha"


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="brief links are the Rust engine's")
def test_brief_links_at_file_page_and_flow_screen_travel_in_the_anyc_to_another_home(env, anyfeedback_home, tmp_path):
    from test_flow import write_flow
    flow = tmp_path / "flow"
    write_flow(flow, {"version": 1, "title": "Login", "edges": [],
                      "screens": [{"id": "login", "label": "Login", "file": "screens/login.html", "width": 390, "height": 300}]},
               {"screens/login.html": "<p>login</p>"})
    c = cli(env, "open", "--flow", str(flow), "--chat", "chat-x")["id"]
    cli(env, "brief", "--canvas", c, "--whole-file", "--text", "Middle", "--link", "https://github.com/acme/middle", "--link-label", "repo")
    cli(env, "brief", "--canvas", c, "--text", "Entrada", "--link", "https://trello.com/c/abc")
    got = cli(env, "brief", "--canvas", c, "--artboard", "login", "--text", "<b>erro</b>", "--link", "https://github.com/acme/middle/blob/main/Login.tsx")
    want = {"artboard": "<b>erro</b>", "page": "Entrada", "file": "Middle",
            "links": {"artboard": [{"url": "https://github.com/acme/middle/blob/main/Login.tsx", "label": ""}],
                      "page": [{"url": "https://trello.com/c/abc", "label": ""}],
                      "file": [{"url": "https://github.com/acme/middle", "label": "repo"}]}}
    assert got == want and cli(env, "brief", "--canvas", c, "--artboard", "login") == want
    r = subprocess.run([*CMD, "brief", "--canvas", c, "--link", "javascript:alert(1)"], env=env, capture_output=True, text=True, timeout=20)
    assert r.returncode != 0 and "http or https" in r.stdout + r.stderr
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    canvas = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())
    packed = urllib.request.urlopen(f"http://127.0.0.1:{port}/api/files/{canvas['file_id']}/download", timeout=10).read()
    home2 = tmp_path / "home2"
    env2 = {**env, "ANYFEEDBACK_HOME": str(home2), "ANYFEEDBACK_PORT": str(free_port())}
    try:
        cli(env2, "create-canvas", "--title", "Other", "--chat", "chat-y")
        import base64
        c2 = _api(home2, "POST", "/api/files/import", {"data": base64.b64encode(packed).decode(), "chat_id": "chat-y"})["flows"][0]["canvas"]
        assert cli(env2, "brief", "--canvas", c2, "--artboard", "login") == want
    finally:
        sj = home2 / "server.json"
        if sj.exists():
            os.kill(json.loads(sj.read_text())["pid"], signal.SIGTERM)


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_flow_refresh_links_each_refreshed_screen_to_the_commit_of_its_repository(env, tmp_path, site):
    root, base = site
    (root / "p.html").write_text("<html><body><p>p</p></body></html>", encoding="utf-8")
    repo = tmp_path / "app"
    flow = repo / "flows" / "login"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Login")
    _run(env, "flow-add-screen", "--flow", str(flow), "--id", "p", "--label", "P", "--url", f"{base}/p.html")
    git = lambda *a: subprocess.run(["git", "-C", str(repo), *a], capture_output=True, text=True, check=True).stdout.strip()
    git("init", "-q")
    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "one")
    assert "commit" not in _run(env, "flow-refresh", "--flow", str(flow))
    git("remote", "add", "origin", "https://bot:token@github.com/acme/app.git")
    sha = git("rev-parse", "HEAD")
    link = {"url": f"https://github.com/acme/app/commit/{sha}", "label": f"commit {sha[:7]}"}
    assert _run(env, "flow-refresh", "--flow", str(flow))["commit"] == link
    assert json.loads((flow / "flow.json").read_text(encoding="utf-8"))["screens"][0]["links"] == [link]
    _run(env, "flow-refresh", "--flow", str(flow))
    assert json.loads((flow / "flow.json").read_text(encoding="utf-8"))["screens"][0]["links"] == [link]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_mark_developing_a_flow_screen_lists_what_changed_since_it_was_frozen(env, anyfeedback_home, tmp_path, site):
    root, base = site
    page = '<html><head><style>h1{color:red}</style></head><body><header><b>Menu</b></header><h1>%s</h1><button class="btn">Go</button></body></html>'
    for name in ("one", "two"):
        (root / f"{name}.html").write_text(page % name, encoding="utf-8")
    pages = tmp_path / "pages.json"
    pages.write_text(json.dumps([{"id": n, "label": n, "url": f"{base}/{n}.html"} for n in ("one", "two")]), encoding="utf-8")
    c = cli(env, "open", "--title", "App", "--chat", "chat-x")["id"]
    _run(env, "flow-import", "--canvas", c, "--pages", str(pages))
    develop = lambda s: cli(env, "mark", "--canvas", c, "--artboard", s, "--state", "developing")
    assert "parts/header.html" in flow_files(anyfeedback_home, c) and develop("one")["changes"] == []
    cli(env, "brief", "--canvas", c, "--artboard", "one", "--text", "desktop")
    cli(env, "patch", "--canvas", c, "--artboard", "one", "--selector", "h1", "--text", "Pedidos")
    cli(env, "patch", "--canvas", c, "--artboard", "one", "--selector", "button", "--attr", "class=btn wide")
    cli(env, "patch", "--canvas", c, "--artboard", "one", "--selector", "header b", "--text", "Início")
    got = develop("one")
    assert [(x["change"], x["from"], x["to"], x.get("part")) for x in got["changes"]] == [
        ("text", "Menu", "Início", "parts/header.html"), ("text", "one", "Pedidos", None), ("class", "btn", "btn wide", None)]
    assert got["state"] == "developing" and got["briefs"]["artboard"] == "desktop"
    assert "Pedidos" in urllib.request.urlopen(got["html_url"], timeout=10).read().decode()
    assert got["changes"] == _run(env, "changes", "--canvas", c, "--screen", "one")["changes"]
    assert [x["change"] for x in develop("two")["changes"]] == ["text"]
    f = tmp_path / "new.html"
    f.write_text("<p>new</p>", encoding="utf-8")
    _run(env, "flow-add-screen", "--canvas", c, "--id", "new", "--label", "New", "--file", str(f))
    assert develop("new")["changes"] is None and "no base" in develop("new")["changes_error"]
    r = subprocess.run([*CMD, "mark", "--canvas", c, "--artboard", "one", "--state", "delivered"], env=env, capture_output=True, text=True, timeout=20)
    assert r.returncode != 0 and "cannot be delivered without a passing verify" in r.stdout + r.stderr
    _api(anyfeedback_home, "POST", f"/api/canvas/{c}/artboards/one/state", {"state": "approved"})
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    arts = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"]
    assert {a["id"]: a["state"] for a in arts} == {"one": "approved", "two": "developing", "new": "developing"}


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_named_states_annotations_and_the_changes_base_come_back_equal_in_another_home(env, anyfeedback_home, tmp_path, site):
    import base64
    root, base = site
    (root / "login.html").write_text(
        '<html><head><link rel="stylesheet" href="app.css"></head><body><h1>Login</h1><p id="err"></p>'
        "<button id=\"go\" onclick=\"document.getElementById('err').textContent='Senha incorreta'\">Entrar</button></body></html>", encoding="utf-8")
    (root / "app.css").write_text("h1{color:red}", encoding="utf-8")
    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Login")
    _run(env, "flow-add-screen", "--flow", str(flow), "--id", "login", "--label", "Login", "--url", f"{base}/login.html")
    _run(env, "flow-add-variant", "--flow", str(flow), "--screen", "login", "--id", "login-erro", "--label", "Erro de senha",
         "--url", f"{base}/login.html", "--click", "#go")
    c = cli(env, "open", "--flow", str(flow), "--chat", "chat-x")["id"]
    cli(env, "brief", "--canvas", c, "--artboard", "login-erro", "--text", "erro", "--link", "https://github.com/acme/app")
    cli(env, "patch", "--canvas", c, "--artboard", "login-erro", "--selector", "h1", "--text", "Entrar")
    sheet, css = next((rel, text) for rel, text in flow_files(anyfeedback_home, c).items() if rel.startswith("shared/") and rel.endswith(".css"))
    put_flow_file(anyfeedback_home, c, sheet, css.replace("red", "blue"))

    def seen(e, home, canvas):
        states = json.loads(flow_files(home, canvas)["flow.json"])["screens"]
        return (states, [cli(e, "brief", "--canvas", canvas, "--artboard", s) for s in ("login", "login-erro")],
                [_run(e, "changes", "--canvas", canvas, "--screen", s) for s in ("login", "login-erro")])

    here = seen(env, anyfeedback_home, c)
    assert [[x["change"] for x in r["changes"]] for r in here[2]] == [["css"], ["text", "css"]]
    assert here[0][0]["variants"][0]["label"] == "Erro de senha"
    file_id = _api(anyfeedback_home, "GET", f"/api/canvas/{c}", None)["file_id"]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    packed = urllib.request.urlopen(f"http://127.0.0.1:{port}/api/files/{file_id}/download", timeout=10).read()
    home2 = tmp_path / "home2"
    env2 = {**env, "ANYFEEDBACK_HOME": str(home2), "ANYFEEDBACK_PORT": str(free_port())}
    try:
        cli(env2, "create-canvas", "--title", "Other", "--chat", "chat-y")
        there = _api(home2, "POST", "/api/files/import", {"data": base64.b64encode(packed).decode(), "chat_id": "chat-y"})["flows"][0]
        assert seen(env2, home2, there["canvas"]) == here
    finally:
        sj = home2 / "server.json"
        if sj.exists():
            os.kill(json.loads(sj.read_text())["pid"], signal.SIGTERM)


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flows live in the app only in the Rust engine")
def test_a_flow_lives_in_the_app_from_open_title_to_the_last_verb(env: dict[str, str], anyfeedback_home: Path, tmp_path: Path, site: tuple[Path, str]) -> None:
    """`open --title` and every flow verb with --canvas keep the flow in the app: no folder appears in the home nor stays in the
    temporary folder, a screen frozen from a page is frozen again by publish --artboard, and a file changed meanwhile is refused."""
    root, base = site
    (root / "p.html").write_text("<html><body><h1>one</h1><a class='go'>Next</a></body></html>", encoding="utf-8")
    temp = tmp_path / "temp"
    temp.mkdir()
    env = {**env, "TMPDIR": str(temp), "TEMP": str(temp), "TMP": str(temp)}
    got = cli(env, "open", "--title", "Checkout", "--chat", "chat-x")
    c = got["id"]
    assert got["title"] == "Checkout" and got["url"].endswith(f"/c/{c}")
    a = _run(env, "publish", "--canvas", c, "--label", "Pay now", "--url", f"{base}/p.html", "--x", "5", "--y", "6")
    page = tmp_path / "done.html"
    page.write_text("<p>done</p>", encoding="utf-8")
    b = cli(env, "publish", "--canvas", c, "--label", "Done", "--file", str(page))
    assert (a["id"], b["id"]) == ("pay-now", "done")
    assert _run(env, "flow-add-edge", "--canvas", c, "--from", "pay-now", "--to", "done", "--label", "Pay", "--selector", "a.go")["id"] == "pay-now-done"
    (root / "p.html").write_text("<html><body><h1>two</h1></body></html>", encoding="utf-8")
    cli(env, "patch", "--canvas", c, "--artboard", "pay-now", "--selector", "h1", "--text", "mine")
    again = _run(env, "publish", "--canvas", c, "--artboard", "pay-now")
    assert again["refreshed"] == ["pay-now"] and [(k["id"], k["changes"][0]["to"]) for k in again["kept"]] == [("pay-now", "mine")]
    [old] = _run(env, "history", "--canvas", c, "--artboard", "pay-now")["history"]
    assert "mine" in urllib.request.urlopen(old["html_url"], timeout=10).read().decode()
    assert "two" in cli(env, "get-node", "--canvas", c, "--artboard", "pay-now", "--selector", "h1")["html"]
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    state = json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())
    assert [(x["id"], x["x"]) for x in state["artboards"]] == [("pay-now", 5), ("done", None)] and len(state["edges"]) == 1
    assert _run(env, "flow-check", "--canvas", c)["screens"] == 2
    with pytest.raises(urllib.error.HTTPError) as e:
        _api(anyfeedback_home, "POST", f"/api/canvas/{c}/files", {"base": {"screens/done.html": "0" * 64}, "flow": None, "files": {"screens/done.html": "eA=="}})
    assert e.value.code == 409 and "screens/done.html" in e.value.read().decode()
    assert not (anyfeedback_home / "flows").exists() and not list(temp.glob("anyfeedback-flow-*"))


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="parts are placed by the Rust engine")
def test_part_verbs_change_every_artboard_of_a_flow_in_the_app(env, anyfeedback_home, tmp_path):
    c = cli(env, "open", "--title", "Orders", "--chat", "chat-x")["id"]
    for i in range(3):
        page = tmp_path / f"{i}.html"
        page.write_text(f'<body><h1>Page {i}</h1><button class="btn primary" type="button">Save {i}</button></body>', encoding="utf-8")
        cli(env, "publish", "--canvas", c, "--label", f"P{i}", "--file", str(page))
    got = cli(env, "part-list", "--canvas", c)
    assert got["parts"] == [] and [s["name"] for s in got["suggestions"]] == ["btn"]
    s = got["suggestions"][0]
    out = cli(env, "part-extract", "--canvas", c, "--artboard", s["artboard"], "--selector", s["selector"], "--name", "save")
    assert (out["file"], out["uses"], out["screens"]) == ("parts/save.html", 3, ["p0", "p1", "p2"])
    assert cli(env, "part-get", "--canvas", c, "--part", "save")["html"].startswith("<button")
    cli(env, "part-detach", "--canvas", c, "--artboard", "p2", "--part", "save")
    cli(env, "part-patch", "--canvas", c, "--part", "save", "--selector", "button", "--attr", "class=btn wide")
    html = [cli(env, "get-node", "--canvas", c, "--artboard", f"p{i}", "--selector", "button")["html"] for i in range(3)]
    assert html == ['<button class="btn wide" type="button">Save 0</button>', '<button class="btn wide" type="button">Save 1</button>',
                    '<button class="btn primary" type="button">Save 2</button>']


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flows live in the app only in the Rust engine")
def test_edit_sends_each_save_back_to_the_app_and_the_canvas_reloads(env, anyfeedback_home, tmp_path):
    c = cli(env, "open", "--title", "Orders", "--chat", "chat-x")["id"]
    page = tmp_path / "p.html"
    page.write_text("<h1>Before</h1>", encoding="utf-8")
    cli(env, "publish", "--canvas", c, "--label", "Home", "--file", str(page))
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    rev = lambda: json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}/api/canvas/{c}", timeout=10).read())["artboards"][0]["rev"]
    first = rev()
    editor = tmp_path / "editor.py"
    editor.write_text("import pathlib, sys, time\np = pathlib.Path(sys.argv[1])\np.write_text('<h1>After</h1>')\ntime.sleep(2)\n"
                      "(p.parent.parent / 'shared').mkdir()\n(p.parent.parent / 'shared' / 'a.css').write_text('h1{}')\n", encoding="utf-8")
    r = subprocess.run([*CMD, "edit", "--canvas", c, "--artboard", "home", "--editor", f"{sys.executable} {editor}"], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    lines = [json.loads(x) for x in r.stdout.splitlines()]
    assert lines == [{"saved": ["screens/home.html"]}, {"saved": ["shared/a.css"]}, {"artboard": "home", "file": "screens/home.html", "saves": 2}], r.stderr
    assert flow_files(anyfeedback_home, c)["screens/home.html"] == "<h1>After</h1>" and rev() != first


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flows live in the app only in the Rust engine")
def test_flow_file_reads_and_writes_one_file_of_the_flow_and_refuses_an_invalid_one(env, anyfeedback_home, tmp_path):
    c = cli(env, "open", "--title", "Orders", "--chat", "chat-x")["id"]
    page = tmp_path / "p.html"
    page.write_text("<h1>Hi</h1>", encoding="utf-8")
    cli(env, "publish", "--canvas", c, "--label", "Home", "--file", str(page))
    css = tmp_path / "a.css"
    css.write_text("h1{color:red}", encoding="utf-8")
    cli(env, "flow-file", "--canvas", c, "--path", "shared/a.css", "--from", str(css))
    assert [f["path"] for f in cli(env, "flow-file", "--canvas", c)["files"]] == ["flow.json", "screens/home.html", "shared/a.css"]
    assert cli(env, "flow-file", "--canvas", c, "--path", "shared/a.css")["text"] == "h1{color:red}"
    flow = tmp_path / "flow.json"
    cli(env, "flow-file", "--canvas", c, "--path", "flow.json", "--out", str(flow))
    data = json.loads(flow.read_text(encoding="utf-8"))
    data["screens"][0]["label"] = "Start"
    flow.write_text(json.dumps(data), encoding="utf-8")
    cli(env, "flow-file", "--canvas", c, "--path", "flow.json", "--from", str(flow))
    data["edges"] = [{"id": "x", "from": "home", "to": "nowhere"}]
    flow.write_text(json.dumps(data), encoding="utf-8")
    r = subprocess.run([*CMD, "flow-file", "--canvas", c, "--path", "flow.json", "--from", str(flow)], env=env, capture_output=True, text=True, timeout=20)
    assert r.returncode == 1 and "nowhere" in r.stderr
    cli(env, "flow-file", "--canvas", c, "--path", "shared/a.css", "--delete")
    held = flow_files(anyfeedback_home, c)
    assert "shared/a.css" not in held and json.loads(held["flow.json"])["screens"][0]["label"] == "Start"


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flows live in the app only in the Rust engine")
def test_into_app_turns_loose_artboards_into_a_flow_with_their_ids_comments_and_images(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "Orders", "--chat", "chat-x", "--label", "l")
    import base64
    pixels = base64.b64encode(b"\x89PNG" + bytes(4000)).decode()
    page = tmp_path / "a.html"
    page.write_text(f'<body><h1>List</h1><img src="data:image/png;base64,{pixels}"></body>', encoding="utf-8")
    a, b = (cli(env, "publish", "--canvas", c["id"], "--label", name, "--file", str(page), "--width", "800", "--height", "600")["id"] for name in ("List", "New"))
    _api(anyfeedback_home, "POST", f"/api/canvas/{c['id']}/comments", {"artboard_id": a, "anchor": {"selector": "h1"}, "text": "bigger", "author": "V"})
    cli(env, "brief", "--canvas", c["id"], "--artboard", a, "--text", "for managers")
    _api(anyfeedback_home, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    script = CLI.parent / "into_app.py"
    run = lambda *more: [json.loads(x) for x in subprocess.run([sys.executable, str(script), "--file", c["file_id"], *more], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60, check=True).stdout.splitlines()]
    assert run("--backup", str(tmp_path / "try"), "--dry-run")[0]["artboards"] == 2
    out = run("--backup", str(tmp_path / "kept"))
    assert out[0] == {"canvas": c["id"], "title": "Orders", "artboards": 2, "files": 4}
    assert (out[1]["converted"], out[1]["skipped"]) == (1, 0) and Path(out[1]["backup"]).is_file()
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    get = lambda p: urllib.request.urlopen(f"http://127.0.0.1:{port}{p}", timeout=10).read()
    st = json.loads(get(f"/api/canvas/{c['id']}"))
    assert st["flow"] and [(x["id"], x["label"], x["state"], x["width"]) for x in st["artboards"]] == [(a, "List", "approved", 800), (b, "New", "active", 800)]
    assert [x["artboard_id"] for x in st["comments"]] == [a]
    assert cli(env, "brief", "--canvas", c["id"], "--artboard", a)["artboard"] == "for managers"
    image = [p for p in flow_files(anyfeedback_home, c["id"]) if p.startswith("shared/assets/")]
    assert len(image) == 1 and get(f"/f/{c['id']}/{image[0]}").startswith(b"\x89PNG")
    assert "lives in the app" in run("--backup", str(tmp_path / "again"))[0]["skipped"]


def test_skills_teach_one_kind_of_canvas():
    skills = CLI.parents[2]
    text = "".join(p.read_text(encoding="utf-8") for s in ("anyfeedback", "flow") for p in sorted((skills / s).glob("**/*.md")))
    for old in ("create-canvas", "publish-many", "flow-init", "--generating", "flows/import"):
        assert old not in text, old
    for verb in ("open --title", "part-patch", "part-extract", "flow-file", "edit --canvas", "history --canvas", "verify --canvas", "coverage --canvas", "release --canvas"):
        assert f"$RF {verb}" in text, verb


SETTINGS = """<!doctype html><meta charset=utf-8><style>*{{box-sizing:border-box}}body{{margin:0;font:14px sans-serif}}</style><body><main><h1>Boards</h1><button>New board</button></main>
<div style="position:absolute;top:0;left:0;width:1440px;height:900px;background:rgba(15,23,42,.45);display:flex;align-items:center;justify-content:center">
<div style="width:1120px;height:780px;background:#fff"><h2>{title}</h2><input value="{title}"><ul>{rows}</ul><footer><button>Cancel</button><button>Save</button></footer></div></div></body>"""
PANEL = """<!doctype html><meta charset=utf-8><style>*{box-sizing:border-box}body{margin:0;font:14px sans-serif}</style><body><main><h1>Boards</h1><button>New board</button></main>
<aside style="position:fixed;top:0;right:0;bottom:0;width:480px;background:#fff;box-shadow:0 0 24px rgba(0,0,0,.3)"><h2>Settings</h2><input value="x"><ul><li>Ana <button>Remove</button></li></ul>
<footer><button>Cancel</button><button>Save</button></footer></aside></body>"""


def settings(title: str = "Settings", people: tuple[str, ...] = ("Ana", "Bia")) -> str:
    """Return the settings page of Acme titled `title`: a modal of 1120 x 780 over the boards, with a row and an action per name in `people`."""
    return SETTINGS.format(title=title, rows="".join(f"<li>{p} <button>Remove</button></li>" for p in people))


def released(env: dict[str, str], home: Path, tmp_path: Path, *names: str) -> tuple[str, list[str]]:
    """Return (canvas, ids) of a new flow with one approved settings artboard per name of `names`, released for development by the person."""
    c = cli(env, "open", "--title", "Rel", "--chat", "designer", "--label", "rel")["id"]
    page = tmp_path / "approved.html"
    page.write_text(settings(), encoding="utf-8")
    ids = [cli(env, "publish", "--canvas", c, "--label", n, "--file", str(page))["id"] for n in names]
    for a in ids:
        _api(home, "POST", f"/api/canvas/{c}/artboards/{a}/state", {"state": "approved"})
    _api(home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "anchor": {"kind": "release", "artboards": ids}, "text": "Released", "author": "Ana", "meta": {"via": "release"}})
    return c, ids


def run_json(env: dict[str, str], *args: str) -> tuple[int, dict]:
    """Run the CLI with `args` and return (exit status, the JSON of its last line)."""
    r = subprocess.run([*CMD, *args], env=env, capture_output=True, text=True, encoding="utf-8", timeout=180)
    assert r.stdout.strip(), r.stderr
    return r.returncode, json.loads(r.stdout.strip().splitlines()[-1])


@rust_only
def test_a_release_hands_over_the_layout_contract_of_each_artboard_and_the_rule_that_it_wins_over_text(env, anyfeedback_home, tmp_path):
    c, ids = released(env, anyfeedback_home, tmp_path, "Settings", "Labels")
    m = cli(env, "inbox", "--chat", "designer")[0]["id"]
    code, out = run_json(env, "start", "--comment", str(m), "--chat", "designer", "--text", "Building")
    assert code == 0 and "artboard wins over any text" in out["release"]["rule"]
    assert [(a["id"], a["contract"]["container"]["says"]) for a in out["release"]["artboards"]] == [(i, "centered modal 1120x780") for i in ids]
    _, one = run_json(env, "contract", "--canvas", c, "--artboard", ids[0])
    assert one["contract"]["tree"] == "heading\ninput\nlist\n  button in each item\nfooter\n  button x2"
    assert {"kind": "button", "name": "Save"} in one["contract"]["actions"]
    _, dev = run_json(env, "mark", "--canvas", c, "--artboard", ids[0], "--state", "developing")
    assert dev["contract"]["container"]["kind"] == "modal" and dev["rule"] == out["release"]["rule"]
    code, got = run_json(env, "release", "--canvas", c, "--url", f"{ids[0]}=http://127.0.0.1:9/settings")
    assert (code, got["rule"], [(a["id"], a["url"]) for a in got["artboards"]]) == (0, dev["rule"], [(ids[0], "http://127.0.0.1:9/settings"), (ids[1], None)])


@rust_only
def test_start_on_a_release_of_the_whole_file_hands_over_the_artboards_of_every_page(env, anyfeedback_home, tmp_path):
    page = tmp_path / "approved.html"
    page.write_text(settings(), encoding="utf-8")
    want = []
    for t in ("1 Orders", "2 Stock"):
        c = cli(env, "open", "--title", t, "--chat", "designer", "--label", "rel", "--file", "Release")["id"]
        want.append((c, cli(env, "publish", "--canvas", c, "--label", "Main", "--file", str(page))["id"]))
    plan = _api(anyfeedback_home, "GET", f"/api/canvas/{want[0][0]}/handover", None)["file"]
    m = _api(anyfeedback_home, "POST", f"/api/canvas/{want[0][0]}/handover", {"scope": "file", "pages": plan["pages"], "text": "go", "author": "Ana"})
    code, out = run_json(env, "start", "--comment", str(m["id"]), "--chat", "designer", "--text", "Building")
    assert code == 0 and [(a["canvas"], a["id"]) for a in out["release"]["artboards"]] == want


@rust_only
def test_verify_fails_a_side_panel_against_an_approved_modal_until_the_person_accepts_it(env, anyfeedback_home, tmp_path, site):
    root, base = site
    c, (a,) = released(env, anyfeedback_home, tmp_path, "Settings")
    (root / "p.html").write_text(PANEL, encoding="utf-8")
    check = ("verify", "--chat", "checker", "--canvas", c, "--artboard", a, "--url", f"{base}/p.html")
    code, v = run_json(env, *check)
    assert code == 1 and v["ok"] is False and v["mode"] == "structure"
    assert v["differences"] == [{"item": "container", "approved": "centered modal 1120x780", "page": "panel on the right 480x900", "accepted": False}]
    assert len(v["log"]) == 1 and "container: approved centered modal 1120x780, page panel on the right 480x900" in v["log"][0]
    assert all(Path(f).is_file() for f in v["files"]) and [Path(f).name for f in v["files"]] == ["contract.json", "report.html"]
    assert [x["id"] for x in _api(anyfeedback_home, "GET", f"/api/canvas/{c}", None)["artboards"]] == [a]
    d = cli(env, "diverge", "--canvas", c, "--artboard", a, "--text", "Container: a panel keeps the board in view")
    code, v = run_json(env, *check)
    assert code == 1 and any(f"divergence {d['id']} is open" in x for x in v["log"])
    _api(anyfeedback_home, "POST", f"/api/comments/{d['id']}/answer", {"text": "Accept", "author": "Ana"})
    code, v = run_json(env, *check)
    assert (code, v["ok"], v["log"], v["differences"][0]["accepted"], v["divergences"][0]["state"]) == (0, True, [], True, "accepted")


@rust_only
def test_verify_passes_the_same_screen_with_other_texts_and_records(env, anyfeedback_home, tmp_path, site):
    root, base = site
    c, (a,) = released(env, anyfeedback_home, tmp_path, "Settings")
    (root / "s.html").write_text(settings("Preferences of the whole workspace", [f"Person {i}" for i in range(17)]), encoding="utf-8")
    code, v = run_json(env, "verify", "--chat", "checker", "--canvas", c, "--artboard", a, "--url", f"{base}/s.html")
    assert "ok" in v, v
    assert (code, v["ok"], v["differences"], v["log"]) == (0, True, [], [])


@rust_only
def test_verify_opens_again_the_modal_the_artboard_was_frozen_with(env, anyfeedback_home, tmp_path, site):
    root, base = site
    body = settings().replace('<div style="position:absolute', '<div id=m hidden style="position:absolute').replace("display:flex;align-items:center;justify-content:center", "")
    page = body.replace("<button>New board</button>", "<button onclick=\"m.hidden=false;m.style.display='grid';m.style.placeItems='center'\">New board</button>")
    (root / "b.html").write_text(page, encoding="utf-8")
    c = cli(env, "open", "--title", "Click", "--chat", "designer")["id"]
    code, art = run_json(env, "publish", "--canvas", c, "--label", "Settings", "--url", f"{base}/b.html", "--click", "New board")
    assert code == 0, art
    _api(anyfeedback_home, "POST", f"/api/canvas/{c}/artboards/{art['id']}/state", {"state": "approved"})
    code, v = run_json(env, "verify", "--chat", "checker", "--canvas", c, "--artboard", art["id"], "--url", f"{base}/b.html")
    assert (code, v["log"]) == (0, []) and json.loads(Path(v["files"][0]).read_text(encoding="utf-8"))["page"]["container"]["kind"] == "modal"
    code, v = run_json(env, "verify", "--chat", "checker", "--mode", "pixel", "--canvas", c, "--artboard", art["id"], "--url", f"{base}/b.html")
    assert (code, v["diff"] <= 0.02, Path(v["image"]).is_file()) == (0, True, True), v


@rust_only
def test_coverage_lists_verified_accepted_and_never_checked_and_fails_until_all_are_proven_and_no_comment_is_open(env, anyfeedback_home, tmp_path, site):
    root, base = site
    c, (a, b, n) = released(env, anyfeedback_home, tmp_path, "Settings", "Labels", "People")
    (root / "s.html").write_text(settings("Other"), encoding="utf-8")
    (root / "p.html").write_text(PANEL, encoding="utf-8")
    assert run_json(env, "verify", "--chat", "checker", "--canvas", c, "--artboard", a, "--url", f"{base}/s.html")[0] == 0
    assert run_json(env, "verify", "--chat", "checker", "--canvas", c, "--artboard", b, "--url", f"{base}/p.html")[0] == 1
    status = lambda got: {x["id"]: x["status"] for x in got["artboards"]}
    code, got = run_json(env, "coverage", "--canvas", c)
    assert (code, got["ok"], status(got)) == (1, False, {a: "verified", b: "failed", n: "never_checked"})
    d = cli(env, "diverge", "--canvas", c, "--artboard", b, "--text", "container: it is a panel here")["id"]
    assert [x["id"] for x in run_json(env, "coverage", "--canvas", c)[1]["open_comments"]] == [d]
    _api(anyfeedback_home, "POST", f"/api/comments/{d}/answer", {"text": "Accept", "author": "Ana"})
    cli(env, "resolve", "--comment", str(d))
    code, got = run_json(env, "coverage", "--canvas", c)
    assert (code, status(got), got["open_comments"]) == (1, {a: "verified", b: "divergence_accepted", n: "never_checked"}, [])
    assert run_json(env, "verify", "--chat", "checker", "--canvas", c, "--artboard", n, "--url", f"{base}/s.html")[0] == 0
    assert run_json(env, "coverage", "--canvas", c)[0] == 0
    m = _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "h2"}, "text": "bigger", "author": "Ana"})["id"]
    code, got = run_json(env, "coverage", "--canvas", c)
    assert (code, got["ok"], [(x["id"], x["artboard"], x["text"]) for x in got["open_comments"]]) == (1, False, [(m, a, "bigger")])


@rust_only
def test_a_verify_run_by_the_chat_that_built_the_page_does_not_count_for_delivery(env, anyfeedback_home, tmp_path, site):
    root, base = site
    c, (a,) = released(env, anyfeedback_home, tmp_path, "Settings")
    (root / "s.html").write_text(settings("Other"), encoding="utf-8")
    env = {**env, "CLAUDE_CODE_SESSION_ID": ""}
    assert run_json(env, "mark", "--canvas", c, "--artboard", a, "--state", "developing", "--chat", "builder")[0] == 0
    check = ("verify", "--canvas", c, "--artboard", a, "--url", f"{base}/s.html")
    deliver = lambda: subprocess.run([*CMD, "mark", "--canvas", c, "--artboard", a, "--state", "delivered"], env=env, capture_output=True, text=True, timeout=60).returncode
    code, v = run_json(env, *check)
    assert (code, v["ok"], v["matches"]) == (1, False, True) and "--chat" in v["log"][0]
    code, v = run_json({**env, "CLAUDE_CODE_SESSION_ID": "builder"}, *check)
    assert (code, v["ok"], v["matches"], v["chat"]) == (1, False, True, "builder") and "another chat must run" in v["log"][0]
    assert deliver() != 0 and run_json(env, "coverage", "--canvas", c)[1]["artboards"][0]["status"] == "failed"
    code, v = run_json(env, *check, "--chat", "checker")
    assert (code, v["ok"], v["log"]) == (0, True, []) and deliver() == 0


@rust_only
def test_publish_on_a_flow_refuses_clip_and_says_where_it_goes(env):
    c = cli(env, "open", "--title", "Clip", "--chat", "designer", "--label", "clip")["id"]
    r = subprocess.run([*CMD, "publish", "--canvas", c, "--label", "A", "--url", "http://localhost:9/", "--clip", "canvas"], env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    assert r.returncode != 0 and "snapshot --clip" in r.stderr


FULL = "<!doctype html><meta charset=utf-8><style>body{{margin:0;background:#fff}}.hero{{height:{tall};background:#0a0}}{more}</style><body><div class=hero></div></body>"


def green(env: dict[str, str], canvas: str, artboard: str, out: Path) -> tuple[bytes, int]:
    """Return (the bytes, the height of the green block at the top) of the picture of `artboard` of `canvas`, taken into `out`."""
    cli(env, "shot", "--canvas", canvas, "--artboard", artboard, "--out", str(out))
    w, h, px = _png(out)
    return out.read_bytes(), next((y for y in range(h) if px(w // 2, y) != (0, 170, 0)), h)


@needs_rust_and_chrome
def test_into_app_keeps_the_pixels_of_100vh_the_fonts_and_the_steps_of_each_artboard(env, anyfeedback_home, tmp_path):
    import base64
    c = cli(env, "create-canvas", "--title", "Heights", "--chat", "chat-x", "--label", "l")
    font = base64.b64encode(b"wOF2" + bytes(4000)).decode()
    page = tmp_path / "a.html"
    page.write_text(FULL.format(tall="100vh", more=f"@font-face{{font-family:Acme;src:url(data:application/octet-stream;base64,{font})}}"), encoding="utf-8")
    half = tmp_path / "b.html"
    half.write_text(FULL.format(tall="50vh", more=""), encoding="utf-8")
    publish = lambda name, file, *more: cli(env, "publish", "--canvas", c["id"], "--label", name, "--file", str(file), "--height", "1000", *more)["id"]
    ids = [publish("Phone", page, "--width", "390"), publish("Tall", page, "--width", "800", "--viewport-height", "940"), publish("Kept", half, "--width", "800", "--keep-vh")]
    _api(anyfeedback_home, "POST", f"/api/artboards/{ids[0]}/source", {"url": "http://127.0.0.1:9/", "width": 390, "click": ["Open"], "wait": "Ready"})
    before = [green(env, c["id"], a, tmp_path / f"{a}-0.png") for a in ids]
    assert [y for _, y in before] == [844, 940, 500]
    subprocess.run([sys.executable, str(CLI.parent / "into_app.py"), "--file", c["file_id"], "--backup", str(tmp_path / "kept")], env=env, capture_output=True, timeout=60, check=True)
    assert [green(env, c["id"], a, tmp_path / f"{a}-1.png") for a in ids] == before
    files = flow_files(anyfeedback_home, c["id"])
    screens = json.loads(files["flow.json"])["screens"]
    assert [s.get("viewport_height") for s in screens] == [None, 940, 0]
    assert (screens[0]["source"]["click"], screens[0]["source"]["wait"]) == (["Open"], "Ready")
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    [name] = [p for p in files if p.endswith(".woff2")]
    assert urllib.request.urlopen(f"http://127.0.0.1:{port}/f/{c['id']}/{name}", timeout=10).headers["Access-Control-Allow-Origin"] == "*"


@needs_rust_and_chrome
def test_screens_sharing_a_stylesheet_each_get_vh_at_their_own_height_and_a_new_height_a_new_picture(env, tmp_path):
    from test_flow import write_flow
    flow = tmp_path / "flow"
    html = '<!doctype html><link rel="stylesheet" href="../shared/app.css"><body><div class=hero></div></body>'
    screens = [{"id": i, "label": i, "file": f"screens/{i}.html", "width": w, "height": 1000} for i, w in (("phone", 390), ("wide", 800))]
    write_flow(flow, {"version": 1, "title": "Shared", "screens": screens, "edges": []}, {f"screens/{s['id']}.html": html for s in screens})
    (flow / "shared").mkdir()
    (flow / "shared" / "app.css").write_text('@import "base.css";body{margin:0;background:#fff}', encoding="utf-8")
    (flow / "shared" / "base.css").write_text(".hero{height:100vh;background:#0a0}", encoding="utf-8")
    c = cli(env, "open", "--flow", str(flow), "--chat", "chat-x")["id"]
    tall = lambda n: [green(env, c, a, tmp_path / f"{a}-{n}.png")[1] for a in ("phone", "wide")]
    assert tall(0) == [844, 900]
    screens[1]["viewport_height"] = 940
    changed = tmp_path / "flow.json"
    changed.write_text(json.dumps({"version": 1, "title": "Shared", "screens": screens, "edges": []}), encoding="utf-8")
    cli(env, "flow-file", "--canvas", c, "--path", "flow.json", "--from", str(changed))
    assert tall(1) == [844, 940]


@needs_rust_and_chrome
def test_viewport_height_and_keep_vh_work_on_a_flow_canvas_and_stay_in_its_anyc(env, anyfeedback_home, tmp_path, site):
    root, base = site
    (root / "p.html").write_text(FULL.format(tall="50vh", more=""), encoding="utf-8")
    file, url = str(root / "p.html"), f"{base}/p.html"
    c = cli(env, "open", "--title", "Heights", "--chat", "designer", "--label", "h")
    size = ("--width", "800", "--height", "1000")
    a = cli(env, "publish", "--canvas", c["id"], "--label", "File", "--file", file, *size, "--viewport-height", "800")
    assert a["view_h"] == 800 and any("window 800 px tall" in w for w in a["warnings"])
    b = _run(env, "publish", "--canvas", c["id"], "--label", "Page", "--url", url, *size, "--keep-vh")
    tall = lambda i: green(env, c["id"], i, tmp_path / "x.png")[1]
    assert (tall(a["id"]), tall(b["id"])) == (400, 500)
    m = _post_comment(env, anyfeedback_home, c["id"], "taller")
    _run(env, "finish", "--comment", str(m["id"]), "--text", "Done", "--publish", f"{a['id']}={file}", "--viewport-height", "600")
    m = _post_comment(env, anyfeedback_home, c["id"], "taller too")
    _run(env, "finish", "--comment", str(m["id"]), "--text", "Done", "--publish", f"{b['id']}={url}", "--viewport-height", "700")
    assert (tall(a["id"]), tall(b["id"])) == (300, 350)
    _api(anyfeedback_home, "POST", f"/api/canvas/{c['id']}/artboards/{b['id']}/state", {"state": "approved"})
    code, v = run_json(env, "verify", "--chat", "checker", "--mode", "pixel", "--canvas", c["id"], "--artboard", b["id"], "--url", url)
    assert (code, v["diff"]) == (0, 0), v
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    get = lambda p: json.loads(urllib.request.urlopen(f"http://127.0.0.1:{port}{p}", timeout=10).read())
    loose = cli(env, "create-canvas", "--title", "Loose", "--chat", "designer", "--label", "h")
    cli(env, "publish", "--canvas", loose["id"], "--label", "L", "--file", file, "--viewport-height", "940")
    for canvas, heights in ((c, [600, 700]), (loose, [940])):
        out = tmp_path / f"{canvas['id']}.anyc"
        file_id = next(f["id"] for f in get("/api/files") if f["first_canvas"] == canvas["id"])
        cli(env, "export", "--file", file_id, "--out", str(out))
        copy = cli(env, "import", "--path", str(out), "--title", "copy")
        first = next(f["first_canvas"] for f in get("/api/files") if f["id"] == copy["id"])
        assert [x["view_h"] for x in get(f"/api/canvas/{first}")["artboards"]] == heights


SITE_CSS = r"""@font-face{font-family:Blocks;src:url(blocks.otf)}
body{margin:0;background:#fff;font:32px Blocks,monospace}
.min-h-\[70vh\]{min-height:70vh;background:#0a0}
img{display:block;width:120px;height:80px}"""
SITE_PAGE = """<!doctype html><html><head><meta charset=utf-8><link rel="stylesheet" href="site.css"></head><body>
<section class="min-h-[70vh]"><p>Call {phone}</p><img src="pic.png" alt=""></section><footer style="height:10vh;background:#00a"></footer></body></html>"""


@needs_rust_and_chrome
def test_a_page_with_its_own_font_a_vh_class_a_phone_and_images_looks_the_same_on_every_path(
        env: dict[str, str], anyfeedback_home: Path, tmp_path: Path, site: tuple[Path, str], monkeypatch: pytest.MonkeyPatch) -> None:
    """The picture of the real page equals, pixel for pixel, the one of its artboard: imported in a flow, published loose, verified and
    in a copy of the .anyc; the canvas loads the font of the page and the text keeps the phone."""
    import http.server
    import shot
    from conftest import live, open_canvas
    from playwright.sync_api import sync_playwright
    phone = "+55 11 91234-5678"
    root, base = site
    monkeypatch.setitem(http.server.SimpleHTTPRequestHandler.extensions_map, ".otf", "font/otf")
    (root / "blocks.otf").write_bytes((Path(__file__).parent / "fixtures" / "blocks.otf").read_bytes())
    (root / "pic.png").write_bytes(shot.png_write(12, 8, b"".join(bytes([x * 20, y * 30, 90, 255]) for y in range(8) for x in range(12))))
    (root / "site.css").write_text(SITE_CSS, encoding="utf-8")
    (root / "home.html").write_text(SITE_PAGE.format(phone=phone), encoding="utf-8")
    url, size = f"{base}/home.html", ("--width", "1000", "--height", "900")
    real = tmp_path / "real.png"
    _run(env, "shot", "--url", url, "--out", str(real), *size)

    def differs(canvas: str, artboard: str) -> float:
        """Return the share of pixels of the artboard's picture that differ from the real page."""
        out = tmp_path / f"{canvas}-{artboard}.png"
        _run(env, "shot", "--canvas", canvas, "--artboard", artboard, "--out", str(out))
        return shot.compare(real.read_bytes(), out.read_bytes(), tmp_path / f"{canvas}-{artboard}-diff.png")

    flow = tmp_path / "flow"
    _run(env, "flow-init", "--flow", str(flow), "--title", "Site")
    spec = tmp_path / "pages.json"
    spec.write_text(json.dumps([{"id": "home", "label": "Home", "url": url, "width": 1000, "height": 900}]), encoding="utf-8")
    assert _run(env, "flow-import", "--flow", str(flow), "--pages", str(spec))["failed"] == []
    assert phone in (flow / "screens" / "home.html").read_text(encoding="utf-8")
    assert len(list((flow / "shared" / "assets").glob("*.otf"))) == 1
    c = _run(env, "open", "--flow", str(flow), "--chat", "designer", "--label", "site")
    assert differs(c["id"], "home") == 0
    server = f"http://127.0.0.1:{json.loads((anyfeedback_home / 'server.json').read_text())['port']}"
    with sync_playwright() as p:
        b = p.chromium.launch()
        page = b.new_page(viewport={"width": 1400, "height": 1000})
        open_canvas(page, f"{server}/c/{c['id']}")
        live(page, "home")
        frame = page.locator('iframe[data-artboard="home"]').element_handle().content_frame()
        assert frame.evaluate("document.fonts.ready.then(() => [...document.fonts].map((f) => f.status))") == ["loaded"]
        b.close()

    loose = _run(env, "create-canvas", "--title", "Loose", "--chat", "designer", "--label", "site")["id"]
    assert differs(loose, _run(env, "publish", "--canvas", loose, "--label", "Home", "--url", url, *size)["id"]) == 0
    assert run_json(env, "verify", "--chat", "checker", "--mode", "pixel", "--canvas", c["id"], "--artboard", "home", "--url", url)[1]["diff"] == 0

    packed = tmp_path / "site.anyc"
    _run(env, "export", "--file", c["file_id"], "--out", str(packed))
    copy = _run(env, "import", "--path", str(packed), "--title", "copy")["id"]
    files = json.loads(urllib.request.urlopen(f"{server}/api/files", timeout=10).read())
    assert differs(next(f["first_canvas"] for f in files if f["id"] == copy), "home") == 0


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine keeps the label of a republished artboard")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_republishing_by_id_without_a_label_keeps_name_size_and_place(env, anyfeedback_home, tmp_path, start):
    page = tmp_path / "list.html"
    page.write_text("<body><h1>One</h1></body>", encoding="utf-8")
    c = cli(env, start, "--title", "T", "--chat", "chat-x")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "Customers", "--file", str(page), "--width", "1200", "--height", "700", "--x", "50", "--y", "60")["id"]
    page.write_text("<body><h1>Two</h1></body>", encoding="utf-8")
    cli(env, "publish", "--canvas", c, "--artboard", a, "--file", str(page))
    got = next(x for x in _api(anyfeedback_home, "GET", f"/api/canvas/{c}", {})["artboards"] if x["id"] == a)
    assert [got[k] for k in ("label", "width", "height", "x", "y")] == ["Customers", 1200, 700, 50, 60]
    assert "Two" in cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", "h1")["html"]
    r = subprocess.run([*CMD, "publish", "--canvas", c, "--file", str(page)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    assert r.returncode == 1 and "--label" in json.loads(r.stdout)["message"]


def test_watch_once_waits_for_a_comment_no_agent_received_and_ends_with_it(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
    _post_comment(env, anyfeedback_home, c, "old")
    cli(env, "wait", "--chat", "chat-x", "--timeout", "5")
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x", "--once"], env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    try:
        time.sleep(1.5)
        assert p.poll() is None
        _post_comment(env, anyfeedback_home, c, "new")
        out, _ = p.communicate(timeout=10)
    finally:
        p.kill()
    assert p.returncode == 0 and out.strip().endswith(":: new") and "old" not in out


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine closes an approval on delivery")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_an_approval_reaches_the_agent_once_and_the_file_says_what_is_left(env, anyfeedback_home, tmp_path, start):
    page = tmp_path / "a.html"
    page.write_text("<p>a</p>", encoding="utf-8")
    made = cli(env, start, "--title", "T", "--chat", "chat-x")
    c = made["id"]
    ids = [cli(env, "publish", "--canvas", c, "--label", n, "--file", str(page))["id"] for n in ("One", "Two", "Three")]
    say = lambda a, anchor, text: _api(anyfeedback_home, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": anchor, "text": text, "author": "V"})["id"]
    say(ids[1], {"selector": "p"}, "bigger")
    cli(env, "wait", "--chat", "chat-x", "--timeout", "5")
    say(ids[0], {"kind": "verdict", "verdict": "approved"}, "Approved")
    r = subprocess.run([*CMD, "watch", "--chat", "chat-x", "--once"], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    assert 'artboard="One"' in r.stdout and 'kind=verdict verdict=approved approved=1/3 left="Two, Three"' in r.stdout
    assert [i["text"] for i in cli(env, "inbox", "--chat", "chat-x")] == ["bigger"]
    r = subprocess.run([*CMD, "coverage", "--file", made["file_id"]], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    p = json.loads(r.stdout)["pages"][0]
    assert r.returncode == 1 and [[a["label"] for a in p[k]] for k in ("approved", "commented", "to_see", "rejected")] == [["One"], ["Two"], ["Three"], []]
    assert [r["text"] for r in p["commented"][0]["requests"]] == ["bigger"]
    say(ids[2], {"kind": "verdict", "verdict": "rejected"}, "Rejected")
    cli(env, "wait", "--chat", "chat-x", "--timeout", "5")
    assert [i["text"] for i in cli(env, "inbox", "--chat", "chat-x")] == ["bigger", "Rejected"]
    say(ids[0], {"kind": "verdict", "verdict": "rejected"}, "Rejected")
    decided = [i for i in cli(env, "inbox", "--chat", "chat-x") if i["anchor"].get("kind") == "verdict"]
    assert [i.get("page", {}).get("of") for i in decided] == [None, 3]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine looks inside the artboards")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_files_places_finds_text_in_artboards_and_comments(env, anyfeedback_home, tmp_path, start):
    page = tmp_path / "a.html"
    page.write_text("<style>.unseen{}</style><p>Total of <b>Invoices</b></p>", encoding="utf-8")
    c = cli(env, start, "--title", "T", "--chat", "chat-x")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "List", "--file", str(page))["id"]
    n = _post_comment(env, anyfeedback_home, c, "sort the invoices by date")["id"]
    got = cli(env, "files", "--q", "INVOICES", "--places")["places"]
    assert [(p["canvas"], p["artboard"], p.get("comment"), p["text"]) for p in got] == [(c, a, None, "List · Total of Invoices"), (c, None, n, "sort the invoices by date")]
    assert cli(env, "files", "--q", "unseen", "--places") == {"places": [], "more": False}


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="publish --dir is in the Rust engine")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_publish_dir_reads_how_each_artboard_is_born_from_one_file(env, anyfeedback_home, tmp_path, start):
    c = cli(env, start, "--title", "T", "--chat", "chat-x")["id"]
    d = tmp_path / "screens"
    d.mkdir()
    for n in ("list", "new"):
        (d / f"{n}.html").write_text(f"<title>{n}</title><p>{n}</p>", encoding="utf-8")
    (d / "artboards.json").write_text(json.dumps({"list.html": {"label": "Customers", "x": 40, "y": 80, "width": 1200, "height": 700, "brief": "for managers"}}), encoding="utf-8")
    ids = {p["label"]: p["id"] for p in cli(env, "publish", "--canvas", c, "--dir", str(d))["published"]}
    assert set(ids) == {"Customers", "new"}
    a = next(x for x in _api(anyfeedback_home, "GET", f"/api/canvas/{c}", {})["artboards"] if x["id"] == ids["Customers"])
    assert [a[k] for k in ("x", "y", "width", "height")] == [40, 80, 1200, 700]
    assert cli(env, "brief", "--canvas", c, "--artboard", ids["Customers"])["artboard"] == "for managers"
    (d / "artboards.json").write_text('{"list.html": {"lable": "x"}}', encoding="utf-8")
    r = subprocess.run([*CMD, "publish", "--canvas", c, "--dir", str(d)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    assert r.returncode == 1 and "wrong lable" in json.loads(r.stdout)["message"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="several comments in one call are in the Rust engine")
def test_state_and_finish_take_several_comments(env, anyfeedback_home):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
    a, b = (str(_post_comment(env, anyfeedback_home, c, t)["id"]) for t in ("one", "two"))
    got = cli(env, "state", "--comment", a, "--comment", b, "--comment", "999", "--state", "doing", "--text", "On it")
    assert [x["state"] for x in got["comments"]] == ["doing", "doing"] and [x["comment"] for x in got["failed"]] == [999]
    got = cli(env, "finish", "--comment", f"{a},{b}", "--text", "Done")
    assert [x["state"] for x in got["comments"]] == ["resolved", "resolved"] and got["failed"] == []
    assert [[r["text"] for r in x["replies"]] for x in _api(anyfeedback_home, "GET", f"/api/canvas/{c}", {})["comments"]] == [["On it", "Done"]] * 2


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine says what a failure left saved")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_a_canvas_asked_twice_is_one_and_a_failure_says_what_was_saved(env, anyfeedback_home, tmp_path, start):
    page = tmp_path / "a.html"
    page.write_text("<p>a</p>", encoding="utf-8")
    one = cli(env, start, "--title", "Same", "--chat", "chat-x")
    assert cli(env, start, "--title", "Same", "--chat", "chat-x") | {"existing": None, "imported": None} == one | {"existing": None, "imported": None}
    assert cli(env, start, "--title", "Same", "--chat", "chat-y")["id"] != one["id"]
    a = cli(env, "publish", "--canvas", one["id"], "--label", "A", "--file", str(page))["id"]
    assert cli(env, start, "--title", "Same", "--chat", "chat-x")["id"] != one["id"]

    def fails(*args):
        r = subprocess.run([*CMD, *args], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
        assert r.returncode == 1
        return json.loads(r.stdout)
    assert fails("publish", "--canvas", "missing", "--label", "A", "--file", str(page))["saved"] is False
    m = _post_comment(env, anyfeedback_home, one["id"])["id"]
    got = fails("finish", "--comment", str(m), "--text", "Done", "--publish", f"{a}={page}", "--publish", f"zzz={page}")
    assert got["message"] == "no artboard zzz" and got["saved"] == [f"canvas/{one['id']}/artboards"]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="flow verbs are in the Rust engine")
def test_flow_check_names_the_arrows_that_leave_no_button_and_ids_come_from_the_label(env, tmp_path):
    page = tmp_path / "a.html"
    page.write_text('<body><button id="go">Go</button><div hidden><button id="off">Off</button></div></body>', encoding="utf-8")
    c = cli(env, "open", "--title", "T", "--chat", "chat-x")["id"]
    long = "The person sees every customer of the branch in a list"
    a = cli(env, "flow-add-screen", "--canvas", c, "--label", long, "--file", str(page))["id"]
    b = cli(env, "flow-add-screen", "--canvas", c, "--label", "Customer", "--file", str(page))["id"]
    assert (a, b) == ("the-person-sees-every-customer", "customer")
    assert cli(env, "flow-add-variant", "--canvas", c, "--screen", b, "--label", "Two columns", "--file", str(page))["id"] == "two-columns"
    edge = lambda *more: cli(env, "flow-add-edge", "--canvas", c, "--from", a, "--to", b, "--label", "Opens", *more)["id"]
    good, gone, off, bare = edge("--selector", "#go"), edge("--selector", "#nope"), edge("--selector", "#off"), edge()
    got = [w for w in cli(env, "flow-check", "--canvas", c)["warnings"] if w.startswith("arrow:")]
    assert len(got) == 3 and gone + " leaves" in got[0] and off + " leaves" in got[1] and f"1 leave no button ({bare})" in got[2]
    assert not any(good + " " in w for w in got)


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine keeps what it knows of the page")
def test_outline_of_a_canvas_names_overlap_and_arrows_without_a_picture(env, tmp_path):
    page = tmp_path / "a.html"
    page.write_text("<body><button id=go>Go</button></body>", encoding="utf-8")
    c = cli(env, "open", "--title", "T", "--chat", "chat-x")["id"]
    a, b = (cli(env, "publish", "--canvas", c, "--label", n, "--file", str(page), "--width", "1440", "--height", "900")["id"] for n in ("List", "New"))
    cli(env, "move", "--canvas", c, "--artboard", a, "--x", "0", "--y", "0")
    cli(env, "move", "--canvas", c, "--artboard", b, "--x", "100", "--y", "0")
    e = cli(env, "flow-add-edge", "--canvas", c, "--from", a, "--to", b, "--label", "Opens")["id"]
    got = cli(env, "outline", "--canvas", c)
    assert got["artboards"] == [f"{a} 0,0 1440x900 List", f"{b} 100,0 1440x900 New"]
    assert got["overlap"] == [f'{a} "List" and {b} "New"'] and got["arrows"][0].startswith(e + ": has no from_selector")


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine moves the pins")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_the_pins_follow_an_artboard_replaced_on_another_page(env, anyfeedback_home, tmp_path, start):
    page = tmp_path / "a.html"
    page.write_text("<p>a</p>", encoding="utf-8")
    one, two = (cli(env, start, "--title", n, "--chat", "chat-x")["id"] for n in ("One", "Two"))
    old = cli(env, "publish", "--canvas", one, "--label", "A", "--file", str(page))["id"]
    say = lambda a, anchor, text: _api(anyfeedback_home, "POST", f"/api/canvas/{one}/comments", {"artboard_id": a, "anchor": anchor, "text": text, "author": "V"})["id"]
    n = say(old, {"selector": "p"}, "bigger")
    say(old, {"kind": "verdict", "verdict": "approved"}, "Approved")
    cli(env, "reply", "--comment", str(n), "--text", "On it")
    new = cli(env, "publish", "--canvas", two, "--label", "B", "--file", str(page), "--replaces", f"{one}/{old}")
    assert new["replaced"] == {"id": new["id"], "pins": 1, "archived": old}
    there = _api(anyfeedback_home, "GET", f"/api/canvas/{two}", {})["comments"]
    assert [(c["text"], c["artboard_id"], c["number"], [r["text"] for r in c["replies"]]) for c in there] == [("bigger", new["id"], 1, ["On it"])]
    left = _api(anyfeedback_home, "GET", f"/api/canvas/{one}", {})
    assert [c["text"] for c in left["comments"]] == ["Approved"] and left["artboards"][0]["state"] == "archived"


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine tells a release answered from one that waits")
def test_a_release_answered_is_not_news_and_names_no_artboard(env, anyfeedback_home, tmp_path):
    page = tmp_path / "a.html"
    page.write_text("<p>a</p>", encoding="utf-8")
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "Orders", "--file", str(page))["id"]
    plan = _api(anyfeedback_home, "GET", f"/api/canvas/{c}/handover", {})["page"]["pages"]
    n = _api(anyfeedback_home, "POST", f"/api/canvas/{c}/handover", {"scope": "page", "pages": plan, "text": f"Released: Orders ({a})", "author": "V"})["id"]
    said = subprocess.run([*CMD, "watch", "--chat", "chat-x", "--once"], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20).stdout
    assert "Released for development: 1 artboard(s) on 1 page(s)" in said and "Orders" not in said
    cli(env, "reply", "--comment", str(n), "--text", "Building")
    assert cli(env, "wait", "--chat", "chat-x", "--timeout", "2") == []
    assert [i["id"] for i in cli(env, "inbox", "--chat", "chat-x")] == [n]
    _api(anyfeedback_home, "POST", f"/api/comments/{n}/answer", {"text": "How long?", "author": "V"})
    assert [i["id"] for i in cli(env, "wait", "--chat", "chat-x", "--timeout", "5")] == [n]


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine reminds the agent to listen")
def test_a_command_says_how_to_listen_only_while_nobody_does(env, anyfeedback_home):
    c = cli(env, "open", "--title", "T", "--chat", "chat-x")
    assert c["listen"].endswith("watch --chat chat-x --once")
    p = subprocess.Popen([*CMD, "watch", "--chat", "chat-x", "--once"], env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    time.sleep(1.5)
    m = _post_comment(env, anyfeedback_home, c["id"], "bigger")
    assert "bigger" in p.communicate(timeout=20)[0]
    assert "listen" not in cli(env, "finish", "--comment", str(m["id"]), "--text", "Done")


@pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the Rust engine reads what the person said")
@pytest.mark.parametrize("start", ["create-canvas", "open"])
def test_what_the_person_said_in_the_chat_is_pinned_in_their_words(env, anyfeedback_home, tmp_path, start):
    said = lambda text, kind, **more: {"type": "user", "origin": {"kind": kind}, "message": {"content": [{"type": "text", "text": text}]}, **more}
    lines = [said("<system-reminder>the app says hi</system-reminder>The button is\n too big.\nAnd change the title", "human"),
             {"type": "attachment", "attachment": {"type": "queued_command", "origin": {"kind": "human"}, "prompt": "a rota está torta"}},
             said("from another session", "peer"), said("from a task", "task-notification"), {**said("from the app", ""), "origin": None},
             said("from a subagent", "human", isSidechain=True)]
    talk = tmp_path / "claude" / "projects" / "p" / "chat-x.jsonl"
    talk.parent.mkdir(parents=True)
    talk.write_text("\n".join(json.dumps(x) for x in lines), encoding="utf-8")
    env = {**env, "CLAUDE_CONFIG_DIR": str(tmp_path / "claude")}
    page = tmp_path / "a.html"
    page.write_text("<button id=go>Go</button>", encoding="utf-8")
    c = cli(env, start, "--title", "T", "--chat", "chat-x")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "One", "--file", str(page))["id"]
    pin = lambda *pins, chat="chat-x": subprocess.run([*CMD, "pin", "--canvas", c, "--chat", chat, "--pins", json.dumps(pins)], env=env, capture_output=True, text=True, encoding="utf-8", timeout=20)
    good = {"quote": "The button is too big.", "artboard": a, "selector": "#go"}
    refused = [("pin 2: the person did not write", {"quote": w}) for w in ("the button is too big", "from another session", "from a task", "from the app", "from a subagent", "the app says hi")]
    refused += [("pin 2: ", {**good, "selector": "#nope"}), ("pin 2: ", {**good, "artboard": "nope"}), ("pin 2: ", {"quote": ""})]
    for why, bad in refused:
        r = pin(good, bad)
        assert r.returncode == 1 and why in r.stdout and "othing was pinned" in r.stdout, (bad, r.stdout)
    assert "Use ask" in pin(good, chat="chat-y").stdout
    assert _api(anyfeedback_home, "GET", f"/api/canvas/{c}", {})["comments"] == []
    made = json.loads(pin(good, {"quote": ["change the title", "a rota está torta"], "artboard": a}, {"quote": "change the title"}).stdout)["pins"]
    got = _api(anyfeedback_home, "GET", f"/api/canvas/{c}", {})["comments"]
    assert [(m["text"], m["artboard_id"]) for m in made] == [("The button is too big.", a), ("change the title\na rota está torta", a), ("change the title", None)]
    assert [(g["state"], g["author"], g["meta"]["via"], g["anchor"].get("selector")) for g in got] == [("doing", "", "chat", "#go"), ("doing", "", "chat", "body"), ("doing", "", "chat", None)]
    assert cli(env, "inbox", "--chat", "chat-x") == []
    _api(anyfeedback_home, "POST", f"/api/comments/{made[0]['id']}/answer", {"text": "smaller still", "author": "V"})
    assert [i["id"] for i in cli(env, "inbox", "--chat", "chat-x")] == [made[0]["id"]]
