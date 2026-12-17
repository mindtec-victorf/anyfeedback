import json
import os
import shutil
import socket
import subprocess
import threading
import time
import urllib.error
import urllib.request
from contextlib import contextmanager
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

from conftest import free_port

FIXTURE = Path(__file__).resolve().parent / "fixtures" / "vite-app"
DEV = "http://127.0.0.1:5196"
BIN = os.environ.get("ANYFEEDBACK_BIN")

pytestmark = pytest.mark.skipif(not BIN, reason="refreezing is done by the Rust engine")
needs_vite = pytest.mark.skipif(not (FIXTURE / "node_modules").is_dir() or not shutil.which("npm"),
                                reason="the Vite fixture needs npm ci in tests/fixtures/vite-app")

OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def answers(url):
    try:
        OPENER.open(url, timeout=1).read()
        return True
    except urllib.error.HTTPError:
        return True
    except OSError:
        return False


def until(check, seconds, what):
    end = time.time() + seconds
    while time.time() < end:
        v = check()
        if v:
            return v
        time.sleep(0.25)
    raise AssertionError(f"timed out waiting for {what}")


@pytest.fixture
def server(anyfeedback_home, monkeypatch, request):
    until(lambda: not answers(DEV), 30, "the dev server of an earlier test to stop")
    marker = request.node.get_closest_marker("dev_idle")
    if marker:
        monkeypatch.setenv("ANYFEEDBACK_DEV_IDLE", str(marker.args[0]))
    port = free_port()
    monkeypatch.setenv("ANYFEEDBACK_PORT", str(port))
    env = dict(os.environ)
    proc = subprocess.Popen([BIN, "serve", "--port", str(port)], env=env)
    url = f"http://127.0.0.1:{port}"
    until(lambda: answers(url + "/api/health"), 15, "the engine to start")
    yield {"url": url, "env": env, "proc": proc}
    proc.kill()
    proc.wait()
    until(lambda: not answers(DEV), 30, "the dev server to stop with the engine")


def cli(server, *args):
    r = subprocess.run([BIN, *args], env=server["env"], capture_output=True, text=True, timeout=400)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


def call(server, method, path, body=None):
    req = urllib.request.Request(server["url"] + path, data=None if body is None else json.dumps(body).encode(), method=method,
                                 headers={"Content-Type": "application/json"})
    try:
        with OPENER.open(req, timeout=300) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"{}")


def art(server, canvas, aid):
    a = next(x for x in call(server, "GET", f"/api/canvas/{canvas}")[1]["artboards"] if x["id"] == aid)
    a["source"] = call(server, "GET", f"/api/artboards/{aid}/source")[1]["source"]
    return a


def html_of(server, aid):
    return OPENER.open(server["url"] + f"/a/{aid}", timeout=10).read().decode()


def drain(sock):
    try:
        while sock.recv(4096):
            pass
    except OSError:
        pass


@contextmanager
def watching(server, canvas):
    port = int(server["url"].rsplit(":", 1)[1])
    s = socket.create_connection(("127.0.0.1", port), timeout=600)
    s.sendall(f"GET /api/canvas/{canvas}/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n".encode())
    head = b""
    while b"\r\n\r\n" not in head:
        chunk = s.recv(4096)
        assert chunk, "the events stream closed before its headers"
        head += chunk
    assert head.startswith(b"HTTP/1.1 200"), head[:80]
    threading.Thread(target=drain, args=(s,), daemon=True).start()
    try:
        yield
    finally:
        s.shutdown(socket.SHUT_RDWR)
        s.close()


@contextmanager
def edited(path, old, new):
    text = path.read_text(encoding="utf-8")
    assert old in text
    path.write_text(text.replace(old, new), encoding="utf-8")
    try:
        yield
    finally:
        path.write_text(text, encoding="utf-8")


def bound_canvas(server, title):
    c = cli(server, "create-canvas", "--title", title, "--chat", "chat-refreeze")["id"]
    p = cli(server, "project", "--canvas", c, "--dir", str(FIXTURE), "--run", "dev")
    assert p["run"] == "dev" and p["owned"] is False
    return c


def freeze(server, c, label, path, *extra):
    return cli(server, "publish", "--canvas", c, "--label", label, "--url", DEV + path, "--width", "800", "--wait", ".scroller", *extra)


