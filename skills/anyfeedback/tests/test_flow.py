import json
import time
from pathlib import Path

import pytest
from playwright.sync_api import expect

from conftest import api, click_still, live, open_canvas, pan_to, until
import flow
import shot
from test_canvas_e2e import _board_pixels

PAGE = '<body style="margin:0"><a class="go" href="#" style="display:block;margin:40px;width:120px">Next</a></body>'


@pytest.fixture
def flow_dir(tmp_path: Path) -> Path:
    """Return a new flow folder beside the server home of `anyfeedback_home`, never holding it."""
    d = tmp_path / "flow"
    d.mkdir()
    return d


def write_flow(root, data=None, pages=None):
    (root / "screens").mkdir(parents=True, exist_ok=True)
    (root / "variants").mkdir(exist_ok=True)
    for rel, html in (pages or {"screens/list.html": PAGE, "screens/new.html": PAGE, "variants/new-b.html": PAGE}).items():
        (root / rel).write_text(html, encoding="utf-8")
    data = data or {
        "version": 1, "title": "Import",
        "screens": [
            {"id": "list", "label": "List", "file": "screens/list.html", "width": 1440, "height": 900},
            {"id": "new", "label": "New", "file": "screens/new.html", "width": 1440, "height": 900,
             "variants": [{"id": "new-b", "label": "Upload first", "file": "variants/new-b.html"}], "chosen": "new-b"},
        ],
        "edges": [{"id": "list-new", "from": "list", "to": "new", "label": "Clicked New", "logic": "managers only", "from_selector": "a.go"}],
    }
    (root / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    return data


def chosen_once(root: Path, expected: str, timeout: float = 10) -> str:
    """Read the chosen version of the second screen from flow.json until it is the expected one.

    A PermissionError raised by a read before the deadline is retried; one raised at or after the deadline propagates.

    :param root: flow folder that holds flow.json.
    :param expected: version that ends the wait.
    :param timeout: seconds to keep reading.
    :return: the expected version, or the one read after the deadline.
    """
    end = time.time() + timeout
    while True:
        late = time.time() >= end
        try:
            chosen = json.loads((root / "flow.json").read_text(encoding="utf-8"))["screens"][1]["chosen"]
            if chosen == expected or late:
                return chosen
        except PermissionError:
            if late:
                raise
        time.sleep(0.05)


def test_load_reads_screens_variants_and_edges(tmp_path):
    write_flow(tmp_path)
    f = flow.load(tmp_path)
    assert f["title"] == "Import"
    assert [(s["id"], s["group"], s["state"]) for s in f["screens"]] == [("list", None, "active"), ("new", None, "archived"), ("new-b", "new", "chosen")]
    assert f["screens"][2]["width"] == 1440
    assert f["edges"] == [{"id": "list-new", "from": "list", "to": "new", "label": "Clicked New", "logic": "managers only", "from_selector": "a.go", "color": None}]
    assert f["files"]["new-b"] == (tmp_path / "variants" / "new-b.html").resolve()


@pytest.mark.parametrize("bad", ["../outside.html", "/etc/passwd", "C:/Windows/win.ini", "screens/../../x.html"])
def test_load_refuses_files_outside_the_folder(tmp_path, bad):
    data = write_flow(tmp_path)
    data["screens"][0]["file"] = bad
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ValueError, match="outside"):
        flow.load(tmp_path)


@pytest.mark.parametrize("change, message", [
    (lambda d: d["screens"].append(dict(d["screens"][0])), "duplicate"),
    (lambda d: d["screens"][0].update(id="Bad Id"), "id"),
    (lambda d: d["edges"][0].update(to="ghost"), "ghost"),
    (lambda d: d.update(version=2), "version"),
    (lambda d: d["screens"][1].update(chosen="nope"), "chosen"),
])
def test_load_rejects_invalid_flows(tmp_path, change, message):
    data = write_flow(tmp_path)
    change(data)
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ValueError, match=message):
        flow.load(tmp_path)


def test_load_rejects_broken_json_and_missing_files(tmp_path):
    write_flow(tmp_path)
    (tmp_path / "flow.json").write_text('{"version": 1, "screens": [', encoding="utf-8")
    with pytest.raises(ValueError):
        flow.load(tmp_path)
    write_flow(tmp_path)
    (tmp_path / "screens" / "list.html").unlink()
    with pytest.raises(ValueError, match="list.html"):
        flow.load(tmp_path)


def test_open_flow_reuses_the_canvas_of_the_same_folder(base, flow_dir):
    write_flow(flow_dir)
    a = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1", "chat_label": "x"})
    b = api(base, "POST", "/api/flows", {"dir": str(flow_dir / "." ), "chat_id": "c1", "chat_label": "x"})
    assert a["id"] == b["id"] and a["title"] == "Import"


