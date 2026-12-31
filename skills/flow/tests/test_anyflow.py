import base64
import json
import os
import signal
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path
from typing import Iterator

import pytest

CLI = Path(__file__).resolve().parents[1] / "scripts" / "anyflow.py"
ENGINE = os.environ.get("ANYFEEDBACK_CLI") or str(Path(__file__).resolve().parents[2] / "anyfeedback" / "scripts" / "anyfeedback.py")
BIN = os.environ.get("ANYFEEDBACK_BIN")
PAGE = '<body style="margin:0"><a class="go" href="#" style="display:block;margin:40px;width:120px">Next</a></body>'


def _free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


@pytest.fixture
def env(tmp_path):
    home = tmp_path / "afhome"
    e = dict(os.environ, ANYFEEDBACK_CLI=ENGINE, ANYFEEDBACK_HOME=str(home), ANYFEEDBACK_PORT=str(_free_port()))
    yield e
    sj = home / "server.json"
    if sj.exists():
        try:
            os.kill(json.loads(sj.read_text())["pid"], signal.SIGTERM)
        except OSError:
            pass


def run(env: dict, *args: object, ok: bool = True) -> dict:
    """Run the AnyFlow verb `args[0]` with the other `args`: the binary's flow-<verb> (`open` and `changes` as they are) when ANYFEEDBACK_BIN is set,
    else anyflow.py; return its JSON answer, or {"error": stderr} for a binary verb that failed, after checking it succeeded
    exactly when `ok`."""
    verb, *rest = map(str, args)
    cmd = [BIN, verb if verb in ("open", "changes") else f"flow-{verb}", *rest] if BIN else [sys.executable, str(CLI), verb, *rest]
    r = subprocess.run(cmd, check=False, env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    lines = r.stdout.strip().splitlines()
    out = json.loads(lines[-1]) if lines and (ok or not BIN) else {"error": r.stderr.strip()}
    assert (r.returncode == 0) == ok, (r.returncode, out, r.stderr)
    return out


@pytest.fixture
def pages(tmp_path):
    d = tmp_path / "src"
    d.mkdir()
    for name in ("list", "new", "new-b", "done"):
        (d / f"{name}.html").write_text(PAGE.replace("Next", name), encoding="utf-8")
    return d


def build(env, flow, pages):
    run(env, "init", "--flow", flow, "--title", "Import")
    run(env, "add-screen", "--flow", flow, "--id", "list", "--label", "Imports", "--file", pages / "list.html")
    run(env, "add-screen", "--flow", flow, "--id", "new", "--label", "New import", "--file", pages / "new.html")
    run(env, "add-screen", "--flow", flow, "--id", "done", "--label", "Done", "--file", pages / "done.html", "--width", 390, "--height", 700)
    run(env, "add-variant", "--flow", flow, "--screen", "new", "--id", "new-b", "--label", "Upload first", "--file", pages / "new-b.html")
    run(env, "add-edge", "--flow", flow, "--from", "list", "--to", "new", "--label", "Clicked New", "--logic", "managers only", "--selector", "a.go")
    return run(env, "add-edge", "--flow", flow, "--from", "new", "--to", "done", "--label", "Sent")


def test_builds_a_flow_folder_that_checks(env, tmp_path, pages):
    flow = tmp_path / "flows" / "import"
    edge = build(env, flow, pages)
    assert edge == {"id": "new-done", "from": "new", "to": "done", "label": "Sent"}
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    assert [s["file"] for s in data["screens"]] == ["screens/list.html", "screens/new.html", "screens/done.html"]
    assert data["screens"][1]["variants"] == [{"id": "new-b", "label": "Upload first", "file": "variants/new-b.html"}]
    assert data["screens"][2]["width"] == 390 and data["edges"][0]["from_selector"] == "a.go" and data["edges"][0]["logic"] == "managers only"
    assert (flow / "variants" / "new-b.html").read_text(encoding="utf-8") == PAGE.replace("Next", "new-b")
    checked = run(env, "check", "--flow", flow)
    assert (checked["ok"], checked["screens"], checked["edges"]) == (True, 4, 2)
    assert [w.split(":")[0] for w in checked["warnings"]] == ["arrow"] and "1 leave no button (new-done)" in checked["warnings"][0]
    assert run(env, "add-edge", "--flow", flow, "--from", "new", "--to", "done", "--label", "Again", "--color", "#0a0") == {"id": "new-done-2", "from": "new", "to": "done", "label": "Again", "color": "#0a0"}


@pytest.mark.parametrize("args, message", [
    (["add-screen", "--id", "list", "--label", "x", "--file", "{pages}/list.html"], "taken"),
    (["add-screen", "--id", "Bad_Id", "--label", "x", "--file", "{pages}/list.html"], "must match"),
    (["add-screen", "--id", "ghost", "--label", "x", "--file", "{pages}/missing.html"], "not found"),
    (["add-variant", "--screen", "nope", "--id", "v", "--label", "x", "--file", "{pages}/list.html"], "no screen"),
    (["add-edge", "--from", "list", "--to", "nope", "--label", "x"], "no screen"),
    (["init", "--title", "again"], "already has"),
])
def test_refuses_bad_changes(env, tmp_path, pages, args, message):
    flow = tmp_path / "f"
    build(env, flow, pages)
    before = (flow / "flow.json").read_text(encoding="utf-8")
    out = run(env, args[0], "--flow", flow, *[a.replace("{pages}", str(pages)) for a in args[1:]], ok=False)
    assert message in out["error"]
    assert (flow / "flow.json").read_text(encoding="utf-8") == before


def test_builds_a_backend_that_checks(env, tmp_path, pages):
    flow = tmp_path / "f"
    build(env, flow, pages)
    run(env, "add-node", "--flow", flow, "--id", "api", "--kind", "server", "--title", "orders-api", "--row", "runtime=Rust", "--code", "validate(body)")
    run(env, "add-node", "--flow", flow, "--id", "db", "--kind", "db", "--title", "orders", "--row", "id=uuid", "--row", "url=a=b", "--join", "any")
    assert run(env, "add-step", "--flow", flow, "--title", "Save", "--text", "One INSERT")["number"] == 1
    wire = run(env, "add-wire", "--flow", flow, "--from", "api", "--to", "db", "--label", "INSERT", "--step", 1)
    assert wire == {"id": "api-db", "from": "api", "to": "db", "label": "INSERT", "step": 1}
    b = json.loads((flow / "flow.json").read_text(encoding="utf-8"))["backend"]
    assert b["nodes"][1]["rows"] == [["id", "uuid"], ["url", "a=b"]] and b["nodes"][0]["code"] == "validate(body)"
    assert b["nodes"][1]["join"] == "any" and "join" not in b["nodes"][0]
    assert run(env, "check", "--flow", flow)["ok"]
    assert "no node" in run(env, "add-wire", "--flow", flow, "--from", "api", "--to", "nope", ok=False)["error"]
    assert "taken" in run(env, "add-node", "--flow", flow, "--id", "db", "--kind", "db", "--title", "x", ok=False)["error"]
    assert "key=value" in run(env, "add-node", "--flow", flow, "--id", "q", "--kind", "queue", "--title", "x", "--row", "bad", ok=False)["error"]


def test_check_reports_a_file_outside_the_folder(env, tmp_path, pages):
    flow = tmp_path / "f"
    build(env, flow, pages)
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    data["screens"][0]["file"] = "../src/list.html"
    (flow / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    assert "invalid flow" in run(env, "check", "--flow", flow, ok=False)["error"]


@pytest.mark.skipif(bool(BIN), reason="the binary carries its own engine")
def test_needs_anyfeedback_1_1(env, tmp_path, pages):
    old = tmp_path / "old" / "anyfeedback"
    (old / ".claude-plugin").mkdir(parents=True)
    (old / ".claude-plugin" / "plugin.json").write_text('{"version": "1.0.0"}', encoding="utf-8")
    cli = old / "skills" / "anyfeedback" / "scripts" / "anyfeedback.py"
    cli.parent.mkdir(parents=True)
    cli.write_text("", encoding="utf-8")
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "T")
    for engine in (cli, tmp_path / "missing.py"):
        out = run(dict(env, ANYFEEDBACK_CLI=str(engine)), "check", "--flow", flow, ok=False)
        assert "AnyFeedback plugin 1.1.0 or newer" in out["error"]


def _api(env, method, path, body=None):
    port = json.loads((Path(env["ANYFEEDBACK_HOME"]) / "server.json").read_text())["port"]
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", method=method, headers={"Content-Type": "application/json"},
                                 data=json.dumps(body).encode() if body is not None else None)
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=10) as r:
        return json.loads(r.read())


