import json
import os
import signal
import socket
import subprocess
import sys
import urllib.request
from pathlib import Path

import pytest

CLI = Path(__file__).resolve().parents[1] / "scripts" / "anyflow.py"
ENGINE = os.environ.get("ANYFEEDBACK_CLI") or str(Path(__file__).resolve().parents[2] / "anyfeedback" / "scripts" / "anyfeedback.py")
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


def run(env, *args, ok=True):
    r = subprocess.run([sys.executable, str(CLI), *map(str, args)], check=False, env=env, capture_output=True, text=True, encoding="utf-8", timeout=60)
    out = json.loads(r.stdout.strip().splitlines()[-1])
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
    assert run(env, "check", "--flow", flow) == {"ok": True, "screens": 4, "edges": 2}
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
    assert json.loads((flow / "flow.json").read_text(encoding="utf-8"))["screens"][1]["chosen"] == "new-b"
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


def test_refresh_freezes_again_the_screens_taken_from_a_url(env: dict, tmp_path: Path) -> None:
    page = tmp_path / "live.html"
    page.write_text("<p>Old text</p>", encoding="utf-8")
    flow = tmp_path / "flow"
    run(env, "init", "--flow", flow, "--title", "Live")
    screen = run(env, "add-screen", "--flow", flow, "--id", "home", "--label", "Home", "--url", page.as_uri(), "--width", 800)
    assert screen["source"] == {"url": page.as_uri(), "width": 800}
    page.write_text("<p>New text</p>", encoding="utf-8")
    out = run(env, "refresh", "--flow", flow)
    assert out == {"refreshed": ["home"], "failed": []}
    html = (flow / "screens" / "home.html").read_text(encoding="utf-8")
    assert "New text" in html and "Old text" not in html
    assert not list((flow / "screens").glob("*.refresh.html"))
    run(env, "check", "--flow", flow)
    assert "taken from a URL" in run(env, "refresh", "--flow", flow, "--id", "nope", ok=False)["error"]