def test_flow_canvas_lists_screens_edges_and_serves_html(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    data = api(base, "GET", f"/api/canvas/{c}")
    assert [a["id"] for a in data["artboards"]] == ["list", "new", "new-b"]
    assert data["artboards"][2]["src"] == f"/f/{c}/variants/new-b.html" and data["artboards"][2]["group"] == "new"
    assert data["edges"][0]["from_selector"] == "a.go" and data["flow_error"] == ""
    import urllib.request
    with urllib.request.urlopen(f"{base}/f/{c}/screens/list.html", timeout=5) as r:
        body = r.read().decode()
        assert "Next" in body and 'data-artboard="list"' in body
        assert "sandbox allow-scripts" in r.headers["Content-Security-Policy"]


def test_unknown_or_hostile_screen_is_404(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    import urllib.error
    import urllib.request
    (flow_dir.parent / "secret.txt").write_text("secret", encoding="utf-8")
    for path in [f"/f/{c}/ghost", f"/f/{c}/screens/ghost.html", f"/f/{c}/..%2Fsecret.txt", f"/f/{c}/screens/..%2F..%2Fsecret.txt", f"/f/{c}/%2E%2E/secret.txt"]:
        with pytest.raises(urllib.error.HTTPError) as e:
            urllib.request.urlopen(base + path, timeout=5)
        assert e.value.code == 404


def test_invalid_flow_json_keeps_the_last_valid_state_and_reports_the_error(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "GET", f"/api/canvas/{c}")
    (flow_dir / "flow.json").write_text('{"version": 1, "screens": [', encoding="utf-8")
    data = api(base, "GET", f"/api/canvas/{c}")
    assert [a["id"] for a in data["artboards"]] == ["list", "new", "new-b"]
    assert data["flow_error"]


def test_comment_on_a_deleted_screen_stays_in_the_inbox(base, flow_dir):
    data = write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": "list", "anchor": {"selector": "a.go"}, "text": "bigger", "author": "v"})
    data["screens"].pop(0)
    data["edges"] = []
    (flow_dir / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    canvas = api(base, "GET", f"/api/canvas/{c}")
    assert "list" not in [a["id"] for a in canvas["artboards"]]
    assert [x["text"] for x in canvas["comments"]] == ["bigger"]
    assert [x["text"] for x in api(base, "GET", "/api/inbox?chat=c1")] == ["bigger"]


def test_changing_a_screen_file_raises_its_rev(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    rev0 = api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["rev"]
    time.sleep(0.05)
    (flow_dir / "screens" / "list.html").write_text(PAGE + "<p>v2</p>", encoding="utf-8")
    assert api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["rev"] > rev0


def test_signature_changes_when_any_file_changes(tmp_path):
    write_flow(tmp_path)
    s0 = flow.signature(tmp_path)
    time.sleep(0.05)
    (tmp_path / "variants" / "new-b.html").write_text(PAGE + "<p>v2</p>", encoding="utf-8")
    assert flow.signature(tmp_path) != s0


@pytest.fixture(scope="module")
def browser():
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


def test_flow_canvas_draws_edges_from_the_element_and_follows_disk_changes(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.wait_for_function("document.querySelector('.ac-edge-dot') && +document.querySelector('.ac-edge-dot').getAttribute('cx') < 1440")
    cx, cy = page.evaluate("[+document.querySelector('.ac-edge-dot').getAttribute('cx'), +document.querySelector('.ac-edge-dot').getAttribute('cy')]")
    assert 150 <= cx <= 170 and 40 + 40 <= cy <= 40 + 80
    assert page.locator('.ab[data-id="new"]').count() == 0
    assert page.locator('.ab[data-id="new-b"] .ft-nav span').text_content() == "2 of 2"
    assert page.locator('.ab[data-id="list"] .rev').text_content() == ""
    live(page, "list")
    (flow_dir / "screens" / "list.html").write_text(PAGE + '<p id="v2">second version</p>', encoding="utf-8")
    page.frame_locator('iframe[data-artboard="list"]').locator("#v2").wait_for(timeout=10000)
    (flow_dir / "flow.json").write_text("{broken", encoding="utf-8")
    page.wait_for_function("document.getElementById('status-text').textContent.includes('⚠')", timeout=10000)
    assert page.locator('.ab[data-id="list"]').count() == 1
    page.close()


def test_load_reads_positions(tmp_path):
    data = write_flow(tmp_path)
    data["screens"][0].update(x=100, y=-40)
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    f = flow.load(tmp_path)
    assert (f["screens"][0]["x"], f["screens"][0]["y"]) == (100, -40)
    assert (f["screens"][1]["x"], f["screens"][1]["y"]) == (None, None)


def test_moving_a_flow_screen_writes_x_and_y_to_flow_json(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "new-b", "x": 3000, "y": 1200})
    data = json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))
    assert data["screens"][1]["variants"][0]["x"] == 3000 and data["screens"][1]["variants"][0]["y"] == 1200
    assert data["edges"][0]["logic"] == "managers only"
    art = [a for a in api(base, "GET", f"/api/canvas/{c}")["artboards"] if a["id"] == "new-b"][0]
    assert (art["x"], art["y"]) == (3000, 1200)


def test_moving_a_published_artboard_is_kept(base):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "c1"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": "<p/>", "x": 10, "y": 20})["id"]
    assert [(x["x"], x["y"]) for x in api(base, "GET", f"/api/canvas/{c}")["artboards"]] == [(10, 20)]
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": a, "x": -500, "y": 900})
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": "<p>v2</p>", "artboard_id": a})
    assert [(x["x"], x["y"]) for x in api(base, "GET", f"/api/canvas/{c}")["artboards"]] == [(-500, 900)]


def test_moving_an_unknown_screen_is_404(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    import urllib.error
    with pytest.raises(urllib.error.HTTPError) as e:
        api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "ghost", "x": 1, "y": 1})
    assert e.value.code == 404


def test_flow_folder_serves_shared_assets_and_reloads_screens_when_they_change(base, flow_dir):
    page = '<html><head><link rel="stylesheet" href="../shared/app.css"></head><body><a class="go">Next</a></body></html>'
    write_flow(flow_dir, pages={"screens/list.html": page, "screens/new.html": page, "variants/new-b.html": page})
    (flow_dir / "shared").mkdir()
    (flow_dir / "shared" / "app.css").write_text(".go{color:red}", encoding="utf-8")
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    import urllib.request
    with urllib.request.urlopen(f"{base}/f/{c}/shared/app.css", timeout=5) as r:
        assert r.read() == b".go{color:red}" and r.headers["Content-Type"].startswith("text/css")
    revs0 = [a["rev"] for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]]
    s0 = flow.signature(flow_dir)
    time.sleep(0.05)
    (flow_dir / "shared" / "app.css").write_text(".go{color:blue}", encoding="utf-8")
    assert flow.signature(flow_dir) != s0
    revs1 = [a["rev"] for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]]
    assert all(b > a for a, b in zip(revs0, revs1))


def test_an_svg_of_the_flow_folder_is_served_without_scripts(base, flow_dir):
    """Serve an SVG of shared/assets/ as image/svg+xml under a plain sandbox CSP, and a stylesheet with scripts allowed."""
    write_flow(flow_dir)
    (flow_dir / "shared" / "assets").mkdir(parents=True)
    (flow_dir / "shared" / "assets" / "logo.svg").write_text('<svg xmlns="http://www.w3.org/2000/svg"/>', encoding="utf-8")
    (flow_dir / "shared" / "app.css").write_text("a{}", encoding="utf-8")
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    import urllib.request
    with urllib.request.urlopen(f"{base}/f/{c}/shared/assets/logo.svg", timeout=5) as r:
        assert r.headers["Content-Type"] == "image/svg+xml" and r.headers["Content-Security-Policy"] == "sandbox"
    with urllib.request.urlopen(f"{base}/f/{c}/shared/app.css", timeout=5) as r:
        assert r.headers["Content-Security-Policy"] == "sandbox allow-scripts"


@pytest.mark.parametrize("name", ["f.woff2", "f.woff", "f.ttf", "f.otf"])
def test_the_sandboxed_screens_may_read_the_fonts_of_the_flow_folder_and_nothing_else(base: str, flow_dir: Path, name: str) -> None:
    """A font of any format answers with Access-Control-Allow-Origin, a 304 included; a picture, a stylesheet, a screen and the API do not."""
    import urllib.error
    import urllib.request
    write_flow(flow_dir)
    (flow_dir / "shared" / "assets").mkdir(parents=True)
    for n in (name, "dot.png", "app.css"):
        (flow_dir / "shared" / "assets" / n).write_bytes(b"x")
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    font = f"{base}/f/{c}/shared/assets/{name}"
    with urllib.request.urlopen(font, timeout=5) as r:
        assert r.headers["Access-Control-Allow-Origin"] == "*"
        tag = r.headers["ETag"]
    with pytest.raises(urllib.error.HTTPError) as seen:
        urllib.request.urlopen(urllib.request.Request(font, headers={"If-None-Match": tag}), timeout=5)
    assert seen.value.code == 304 and seen.value.headers["Access-Control-Allow-Origin"] == "*"
    for path in (f"/f/{c}/shared/assets/dot.png", f"/f/{c}/shared/assets/app.css", f"/f/{c}/screens/list.html", f"/api/canvas/{c}"):
        with urllib.request.urlopen(base + path, timeout=5) as r:
            assert r.headers["Access-Control-Allow-Origin"] is None, path


def _picture_of(page: "playwright.sync_api.Page", a: str) -> list[list[int]]:
    """Wait until artboard `a` shows its still with no page loaded and return the board pixels along the row of its link.

    Args:
        page: Playwright page showing the canvas.
        a: artboard id.

    Returns:
        list[list[int]]: RGB of 13 points from x 40 to 160 page px at y 50 page px, scaled into the frame on screen.
    """
    expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=30000)
    expect(page.locator(f'iframe[data-artboard="{a}"]')).to_have_count(0, timeout=8000)
    page.wait_for_timeout(300)
    box = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    k = box["width"] / 1440
    return _board_pixels(page, [(box["x"] + x * k, box["y"] + 50 * k) for x in range(40, 170, 10)], world=True)


