import json
import os
import subprocess
import sys
import time
import urllib.request

import pytest

from conftest import live, open_canvas
from test_cli import CMD, cli, flow_files

PAGE = ('<!doctype html><html><head><title>t</title></head><body>\n<div id="app"><header><a href="/">Home</a><a href="/b">Blog</a></header>\n'
        '<main><section class="card"><h2>Orders</h2><p>None yet</p></section>'
        '<section class="card"><h2>Address</h2><p>Rua A, 1</p><button>Edit</button></section></main></div>\n</body></html>')
TEXT = "#app > main:nth-of-type(1) > section:nth-of-type(2) > p:nth-of-type(1)"
CARD = "#app > main:nth-of-type(1) > section:nth-of-type(2)"


def _get(home, path):
    port = json.loads((home / "server.json").read_text())["port"]
    return json.loads(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"http://127.0.0.1:{port}{path}", timeout=10).read())


def _published(env, tmp_path):
    page = tmp_path / "page.html"
    page.write_text(PAGE, encoding="utf-8")
    c = cli(env, "create-canvas", "--title", "Edit", "--chat", "node-chat")["id"]
    a = cli(env, "publish", "--canvas", c, "--label", "Account", "--file", str(page), "--width", "800", "--height", "600")["id"]
    return c, a


def test_outline_get_node_and_patch_change_only_the_element_on_a_published_artboard(env, anyfeedback_home, tmp_path):
    c, a = _published(env, tmp_path)
    out = cli(env, "outline", "--canvas", c, "--artboard", a)
    assert f'{CARD} section "Address"' in out["outline"] and len(out["outline"]) <= 2048
    node = cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", TEXT)
    assert (node["html"], node["matches"]) == ("<p>Rua A, 1</p>", 1)
    before = cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", "html")["html"]
    rev = next(x["rev"] for x in _get(anyfeedback_home, f"/api/canvas/{c}")["artboards"] if x["id"] == a)
    r = cli(env, "patch", "--canvas", c, "--artboard", a, "--selector", TEXT, "--text", "Rua B, 2")
    assert (r["file"], r["matches"], r["bytes_before"], r["bytes_after"]) == (None, 1, 15, 15)
    after = cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", "html")["html"]
    assert after == before.replace("<p>Rua A, 1</p>", "<p>Rua B, 2</p>")
    assert next(x["rev"] for x in _get(anyfeedback_home, f"/api/canvas/{c}")["artboards"] if x["id"] == a) == rev + 1
    cli(env, "patch", "--canvas", c, "--artboard", a, "--selector", CARD, "--attr", "data-tone=warm")
    assert cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", CARD)["html"].startswith('<section class="card" data-tone="warm">')


def test_patch_on_a_flow_screen_writes_only_that_element_and_a_part_element_into_its_part(env, anyfeedback_home, tmp_path):
    root = tmp_path / "flow"
    (root / "screens").mkdir(parents=True)
    (root / "parts").mkdir()
    screen = '<body><af-part src="parts/nav.html"></af-part>\n<main id="m"><h1>Hello</h1><p class="lead">Old lead</p></main></body>'
    part = '<nav id="nav"><a href="/">Menu</a><a href="/x">Other</a></nav>\n'
    (root / "screens" / "s1.html").write_text(screen, encoding="utf-8", newline="\n")
    (root / "parts" / "nav.html").write_text(part, encoding="utf-8", newline="\n")
    (root / "flow.json").write_text(json.dumps({"version": 1, "title": "F", "screens": [{"id": "s1", "label": "One", "file": "screens/s1.html", "width": 800, "height": 600}]}), encoding="utf-8")
    c = cli(env, "open", "--flow", str(root), "--chat", "node-flow")["id"]
    out = cli(env, "outline", "--canvas", c, "--artboard", "s1")["outline"]
    assert "#nav nav" in out and "#m main" in out
    r = cli(env, "patch", "--canvas", c, "--artboard", "s1", "--selector", "#m > p:nth-of-type(1)", "--html", '<p class="lead">New lead</p>')
    assert r["file"] == "screens/s1.html"
    assert flow_files(anyfeedback_home, c)["screens/s1.html"] == screen.replace("Old lead", "New lead")
    r = cli(env, "patch", "--canvas", c, "--artboard", "s1", "--selector", "#nav > a:nth-of-type(1)", "--text", "Start")
    assert r["file"] == "parts/nav.html"
    assert flow_files(anyfeedback_home, c)["parts/nav.html"] == part.replace(">Menu<", ">Start<")
    assert flow_files(anyfeedback_home, c)["screens/s1.html"] == screen.replace("Old lead", "New lead")


def test_mcp_answers_outline_get_node_and_patch_like_the_cli(env, tmp_path):
    c, a = _published(env, tmp_path)
    calls = [("outline", {"canvas": c, "artboard": a}), ("get_node", {"canvas": c, "artboard": a, "selector": TEXT}),
             ("patch", {"canvas": c, "artboard": a, "selector": TEXT, "text": "Via MCP"}), ("get_node", {"canvas": c, "artboard": a, "selector": TEXT})]
    lines = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}]
    lines += [{"jsonrpc": "2.0", "id": i + 2, "method": "tools/call", "params": {"name": n, "arguments": args}} for i, (n, args) in enumerate(calls)]
    r = subprocess.run([*CMD, "mcp"], env=env, input="\n".join(json.dumps(x) for x in lines) + "\n", capture_output=True, text=True, encoding="utf-8", timeout=60)
    got = {x["id"]: json.loads(x["result"]["content"][0]["text"]) for x in map(json.loads, r.stdout.splitlines()) if x["id"] > 1}
    assert got[2] == cli(env, "outline", "--canvas", c, "--artboard", a)
    assert got[3]["html"] == "<p>Rua A, 1</p>" and got[4]["matches"] == 1
    assert got[5] == cli(env, "get-node", "--canvas", c, "--artboard", a, "--selector", TEXT) and got[5]["html"] == "<p>Via MCP</p>"