def test_open_comment_on_an_arrow_and_choose_a_variant(env, tmp_path, pages):
    flow = tmp_path / "f"
    build(env, flow, pages)
    canvas = run(env, "open", "--flow", flow, "--chat", "chat-flow", "--label", "import")
    assert canvas["url"].endswith("/c/" + canvas["id"])
    state = _api(env, "GET", f"/api/canvas/{canvas['id']}")
    assert [a["id"] for a in state["artboards"]] == ["list", "new", "new-b", "done"] and len(state["edges"]) == 2
    _api(env, "POST", f"/api/canvas/{canvas['id']}/comments", {"artboard_id": None, "text": "only managers?", "author": "Ana",
         "anchor": {"kind": "edge", "edge": "list-new", "t": 0.5, "from": "list", "to": "new", "x": 0, "y": 0}})
    _api(env, "POST", f"/api/canvas/{canvas['id']}/choose", {"artboard_id": "new-b"})
    saved = base64.b64decode(_api(env, "GET", f"/api/canvas/{canvas['id']}/files")["files"]["flow.json"]) if BIN else (flow / "flow.json").read_bytes()
    assert json.loads(saved)["screens"][1]["chosen"] == "new-b"
    inbox = _api(env, "GET", "/api/inbox?chat=chat-flow")
    assert [(i["anchor"]["kind"], i["anchor"]["edge"]) for i in inbox] == [("edge", "list-new")]
    assert run(env, "check", "--flow", flow)["ok"]


def test_a_decision_splits_the_flow_and_the_engine_accepts_it(env, tmp_path, pages):
    flow = tmp_path / "flows" / "import"
    build(env, flow, pages)
    d = run(env, "add-decision", "--flow", flow, "--id", "valid", "--label", "File valid?", "--from", "new", "--selector", "a.go")
    assert d == {"id": "valid", "label": "File valid?", "from": "new", "from_selector": "a.go"}
    assert run(env, "add-edge", "--flow", flow, "--from", "valid", "--to", "done", "--label", "yes")["id"] == "valid-done"
    assert run(env, "add-edge", "--flow", flow, "--from", "valid", "--to", "list", "--label", "no")["id"] == "valid-list"
    assert "taken" in run(env, "add-decision", "--flow", flow, "--id", "new", "--label", "x", "--from", "list", ok=False)["error"]
    assert "no screen" in run(env, "add-decision", "--flow", flow, "--id", "z", "--label", "x", "--from", "nope", ok=False)["error"]
    assert run(env, "check", "--flow", flow)["ok"] is True