def test_hiding_archived_screens_keeps_the_chosen_variant_and_its_edges(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    pan_to(page, "new-b")
    page.locator('.ab[data-id="new-b"] .frame').hover()
    page.locator('.ab[data-id="new-b"] .ve').click()
    page.locator('.ab[data-id="new"]').wait_for()
    pictures = bool(shot.browser())
    if pictures:
        page.mouse.move(1590, 890)
        page.reload()
        page.locator('.ab[data-id="new"]').wait_for()
    before = _picture_of(page, "new") if pictures else None
    page.click("#t-arch")
    page.locator('.ab[data-id="new"]').wait_for(state="detached")
    assert page.locator('.ab[data-id="new-b"]').count() == 1 and page.locator(".ac-edge-dot").count() == 1
    page.reload()
    page.locator('.ab[data-id="new-b"]').wait_for()
    assert page.locator('.ab[data-id="new"]').count() == 0 and page.get_attribute("#t-arch", "aria-pressed") == "true"
    page.click("#t-arch")
    page.locator('.ab[data-id="new"]').wait_for()
    if pictures:
        after = _picture_of(page, "new")
        assert any(p[2] - p[0] > 20 for p in before), f"the still of the archived screen shows no link: {before}"
        assert max(abs(u - v) for p, q in zip(before, after) for u, v in zip(p, q)) < 40, f"{before} != {after}"
    live(page, "new")
    page.frame_locator('iframe[data-artboard="new"]').locator("a.go").wait_for(timeout=8000)
    page.close()


def test_choose_sets_the_chosen_version_and_keeps_the_rest(tmp_path):
    data = write_flow(tmp_path)
    flow.choose(tmp_path, "new")
    after = json.loads((tmp_path / "flow.json").read_text(encoding="utf-8"))
    assert after["screens"][1]["chosen"] == "new" and after["edges"] == data["edges"]
    assert [s["state"] for s in flow.load(tmp_path)["screens"]] == ["active", "chosen", "archived"]
    with pytest.raises(KeyError):
        flow.choose(tmp_path, "list")
    with pytest.raises(KeyError):
        flow.choose(tmp_path, "nope")


def test_choose_through_the_api(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/choose", {"artboard_id": "new"})
    states = {a["id"]: a["state"] for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]}
    assert states == {"list": "active", "new": "chosen", "new-b": "archived"}
    with pytest.raises(Exception, match="404"):
        api(base, "POST", f"/api/canvas/{c}/choose", {"artboard_id": "list"})


def test_choose_button_on_an_archived_version(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    pan_to(page, "new-b")
    page.locator('.ab[data-id="new-b"]').hover()
    assert not page.locator('.ab[data-id="new-b"] .pick').is_visible()
    page.locator('.ab-pile [data-id="new"]').dispatch_event("click")
    live(page, "new")
    page.frame_locator('iframe[data-artboard="new"]').locator("a.go").wait_for()
    page.hover('.ab[data-id="new"] .ab-lab b')
    page.click('.ab[data-id="new"] .pick')
    page.wait_for_function("!document.querySelector('.ab[data-id=\"new\"]').classList.contains('can-pick')", timeout=10000)
    assert chosen_once(flow_dir, "new") == "new"
    page.close()


def test_layout_is_written_to_the_screen_and_asks_for_versions(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/layout", {"artboard_id": "new-b", "layout": "side"})
    assert json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))["screens"][1]["layout"] == "side"
    arts = {a["id"]: a for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]}
    assert arts["new"]["layout"] == "side" and "layout" not in arts["new-b"] and "layout" not in arts["list"]
    with pytest.raises(Exception, match="400"):
        api(base, "POST", f"/api/canvas/{c}/layout", {"artboard_id": "new", "layout": "grid"})
    with pytest.raises(Exception, match="404"):
        api(base, "POST", f"/api/canvas/{c}/layout", {"artboard_id": "list", "layout": "stack"})


def test_a_stacked_screen_asks_only_for_the_page_of_its_top_version(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    asked = []
    page.on("request", lambda r: asked.append(r.url))
    open_canvas(page, f"{base}/c/{c}")
    live(page, "new-b")
    page.frame_locator('iframe[data-artboard="new-b"]').locator("a.go").wait_for(timeout=8000)
    assert not any(u.split("?")[0].endswith("/screens/new.html") for u in asked)
    page.locator('.ab-pile [data-id="new"]').dispatch_event("click")
    live(page, "new")
    page.frame_locator('iframe[data-artboard="new"]').locator("a.go").wait_for(timeout=8000)
    page.close()


def test_keep_this_one_chooses_from_spread_versions_and_arrows_flip_a_stack(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    page.locator('.ab[data-id="new-b"] .ab-lab b').click()
    page.keyboard.press("ArrowRight")
    page.locator('.ab[data-id="new"]').wait_for()
    page.locator('.ab[data-id="new"] .ve').click()
    page.locator('.ab[data-id="new"] .ft-keep').dispatch_event("click")
    page.wait_for_function("document.querySelector('.ab[data-id=\\'new\\'] .ft-keep').hidden", timeout=10000)
    assert chosen_once(flow_dir, "new") == "new"
    page.close()


def test_resize_writes_the_width_to_flow_json_or_the_database(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/width", {"artboard_id": "new-b", "width": 1280})
    assert json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))["screens"][1]["variants"][0]["width"] == 1280
    assert {a["id"]: a["width"] for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]}["new-b"] == 1280
    for bad in (100, 4000, "wide", 1280.5):
        with pytest.raises(Exception, match="400"):
            api(base, "POST", f"/api/canvas/{c}/width", {"artboard_id": "new-b", "width": bad})
    d = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "c2", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{d}/artboards", {"label": "A", "html": "<p>a</p>"})["id"]
    api(base, "POST", f"/api/canvas/{d}/width", {"artboard_id": a, "width": 768})
    assert api(base, "GET", f"/api/canvas/{d}")["artboards"][0]["width"] == 768


def test_comment_on_an_edge_pins_on_the_arrow_and_follows_it(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    live(page, "list")
    page.frame_locator('iframe[data-artboard="list"]').locator("a.go").wait_for()
    page.wait_for_function("document.querySelector('.ac-edge-dot') && +document.querySelector('.ac-edge-dot').getAttribute('cx') < 1440")
    page.keyboard.press("KeyC")
    box = page.locator(".ac-edge-dot").bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2 + 60, box["y"] + box["height"] / 2)
    page.locator(".composer textarea").fill("managers only?")
    page.locator(".composer textarea").press("Control+Enter")
    expect = page.locator(".canvas-pin")
    expect.wait_for(timeout=5000)
    com = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"][0])
    assert com["artboard_id"] is None and com["anchor"]["kind"] == "edge" and com["anchor"]["edge"] == "list-new"
    assert (com["anchor"]["from"], com["anchor"]["to"]) == ("list", "new") and 0 < com["anchor"]["t"] < 1
    x0 = page.evaluate("parseFloat(document.querySelector('.canvas-pin').style.left)")
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "list", "x": -600, "y": 0})
    page.wait_for_function(f"parseFloat(document.querySelector('.canvas-pin').style.left) < {x0} - 100", timeout=10000)
    page.close()