def test_get_node_with_styles_reads_the_computed_style_from_chrome(env, tmp_path):
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        env["ANYFEEDBACK_CHROME"] = p.chromium.executable_path
    if sys.platform.startswith("linux"):
        wrap = tmp_path / "chrome.sh"
        wrap.write_text(f'#!/bin/sh\nexec "{env["ANYFEEDBACK_CHROME"]}" --no-sandbox "$@"\n')
        wrap.chmod(0o755)
        env["ANYFEEDBACK_CHROME"] = str(wrap)
    c, a = _published(env, tmp_path)
    cli(env, "patch", "--canvas", c, "--artboard", a, "--selector", CARD, "--attr", "style=display:flex;gap:12px;color:rgb(200, 0, 0)")
    r = subprocess.run([*CMD, "get-node", "--canvas", c, "--artboard", a, "--selector", CARD, "--styles"],
                       env=env, capture_output=True, text=True, encoding="utf-8", timeout=150)
    assert r.returncode == 0, r.stderr
    node = json.loads(r.stdout)
    assert node["styles"]["display"] == "flex" and node["styles"]["gap"] == "12px" and node["styles"]["color"] == "rgb(200, 0, 0)"
    assert len(node["styles"]["box"].split()) == 4


def test_pin_on_text_then_outline_and_patch_on_its_container_updates_the_canvas(env, anyfeedback_home, tmp_path):
    from playwright.sync_api import expect, sync_playwright
    c, a = _published(env, tmp_path)
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    with sync_playwright() as p:
        b = p.chromium.launch()
        page = b.new_page(viewport={"width": 1600, "height": 900})
        page.goto(f"http://127.0.0.1:{port}/c/{c}")
        view = page.frame_locator(f'iframe[data-artboard="{a}"]')
        live(page, a)
        view.locator("p", has_text="Rua A, 1").wait_for()
        page.wait_for_timeout(800)
        page.keyboard.press("KeyC")
        view.locator("p", has_text="Rua A, 1").click()
        box = page.locator(".composer textarea")
        box.wait_for()
        box.fill("Make this whole card stand out")
        box.press("Control+Enter")
        t0, items = time.time(), []
        while not items and time.time() - t0 < 5:
            items = _get(anyfeedback_home, "/api/inbox?chat=node-chat")
            time.sleep(0.1)
        anchor = items[0]["anchor"]
        assert anchor["selector"] == TEXT and anchor["trail"][0]["selector"] == CARD
        assert f"{CARD} section" in cli(env, "outline", "--canvas", c, "--artboard", a)["outline"]
        cli(env, "patch", "--canvas", c, "--artboard", a, "--selector", anchor["trail"][0]["selector"], "--attr", "style=outline:4px solid rgb(255, 0, 0)")
        expect(view.locator("section.card").nth(1)).to_have_attribute("style", "outline:4px solid rgb(255, 0, 0)", timeout=8000)
        page.screenshot(path=str(tmp_path / "patched.png"))
        b.close()


def test_delete_on_an_artboard_of_a_flow_removes_it_from_the_app_after_the_undo_window(env, anyfeedback_home, tmp_path):
    from playwright.sync_api import expect, sync_playwright
    if not os.environ.get("ANYFEEDBACK_BIN"):
        pytest.skip("flows kept in the app are in the Rust engine")
    (tmp_path / "p.html").write_text(PAGE, encoding="utf-8")
    c = cli(env, "open", "--title", "Orders", "--chat", "designer", "--label", "orders")["id"]
    a, b = (cli(env, "publish", "--canvas", c, "--label", n, "--file", str(tmp_path / "p.html"))["id"] for n in ("List", "Detail"))
    port = json.loads((anyfeedback_home / "server.json").read_text())["port"]
    shots = os.environ.get("ANYFEEDBACK_E2E_SHOTS")
    with sync_playwright() as p:
        chrome = p.chromium.launch()
        page = chrome.new_page(viewport={"width": 1600, "height": 900})
        open_canvas(page, f"http://127.0.0.1:{port}/c/{c}")
        page.locator(f'.ab[data-id="{a}"] .ab-lab b').hover()
        page.locator(f'.ab[data-id="{a}"] .vd .vmore').click()
        delete = page.locator('.ctx [data-act="delete"]')
        delete.hover()
        if shots:
            page.wait_for_timeout(800)
            page.screenshot(path=os.path.join(shots, "flow-delete.png"))
        delete.click()
        expect(page.locator(f'.ab[data-id="{a}"]')).to_have_count(0)
        expect(page.locator(f'.ab[data-id="{b}"]')).to_have_count(1)
        if shots:
            page.screenshot(path=os.path.join(shots, "flow-delete-undo.png"))
        page.wait_for_timeout(5800)
        chrome.close()
    assert [x["id"] for x in _get(anyfeedback_home, f"/api/canvas/{c}")["artboards"]] == [b]