def test_a_second_chat_joins_the_same_file_and_takes_over_a_page(env: dict, tmp_path: Path, pages: Path) -> None:
    """`open --file` puts a new flow page in another chat's file; opening an existing page from another chat moves it there."""
    one, two = tmp_path / "one", tmp_path / "two"
    build(env, one, pages)
    build(env, two, pages)
    first = run(env, "open", "--flow", one, "--chat", "chat-plan", "--label", "plan")
    second = run(env, "open", "--flow", two, "--chat", "chat-module", "--label", "module", "--file", first["file_id"])
    assert second["file_id"] == first["file_id"] and second["chat_id"] == "chat-module"
    again = run(env, "open", "--flow", one, "--chat", "chat-module", "--label", "module")
    assert (again["id"], again["file_id"], again["chat_id"]) == (first["id"], first["file_id"], "chat-module")


def test_refresh_freezes_again_the_screens_taken_from_a_url(env: dict, tmp_path: Path, app: "App") -> None:
    app.pages["/live"] = "<p>Old text</p>"
    flow = tmp_path / "flow"
    run(env, "init", "--flow", flow, "--title", "Live")
    screen = run(env, "add-screen", "--flow", flow, "--id", "home", "--label", "Home", "--url", f"{app.url}/live", "--width", 800)
    assert screen["source"] == {"url": f"{app.url}/live", "width": 800}
    app.pages["/live"] = "<p>New text</p>"
    out = run(env, "refresh", "--flow", flow)
    assert out["refreshed"] == ["home"] and out["failed"] == []
    html = (flow / "screens" / "home.html").read_text(encoding="utf-8")
    assert "New text" in html and "Old text" not in html
    assert not list((flow / "screens").glob("*.refresh.html")) and not list((flow / "screens").glob("*.tmp.html"))
    run(env, "check", "--flow", flow)
    assert "taken from a URL" in run(env, "refresh", "--flow", flow, "--id", "nope", ok=False)["error"]

needs_bin = pytest.mark.skipif(not BIN, reason="needs ANYFEEDBACK_BIN")

FAKE_SNAP = r'''
import json, os, sys, urllib.request
from pathlib import Path
from typing import Iterator
with open(os.environ["FAKE_SNAP_CALLS"], "a") as f:
    f.write("call\n")
jobs = json.loads(Path(sys.argv[sys.argv.index("--batch") + 1]).read_text())
Path(os.environ["FAKE_SNAP_CALLS"] + ".jobs").write_text(json.dumps(jobs))
for j in jobs:
    try:
        html = urllib.request.build_opener(urllib.request.ProxyHandler({})).open(j["url"], timeout=10).read().decode()
        Path(j["out"]).write_text(html, encoding="utf-8")
        print(json.dumps({"file": j["out"], "url": j["url"], "width": j["width"], "height": 900}))
    except Exception as e:
        print(json.dumps({"error": "error", "message": str(e), "url": j["url"]}))
'''


class App:
    def __init__(self) -> None:
        """Serve the HTML of `self.pages` (path -> HTML) on 127.0.0.1 at `self.url`; a path without a page answers 500."""
        import http.server
        import threading

        pages: dict[str, str] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                """Answer with the page of the path, or 500 when there is none."""
                body = pages.get(self.path)
                self.send_response(200 if body else 500)
                self.send_header("Content-Type", "text/html")
                self.end_headers()
                self.wfile.write((body or "down").encode())

            def log_message(self, *a: object) -> None:
                """Log nothing."""

        self.pages = pages
        self.srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.srv.server_address[1]}"
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()


@pytest.fixture
def app() -> Iterator[App]:
    """Yield a running App and stop it afterwards."""
    a = App()
    yield a
    a.srv.shutdown()


@pytest.fixture
def snap(env: dict, tmp_path: Path) -> tuple[dict, Path]:
    """Return `env` with ANYFEEDBACK_ANYSNAP set to a fake AnySnap that fetches each --batch job's URL into its out file (an
    error report for a page that does not answer 200), and the file where each of its runs adds one line."""
    fake = tmp_path / "fakesnap.py"
    fake.write_text(FAKE_SNAP, encoding="utf-8")
    calls = tmp_path / "snap-calls"
    return dict(env, ANYFEEDBACK_ANYSNAP=f"{sys.executable} {fake}", FAKE_SNAP_CALLS=str(calls)), calls


def _pages(tmp_path: Path, app: App, ids: list[str]) -> Path:
    """Serve one page per id at /<id> and write the --pages list of flow-import for them; return its path."""
    for i in ids:
        app.pages[f"/{i}"] = f"<html><body><h1>{i} v1</h1></body></html>"
    p = tmp_path / "pages.json"
    p.write_text(json.dumps([{"id": i, "label": i.upper(), "url": f"{app.url}/{i}"} for i in ids]), encoding="utf-8")
    return p