def test_agent_question_shows_as_a_question_pin_and_takes_an_answer(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"artboard_id": "list", "selector": "a.go", "text": "Only managers?"})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    pin = page.locator('.ab[data-id="list"] .pin.ask')
    pin.wait_for(timeout=10000)
    assert pin.text_content() == "?"
    click_still(pin)
    page.locator(".thread").wait_for()
    assert page.locator(".thread .m .who b").first.text_content() == "Agent"
    page.locator(".thread .answer textarea").fill("Yes, managers only")
    page.locator(".thread .answer textarea").press("Control+Enter")
    page.wait_for_function("!document.querySelector('.pin.ask')", timeout=10000)
    after = until(lambda: next(x for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["id"] == q["id"]), lambda x: x["state"] == "open")
    assert after["state"] == "open"
    page.close()


def test_a_long_chat_name_and_the_card_of_a_screen_fit_a_narrow_window(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1", "chat_label": "0123456789" * 5})["id"]
    page = browser.new_page(viewport={"width": 1100, "height": 700})
    open_canvas(page, f"{base}/c/{c}")
    page.locator('.ab[data-id="list"] .frame').hover()
    page.locator(".focus-card").wait_for()
    title, more, panel, card, dock = [page.locator(q).bounding_box() for q in ("#tw", "#t-release-more", "#t-q", ".focus-card", "#dock")]
    assert title["width"] > 40 and more["x"] + more["width"] <= panel["x"] and panel["x"] + panel["width"] <= 1100
    assert card["y"] + card["height"] <= dock["y"]
    if page.locator("#bp").is_hidden():
        page.locator("#t-q").click()
    page.locator("#bp").wait_for()
    assert page.evaluate("""() => {
        const grip = document.querySelector('.rz.r').getBoundingClientRect(), dock = document.querySelector('#dock'), d = dock.getBoundingClientRect(), x = grip.x + 3;
        return d.left < x && x < d.right && dock.contains(document.elementFromPoint(x, d.y + d.height / 2));
    }""")
    page.close()


def test_arrange_forgets_positions_in_flow_json_and_the_database(base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "new-b", "x": 3000, "y": 1200})
    api(base, "POST", f"/api/canvas/{c}/arrange", {})
    data = json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))
    assert all("x" not in v and "y" not in v for s in data["screens"] for v in [s, *s.get("variants", [])])
    assert data["edges"] and data["screens"][1]["chosen"] == "new-b"
    d = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "c2", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{d}/artboards", {"label": "A", "html": "<p>a</p>", "x": 10, "y": 20})["id"]
    api(base, "POST", f"/api/canvas/{d}/arrange", {})
    art = api(base, "GET", f"/api/canvas/{d}")["artboards"][0]
    assert (art["id"], art["x"], art["y"]) == (a, None, None)


def _decision_flow(root):
    data = {
        "version": 1,
        "screens": [{"id": s, "label": s, "file": f"screens/{s}.html"} for s in ("list", "new", "deny")],
        "decisions": [{"id": "is-manager", "label": "Is a manager?", "from": "list", "from_selector": "a.go"}],
        "edges": [{"id": "yes", "from": "is-manager", "to": "new", "label": "Yes"}, {"id": "no", "from": "is-manager", "to": "deny", "label": "No"}],
    }
    return write_flow(root, data, {"screens/list.html": PAGE, "screens/new.html": PAGE, "screens/deny.html": PAGE})


def test_a_decision_gets_an_edge_from_its_screen_and_edges_leave_from_it(tmp_path):
    _decision_flow(tmp_path)
    fl = flow.load(tmp_path)
    assert fl["decisions"] == [{"id": "is-manager", "label": "Is a manager?", "from": "list", "from_selector": "a.go", "x": None, "y": None}]
    assert [(e["id"], e["from"], e["to"], e["from_selector"]) for e in fl["edges"]] == [
        ("d:is-manager", "list", "is-manager", "a.go"), ("yes", "is-manager", "new", ""), ("no", "is-manager", "deny", "")]
    data = json.loads((tmp_path / "flow.json").read_text(encoding="utf-8"))
    data["decisions"][0]["from"] = "ghost"
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ValueError, match="decision is-manager comes from a screen that does not exist"):
        flow.load(tmp_path)
    data["decisions"][0]["from"] = "list"
    data["decisions"][0]["id"] = "new"
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ValueError, match="duplicate decision id: new"):
        flow.load(tmp_path)


def test_a_decision_is_drawn_as_a_diamond_and_moving_it_writes_flow_json(browser, base, flow_dir):
    _decision_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    assert api(base, "GET", f"/api/canvas/{c}")["decisions"][0]["label"] == "Is a manager?"
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator('.dn[data-id="is-manager"] polygon').wait_for()
    assert page.locator('.dn[data-id="is-manager"] p').text_content() == "Is a manager?"
    assert page.locator('.ac-edge[data-id="d:is-manager"]').count() == 1
    dots = page.evaluate("['yes', 'no'].map(i => { const d = document.querySelector(`.ac-edge-dot[data-id='${i}']`); return [+d.getAttribute('cx'), +d.getAttribute('cy')]; })")
    box = page.evaluate("(() => { const s = document.querySelector('.dn[data-id=\"is-manager\"]'); return [parseFloat(s.style.left), parseFloat(s.style.top)]; })()")
    assert dots[0] == dots[1] == [box[0] + 168, box[1] + 40 + 52]
    page.close()
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "is-manager", "x": 2000, "y": 300})
    data = json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))
    assert (data["decisions"][0]["x"], data["decisions"][0]["y"]) == (2000, 300)
    assert api(base, "GET", f"/api/canvas/{c}")["decisions"][0]["x"] == 2000