@needs_vite
def test_saving_a_file_refreezes_only_the_artboards_that_loaded_it(server):
    c = bound_canvas(server, "Golden rule")
    a, b = freeze(server, c, "A", "/a"), freeze(server, c, "B", "/b")
    assert cli(server, "project", "--canvas", c)["owned"] is True
    sa, sb = art(server, c, a["id"])["source"], art(server, c, b["id"])["source"]
    assert "/src/Menu.tsx" in sa["deps"] and "/src/PageA.tsx" in sa["deps"] and "/src/PageB.tsx" not in sa["deps"]
    assert "/src/PageB.tsx" in sb["deps"] and "/src/Menu.tsx" not in sb["deps"]
    assert any(d.startswith("/@fs/") and d.endswith("vite-shared/Shell.tsx") for d in sa["deps"])
    assert sa["url"] == DEV + "/a" and sa["at"] > 0 and sa["stale"] is None and sa["wait"] == ".scroller"
    with watching(server, c):
        with edited(FIXTURE / "src" / "Menu.tsx", "Abrir menu", "Abrir o menu agora"):
            until(lambda: art(server, c, a["id"])["rev"] == a["rev"] + 1, 120, "artboard A to be refrozen")
            time.sleep(3)
            nb = art(server, c, b["id"])
            assert nb["rev"] == b["rev"] and nb["source"]["at"] == sb["at"]
            assert "Abrir o menu agora" in html_of(server, a["id"])
            with edited(FIXTURE / "src" / "styles.css", "#f6f7f9", "#e9f0ff"):
                until(lambda: art(server, c, b["id"])["rev"] == b["rev"] + 1, 120, "artboard B to be refrozen by the shared CSS")
                until(lambda: art(server, c, a["id"])["rev"] == a["rev"] + 2, 120, "artboard A to be refrozen by the shared CSS")


@needs_vite
def test_a_global_file_refreezes_every_artboard_and_identical_html_is_not_republished(server):
    c = bound_canvas(server, "Globals")
    a, b = freeze(server, c, "A", "/a"), freeze(server, c, "B", "/b")
    at_a, at_b = art(server, c, a["id"])["source"]["at"], art(server, c, b["id"])["source"]["at"]
    only = cli(server, "refreeze", "--canvas", c, "--artboards", a["id"])
    assert [(x["id"], x["status"], x["rev"]) for x in only] == [(a["id"], "unchanged", a["rev"])]
    assert art(server, c, a["id"])["source"]["at"] > at_a and art(server, c, b["id"])["source"]["at"] == at_b
    at_a = art(server, c, a["id"])["source"]["at"]
    with watching(server, c):
        with edited(FIXTURE / "vite.config.ts", "plugins: [react()],", "plugins: [react()],\n  clearScreen: false,"):
            until(lambda: art(server, c, a["id"])["source"]["at"] > at_a and art(server, c, b["id"])["source"]["at"] > at_b, 180,
                  "both artboards to be refrozen by vite.config.ts")
    assert (art(server, c, a["id"])["rev"], art(server, c, b["id"])["rev"]) == (a["rev"], b["rev"])


@needs_vite
def test_an_approved_artboard_is_never_refrozen_and_turns_stale(server):
    c = bound_canvas(server, "Approved")
    a = freeze(server, c, "A", "/a")
    assert call(server, "POST", f"/api/artboards/{a['id']}/state", {"state": "approved"})[0] == 200
    with edited(FIXTURE / "src" / "Menu.tsx", "Abrir menu", "Menu novo"):
        out = cli(server, "refreeze", "--canvas", c)
    assert out[0]["status"] == "skipped" and "verify" in out[0]["reason"]
    now = art(server, c, a["id"])
    assert now["rev"] == a["rev"] and now["state"] == "approved" and now["source"]["stale"] > 0
    assert "Menu novo" not in html_of(server, a["id"])


@needs_vite
def test_publish_many_records_the_source_of_each_page(server, tmp_path):
    c = bound_canvas(server, "Many")
    freeze(server, c, "A", "/a")
    pages = tmp_path / "pages.json"
    page = {"label": "B", "url": DEV + "/b", "width": 800, "wait": ".scroller", "data": "keep", "scroll": {"selector": ".scroller", "to": 120}}
    pages.write_text(json.dumps([page]), encoding="utf-8")
    [b] = cli(server, "publish-many", "--canvas", c, "--pages", str(pages))
    s = art(server, c, b["id"])["source"]
    assert s["url"] == DEV + "/b" and s["data"] == "keep" and s["scroll"] == {"selector": ".scroller", "to": 120}
    assert s["wait"] == ".scroller" and s["at"] > 0 and s["stale"] is None
    assert "/src/PageB.tsx" in s["deps"] and "/src/PageA.tsx" not in s["deps"]


@needs_vite
def test_the_frozen_scroll_and_open_popover_come_back_on_the_canvas(server):
    from playwright.sync_api import sync_playwright
    c = bound_canvas(server, "Scroll")
    a = cli(server, "publish", "--canvas", c, "--label", "A", "--url", DEV + "/a?popover", "--width", "800",
            "--wait", "#menu:popover-open", "--scroll", "480", "--scroll-in", ".scroller")
    assert art(server, c, a["id"])["source"]["scroll"] == {"selector": ".scroller", "to": 480}
    html = html_of(server, a["id"])
    assert 'data-anysnap-popover="open"' in html and "data-anysnap-scroll=" in html and '<script src="/bridge.js"' in html
    with sync_playwright() as p:
        b = p.chromium.launch()
        page = b.new_page()
        page.goto(server["url"] + f"/a/{a['id']}")
        page.wait_for_load_state("load")
        assert page.evaluate("document.querySelector('.scroller').scrollTop") == 480
        assert page.evaluate("document.querySelector('#menu').matches(':popover-open')")
        b.close()