@needs_bin
def test_a_flow_built_by_anyflow_py_checks_and_opens_in_the_binary(env: dict, tmp_path: Path, pages: Path) -> None:
    flow = tmp_path / "py-flow"
    py = dict(env, ANYFEEDBACK_CLI=ENGINE)
    for args in (["init", "--flow", flow, "--title", "From Python"],
                 ["add-screen", "--flow", flow, "--id", "list", "--label", "Imports", "--file", pages / "list.html"],
                 ["add-screen", "--flow", flow, "--id", "done", "--label", "Done", "--file", pages / "done.html"],
                 ["add-edge", "--flow", flow, "--from", "list", "--to", "done", "--label", "Sent"]):
        r = subprocess.run([sys.executable, str(CLI), *map(str, args)], env=py, capture_output=True, text=True, encoding="utf-8", timeout=60)
        assert r.returncode == 0, r.stdout + r.stderr
    assert run(env, "check", "--flow", flow) == {"ok": True, "screens": 2, "edges": 1, "warnings": [
        "arrow: 1 leave no button (list-done): give each its from_selector in flow.json, or add it with flow-add-edge --selector"]}
    canvas = run(env, "open", "--flow", flow, "--chat", "chat-py", "--label", "py")
    assert [a["id"] for a in _api(env, "GET", f"/api/canvas/{canvas['id']}")["artboards"]] == ["list", "done"]


@needs_bin
def test_the_flow_verbs_never_start_a_server(env: dict, tmp_path: Path, pages: Path) -> None:
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Offline")
    run(env, "add-screen", "--flow", flow, "--id", "list", "--label", "List", "--file", pages / "list.html")
    run(env, "add-screen", "--flow", flow, "--id", "done", "--label", "Done", "--file", pages / "done.html")
    run(env, "add-edge", "--flow", flow, "--from", "list", "--to", "done", "--label", "Go")
    assert run(env, "check", "--flow", flow)["screens"] == 2
    assert not (Path(env["ANYFEEDBACK_HOME"]) / "server.json").exists()


@needs_bin
def test_ten_screens_added_at_once_all_land_in_flow_json(env: dict, tmp_path: Path, pages: Path) -> None:
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Race")
    procs = [subprocess.Popen([BIN, "flow-add-screen", "--flow", str(flow), "--id", f"s{i}", "--label", f"S{i}", "--file", str(pages / "list.html")],
                              env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) for i in range(10)]
    assert all(p.wait(60) == 0 for p in procs), [p.stderr.read() for p in procs]
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    assert sorted(s["id"] for s in data["screens"]) == sorted(f"s{i}" for i in range(10))
    assert all((flow / "screens" / f"s{i}.html").is_file() for i in range(10))


@needs_bin
def test_import_freezes_every_page_in_one_anysnap_run(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, calls = snap
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Import")
    out = run(env, "import", "--flow", flow, "--pages", _pages(tmp_path, app, ["a", "b", "c", "d", "e"]))
    assert [s["id"] for s in out["imported"]] == ["a", "b", "c", "d", "e"] and out["failed"] == []
    assert len(calls.read_text().splitlines()) == 1
    jobs = json.loads(Path(f"{calls}.jobs").read_text())
    shared = (flow / "shared").resolve()
    assert {(Path(j["cssDir"]), Path(j["assetDir"])) for j in jobs} == {(shared, shared / "assets")}
    assert {j["data"] for j in jobs} == {"keep"}
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    assert [s["source"] for s in data["screens"]] == [{"url": f"{app.url}/{i}", "width": 1440} for i in "abcde"]
    assert "<h1>c v1</h1>" in (flow / "screens" / "c.html").read_text(encoding="utf-8")
    assert run(env, "check", "--flow", flow)["screens"] == 5
    assert "taken" in run(env, "import", "--flow", flow, "--pages", tmp_path / "pages.json", ok=False)["error"]


@needs_bin
def test_refresh_replaces_only_screens_with_a_source_and_keeps_a_failed_one(snap: tuple[dict, Path], tmp_path: Path, app: App, pages: Path) -> None:
    env, calls = snap
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Refresh")
    run(env, "add-screen", "--flow", flow, "--id", "drawn", "--label", "Drawn", "--file", pages / "list.html")
    run(env, "import", "--flow", flow, "--pages", _pages(tmp_path, app, ["ok", "gone"]))
    app.pages["/ok"] = "<h1>ok v2</h1>"
    del app.pages["/gone"]
    out = run(env, "refresh", "--flow", flow)
    assert out["refreshed"] == ["ok"] and [f["id"] for f in out["failed"]] == ["gone"]
    assert "ok v2" in (flow / "screens" / "ok.html").read_text(encoding="utf-8")
    assert "gone v1" in (flow / "screens" / "gone.html").read_text(encoding="utf-8")
    assert (flow / "screens" / "drawn.html").read_text(encoding="utf-8") == (pages / "list.html").read_text(encoding="utf-8")
    assert sorted(p.name for p in (flow / "screens").iterdir()) == ["drawn.html", "gone.html", "ok.html"]
    assert len(calls.read_text().splitlines()) == 2


@needs_bin
def test_check_lists_the_addresses_a_screen_still_loads(env: dict, tmp_path: Path) -> None:
    src = tmp_path / "remote.html"
    src.write_text('<link rel="stylesheet" href="../shared/app.css"><img src="http://localhost:3000/x.png"><a href="https://example.com">site</a>', encoding="utf-8")
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Remote")
    run(env, "add-screen", "--flow", flow, "--id", "home", "--label", "Home", "--file", src)
    (flow / "shared").mkdir()
    (flow / "shared" / "app.css").write_text("body{background:url(https://cdn.test/bg.png)}", encoding="utf-8")
    assert run(env, "check", "--flow", flow)["warnings"] == ["network: screens/home.html: http://localhost:3000/x.png", "network: shared/app.css: https://cdn.test/bg.png"]


@needs_bin
def test_mcp_tells_the_flow_verbs() -> None:
    req = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "verbs"}}) + "\n"
    r = subprocess.run([BIN, "mcp"], input=req, capture_output=True, text=True, encoding="utf-8", timeout=30)
    names = {t.split("(")[0] for t in json.loads(r.stdout.splitlines()[0])["result"]["content"][0]["text"].splitlines()}
    assert {"flow_init", "flow_import", "flow_add_screen", "flow_add_variant", "flow_add_edge", "flow_add_decision", "flow_add_node",
            "flow_add_wire", "flow_add_step", "flow_refresh", "flow_check", "flow_extract_parts"} <= names