def test_arrows_button_hides_the_arrows_and_remembers_it(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c-arrows"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator(".ac-edge-dot").first.wait_for()
    page.click("#t-arrows")
    expect(page.locator(".ac-edges").first).to_be_hidden()
    page.reload()
    page.locator('.ab[data-id="new-b"]').wait_for()
    expect(page.locator("#t-arrows")).to_have_attribute("aria-pressed", "true")
    expect(page.locator(".ac-edges").first).to_be_hidden()
    page.click("#t-arrows")
    expect(page.locator(".ac-edges").first).to_be_visible()
    page.close()


def test_versions_fold_into_one_screen_that_cycles_and_unfolds(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator('.ab[data-id="new-b"]').wait_for()
    assert page.locator(".ab").count() == 2 and page.locator(".ac-group").count() == 0
    page.locator('.ab-pile [data-id="new"]').dispatch_event("click")
    page.locator('.ab[data-id="new"]').wait_for()
    assert page.locator('.ab[data-id="new-b"]').count() == 0
    assert page.locator('.ab[data-id="new"] .ab-pile [data-id="new-b"]').count() == 1
    assert not page.evaluate("document.querySelector('.ab[data-id=\"new\"]').classList.contains('archived')")
    page.wait_for_function("document.querySelectorAll('.ac-edge').length === 1")
    pan_to(page, "new")
    page.locator('.ab[data-id="new"] .frame').hover()
    page.locator('.ab[data-id="new"] .ve').click()
    page.locator('.ab[data-id="new-b"]').wait_for()
    assert page.locator(".ab").count() == 3
    assert page.locator(".ab-pile button").count() == 0
    assert page.locator(".ac-group").count() == 1
    page.reload()
    page.locator('.ab[data-id="new-b"]').wait_for()
    assert page.locator(".ab").count() == 3
    page.close()


def test_a_question_and_an_arrow_find_their_element_on_a_screen_nobody_touched_which_stays_a_picture(browser, base, flow_dir):
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    expect(page.locator(".ab .frame.has-still")).to_have_count(2, timeout=30000)
    api(base, "POST", f"/api/canvas/{c}/ask", {"artboard_id": "list", "selector": "a.go", "text": "Only managers?"})
    page.reload()
    page.locator('.ab[data-id="list"] .pin.ask').wait_for(timeout=10000)
    page.wait_for_function("(() => { const d = document.querySelector('.ac-edge-dot'), x = d && +d.getAttribute('cx'); return x >= 150 && x <= 170; })()", timeout=10000)
    expect(page.locator(".ab .frame.has-still")).to_have_count(2, timeout=10000)
    expect(page.locator(".ab iframe")).to_have_count(0, timeout=8000)
    expect(page.locator('.ab[data-id="list"] .pin.ask')).to_be_visible()
    page.close()


def test_flow_reads_as_a_numbered_trail_a_storyboard_and_lights_the_arrows_of_the_screen_in_focus(browser, base, flow_dir):
    ids = ["a", "b", "c", "d", "x"]
    pages = {f"screens/{i}.html": PAGE for i in ids}
    screens = [{"id": i, "label": i.upper(), "file": f"screens/{i}.html", "width": 400, "height": 300} for i in ids]
    screens[0]["note"] = "Sign in with the company e-mail"
    edges = [{"id": "ab", "from": "a", "to": "b"}, {"id": "bx", "from": "b", "to": "x", "label": "No access"},
             {"id": "bc", "from": "b", "to": "c"}, {"id": "cd", "from": "c", "to": "d"}, {"id": "db", "from": "d", "to": "b", "label": "Back"}]
    write_flow(flow_dir, {"version": 1, "title": "Trail", "screens": screens, "edges": edges}, pages)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator('.ab[data-id="x"] .ab-lab .step').wait_for()
    steps = {i: page.locator(f'.ab[data-id="{i}"] .ab-lab .step').text_content() for i in ids}
    assert steps == {"a": "1", "b": "2", "c": "3", "d": "4", "x": "2a"}
    tops = page.evaluate("['a','b','c','d','x'].map(i => document.querySelector(`.ac-node[data-id=\"${i}\"]`).style.top)")
    assert len(set(tops[:4])) == 1 and tops[4] != tops[0]
    assert page.locator('.ab[data-id="a"] .ab-note').text_content() == "Sign in with the company e-mail"
    assert "ac-jump" in page.locator('path.ac-edge[data-id="db"]').get_attribute("class")
    page.locator("#t-arrows").click(button="right")
    page.locator(".ctx button", has_text="Storyboard").click()
    page.keyboard.press("Escape")
    expect(page.locator('path.ac-edge[data-id="ab"]')).to_be_hidden()
    expect(page.locator('path.ac-edge[data-id="bx"]')).to_be_visible()
    page.locator('.ab[data-id="b"] .ab-lab b').hover()
    card = page.locator(".focus-card")
    expect(card).to_be_visible()
    expect(card).to_contain_text("Reached from")
    assert [t.strip() for t in card.locator("button").all_text_contents()] == ["← A", "← D (Back)", "→ X (No access)", "→ C"]
    assert page.locator('path.ac-edge[data-lit]').count() == 4
    page.close()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="flow folders travel inside the .anyc of the Rust engine")
def test_anyc_carries_the_flow_folder_to_another_home(browser, base, flow_dir, tmp_path):
    import base64
    import hashlib
    import shutil
    import urllib.request
    from conftest import rust_server
    page = '<html><head><link rel="stylesheet" href="../shared/app.css"></head><body><af-part src="parts/nav.html"></af-part><a class="go">Next</a><img id="pic" src="../shared/assets/dot.png"></body></html>'
    ids = [f"s{i}" for i in range(5)]
    data = {"version": 1, "title": "Five", "screens": [{"id": i, "label": i, "file": f"screens/{i}.html", "width": 400, "height": 300} for i in ids],
            "edges": [{"id": f"e{n}", "from": a, "to": b, "label": "Next"} for n, (a, b) in enumerate(zip(ids, ids[1:]))]}
    write_flow(flow_dir, data, {f"screens/{i}.html": page for i in ids})
    (flow_dir / "shared").mkdir()
    (flow_dir / "shared" / "app.css").write_text(".go{color:rgb(255, 0, 0)}", encoding="utf-8")
    (flow_dir / "parts").mkdir()
    (flow_dir / "parts" / "nav.html").write_text('<nav id="nav">Menu</nav>', encoding="utf-8")
    (flow_dir / "shared" / "assets").mkdir()
    (flow_dir / "shared" / "assets" / "f.woff2").write_bytes(b"wOF2")
    (flow_dir / "shared" / "assets" / "dot.png").write_bytes(base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="))
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})
    api(base, "POST", f"/api/canvas/{c['id']}/comments", {"artboard_id": "s1", "anchor": {"selector": "a.go"}, "text": "bigger", "author": "v"})
    with urllib.request.urlopen(f"{base}/api/files/{c['file_id']}/download", timeout=10) as r:
        packed = r.read()
    assert str(flow_dir).encode() not in packed
    shutil.rmtree(flow_dir)
    home2 = tmp_path / "home2"
    with rust_server(home2) as base2:
        got = api(base2, "POST", "/api/files/import", {"data": base64.b64encode(packed).decode()})
        [fl] = got["flows"]
        files = api(base2, "GET", f"/api/canvas/{fl['canvas']}/files")["files"]
        assert not (home2 / "flows").exists() and {"shared/app.css", "shared/assets/dot.png", "parts/nav.html"} <= set(files)
        canvas = api(base2, "GET", f"/api/canvas/{fl['canvas']}")
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"{base2}/f/{fl['canvas']}/shared/assets/f.woff2", timeout=10) as r:
            assert r.headers["Access-Control-Allow-Origin"] == "*"
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(f"{base2}/f/{fl['canvas']}/shared/assets/dot.png", timeout=10) as r:
            assert r.headers["Access-Control-Allow-Origin"] is None
        assert [x["text"] for x in canvas["comments"]] == ["bigger"]
        assert [a["id"] for a in canvas["artboards"]] == ids
        view = browser.new_page(viewport={"width": 1600, "height": 900})
        for a in canvas["artboards"]:
            view.goto(base2 + a["src"])
            assert view.locator("a.go").evaluate("e => getComputedStyle(e).color") == "rgb(255, 0, 0)"
            assert view.locator("#pic").evaluate("e => e.complete && e.naturalWidth") == 1
            assert view.locator("#nav").text_content() == "Menu" and "<af-part" not in view.content()
        view.goto(f"{base2}/c/{fl['canvas']}")
        live(view, "s0")
        view.frame_locator('iframe[data-artboard="s0"]').locator("a.go").wait_for(timeout=10000)
        time.sleep(0.05)
        api(base2, "POST", f"/api/canvas/{fl['canvas']}/files", {"base": {"screens/s0.html": hashlib.sha256(page.encode()).hexdigest()}, "flow": None,
            "files": {"screens/s0.html": base64.b64encode(page.replace("Next", '<span id="v2">second</span>').encode()).decode()}})
        view.frame_locator('iframe[data-artboard="s0"]').locator("#v2").wait_for(timeout=10000)
        view.close()