@needs_vite
@pytest.mark.dev_idle(3)
def test_the_dev_server_starts_on_demand_and_stops_when_nobody_looks(server):
    c = bound_canvas(server, "Idle")
    assert not answers(DEV)
    freeze(server, c, "A", "/a")
    assert answers(DEV) and cli(server, "project", "--canvas", c)["owned"] is True
    until(lambda: not answers(DEV), 40, "the idle dev server to stop")
    assert cli(server, "project", "--canvas", c)["owned"] is False
    with watching(server, c):
        until(lambda: answers(DEV), 90, "watching the canvas to start the dev server")


@needs_vite
def test_ending_the_engine_ends_the_dev_server(server):
    c = bound_canvas(server, "End")
    freeze(server, c, "A", "/a")
    assert answers(DEV)
    server["proc"].kill()
    server["proc"].wait()
    until(lambda: not answers(DEV), 30, "the dev server to end with the engine")


def test_the_project_runs_only_a_package_script_and_only_from_this_computer(server, tmp_path):
    proj = tmp_path / "proj"
    proj.mkdir()
    (proj / "package.json").write_text(json.dumps({"scripts": {"dev": "node -e 0"}}), encoding="utf-8")
    c = cli(server, "create-canvas", "--title", "Guard", "--chat", "chat-guard")["id"]
    for run in ("node -e 0", "build", "dev;calc"):
        assert call(server, "POST", f"/api/canvas/{c}/project", {"dir": str(proj), "run": run})[0] == 400, run
    assert call(server, "POST", f"/api/canvas/{c}/project", {"dir": "relative/dir", "run": "dev"})[0] == 400
    assert call(server, "POST", f"/api/canvas/{c}/project", {"dir": str(proj), "run": "dev"})[0] == 200
    on = call(server, "POST", "/api/lan", {"on": True})[1]
    lan = f"http://127.0.0.1:{on['port']}"
    cookie = "afk=" + on["url"].split("k=")[1]

    def from_lan(path, body):
        req = urllib.request.Request(lan + path, data=json.dumps(body).encode(), method="POST",
                                     headers={"Content-Type": "application/json", "Cookie": cookie})
        try:
            with OPENER.open(req, timeout=10) as r:
                return r.status
        except urllib.error.HTTPError as e:
            return e.code

    assert from_lan(f"/api/canvas/{c}/project", {"dir": str(proj), "run": "dev"}) == 403
    assert from_lan(f"/api/canvas/{c}/refreeze", {}) == 403
    assert from_lan(f"/api/canvas/{c}/up", {"url": "http://127.0.0.1:1/"}) == 403
    page = {"label": "P", "html": "<p>x</p>", "width": 300, "height": 200}
    assert from_lan(f"/api/canvas/{c}/artboards", {**page, "source": {"url": "http://127.0.0.1:1/"}}) == 403
    assert from_lan(f"/api/canvas/{c}/artboards", page) == 200
    aid = call(server, "GET", f"/api/canvas/{c}")[1]["artboards"][0]["id"]
    assert from_lan(f"/api/artboards/{aid}/source", {"url": "http://127.0.0.1:1/"}) == 403
    call(server, "POST", "/api/lan", {"on": False})


def test_a_page_served_as_one_bundle_refreezes_only_when_asked(server, tmp_path):
    proj = tmp_path / "bundled"
    (proj / "src").mkdir(parents=True)
    (proj / "dist").mkdir()
    (proj / "package.json").write_text(json.dumps({"scripts": {"dev": "node -e 0"}}), encoding="utf-8")
    (proj / "dist" / "index.html").write_text("<!doctype html><body><h1 id=t>x</h1><script src=/bundle.js></script></body>", encoding="utf-8")

    def build(word):
        (proj / "src" / "app.js").write_text(f"document.getElementById('t').textContent = '{word}'", encoding="utf-8")
        shutil.copy(proj / "src" / "app.js", proj / "dist" / "bundle.js")

    build("first build")
    quiet = type("Quiet", (SimpleHTTPRequestHandler,), {"log_message": lambda *a: None})
    site = ThreadingHTTPServer(("127.0.0.1", 0), partial(quiet, directory=str(proj / "dist")))
    threading.Thread(target=site.serve_forever, daemon=True).start()
    try:
        url = f"http://127.0.0.1:{site.server_address[1]}/index.html"
        c = cli(server, "create-canvas", "--title", "Bundle", "--chat", "chat-bundle")["id"]
        cli(server, "project", "--canvas", c, "--dir", str(proj), "--run", "dev")
        a = cli(server, "publish", "--canvas", c, "--label", "Bundle", "--url", url, "--width", "500")
        assert "/bundle.js" in art(server, c, a["id"])["source"]["deps"]
        with watching(server, c):
            time.sleep(2)
            build("second build")
            time.sleep(5)
            assert art(server, c, a["id"])["rev"] == a["rev"]
        out = cli(server, "refreeze", "--canvas", c, "--artboards", a["id"])
        assert [(x["status"], x["rev"]) for x in out] == [("published", a["rev"] + 1)]
        assert "second build" in html_of(server, a["id"])
    finally:
        site.shutdown()
        site.server_close()