@needs_bin
def test_pages_that_are_not_http_are_never_frozen(snap: tuple[dict, Path], tmp_path: Path, app: App, pages: Path) -> None:
    env, calls = snap
    secret = tmp_path / "secret.txt"
    secret.write_text("secret", encoding="utf-8")
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Untrusted")
    assert "http and https" in run(env, "add-screen", "--flow", flow, "--id", "x", "--label", "X", "--url", secret.as_uri(), ok=False)["error"]
    run(env, "import", "--flow", flow, "--pages", _pages(tmp_path, app, ["a", "b", "c"]))
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    data["screens"][0]["source"]["url"] = secret.as_uri()
    data["screens"][1]["source"]["before"] = ["file:///etc/passwd"]
    data["screens"][2]["source"]["state"] = str(secret)
    (flow / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    out = run(env, "refresh", "--flow", flow)
    assert out["refreshed"] == [] and [f["id"] for f in out["failed"]] == ["a", "b", "c"]
    assert "--state" in out["failed"][2]["error"] and "a v1" in (flow / "screens" / "a.html").read_text(encoding="utf-8")
    assert len(calls.read_text().splitlines()) == 1


def _link(link: Path, to: Path) -> None:
    """Make `link` a symbolic link to `to`, skipping the test where links cannot be made."""
    try:
        link.symlink_to(to, target_is_directory=to.is_dir())
    except OSError as e:
        pytest.skip(f"no symbolic links here: {e}")


@needs_bin
def test_a_screen_file_that_is_a_symbolic_link_is_never_written_through(env: dict, tmp_path: Path, pages: Path) -> None:
    outside = tmp_path / "outside.txt"
    outside.write_text("keep", encoding="utf-8")
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Links")
    (flow / "screens").mkdir()
    _link(flow / "screens" / "evil.html", outside)
    assert "symbolic link" in run(env, "add-screen", "--flow", flow, "--id", "evil", "--label", "E", "--file", pages / "list.html", ok=False)["error"]
    assert outside.read_text(encoding="utf-8") == "keep"
    other = tmp_path / "elsewhere"
    other.mkdir()
    _link(flow / "variants", other)
    run(env, "add-screen", "--flow", flow, "--id", "ok", "--label", "Ok", "--file", pages / "list.html")
    assert "outside the flow folder" in run(env, "add-variant", "--flow", flow, "--screen", "ok", "--id", "v", "--label", "V", "--file", pages / "new.html", ok=False)["error"]
    assert list(other.iterdir()) == []


@needs_bin
def test_a_shared_folder_that_is_a_symbolic_link_is_refused(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, calls = snap
    other = tmp_path / "elsewhere"
    other.mkdir()
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Links")
    _link(flow / "shared", other)
    assert "symbolic link" in run(env, "import", "--flow", flow, "--pages", _pages(tmp_path, app, ["a"]), ok=False)["error"]
    assert not calls.exists() and list(other.iterdir()) == [] and not list((flow / "screens").iterdir())
    (flow / "shared").unlink()
    (flow / "shared").mkdir()
    _link(flow / "shared" / "assets", other)
    assert "shared/assets is a symbolic link" in run(env, "import", "--flow", flow, "--pages", tmp_path / "pages.json", ok=False)["error"]
    assert not calls.exists() and list(other.iterdir()) == []


def _menu_pages(tmp_path: Path, app: App, ids: list[str]) -> Path:
    """Serve one page per id at /<id> with the same header and a menu whose link to that page is aria-current, and write the
    --pages list of flow-import for them; return its path."""
    for me in ids:
        cur = ' aria-current="page"'
        menu = "".join(f'<a href="/{i}"{cur if i == me else ""}>{i}</a>' for i in ids)
        app.pages[f"/{me}"] = f'<html><body><header><b>Acme</b></header><nav>{menu}</nav><main>{me}</main></body></html>'
    p = tmp_path / "pages.json"
    p.write_text(json.dumps([{"id": i, "label": i.upper(), "url": f"{app.url}/{i}"} for i in ids]), encoding="utf-8")
    return p


@needs_bin
def test_import_extracts_the_shared_parts_and_refresh_never_overwrites_an_edited_one(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, _ = snap
    flow = tmp_path / "f"
    ids = [f"p{i}" for i in range(10)]
    run(env, "init", "--flow", flow, "--title", "Parts")
    out = run(env, "import", "--flow", flow, "--pages", _menu_pages(tmp_path, app, ids))
    assert [(p["file"], p["new"], p["screens"]) for p in out["extracted"]["parts"]] == [("parts/header.html", True, ids), ("parts/nav.html", True, ids)]
    assert run(env, "check", "--flow", flow)["screens"] == 10
    edited = "<header><b>Acme by hand</b></header>"
    (flow / "parts" / "header.html").write_text(edited, encoding="utf-8")
    out = run(env, "refresh", "--flow", flow)
    assert out["refreshed"] == ids
    assert [(p["file"], p["new"]) for p in out["extracted"]["parts"]] == [("parts/header-2.html", True), ("parts/nav.html", False)]
    assert (flow / "parts" / "header.html").read_text(encoding="utf-8") == edited
    assert all('<af-part src="parts/header-2.html">' in (flow / "screens" / f"{i}.html").read_text(encoding="utf-8") for i in ids)


@needs_bin
def test_a_screen_whose_tags_do_not_balance_is_skipped_and_left_as_it_was(env: dict, tmp_path: Path) -> None:
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Skip")
    good = "<header><b>Acme</b></header><main>x</main>"
    bad = {"open": "<header><b>Acme</b></header><nav><a>x</a><main>x</main>",
           "attr": '<header><b>Acme</b></header><div title="<nav>">x</div>',
           "cross": "<header><b>Acme</b><nav></header></nav>"}
    for i, html in [("a", good), ("b", good), *bad.items()]:
        (tmp_path / f"{i}.html").write_text(html, encoding="utf-8")
        run(env, "add-screen", "--flow", flow, "--id", i, "--label", i, "--file", tmp_path / f"{i}.html")
    out = run(env, "extract-parts", "--flow", flow)
    assert out["screens"] == ["a", "b"] and sorted(s["id"] for s in out["skipped"]) == sorted(bad)
    for i, html in bad.items():
        assert (flow / "screens" / f"{i}.html").read_text(encoding="utf-8") == html


@needs_bin
def test_click_and_wait_reach_anysnap_in_the_order_given_and_refresh_repeats_them(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, calls = snap
    app.pages["/live"] = "<p>Live</p>"
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Steps")
    order = [{"click": "A"}, {"wait": "B"}, {"click": "C"}]
    screen = run(env, "add-screen", "--flow", flow, "--id", "home", "--label", "Home", "--url", f"{app.url}/live",
                 "--click", "A", "--wait", "B", "--click", "C")
    assert json.loads(Path(f"{calls}.jobs").read_text())[0]["steps"] == order
    assert screen["source"]["steps"] == order and "click" not in screen["source"] and "wait" not in screen["source"]
    assert json.loads((flow / "flow.json").read_text(encoding="utf-8"))["screens"][0]["source"]["steps"] == order
    run(env, "add-variant", "--flow", flow, "--screen", "home", "--id", "home-b", "--label", "B", "--url", f"{app.url}/live",
        "--wait", "X", "--click", "Y")
    assert json.loads(Path(f"{calls}.jobs").read_text())[0]["steps"] == [{"wait": "X"}, {"click": "Y"}]
    Path(f"{calls}.jobs").unlink()
    assert run(env, "refresh", "--flow", flow)["refreshed"] == ["home", "home-b"]
    assert [j["steps"] for j in json.loads(Path(f"{calls}.jobs").read_text())] == [order, [{"wait": "X"}, {"click": "Y"}]]


@needs_bin
def test_an_older_source_with_click_and_wait_still_refreshes_and_import_takes_steps_per_page(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, calls = snap
    app.pages["/a"] = app.pages["/b"] = "<p>Page</p>"
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Old")
    pages = tmp_path / "pages.json"
    pages.write_text(json.dumps([{"id": "a", "label": "A", "url": f"{app.url}/a", "steps": [{"wait": "W"}, {"click": "K"}]},
                                 {"id": "b", "label": "B", "url": f"{app.url}/b", "click": ["K1", "K2"], "wait": "W"}]), encoding="utf-8")
    assert [s["id"] for s in run(env, "import", "--flow", flow, "--pages", pages)["imported"]] == ["a", "b"]
    older = [{"click": "K1"}, {"click": "K2"}, {"wait": "W"}]
    assert [j["steps"] for j in json.loads(Path(f"{calls}.jobs").read_text())] == [[{"wait": "W"}, {"click": "K"}], older]
    data = json.loads((flow / "flow.json").read_text(encoding="utf-8"))
    assert [s["source"]["steps"] for s in data["screens"]] == [[{"wait": "W"}, {"click": "K"}], older]
    data["screens"][0]["source"] = {"url": f"{app.url}/a", "width": 1440, "click": ["K1", "K2"], "wait": "W"}
    (flow / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    assert run(env, "refresh", "--flow", flow, "--id", "a")["refreshed"] == ["a"]
    assert json.loads(Path(f"{calls}.jobs").read_text())[0]["steps"] == older


FORM = ('<form><input name="cpf" id="cpf"><select id="p"><option value="">-</option><option value="S">Sim</option></select>'
        '<button type="button" onclick="m.textContent=cpf.value.length>=3?\'ok\':\'CPF invalid\'">Salvar</button></form><p id="a"></p><p id="m"></p>'
        '<script>p.onchange=()=>{a.textContent=p.selectedOptions[0].text==="Sim"?"Portability warning":""}</script>')


@needs_bin
def test_fill_and_select_reach_anysnap_in_order_and_refresh_repeats_them(snap: tuple[dict, Path], tmp_path: Path, app: App) -> None:
    env, calls = snap
    app.pages["/live"] = "<p>Live</p>"
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Fill")
    order = [{"select": {"selector": "#p", "value": "Sim"}}, {"fill": {"selector": "input[name=cpf]", "value": "123"}}, {"click": "Salvar"}]
    screen = run(env, "add-screen", "--flow", flow, "--id", "home", "--label", "Home", "--url", f"{app.url}/live",
                 "--select", "#p=Sim", "--fill", "input[name=cpf]=123", "--click", "Salvar")
    assert json.loads(Path(f"{calls}.jobs").read_text())[0]["steps"] == order
    assert screen["source"]["steps"] == order
    Path(f"{calls}.jobs").unlink()
    assert run(env, "refresh", "--flow", flow)["refreshed"] == ["home"]
    assert json.loads(Path(f"{calls}.jobs").read_text())[0]["steps"] == order


SLOW_SNAP = '''
import json, os, sys, time
from pathlib import Path
jobs = json.loads(Path(sys.argv[sys.argv.index("--batch") + 1]).read_text())
for n, j in enumerate(jobs):
    if n == 1:
        for _ in range(600):
            if Path(os.environ["SLOW_SNAP_GO"]).exists():
                break
            time.sleep(0.1)
        if os.environ.get("SLOW_SNAP_DIES"):
            sys.exit("the browser went away")
    shared = Path(j["cssDir"])
    (shared / f"{n}.css").write_text(f"h1{{margin:{n}px}}")
    Path(j["out"]).write_text(f'<html><head><link rel="stylesheet" href="../shared/{n}.css"></head><body><header><b>Acme</b></header><h1>{n}</h1></body></html>')
    print(json.dumps({"file": j["out"], "css": [str(shared / f"{n}.css")], "url": j["url"], "width": j["width"], "height": 900}), flush=True)
'''


def _import_held_after_the_first_page(env: dict, tmp_path: Path, **more: str) -> tuple[str, dict, subprocess.CompletedProcess]:
    """Import pages a, b and c into a new canvas with an AnySnap that reports a and then waits; once a is on the canvas, let it go
    on. Return the canvas id, the artboard a as it was then, and the finished command."""
    fake, go = tmp_path / "slowsnap.py", tmp_path / "go"
    fake.write_text(SLOW_SNAP, encoding="utf-8")
    pages = tmp_path / "pages.json"
    pages.write_text(json.dumps([{"id": i, "label": i.upper(), "url": f"http://127.0.0.1:9/{i}"} for i in "abc"]), encoding="utf-8")
    c = run(env, "open", "--title", "Live", "--chat", "chat-live", "--label", "l")["id"]
    p = subprocess.Popen([BIN, "flow-import", "--canvas", c, "--pages", str(pages)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8",
                         env={**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}", "SLOW_SNAP_GO": str(go), **more})
    try:
        for _ in range(300):
            arts = _api(env, "GET", f"/api/canvas/{c}")["artboards"]
            if any(a["state"] != "generating" for a in arts) or p.poll() is not None:
                break
            time.sleep(0.1)
        assert [(a["id"], a["state"]) for a in arts] == [("a", "active"), ("b", "generating"), ("c", "generating")] and p.poll() is None
        assert set(_api(env, "GET", f"/api/canvas/{c}/files")["files"]) >= {"screens/a.html", "shared/0.css"}
    finally:
        go.write_text("")
        out, err = p.communicate(timeout=60)
    return c, arts[0], subprocess.CompletedProcess(p.args, p.returncode, out, err)


@needs_bin
def test_an_imported_page_shows_before_the_next_ones_are_frozen_and_keeps_its_revision(env: dict, tmp_path: Path) -> None:
    c, first, r = _import_held_after_the_first_page(env, tmp_path)
    out = json.loads(r.stdout.splitlines()[-1])
    assert [e["id"] for e in out["imported"]] == ["a", "b", "c"] and out["failed"] == [], r.stderr
    assert out["extracted"]["parts"] == [{"file": "parts/header.html", "new": True, "screens": ["a", "b", "c"]}]
    arts = _api(env, "GET", f"/api/canvas/{c}")["artboards"]
    assert [a["id"] for a in arts] == ["a", "b", "c"] and arts[0]["rev"] == first["rev"]
    assert "<af-part" in base64.b64decode(_api(env, "GET", f"/api/canvas/{c}/files")["files"]["screens/a.html"]).decode()
    assert run(env, "changes", "--canvas", c, "--screen", "a")["changes"] == []


@needs_bin
def test_an_import_that_loses_anysnap_keeps_the_pages_already_shown(env: dict, tmp_path: Path) -> None:
    c, _, r = _import_held_after_the_first_page(env, tmp_path, SLOW_SNAP_DIES="1")
    out = json.loads(r.stdout.splitlines()[-1])
    assert [e["id"] for e in out["imported"]] == ["a"], r.stderr
    assert [f["id"] for f in out["failed"]] == ["b", "c"] and "the browser went away" in out["failed"][0]["error"]
    arts = _api(env, "GET", f"/api/canvas/{c}")["artboards"]
    assert [(a["id"], "the browser went away" in (a.get("error") or "")) for a in arts] == [("a", False), ("b", True), ("c", True)]
    assert _api(env, "POST", f"/api/canvas/{c}/artboards/b/delete", {})["id"] == "b"
    assert [a["id"] for a in _api(env, "GET", f"/api/canvas/{c}")["artboards"]] == ["a", "c"]


READY_SNAP = '''
import json, os, sys, time
from pathlib import Path
if os.environ.get("READY_SNAP_OLD") and "--as-ready" in sys.argv:
    sys.exit("TypeError [ERR_PARSE_ARGS_UNKNOWN_OPTION]: Unknown option '--as-ready'")
jobs = json.loads(Path(sys.argv[sys.argv.index("--batch") + 1]).read_text())
ready = "--as-ready" in sys.argv
for n in (2, 0) if ready else range(3):
    Path(jobs[n]["out"]).write_text(f"<body><h1>{n}</h1></body>")
    print(json.dumps({"file": jobs[n]["out"], "css": [], "url": jobs[n]["url"], "width": 1440, "height": 900, **({"index": n} if ready else {})}), flush=True)
    while ready and n == 2 and not Path(os.environ["READY_SNAP_GO"]).exists():
        time.sleep(0.1)
if ready:
    sys.exit("the browser went away")
'''


@needs_bin
def test_pages_that_get_ready_out_of_order_take_their_place_in_the_list(env: dict, tmp_path: Path) -> None:
    fake, go, pages = tmp_path / "readysnap.py", tmp_path / "go", tmp_path / "pages.json"
    fake.write_text(READY_SNAP, encoding="utf-8")
    pages.write_text(json.dumps([{"id": i, "label": i.upper(), "url": f"http://127.0.0.1:9/{i}"} for i in "abc"]), encoding="utf-8")
    env = {**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}", "READY_SNAP_GO": str(go)}
    c = run(env, "open", "--title", "Ready", "--chat", "chat-ready", "--label", "l")["id"]
    p = subprocess.Popen([BIN, "flow-import", "--canvas", c, "--pages", str(pages)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", env=env)
    shown = lambda: [(a["id"], a["state"]) for a in _api(env, "GET", f"/api/canvas/{c}")["artboards"]]
    try:
        for _ in range(300):
            if ("c", "active") in shown() or p.poll() is not None:
                break
            time.sleep(0.1)
        assert shown() == [("a", "generating"), ("b", "generating"), ("c", "active")]
    finally:
        go.write_text("")
        out, err = p.communicate(timeout=60)
    out = json.loads(out.splitlines()[-1])
    assert [e["id"] for e in out["imported"]] == ["a", "c"], err
    assert [f["id"] for f in out["failed"]] == ["b"] and "the browser went away" in out["failed"][0]["error"]
    files = _api(env, "GET", f"/api/canvas/{c}/files")["files"]
    assert [s["id"] for s in json.loads(base64.b64decode(files["flow.json"]))["screens"]] == ["a", "c"]
    assert "<h1>2</h1>" in base64.b64decode(files["screens/c.html"]).decode()
    assert [i for i, _ in shown()] == ["a", "b", "c"]


@needs_bin
def test_an_anysnap_that_does_not_know_as_ready_still_imports_every_page(env: dict, tmp_path: Path) -> None:
    fake, pages = tmp_path / "readysnap.py", tmp_path / "pages.json"
    fake.write_text(READY_SNAP, encoding="utf-8")
    pages.write_text(json.dumps([{"id": i, "label": i.upper(), "url": f"http://127.0.0.1:9/{i}"} for i in "abc"]), encoding="utf-8")
    env = {**env, "ANYFEEDBACK_ANYSNAP": f"{sys.executable} {fake}", "READY_SNAP_OLD": "1"}
    c = run(env, "open", "--title", "Old", "--chat", "chat-old", "--label", "l")["id"]
    out = run(env, "import", "--canvas", c, "--pages", pages)
    assert [e["id"] for e in out["imported"]] == ["a", "b", "c"] and out["failed"] == []


REAL_SNAP = os.environ.get("ANYFEEDBACK_ANYSNAP")


@needs_bin
@pytest.mark.skipif(not REAL_SNAP, reason="needs ANYFEEDBACK_ANYSNAP")
def test_a_screen_frozen_with_fill_and_select_is_frozen_again_in_the_same_state_by_refresh(env: dict, tmp_path: Path, app: App) -> None:
    app.pages["/form"] = FORM
    flow = tmp_path / "f"
    run(env, "init", "--flow", flow, "--title", "Real")
    run(env, "add-screen", "--flow", flow, "--id", "form", "--label", "Form", "--url", f"{app.url}/form",
        "--select", "#p=Sim", "--fill", "input[name=cpf]=123", "--click", "Salvar")
    html = (flow / "screens" / "form.html").read_text(encoding="utf-8")
    assert "Portability warning" in html and '<p id="m">ok</p>' in html
    (flow / "screens" / "form.html").write_text(html.replace("Portability warning", "stale"), encoding="utf-8")
    assert run(env, "refresh", "--flow", flow, "--id", "form")["refreshed"] == ["form"]
    assert "Portability warning" in (flow / "screens" / "form.html").read_text(encoding="utf-8")