NEEDS_BIN = pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="parts are placed by the Rust engine")
HEADER = '<header style="height:60px"><b id="brand">Acme v1</b> <a class="menu" href="#" style="margin-left:40px">Menu</a></header>'


def _part_flow(root, n=10):
    ids = [f"s{i}" for i in range(n)]
    data = {"version": 1, "title": "Parts", "screens": [{"id": i, "label": i, "file": f"screens/{i}.html", "width": 400, "height": 300} for i in ids], "edges": []}
    write_flow(root, data, {f"screens/{i}.html": f'<body style="margin:0"><af-part src="parts/header.html"></af-part><main id="m">{i}</main></body>' for i in ids})
    (root / "parts").mkdir()
    (root / "parts" / "header.html").write_text(HEADER, encoding="utf-8")
    return ids


@NEEDS_BIN
def test_editing_a_part_changes_every_screen_on_the_open_canvas_and_keeps_its_pins(browser, base, flow_dir):
    import urllib.request
    ids = _part_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    seen = []
    page.on("response", lambda r: seen.append(r) if r.url.endswith(f"/api/canvas/{c}") and r.status == 200 else None)
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#loader")).to_be_hidden(timeout=20000)
    live(page, "s3")
    page.frame_locator('iframe[data-artboard="s3"]').locator("#brand").wait_for(timeout=15000)
    live_ids = ["s3"]
    for i in live_ids:
        expect(page.frame_locator(f'iframe[data-artboard="{i}"]').locator("#brand")).to_have_text("Acme v1")
    page.keyboard.press("KeyC")
    page.frame_locator('iframe[data-artboard="s3"]').locator("a.menu").click()
    page.locator(".composer textarea").fill("rename")
    page.locator(".composer textarea").press("Control+Enter")
    sel = None
    for _ in range(50):
        got = api(base, "GET", f"/api/canvas/{c}")["comments"]
        if got:
            sel = got[0]["anchor"]["selector"]
            break
        time.sleep(0.1)
    assert sel
    rev0 = {a["id"]: a["rev"] for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]}
    time.sleep(0.05)
    seen.clear()
    t0 = time.monotonic()
    (flow_dir / "parts" / "header.html").write_text(HEADER.replace("Acme v1", "Acme v2"), encoding="utf-8")
    shown = {}
    while time.monotonic() - t0 < 10 and not (shown and all(shown[i] > rev0[i] for i in ids)):
        page.wait_for_timeout(50)
        for r in list(seen):
            try:
                shown = {a["id"]: a["rev"] for a in r.json()["artboards"]}
            except Exception:
                pass
    for i in live_ids:
        expect(page.frame_locator(f'iframe[data-artboard="{i}"]').locator("#brand")).to_have_text("Acme v2", timeout=10000)
    took = time.monotonic() - t0
    print(f"part edit -> canvas holds the new revision of {len(ids)} screens, live {live_ids} repainted, in {took:.2f} s")
    assert sorted(shown) == ids and all(shown[i] > rev0[i] for i in ids)
    for a in api(base, "GET", f"/api/canvas/{c}")["artboards"]:
        with urllib.request.urlopen(f"{base}{a['src']}?r={a['rev']}", timeout=5) as r:
            assert "Acme v2" in r.read().decode()
    assert page.frame_locator('iframe[data-artboard="s3"]').locator(sel).evaluate("e => e.textContent") == "Menu"
    page.close()


@NEEDS_BIN
def test_a_missing_part_shows_a_banner_on_its_screen_only_and_fails_flow_check(browser, base, flow_dir):
    import os
    import subprocess
    import urllib.request
    _part_flow(flow_dir, 3)
    (flow_dir / "screens" / "s1.html").write_text('<body><af-part src="parts/gone.html"></af-part><main id="m">s1</main></body>', encoding="utf-8")
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    view = browser.new_page()
    view.goto(f"{base}/f/{c}/screens/s1.html")
    expect(view.locator("[data-af-part-error]")).to_contain_text("parts/gone.html")
    assert view.locator("#m").text_content() == "s1"
    for i in ("s0", "s2"):
        view.goto(f"{base}/f/{c}/screens/{i}.html")
        assert view.locator("[data-af-part-error]").count() == 0 and view.locator("#brand").text_content() == "Acme v1"
    view.close()
    with urllib.request.urlopen(f"{base}/f/{c}/screens/s0.html", timeout=5) as r:
        assert "<af-part" not in r.read().decode()
    r = subprocess.run([os.environ["ANYFEEDBACK_BIN"], "flow-check", "--flow", str(flow_dir)], capture_output=True, text=True, timeout=60)
    assert r.returncode != 0
    assert "screen s1 (screens/s1.html)" in r.stdout + r.stderr and "parts/gone.html" in r.stdout + r.stderr


def _menu_flow(root: Path, n: int = 10) -> list[str]:
    """Write a flow of `n` screens s0…s<n-1>, each with the same header, a menu whose link to itself is aria-current and its own
    main; s5 also has an aside no other screen has. Return the ids."""
    ids = [f"s{i}" for i in range(n)]
    cur = ' aria-current="page"'
    menu = lambda me: '<nav class="menu">' + "".join(f'<a href="#{i}"{cur if i == me else ""}>{i.upper()}</a>' for i in ids) + "</nav>"
    page = lambda me: ('<!doctype html><html><body style="margin:0">\n<header class="top"><b id="brand">Acme</b></header>\n' + menu(me)
                       + (f'\n<aside id="only">{me}</aside>' if me == "s5" else "") + f'\n<main id="m">{me}</main>\n</body></html>')
    data = {"version": 1, "title": "Menu", "screens": [{"id": i, "label": i, "file": f"screens/{i}.html", "width": 400, "height": 300} for i in ids], "edges": []}
    write_flow(root, data, {f"screens/{i}.html": page(i) for i in ids})
    return ids


def _extract(flow_dir: Path) -> dict:
    """Run flow-extract-parts of the binary on `flow_dir`, check it succeeded and return its JSON answer."""
    import os
    import subprocess
    r = subprocess.run([os.environ["ANYFEEDBACK_BIN"], "flow-extract-parts", "--flow", str(flow_dir)], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr
    return json.loads(r.stdout.strip().splitlines()[-1])


@NEEDS_BIN
def test_extracting_parts_keeps_every_screen_byte_for_byte_and_its_active_menu_item(browser, base, flow_dir):
    import urllib.request
    ids = _menu_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    get = lambda i: urllib.request.urlopen(f"{base}/f/{c}/screens/{i}.html", timeout=5).read()
    before = {i: get(i) for i in ids}
    out = _extract(flow_dir)
    assert sorted(p.name for p in (flow_dir / "parts").iterdir()) == ["header.html", "nav.html"]
    assert [(p["file"], p["new"], p["screens"]) for p in out["parts"]] == [("parts/header.html", True, ids), ("parts/nav.html", True, ids)]
    assert out["screens"] == ids and out["skipped"] == []
    for i in ids:
        html = (flow_dir / "screens" / f"{i}.html").read_text(encoding="utf-8")
        assert '<af-part src="parts/header.html"></af-part>' in html and '<af-part src="parts/nav.html">' in html and "<nav" not in html
        assert get(i) == before[i], i
    assert '<aside id="only">s5</aside>' in (flow_dir / "screens" / "s5.html").read_text(encoding="utf-8")
    files = lambda: {p: p.read_bytes() for p in flow_dir.rglob("*") if p.is_file() and p.name != ".flow.lock"}
    snap = files()
    stamp = {p: p.stat().st_mtime_ns for p in snap}
    assert _extract(flow_dir) == {"parts": [], "screens": [], "skipped": []}
    assert files() == snap and {p: p.stat().st_mtime_ns for p in files()} == stamp
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#loader")).to_be_hidden(timeout=20000)
    live(page, ids[0])
    for i in ids[:1]:
        expect(page.frame_locator(f'iframe[data-artboard="{i}"]').locator('nav a[aria-current="page"]')).to_have_text(i.upper())
    for i in ids:
        page.goto(f"{base}/f/{c}/screens/{i}.html")
        assert page.locator('nav a[aria-current="page"]').all_text_contents() == [i.upper()]
    page.close()


def test_the_artboard_under_the_mouse_opens_first_when_no_artboard_has_a_picture(browser, base, flow_dir):
    ids = _menu_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    for path in ("shot", "render"):
        page.route(f"**/api/{path}*", lambda r: r.fulfill(status=404))
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#loader")).to_be_hidden(timeout=20000)
    opened = lambda: page.evaluate("[...document.querySelectorAll('.ab iframe')].map((n) => n.dataset.artboard).sort()")
    assert until(opened, lambda x: x == ids[1:4]) == ids[1:4]
    live(page, ids[0])
    assert opened() == ids[:3]
    page.close()


FAKE_SHOTS = """
window.__t = { asked: [], delay: {}, held: {}, fail: [], first: {}, seen: {} };
const real = window.fetch, ctx = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = function (k, o) { return ctx.call(this, k, k === "webgl2" ? { ...o, preserveDrawingBuffer: true } : o); };
const plain = (color) => {
  const c = new OffscreenCanvas(40, 30), g = c.getContext("2d");
  g.fillStyle = color;
  g.fillRect(0, 0, 40, 30);
  return c.convertToBlob({ type: "image/png" });
};
const red = plain("#cc0000"), blue = plain("#0000cc");
window.fetch = async (url, o) => {
  const u = new URL(url, location.href);
  if (u.pathname === "/api/render") return new Response("", { status: 404 });
  if (u.pathname !== "/api/shot") return real(url, o);
  if (u.searchParams.has("only")) return new Response("", { status: 404 });
  const id = u.searchParams.get("src").match(/(s\\d+)\\.html/)[1], r = u.searchParams.get("r"), T = window.__t;
  T.first[id] = T.first[id] || r;
  const edited = T.first[id] !== r;
  if (edited) T.asked.push(id);
  await new Promise((ok) => setTimeout(ok, edited ? T.delay[id] || 20 : 1));
  if (edited && T.held[id]) await T.held[id];
  if (edited && T.fail.includes(id)) return new Response("", { status: 502 });
  return new Response(await (edited ? blue : red), { headers: { "Content-Type": "image/png" } });
};
window.__watch = () => {
  const board = document.querySelector(".board-gl"), c = document.createElement("canvas"), g = c.getContext("2d", { willReadFrequently: true });
  const look = (now) => {
    c.width = board.width; c.height = board.height;
    g.drawImage(board, 0, 0);
    for (const n of document.querySelectorAll(".ab[data-id]")) {
      const b = n.querySelector(".frame").getBoundingClientRect(), o = board.getBoundingClientRect();
      const x = Math.round(b.x + b.width / 2 - o.x), y = Math.round(b.y + b.height / 2 - o.y);
      if (x < 0 || y < 0 || x >= c.width || y >= c.height) continue;
      (window.__t.seen[n.dataset.id] = window.__t.seen[n.dataset.id] || []).push([now, ...g.getImageData(x, y, 1, 1).data.slice(0, 3)]);
    }
    requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
};
"""


def _open_cascade(browser: "playwright.sync_api.Browser", base: str, flow_dir: Path, **context: object) -> tuple["playwright.sync_api.Page", list[str], list[str]]:
    """Open a flow of 18 screens in 3 rows that share a header, with the waves off and red fake stills that turn blue once edited, wait until every screen has left its placeholder, and touch screen s8.

    Args:
        browser: Playwright browser.
        base: server address.
        flow_dir: folder the flow is written to.
        context: options of the new page.

    Returns:
        tuple: the page, the other screens in view from the nearest to s8 to the farthest, and the ones out of view in the same order.
    """
    ids = _part_flow(flow_dir, 18)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    for n, i in enumerate(ids):
        api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": i, "x": n % 6 * 460 + [0, 37, 111][n // 6], "y": n // 6 * 420})
    page = browser.new_page(viewport={"width": 1600, "height": 900}, **context)
    page.add_init_script(FAKE_SHOTS)
    page.add_init_script("localStorage.setItem('anyfeedback.effects', 'off')")
    open_canvas(page, f"{base}/c/{c}")
    if not page.locator(".board-gl").count():
        page.close()
        pytest.skip("no WebGL2 in this browser")
    expect(page.locator(".ab .frame.has-still")).to_have_count(18, timeout=20000)
    expect(page.locator(".ab .sk")).to_have_count(0, timeout=20000)
    live(page, "s8")
    expect(page.locator(".ab iframe")).to_have_count(1, timeout=8000)
    at = page.evaluate("""() => { const s = document.getElementById("stage").getBoundingClientRect();
        return Object.fromEntries([...document.querySelectorAll(".ab[data-id]")].map((n) => { const b = n.querySelector(".frame").getBoundingClientRect();
            return [n.dataset.id, [b.x + b.width / 2, b.y + b.height / 2, b.right > s.x && b.bottom > s.y && b.x < s.right && b.y < s.bottom]]; })); }""")
    far = lambda i: ((at[i][0] - at["s8"][0]) ** 2 + (at[i][1] - at["s8"][1]) ** 2) ** 0.5
    rest = sorted((i for i in ids if i != "s8"), key=far)
    near, out = [i for i in rest if at[i][2]], [i for i in rest if not at[i][2]]
    assert len(near) >= 8 and len(out) >= 2
    return page, near, out


def _edit_header(page: "playwright.sync_api.Page", flow_dir: Path, done: list[str], timeout: int = 25000) -> dict[str, list[list[float]]]:
    """Change the shared header, wait until every screen of `done` with a watched pixel is blue on the board, and return what each showed.

    Args:
        page: page opened by `_open_cascade`.
        flow_dir: folder of the flow.
        done: screens that must get their new picture.
        timeout: longest wait in ms.

    Returns:
        dict[str, list]: per screen whose middle is on the board, `[ms, red, green, blue]` at every frame.
    """
    page.evaluate("window.__watch()")
    page.wait_for_timeout(200)
    (flow_dir / "parts" / "header.html").write_text(HEADER.replace("Acme v1", "Acme v2"), encoding="utf-8")
    page.wait_for_function("(ids) => ids.every((i) => { const s = window.__t.seen[i]; return !s || s[s.length - 1][3] > 195; }) && window.__t.asked.length > 0", arg=done, timeout=timeout)
    page.wait_for_timeout(300)
    return page.evaluate("window.__t.seen")


def _starts(seen: dict[str, list[list[float]]], ids: list[str]) -> list[float]:
    """Return the ms at which each watched screen of `ids` first left its old red picture, in the order of `ids`."""
    return [next(p[0] for p in seen[i] if p[3] > 8) for i in ids if i in seen]


def _never_blank(seen: dict[str, list[list[float]]]) -> None:
    """Check that every sample of every screen lies between the old red and the new blue, with no white and no dip in tone."""
    for i, samples in seen.items():
        for _, r, g, b in samples:
            assert g < 12 and abs(r + b - 204) < 14, f"{i} showed {(r, g, b)} while its picture changed"


@NEEDS_BIN
def test_a_part_edit_cascades_from_the_touched_screen_outwards_and_never_leaves_a_screen_without_its_picture(browser, base, flow_dir):
    page, near, out = _open_cascade(browser, base, flow_dir)
    page.evaluate("(i) => { window.__t.delay[i] = 200; }", near[0])
    seen = _edit_header(page, flow_dir, near)
    page.wait_for_function("window.__t.asked.length === 18", timeout=8000)
    assert page.evaluate("window.__t.asked") == ["s8", *near, *out]
    expect(page.frame_locator('iframe[data-artboard="s8"]').locator("#brand")).to_have_text("Acme v2", timeout=8000)
    starts = _starts(seen, near)
    assert len(starts) >= 6 and all(b - a >= 30 for a, b in zip(starts, starts[1:])), f"not one after the other: {starts}"
    _never_blank(seen)
    assert any(20 < p[3] < 180 for i in near if i in seen for p in seen[i]), "no screen was seen fading"
    page.close()


@NEEDS_BIN
def test_a_slow_or_failed_picture_keeps_the_old_one_and_does_not_hold_the_cascade(browser, base, flow_dir):
    page, near, out = _open_cascade(browser, base, flow_dir)
    slow, failed, others = near[0], near[1], near[2:]
    page.evaluate("([s, f]) => { window.__t.delay[s] = 8000; window.__t.fail.push(f); }", [slow, failed])
    seen = _edit_header(page, flow_dir, near[:1] + others)
    assert max(_starts(seen, others)) < _starts(seen, [slow])[0] - 1000
    assert all(p[1] > 195 for p in seen[failed])
    _never_blank(seen)
    page.close()


@NEEDS_BIN
def test_the_screens_out_of_view_wait_for_the_ones_in_view_and_skip_the_revision_a_newer_edit_replaced(browser: "playwright.sync_api.Browser", base: str, flow_dir: Path) -> None:
    page, near, out = _open_cascade(browser, base, flow_dir)
    page.evaluate("(i) => { window.__t.held[i] = new Promise((go) => { window.__t.free = go; }); }", near[0])
    header = flow_dir / "parts" / "header.html"
    header.write_text(HEADER.replace("Acme v1", "Acme v2"), encoding="utf-8")
    page.wait_for_function("(n) => window.__t.asked.length === n", arg=len(near) + 1, timeout=30000)
    page.wait_for_timeout(700)
    assert page.evaluate("window.__t.asked") == ["s8", *near]
    header.write_text(HEADER.replace("Acme v1", "Acme v3"), encoding="utf-8")
    page.wait_for_function("(i) => window.__t.asked.filter((x) => x === i).length === 2", arg="s8", timeout=30000)
    assert not set(page.evaluate("window.__t.asked")) & set(out)
    page.evaluate("window.__t.free()")
    page.wait_for_function("(ids) => ids.every((i) => window.__t.asked.includes(i))", arg=out, timeout=30000)
    asked = page.evaluate("window.__t.asked")
    assert [asked.count(i) for i in out] == [1] * len(out)
    page.close()


@NEEDS_BIN
def test_with_reduced_motion_the_pictures_of_a_part_edit_only_fade(browser, base, flow_dir):
    page, near, out = _open_cascade(browser, base, flow_dir, reduced_motion="reduce")
    seen = _edit_header(page, flow_dir, near)
    _never_blank(seen)
    assert [p for i in near if i in seen for p in seen[i] if 8 < p[3] < 195] and not page.locator(".wave").count()
    page.close()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="brief links are the Rust engine's")
def test_the_brief_panel_and_the_agent_see_each_others_text_and_links(browser, base, flow_dir):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator('.ab[data-id="list"]').wait_for()
    page.locator("#t-q").click()
    page.locator('#bp [data-tab="brief"]').click()
    panel = page.locator("#brief")
    first = panel.locator("section.first")
    expect(panel.locator("section[data-level]")).to_have_count(2)
    heading_y = "document.querySelector('#brief section .h')?.getBoundingClientRect().y"
    links_at = page.wait_for_function(heading_y).json_value()
    first.locator(".bt.none").click()
    expect(first.locator(".st")).to_have_text("0 of 800")
    assert page.wait_for_function(heading_y).json_value() == links_at
    first.locator("textarea").fill("<b>Fluxo de importação</b>")
    expect(first.locator(".st")).to_have_text("26 of 800 · Saved")
    first.locator("textarea").press("Escape")
    expect(first.locator(".bt")).to_have_text("<b>Fluxo de importação</b>")
    expect(first.locator(".st")).to_have_count(0)
    assert api(base, "GET", f"/api/canvas/{c}/brief")["page"] == "<b>Fluxo de importação</b>"
    api(base, "POST", f"/api/canvas/{c}/brief", {"link": {"url": "https://example.com/page", "label": "Da página"}})
    expect(panel.locator(".lk")).to_have_count(1)
    api(base, "POST", f"/api/canvas/{c}/brief", {"unlink": "https://example.com/page"})
    expect(panel.locator(".lk")).to_have_count(0)
    panel.get_by_role("button", name="Add link").click()
    panel.locator(".add input.u").fill("javascript:alert(1)")
    panel.locator(".add button").click()
    expect(panel.locator(".add")).to_have_class("add bad")
    assert "links" not in api(base, "GET", f"/api/canvas/{c}/brief")
    api(base, "POST", f"/api/canvas/{c}/artboards/list/brief", {"brief": "Lista do agente", "link": {"url": "https://github.com/acme/app/blob/main/List.tsx", "label": "<img src=x onerror=alert(1)>"}})
    page.locator('.ab[data-id="list"] .frame').hover()
    page.locator('.ab[data-id="list"] .vmore').click()
    page.locator('.ctx [data-act="brief"]').click()
    expect(first.locator(".bt")).to_have_text("Lista do agente")
    link = panel.locator(".lk a")
    expect(link.locator("b")).to_have_text("<img src=x onerror=alert(1)>")
    assert link.get_attribute("href") == "https://github.com/acme/app/blob/main/List.tsx" and panel.locator("img").count() == 0
    expect(panel.locator('[data-level="page"] .bt')).to_have_text("<b>Fluxo de importação</b>")
    panel.get_by_role("button", name="Add link").click()
    panel.locator(".add input.u").fill("https://trello.com/c/abc")
    panel.locator(".add input.l").fill("Cartão")
    panel.locator(".add button").click()
    expect(panel.locator(".lk")).to_have_count(2)
    saved = until(lambda: json.loads((flow_dir / "flow.json").read_text(encoding="utf-8"))["screens"][0], lambda x: len(x.get("links", [])) == 2)
    assert saved["brief"] == "Lista do agente" and saved["links"][1] == {"url": "https://trello.com/c/abc", "label": "Cartão"}
    panel.locator(".lk button").first.click()
    expect(panel.locator(".lk")).to_have_count(1)
    page.close()
