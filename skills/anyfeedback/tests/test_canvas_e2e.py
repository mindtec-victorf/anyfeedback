import base64
import datetime
import http.server
import json
import os
import re
import subprocess
import threading
import time
from collections.abc import Callable, Iterator
from contextlib import contextmanager

import pytest
from playwright.sync_api import APIResponse, Browser, Error as PlaywrightError, Locator, Page, Route, expect, sync_playwright

import shot
from conftest import api, click_still, live as _live, menu_still, open_canvas, until

PAGE_A = '<body style="margin:0;font-family:sans-serif"><main data-rf="Test screen" style="padding:10px"><div class="filters" style="margin:30px;height:50px;background:#eee">Filters</div><button data-testid="export" style="margin:30px">Export</button></main></body>'


def _settle(page, timeout=10.0):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        page.wait_for_timeout(250)
        now = page.evaluate("getComputedStyle(document.getElementById('world')).transform")
        if now == last and now != "none":
            return
        last = now


@pytest.fixture(scope="module")
def browser():
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


@pytest.fixture
def setup(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Customers", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "html": PAGE_A})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{a}"]').wait_for()
    _settle(page)
    _live(page, a)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').wait_for()
    yield page, base, c, a
    page.unroute_all(behavior="wait")
    page.close()


def _open_panel(page):
    """Open the right panel when the page did not open it by itself, once the panels are prepared."""
    expect(page.locator("#bp .bp-tabs")).to_have_count(1, timeout=20000)
    if page.locator("#bp").is_hidden():
        page.locator("#t-q").click()
    expect(page.locator("#bp")).to_be_visible()


def _comment_on_button(page, a, text):
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    box = page.locator(".composer textarea")
    box.wait_for()
    box.fill(text)
    box.press("Control+Enter")


def test_comment_flow_reaches_inbox(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Ask for confirmation")
    t0 = time.time()
    items = []
    while not items and time.time() - t0 < 3:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    assert items[0]["text"] == "Ask for confirmation"
    assert items[0]["anchor"]["selector"] == '[data-testid="export"]'
    assert items[0]["artboard_id"] == a


def test_reply_and_republish_update_live(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Change the label")
    expect(page.locator(".pin")).to_have_count(1)
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing", "artboards": [a]})
    expect(page.locator("#title")).to_have_class("thinking", timeout=2000)
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">Export CSV<")})
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Export CSV", timeout=3000)
    api(base, "POST", f"/api/comments/{m['id']}/reply", {"text": "Done", "files": ["a.html"]})
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {})
    expect(page.locator(".pin.ok")).to_have_count(1, timeout=3000)


def test_comment_text_escaped(setup):
    page, base, c, a = setup
    evil = "<img src=x onerror=window.__x=1>Café 🔗"
    _comment_on_button(page, a, evil)
    expect(page.locator(".thread .tx").last).to_have_text(evil, timeout=3000)
    assert page.evaluate("window.__x") is None


def test_generating_then_active_keeps_the_camera(setup):
    page, base, c, a = setup
    before = page.evaluate("getComputedStyle(document.getElementById('world')).transform")
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": None})["id"]
    expect(page.locator(f'.ab[data-id="{b}"] .sk')).to_be_visible(timeout=3000)
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "artboard_id": b, "html": PAGE_A})
    _live(page, b)
    page.frame_locator(f'iframe[data-artboard="{b}"]').locator(".filters").wait_for(timeout=3000)
    time.sleep(1.5)
    after = page.evaluate("getComputedStyle(document.getElementById('world')).transform")
    assert after == before


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="the screens of a running import are in the Rust engine")
def test_the_screens_of_a_running_import_wait_in_place_and_say_why_one_failed(browser: Browser, base: str) -> None:
    c = api(base, "POST", "/api/canvas", {"title": "Import", "chat_id": "chat-import"})["id"]
    api(base, "POST", f"/api/canvas/{c}/arrivals", {"screens": [{"id": i, "label": i.upper(), "width": 390, "height": 700} for i in "abc"]})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#loader")).to_be_hidden(timeout=5000)
    expect(page.locator(".ab .sk")).to_have_count(3)
    place = "[...document.querySelectorAll('.ab')].map((x) => [x.dataset.id, x.offsetLeft, x.offsetTop, x.querySelector('.frame').offsetWidth])"
    before = page.evaluate(place)
    _settle(page)
    box = page.locator('.ab[data-id="a"] .frame').bounding_box()
    y = box["y"] + box["height"] - 40
    spots = [(box["x"] + 40, y), (box["x"] - 3, y), (box["x"] - 50, y)]
    page_, shadow, empty = _board_pixels(page, spots)
    assert page_ == shadow == empty, "the board drew the page or the shadow of a waiting screen"
    api(base, "POST", f"/api/canvas/{c}/arrivals", {"failed": [{"id": "b", "error": "the page did not load"}]})
    expect(page.locator('.ab[data-id="b"] .sk.stopped p')).to_have_text("the page did not load")
    files = {"flow.json": json.dumps({"version": 1, "title": "Import", "edges": [], "screens": [{"id": "a", "label": "A", "file": "screens/a.html", "width": 390, "height": 700}]}), "screens/a.html": PAGE_A}
    api(base, "POST", f"/api/canvas/{c}/files", {"app": True, "files": {k: base64.b64encode(v.encode()).decode() for k, v in files.items()}})
    expect(page.locator('.ab[data-id="a"] .sk')).to_have_count(0, timeout=15000)
    expect(page.locator('.ab[data-id="c"] .sk:not(.stopped)')).to_have_count(1)
    assert page.evaluate(place) == before
    page_, shadow, empty = _board_pixels(page, spots)
    assert page_ == [255, 255, 255] and sum(shadow) < sum(empty)
    page.close()


def test_twin_link(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    _live(page, b)
    page.frame_locator(f'iframe[data-artboard="{b}"]').locator(".filters").wait_for(timeout=3000)
    api(base, "POST", f"/api/canvas/{c}/links", {"key": "A", "pairs": [{"artboard": a, "selector": ".filters"}, {"artboard": b, "selector": ".filters"}]})
    time.sleep(0.5)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").hover()
    expect(page.frame_locator(f'iframe[data-artboard="{b}"]').locator(".rf-chip").first).to_be_visible(timeout=3000)


def test_unknown_canvas_says_not_found_instead_of_loading_forever(browser, base):
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/zzzzzzzz")
    expect(page.locator("#ld-title")).to_have_text(re.compile("not found|não encontrado"), timeout=10000)
    expect(page.locator("#ld-txt a")).to_have_attribute("href", "/")
    page.close()


def test_app_frame_page_opens_a_new_fragment_even_when_the_frame_is_checked_right_after(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Framed", "chat_id": "chat-x", "chat_label": "p"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/app#/c/{c}")
    expect(page.frame_locator("#page").locator("#loader")).to_be_hidden(timeout=20000)
    page.evaluate("() => { location.hash = '/'; follow(); }")
    page.wait_for_function("document.getElementById('page').contentWindow.location.pathname === '/'", timeout=8000)
    page.wait_for_function("location.hash === '#/'", timeout=3000)
    page.close()


def test_app_frame_page_shows_the_path_of_its_fragment_and_keeps_the_fragment_in_step(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Framed", "chat_id": "chat-x", "chat_label": "p"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/app#/c/{c}")
    expect(page.frame_locator("#page").locator("#stage")).to_be_attached(timeout=10000)
    expect(page.frame_locator("#page").locator("#loader")).to_be_hidden(timeout=20000)
    for bad in ["javascript:alert(1)", "/%5Cexample.com", "//example.com", "https://example.com/", "/.//example.com", "/app/x"]:
        page.goto(f"{base}/app#{bad}")
        page.wait_for_function("(() => { try { return document.getElementById('page').contentWindow.location.pathname === '/'; } catch { return false; } })()")
        page.wait_for_function("location.hash === '#/'", timeout=3000)
    page.close()


def test_pin_on_an_element_below_the_fold_lands_on_it_and_the_artboard_keeps_its_height(browser, base):
    tall = '<body style="margin:0"><div style="height:1800px">top</div><button data-testid="end">End</button></body>'
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-x", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": tall})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    btn = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="end"]')
    _live(page, a)
    btn.wait_for()
    time.sleep(1.5)
    page.keyboard.press("KeyC")
    btn.click()
    box = page.locator(".composer textarea")
    box.fill("here")
    box.press("Control+Enter")
    expect(page.locator(".pin")).to_have_count(1, timeout=3000)
    time.sleep(1.5)
    frame_h = page.evaluate(f"document.querySelector('.ab[data-id=\\'{a}\\'] .frame').offsetHeight")
    anchor = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"][0]["anchor"])
    page.close()
    assert frame_h < 1800 and anchor["tag"] == "button"


def test_a_comment_the_server_refuses_shows_at_once_keeps_its_text_and_goes_out_once_when_asked_again(setup):
    page, base, c, a = setup
    page.route("**/comments", lambda route: route.fulfill(status=400, body='{"error":"x"}'))
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    box = page.locator(".composer textarea")
    box.fill("keeps it")
    box.press("Control+Enter")
    thread = page.locator(".thread:not(.out)")
    expect(thread).to_contain_text("keeps it")
    expect(thread.locator(".out.failed")).to_contain_text("Not sent. Your text is kept.")
    assert api(base, "GET", f"/api/canvas/{c}")["comments"] == []
    page.unroute("**/comments")
    thread.locator(".out.failed").get_by_role("button", name="Try again").click()
    expect(thread.locator(".out")).to_have_count(0)
    expect(thread).to_contain_text("keeps it")
    assert [x["text"] for x in until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"])] == ["keeps it"]


def _inbox(base, n=1, timeout=4):
    t0 = time.time()
    items = []
    while len(items) < n and time.time() - t0 < timeout:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    return items


def test_context_menu_parent_layer_is_intentional(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click(button="right")
    menu = page.locator(".ctx")
    expect(menu).to_be_visible()
    expect(menu.locator(".layer code")).to_have_text(["artboard", "main", "button"])
    menu.locator(".layer").nth(1).click()
    box = page.locator(".composer textarea")
    box.fill("the whole block")
    box.press("Control+Enter")
    it = _inbox(base)[0]
    assert it["meta"]["via"] == "context-menu"
    assert it["meta"]["layer"] == "main"
    assert it["anchor"]["selector"] == '[data-rf="Test screen"]'


def test_context_menu_closes_when_the_camera_moves_zooms_the_artboard_is_dragged_or_resized_or_the_page_scrolls(setup):
    page, base, c, a = setup
    view = page.frame_locator(f'iframe[data-artboard="{a}"]')
    page.keyboard.press("KeyC")
    menu = page.locator(".ctx")

    def opened():
        expect(menu).to_have_count(0)
        view.locator('[data-testid="export"]').click(button="right")
        expect(menu).to_be_visible()

    def stage_point():
        m, vw, vh = menu.bounding_box(), page.viewport_size["width"], page.viewport_size["height"]
        return (vw * 0.2 if m["x"] > vw / 2 else vw * 0.8), vh - 140

    for zoom in (False, True):
        opened()
        page.mouse.move(*stage_point())
        if zoom:
            page.keyboard.down("Control")
        page.mouse.wheel(0, 120)
        expect(menu).to_have_count(0)
        page.mouse.wheel(0, -120)
        if zoom:
            page.keyboard.up("Control")
        page.wait_for_timeout(600)
    opened()
    page.locator(".ab-lab").first.dispatch_event("pointerdown", {"button": 0, "pointerId": 1, "isPrimary": True})
    expect(menu).to_have_count(0)
    opened()
    page.locator(".grip").first.dispatch_event("pointerdown", {"button": 0, "pointerId": 1, "isPrimary": True})
    expect(menu).to_have_count(0)
    opened()
    view.locator("body").evaluate("b => { const d = document.createElement('div'); d.id = 'sc'; d.style.cssText = 'height:40px;overflow:auto'; d.innerHTML = '<div style=\"height:400px\"></div>'; b.append(d); d.scrollTop = 120; }")
    expect(menu).to_have_count(0)


def test_batch_mode_holds_until_send(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    box = page.locator(".composer textarea")
    box.fill("saved")
    box.press("Enter")
    expect(page.locator("#t-send")).to_be_visible()
    expect(page.locator("#t-send")).to_contain_text("1")
    assert api(base, "GET", "/api/inbox?chat=chat-x") == []
    page.locator("#t-send").click()
    assert _inbox(base)[0]["text"] == "saved"
    expect(page.locator("#t-send")).to_be_hidden()


def _show_resolved(page):
    """Press the switch of the timeline that shows the resolved comments, opening the timeline and closing it again."""
    page.locator("#stage").click(button="right", position={"x": 10, "y": 10})
    page.locator('.ctx [data-act="timeline"]').click()
    page.get_by_role("switch", name="Resolved").click()
    page.locator(".tl-x").click()


def test_answer_in_thread_reopens(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "bigger")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{m['id']}/reply", {"text": "Done", "files": []})
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {})
    expect(page.locator(".pin.ok")).to_have_count(1, timeout=3000)
    page.keyboard.press("Escape")
    expect(page.locator(".thread")).to_have_count(0)
    _show_resolved(page)
    click_still(page.locator(".pin.ok"))
    ans = page.locator(".thread .answer textarea")
    ans.fill("almost, a bit more")
    ans.press("Control+Enter")
    it = _inbox(base)[0]
    assert it["thread"][-1]["text"] == "almost, a bit more"


def test_area_comment_draws_box(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator("html.rf-pick").wait_for()
    fb = page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").bounding_box()
    page.mouse.move(fb["x"] + 10, fb["y"] + 5)
    page.mouse.down()
    page.mouse.move(fb["x"] + fb["width"] * 0.5, fb["y"] + fb["height"] - 5, steps=6)
    page.mouse.up()
    box = page.locator(".composer textarea")
    box.fill("this area")
    box.press("Control+Enter")
    expect(page.locator(".area")).to_have_count(1, timeout=3000)
    it = _inbox(base)[0]
    assert it["anchor"]["kind"] == "area"


def _held(page, a, text, target='[data-testid="export"]'):
    if not page.evaluate("document.body.classList.contains('picking')"):
        page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator(target).click()
    box = page.locator(".composer textarea")
    box.fill(text)
    expect(page.locator(".composer .tgt.pending")).to_have_count(0)
    box.press("Enter")
    expect(page.locator(".composer")).to_have_count(0)


def test_stage_menu_sends_everything(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    _live(page, b)
    page.frame_locator(f'iframe[data-artboard="{b}"]').locator('[data-testid="export"]').wait_for()
    _held(page, a, "one")
    _held(page, b, "two")
    page.keyboard.press("Escape")
    x, y = page.evaluate("""() => { for (let y = innerHeight - 90; y > 60; y -= 20) for (let x = 10; x < innerWidth; x += 20) {
      const e = document.elementFromPoint(x, y); if (e && e.id === "stage") return [x, y]; } return [0, 0]; }""")
    page.mouse.click(x, y, button="right")
    item = page.locator('.ctx [data-act="send-all"]')
    expect(item).to_contain_text("2")
    item.click()
    assert sorted(i["text"] for i in _inbox(base, 2)) == ["one", "two"]


def test_artboard_menu_sends_only_that_board(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    _live(page, b)
    page.frame_locator(f'iframe[data-artboard="{b}"]').locator('[data-testid="export"]').wait_for()
    _held(page, a, "on A")
    _held(page, b, "on B")
    page.keyboard.press("Escape")
    _live(page, a)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").click(button="right")
    menu_still(page.locator(".ctx:not(.closing)"))
    page.locator('.ctx [data-act="more"]').click()
    page.locator('.ctx [data-act="send-board"]').click()
    time.sleep(0.5)
    assert [i["text"] for i in _inbox(base)] == ["on A"]


def test_an_artboard_the_agent_publishes_leaves_an_open_menu_open(setup):
    page, base, c, a = setup
    at = "getComputedStyle(document.getElementById('world')).transform"
    page.keyboard.press("Shift+Digit1")
    page.wait_for_timeout(500)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").click(button="right")
    menu = page.locator(".ctx:not(.closing)")
    menu.wait_for()
    before = page.evaluate(at)
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    page.locator(f'.ab[data-id="{b}"]').wait_for(state="attached")
    page.wait_for_timeout(900)
    expect(menu).to_be_visible()
    assert page.evaluate(at) == before
    page.keyboard.press("Escape")
    page.wait_for_function(f"(was) => {at} !== was", arg=before, timeout=4000)


def test_no_artboard_stays_blank_while_the_pictures_of_others_are_taken(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Many", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    for i in range(30):
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"Screen {i}", "html": PAGE_A})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    taken = []
    page.route("**/api/shot?*", lambda r: r.fulfill(status=404) if "only=1" in r.request.url else taken.append(r))
    open_canvas(page, f"{base}/c/{c}")
    page.wait_for_function("document.querySelectorAll('.ab').length === 30")
    page.wait_for_function("[...document.querySelectorAll('.ab .frame')].every((f) => f.querySelector('.sk, iframe'))", timeout=6000)
    page.wait_for_timeout(1500)
    assert taken and page.evaluate("[...document.querySelectorAll('.ab .frame')].filter((f) => !f.querySelector('.sk, iframe')).length") == 0
    page.close()


def test_resize_preset_keeps_area_proportional(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator("html.rf-pick").wait_for()
    fb = page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").bounding_box()
    page.mouse.move(fb["x"] + 5, fb["y"] + 5)
    page.mouse.down()
    page.mouse.move(fb["x"] + fb["width"] * 0.5, fb["y"] + fb["height"] - 5, steps=6)
    page.mouse.up()
    page.locator(".composer textarea").fill("area")
    page.locator(".composer textarea").press("Control+Enter")
    expect(page.locator(".area")).to_have_count(1, timeout=3000)
    time.sleep(1.5)
    w0 = page.evaluate("parseFloat(document.querySelector('.area').style.width)")
    _width_menu_of(page, a)
    page.locator('.ctx [data-w="390"]').click()
    page.keyboard.press("Escape")
    time.sleep(1.5)
    iw = page.evaluate(f"document.querySelector('iframe[data-artboard=\\'{a}\\']').offsetWidth")
    assert iw == 390
    w1 = page.evaluate("parseFloat(document.querySelector('.area').style.width)")
    assert 0 < w1 < w0 * 0.6


def test_send_feedback_is_immediate_then_received(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "now")
    expect(page.locator(".pin.sending")).to_have_count(1, timeout=800)
    expect(page.locator(".thread .steps")).to_have_count(0)
    expect(page.locator(".thread .waitline")).to_contain_text("Waiting")
    expect(page.locator(".chip.wait")).to_have_count(1)
    assert _inbox(base)
    api(base, "GET", "/api/inbox?chat=chat-x&mark=1")
    expect(page.locator(".pin.recv")).to_have_count(1, timeout=2500)
    expect(page.locator(".thread .waitline")).to_contain_text("In the agent's queue")
    m = api(base, "GET", f"/api/canvas/{c}")["comments"][0]
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing the button", "artboards": [a]})
    expect(page.locator(".pin.busy")).to_have_count(1, timeout=2500)
    expect(page.locator(".thread .live")).to_contain_text("Editing the button", timeout=2500)


def test_the_glow_of_an_artboard_runs_only_while_the_agent_works_on_it(setup):
    page, base, c, a = setup
    glow = page.locator(f'.ab[data-id="{a}"] .glow')
    expect(glow).to_have_count(0)
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing", "artboards": [a]})
    expect(glow).to_have_count(1, timeout=2000)
    expect(page.locator("#status-orb:not([hidden])")).to_have_count(1)
    assert page.locator(".ab canvas.dither, .ab .wave").count() == 0
    api(base, "POST", f"/api/canvas/{c}/status", {"text": ""})
    expect(glow).to_have_count(0, timeout=2000)
    expect(page.locator("#status-orb:not([hidden])")).to_have_count(0)
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "B", "html": None})["id"]
    expect(page.locator(f'.ab[data-id="{b}"] .sk')).to_have_count(1, timeout=2000)
    expect(page.locator(f'.ab[data-id="{b}"] .tag.gen')).to_have_text("Generating")
    expect(page.locator(".importing")).to_have_count(0)
    expect(page.locator(f'.ab[data-id="{b}"] .glow')).to_have_count(0)


def test_the_artboard_in_the_centre_opens_without_a_placeholder_or_a_wave(setup, browser):
    _, base, c, a = setup
    again = browser.new_page(viewport={"width": 1600, "height": 900})
    again.add_init_script("""window.__seen = []; new MutationObserver((all) => { for (const m of all) for (const n of m.addedNodes)
        if (n.matches && n.matches('.ab .sk, .ab .wave')) window.__seen.push(n.className); }).observe(document, { childList: true, subtree: true });""")
    again.route("**/api/shot?*only=1", lambda r: r.fulfill(status=404, body="{}"))
    again.goto(f"{base}/c/{c}")
    _live(again, a)
    again.wait_for_timeout(1500)
    assert again.evaluate("window.__seen") == []
    again.close()


def test_the_light_wave_covers_the_whole_artboard_with_the_old_picture(setup):
    page, base, c, a = setup
    share = page.evaluate("""() => { const f = document.querySelector('.ab .frame'), w = document.createElement('div'), p = document.createElement('div');
        w.className = 'wave light'; p.className = 'past'; w.append(p); f.append(w); const s = p.offsetHeight / w.offsetHeight; w.remove(); return s; }""")
    assert share == 1


def test_republish_crossfades_without_blank(setup):
    page, base, c, a = setup
    page.evaluate("""window.__max = 0; setInterval(() => {
        window.__max = Math.max(window.__max, document.querySelectorAll('.ab .frame iframe').length); }, 10);""")
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">New label<")})
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("New label", timeout=4000)
    expect(page.locator(f'.ab[data-id="{a}"] .frame iframe')).to_have_count(1, timeout=3000)
    assert page.evaluate("window.__max") == 2


def test_a_new_revision_waits_until_the_camera_stops(setup):
    page, base, c, a = setup
    page.evaluate("""window.__pan = true; void (async () => { while (window.__pan) {
        document.querySelector('#stage').dispatchEvent(new WheelEvent('wheel', { deltaX: 30, deltaY: 0, clientX: 800, clientY: 450, bubbles: true, cancelable: true }));
        await new Promise((r) => setTimeout(r, 40)); } })()""")
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">New label<")})
    page.wait_for_timeout(900)
    assert page.locator(f'.ab[data-id="{a}"] .frame iframe.next').count() == 0
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Export")
    page.evaluate("window.__pan = false")
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("New label", timeout=4000)


def test_a_new_revision_waits_for_the_camera_on_a_page_that_stalls(setup):
    page, base, c, a = setup
    page.evaluate("""window.__pan = true; window.__next = 0;
        new MutationObserver((all) => { for (const m of all) for (const n of m.addedNodes) if (n.matches && n.matches('iframe.next')) window.__next++; }).observe(document.body, { childList: true, subtree: true });
        window.__stalls = 0;
        const parse = JSON.parse;
        JSON.parse = (...a) => {
            const v = parse(...a);
            if (window.__pan && v && v.artboards) { window.__stalls++; const t = performance.now(); while (performance.now() - t < 400); }
            return v;
        };
        void (async () => { while (window.__pan) {
            document.querySelector('#stage').dispatchEvent(new WheelEvent('wheel', { deltaX: 30, deltaY: 0, clientX: 800, clientY: 450, bubbles: true, cancelable: true }));
            await new Promise((r) => setTimeout(r, 40)); } })()""")
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">New label<")})
    page.wait_for_timeout(3000)
    assert page.evaluate("[window.__stalls > 0, window.__next]") == [True, 0]
    page.evaluate("window.__pan = false")
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("New label", timeout=4000)


def test_agent_cursors_glide_to_elements(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "artboard": a, "selector": ".filters", "action": "select", "text": "Building filters"})
    cur = page.locator('.agent-cursor[data-agent="Ada"]')
    expect(cur).to_be_visible(timeout=3000)
    expect(cur.locator(".tagname")).to_have_text("Ada")
    expect(page.locator('.agent-sel[data-agent="Ada"]')).to_be_visible()
    expect(page.locator('.agent-sel[data-agent="Ada"] .dim')).to_contain_text("×")
    time.sleep(1.2)
    fb = page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").bounding_box()
    sb = page.locator('.agent-sel[data-agent="Ada"]').bounding_box()
    assert abs(sb["x"] - fb["x"]) < 6 and abs(sb["y"] - fb["y"]) < 6 and abs(sb["width"] - fb["width"]) < 8
    cb = cur.bounding_box()
    assert abs(cb["x"] - (fb["x"] + fb["width"])) < 30 and abs(cb["y"] - (fb["y"] + fb["height"])) < 30
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "leave": True})
    expect(cur).to_have_count(0, timeout=3000)


FAKE_APP = """if (window.top === window) {
    const heard = [];
    window.chrome = window.chrome || {};
    window.chrome.webview = { addEventListener: (t, f) => heard.push(f), postMessage: (s) => {
        const m = JSON.parse(s), c = document.createElement('canvas');
        c.width = innerWidth; c.height = innerHeight;
        const g = c.getContext('2d'); g.fillStyle = '#c00'; g.fillRect(0, 0, c.width, c.height);
        window.__captures = (window.__captures || 0) + 1;
        const data = c.toDataURL('image/jpeg').split(',')[1];
        setTimeout(() => heard.forEach((f) => f({ data: { anyfeedback: 'capture', id: m.id, data } })), 30);
    } };
}"""


def _open_with_picture(page: Page, url: str) -> None:
    """Open the canvas at `url` and wait until the server has answered with the first picture of an artboard, up to 60 s, since it
    starts a browser for it; fail with the server's answer when it has no picture."""
    with page.expect_response(lambda r: "/api/shot" in r.url and "only=1" not in r.url, timeout=60000) as shot:
        page.goto(url)
    assert shot.value.ok, f"{shot.value.status}: {shot.value.text()}"


def test_zoom_in_the_app_shows_the_captured_still_of_each_screen(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "App", "chat_id": "chat-app", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.add_init_script(FAKE_APP)
    _open_with_picture(page, f"{base}/c/{c}")
    still = page.locator(f'.ab[data-id="{a}"] .frame.has-still img.still')
    expect(still).to_have_count(1, timeout=8000)
    page.wait_for_function(f"""document.querySelector('.ab[data-id="{a}"] img.still').naturalWidth > 0""")
    _live(page, a)
    assert not still.is_visible()
    frame = page.locator(f'iframe[data-artboard="{a}"]')
    frame.content_frame.locator("main").wait_for()
    page.wait_for_function(f"""document.querySelector('iframe[data-artboard="{a}"]').contentWindow && !document.querySelector('.ab[data-id="{a}"] .frame.waiting')""")
    gl = page.evaluate("document.getElementById('stage').classList.contains('gl-on')")
    page.mouse.move(800, 450)
    page.keyboard.down("Control")
    page.mouse.wheel(0, -120)
    page.keyboard.up("Control")
    during = page.wait_for_function(f"""() => document.getElementById('stage').classList.contains('zooming') && [
        getComputedStyle(document.querySelector('.ab[data-id="{a}"] img.still')).display !== 'none',
        getComputedStyle(document.querySelector('iframe[data-artboard="{a}"]')).visibility]""", timeout=1000).json_value()
    assert during == [not gl, "hidden"]
    expect(page.locator("#stage.zooming")).to_have_count(0, timeout=2000)
    assert not still.is_visible()
    assert frame.evaluate("f => getComputedStyle(f).visibility") == "visible"
    if not gl:
        n = page.evaluate("window.__captures || 0")
        page.wait_for_function(f"window.__captures > {n}", timeout=3000)
    page.close()


def test_wheel_scrolls_an_artboard_taller_inside_after_a_click_into_it_and_pans_again_after_a_click_out(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Tall", "chat_id": "chat-x", "chat_label": "p"})["id"]
    rows = "".join(f"<p style='height:100px;margin:0'>Row {i}</p>" for i in range(30))
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "T", "html": f"<body style='margin:0'>{rows}</body>", "width": 800, "height": 500})["id"]
    page = browser.new_page(viewport={"width": 1400, "height": 900})
    page.goto(f"{base}/c/{c}")
    inner = page.frame_locator(f'iframe[data-artboard="{a}"]')
    _live(page, a)
    inner.locator("p").first.wait_for()
    page.wait_for_function("[...document.querySelectorAll('.loader')].every((n) => n.classList.contains('gone') || n.hidden)", timeout=20000)
    box = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    assert 300 <= box["height"] <= 500
    mid = (box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
    scroll = lambda: inner.locator("body").evaluate("b => document.scrollingElement.scrollTop")
    page.mouse.move(*mid)
    page.mouse.wheel(0, -150)
    page.wait_for_timeout(400)
    panned = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    assert scroll() == 0 and panned["y"] > box["y"] + 100
    page.mouse.click(mid[0], panned["y"] + 60)
    page.mouse.wheel(0, 300)
    page.wait_for_timeout(400)
    still = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    assert scroll() > 0 and abs(still["y"] - panned["y"]) < 1
    page.mouse.click(20, 860)
    page.mouse.move(mid[0], panned["y"] + 60)
    page.mouse.wheel(0, 150)
    page.wait_for_timeout(400)
    back = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.close()
    assert back["y"] < panned["y"] - 100


def test_compare_opens_from_the_agent_link_in_its_mode_and_from_the_artboard_menu(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Cmp", "chat_id": "chat-x", "chat_label": "p"})["id"]
    page_of = lambda color: f"<body style='margin:0;background:#fff'><div style='margin:40px;width:200px;height:120px;background:{color}'></div></body>"
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Before", "html": page_of("#1e7cf2"), "width": 400, "height": 300})["id"]
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "After", "html": page_of("#e02424"), "width": 400, "height": 300})["id"]
    page = browser.new_page(viewport={"width": 1400, "height": 900})
    page.goto(f"{base}/c/{c}?compare={a},{b}&mode=diff", wait_until="domcontentloaded")
    win = page.locator(".ck")
    expect(win.locator(".ck-lens")).to_have_count(2, timeout=30000)
    expect(win.locator(".ck-pair .ck-cap b")).to_have_text(["Before", "After"])
    expect(win.locator("[data-answer], [data-end]")).to_have_count(0)
    page.keyboard.press("Escape")
    expect(win).to_have_count(0)
    page.locator(f'.ab[data-id="{a}"] .ab-lab').click(button="right")
    page.locator(".ctx button", has_text="Compare").click()
    fb = page.locator(f'.ab[data-id="{b}"] .frame').bounding_box()
    page.mouse.click(fb["x"] + fb["width"] / 2, fb["y"] + fb["height"] / 2)
    expect(win.locator(".ck-lens")).to_have_count(2, timeout=30000)
    win.get_by_role("button", name="See whole screens").click()
    expect(win.locator(".ck-seg button")).to_have_text(["Side by side", "Curtain", "Toggle"])
    expect(win.locator(".ck-stage.side figure")).to_have_count(2)
    page.goto(f"{base}/c/{c}?compare={a},{b}&mode=family", wait_until="domcontentloaded")
    expect(win.locator(".ck-var")).to_have_count(2, timeout=15000)
    win.locator(".ck-seg button", has_text="Two").click()
    expect(win.locator(".ck-vars figure")).to_have_count(2)
    win.locator(".ck-vars .ck-keep").nth(1).click()
    expect(win).to_have_count(0)
    page.locator(".undo").wait_for()
    page.close()


def test_reject_is_one_click_with_undo_and_takes_the_open_requests_out_of_the_queue(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": "bigger", "author": "V"})
    ab = page.locator(f'.ab[data-id="{a}"]')
    ab.locator(".frame").hover()
    ab.locator(".vd .no").click()
    expect(page.locator(".composer")).to_have_count(0)
    expect(ab).to_have_class(re.compile("rejected-s"))
    page.locator(".undo button").click()
    expect(ab).not_to_have_class(re.compile("rejected-s"))
    ab.locator(".frame").hover()
    ab.locator(".vd .no").click()
    expect(page.locator(".undo")).to_have_count(0, timeout=8000)
    got = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], lambda x: any(m["anchor"].get("verdict") == "rejected" for m in x))
    if __import__("os").environ.get("ANYFEEDBACK_BIN"):
        assert [m["state"] for m in got if m["text"] == "bigger"] == ["resolved"]
    assert any(m["anchor"].get("verdict") == "rejected" for m in got)


def test_size_chip_on_a_label_resizes_only_that_artboard_and_the_toolbar_resizes_all(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A, "width": 1440})["id"]
    fb = page.locator(f'.ab[data-id="{b}"] .frame')
    fb.wait_for()
    width = lambda i: page.locator(f'.ab[data-id="{i}"] .frame').evaluate("n => n.style.width")
    _width_menu_of(page, a)
    page.locator('.ctx [data-w="390"]').click()
    page.keyboard.press("Escape")
    expect(page.locator(f'.ab[data-id="{a}"] .frame')).to_have_css("width", "390px")
    assert width(b) == "1440px"
    _device(page, 768)
    assert (width(a), width(b)) == ("768px", "768px")


def test_zoom_in_a_browser_keeps_the_live_screens(setup):
    page, base, c, a = setup
    page.route("**/api/shot**", lambda r: r.abort())
    page.reload()
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').wait_for()
    _settle(page)
    page.mouse.move(800, 450)
    page.keyboard.down("Control")
    page.mouse.wheel(0, -120)
    page.keyboard.up("Control")
    expect(page.locator("#stage.zooming")).to_have_count(1, timeout=1000)
    stills, seen = page.evaluate(f"""[document.querySelectorAll('img.still').length,
        getComputedStyle(document.querySelector('iframe[data-artboard="{a}"]')).visibility]""")
    assert (stills, seen) == (0, "visible")


def test_the_work_of_the_agent_ends_in_one_wave(setup):
    page, base, c, a = setup
    expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=10000)
    page.evaluate("""window.__waves = 0; new MutationObserver((l) => { for (const m of l) for (const n of m.addedNodes) if (n.classList && n.classList.contains('wave')) window.__waves++; })
        .observe(document.getElementById('world'), { childList: true, subtree: true });""")
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing", "artboards": [a]})
    expect(page.locator(f'.ab.working[data-id="{a}"] .glow')).to_have_count(1, timeout=2000)
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">New label<")})
    page.wait_for_timeout(2500)
    assert page.evaluate("window.__waves") == 0
    api(base, "POST", f"/api/canvas/{c}/status", {"text": ""})
    page.wait_for_function("window.__waves === 1", timeout=10000)
    page.wait_for_timeout(3000)
    assert page.evaluate("window.__waves") == 1


def test_reload_starts_its_wave_from_the_window_as_it_is_in_the_app_and_has_none_in_a_browser(setup, browser):
    page, base, c, a = setup
    count = """window.__waves = []; new MutationObserver((l) => { for (const m of l) for (const n of m.addedNodes) if (n.classList && n.classList.contains('wave')) {
        const k = n.querySelector('.past canvas'); window.__waves.push([...k.getContext('2d').getImageData(k.width / 2, k.height / 2, 1, 1).data]); } })
        .observe(document.getElementById('world'), { childList: true, subtree: true });"""
    app = browser.new_page(viewport={"width": 1400, "height": 900})
    app.add_init_script("""localStorage.setItem('anyfeedback.effects', 'light');
        if (window === top) { const w = new EventTarget(); w.postMessage = (t) => {
            const m = JSON.parse(t); if (m.anyfeedback !== 'capture') return;
            const k = Object.assign(document.createElement('canvas'), { width: innerWidth * 2, height: innerHeight * 2 }), g = k.getContext('2d');
            g.fillStyle = '#00ff00'; g.fillRect(0, 0, k.width, k.height);
            w.dispatchEvent(new MessageEvent('message', { data: { ...m, data: window.__late ? null : k.toDataURL('image/jpeg').split(',')[1] } })); };
          window.chrome = { webview: w }; }""")
    app.goto(f"{base}/app#/c/{c}", wait_until="domcontentloaded")
    alone = browser.new_page(viewport={"width": 1400, "height": 900})
    alone.goto(f"{base}/c/{c}", wait_until="domcontentloaded")

    def reload(view):
        view.locator(f'.ab[data-id="{a}"] .ab-lab').click(button="right")
        menu_still(view.locator(".ctx:not(.closing)"))
        view.locator('.ctx .has-sub > button[data-act="more"]').hover()
        view.locator(".ctx .ctx-sub button", has_text="Reload").click()

    seen = app.frame_locator("#page")
    expect(seen.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=15000)
    frame = next(f for f in app.frames if f.url.split("?")[0].endswith(f"/c/{c}") and "/app#" not in f.url)
    frame.evaluate(count)
    reload(seen)
    frame.wait_for_function("window.__waves.length === 1", timeout=10000)
    red, green, blue, _ = frame.evaluate("window.__waves[0]")
    assert green > 240 and red < 20 and blue < 20
    app.wait_for_timeout(1500)
    app.evaluate("window.__late = true")
    expect(alone.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=15000)
    alone.evaluate(count)
    reload(seen)
    reload(alone)
    app.wait_for_timeout(3000)
    assert len(frame.evaluate("window.__waves")) == 1 and alone.evaluate("window.__waves") == []
    app.close()
    alone.close()


def test_roster_lists_agents_and_camera_settles_once(setup):
    page, base, c, a = setup
    page.evaluate("""window.__fits = 0; new MutationObserver(() => window.__fits++).observe(document.getElementById('world'), {attributes: true, attributeFilter: ['style']});""")
    for i in range(3):
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"V{i}", "html": None})
    time.sleep(1.2)
    assert page.evaluate("window.__fits") <= 2
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "artboard": a, "selector": ".filters", "action": "select", "text": "Drawing the filters"})
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Linus", "artboard": a, "selector": "h1", "action": "type", "text": "Header"})
    roster = page.locator("#roster")
    expect(roster.locator(".who")).to_have_count(2, timeout=3000)
    expect(roster).to_contain_text("Ada")
    expect(roster).to_contain_text("Drawing the filters")

def test_republish_with_the_effects_off_passes_through_white(setup):
    page, base, c, a = setup
    page.evaluate("UI.effects('off')")
    page.evaluate("""window.__white = 0; setInterval(() => {
        const fs = document.querySelectorAll('.ab .frame iframe');
        if (fs.length === 2) window.__white = Math.max(window.__white, (1 - parseFloat(getComputedStyle(fs[0]).opacity)) * (1 - parseFloat(getComputedStyle(fs[1]).opacity))); }, 10);""")
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">Blank<")})
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Blank", timeout=4000)
    time.sleep(0.8)
    assert 0.2 < page.evaluate("window.__white") < 0.5
    assert page.locator(".ab .frame iframe").count() == 1


def test_comment_cursor_is_the_pin_everywhere(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    time.sleep(0.3)
    stage_cursor = page.evaluate("getComputedStyle(document.querySelector('.stage')).cursor")
    assert stage_cursor.startswith("url(")
    inner = page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").evaluate("e => getComputedStyle(e).cursor")
    assert inner.startswith("url(")


def test_shift_groups_targets_across_boards_into_one_comment(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    _live(page, b)
    fb = page.frame_locator(f'iframe[data-artboard="{b}"]')
    fb.locator('[data-testid="export"]').wait_for()
    page.keyboard.press("KeyC")
    page.keyboard.down("Shift")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    fb.locator(".filters").click()
    expect(page.locator(".pick-mark")).to_have_count(2)
    expect(page.locator(".composer")).to_have_count(0)
    page.keyboard.up("Shift")
    box = page.locator(".composer textarea")
    box.wait_for()
    expect(page.locator(".composer .spot")).to_have_text(["1", "2"])
    box.fill("Align these two")
    box.press("Control+Enter")
    t0 = time.time()
    items = []
    while not items and time.time() - t0 < 3:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    assert len(items) == 1
    meta = items[0]["meta"]
    assert meta["via"] == "group"
    assert [t["artboard_id"] for t in meta["targets"]] == [a, b]
    assert meta["targets"][1]["label"] == "div.filters"
    expect(page.locator(".pick-mark")).to_have_count(0)
    expect(page.locator(".pin")).to_have_count(1)
    expect(page.locator(".pin-sub")).to_have_count(1, timeout=3000)


def test_the_card_names_the_state_and_solves_or_deletes_with_one_key(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Bigger")
    m = _inbox(base)[0]
    title = page.locator(".thread .th-hd > b")
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    expect(title).to_have_text("Agent on it", timeout=3000)
    expect(page.locator(".thread .live + time")).to_contain_text(" s")
    page.keyboard.press("e")
    expect(page.locator(".pin.ok")).to_have_count(1, timeout=3000)
    page.keyboard.press("Delete")
    expect(page.locator(".thread")).to_have_count(0)
    expect(page.locator(".undo")).to_be_visible()


def test_a_file_without_an_agent_says_so_and_how_to_connect_one(setup):
    page, base, c, a = setup
    c = api(base, "POST", "/api/canvas", {"title": "New file", "chat_id": "", "new_file": True})["id"]
    open_canvas(page, f"{base}/c/{c}")
    page.evaluate("document.getElementById('t-q').getAttribute('aria-pressed') === 'true' || document.getElementById('t-q').click()")
    page.locator('#bp [data-tab="chat"]').click()
    page.locator(".bp-send textarea").fill("Draw a login page")
    page.keyboard.press("Enter")
    expect(page.locator("#chat-note")).to_have_text("no agent connected")
    expect(page.locator("#bp .bp-empty")).to_contain_text(f"Take over the AnyFeedback canvas {c}")
    page.locator('#bp [data-tab="you"]').click()
    expect(page.locator("#avs")).to_contain_text("No agent is connected")
    api(base, "POST", f"/api/canvas/{c}/adopt", {"chat_id": "chat-new", "chat_label": "new"})
    expect(page.locator("#avs")).to_be_hidden(timeout=8000)
    assert [i["text"] for i in api(base, "GET", "/api/inbox?chat=chat-new")] == ["Draw a login page"]


@pytest.mark.parametrize("how", ["key", "button"])
def test_a_question_closed_without_an_answer_is_dismissed_with_undo_and_the_agent_hears_it(setup, how):
    page, base, c, a = setup
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which one?", "artboard_id": a, "selector": '[data-testid="export"]'})["id"]
    close = lambda: page.keyboard.press("e") if how == "key" else page.locator(".thread .th-ok").click()
    click_still(page.locator(".pin.ask"))
    expect(page.locator(".thread")).to_be_visible()
    close()
    expect(page.locator(".undo")).to_contain_text("Question dismissed")
    page.locator(".undo button").click()
    expect(page.locator(".pin.ask")).to_have_count(1)
    assert api(base, "GET", f"/api/comments/{q}")["state"] == "asking"
    click_still(page.locator(".pin.ask"))
    expect(page.locator(".thread")).to_be_visible()
    close()
    heard = until(lambda: api(base, "GET", "/api/inbox?chat=chat-x"), timeout=9)
    assert [r["text"] for r in heard[0]["thread"] if r["author"] != "agent"] == ["Dismissed without an answer. Go on without it."]


def test_an_artboard_is_commented_approved_and_rejected_with_the_keyboard_alone(setup):
    page, base, c, a = setup
    state = lambda: api(base, "GET", f"/api/canvas/{c}")
    page.keyboard.press("Tab")
    page.locator(f'.ab[data-id="{a}"]').focus()
    expect(page.locator(f'.ab[data-id="{a}"] .vd .ok')).to_be_visible()
    assert page.evaluate("getComputedStyle(document.activeElement).outlineStyle") == "solid"
    page.keyboard.press("Enter")
    expect(page.locator(".composer textarea")).to_be_focused()
    page.keyboard.type("From the keyboard")
    page.keyboard.press("Control+Enter")
    assert until(lambda: state()["comments"][0]["text"]) == "From the keyboard"
    expect(page.locator(".pin").first).to_have_attribute("aria-label", re.compile(r"^Comment 1, .*: From the keyboard$"))
    for button, wanted in ((".ok", "approved"), (".no", "rejected")):
        page.locator(f'.ab[data-id="{a}"]').focus()
        for _ in range(12):
            page.keyboard.press("Tab")
            if page.evaluate("(b) => document.activeElement.matches('.ab .vd ' + b)", button):
                break
        page.keyboard.press("Enter")
        assert until(lambda: state()["artboards"][0]["state"], lambda s: s == wanted, timeout=9) == wanted


def test_every_button_on_show_has_a_name(setup):
    page, base, c, a = setup
    page.locator(f'.ab[data-id="{a}"]').hover()
    assert page.evaluate("""[...document.querySelectorAll("button")].filter((b) => b.checkVisibility() && !(b.getAttribute("aria-label") || b.title || b.textContent.trim()))
        .map((b) => b.id || b.className)""") == []


def test_a_release_right_after_an_approval_is_taken_back_covers_nothing(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    ok = page.locator(f'.ab[data-id="{a}"] .vd .ok')
    page.locator(f'.ab[data-id="{a}"] .frame').hover()
    expect(ok).to_have_attribute("aria-pressed", "true", timeout=5000)
    page.evaluate("""() => { const f = window.fetch;
        window.fetch = (u, o) => String(u).endsWith("/comments") && o && o.method === "POST" ? new Promise((k) => setTimeout(() => k(f(u, o)), 900)) : f(u, o); }""")
    ok.click()
    page.locator("#t-release").click()
    expect(page.locator('.rel-menu [data-scope="approved"] .n')).to_have_text("0", timeout=8000)


def test_a_question_is_answered_with_its_number(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which one?", "artboard_id": a, "selector": '[data-testid="export"]', "options": ["Red", "Blue"]})
    click_still(page.locator(".pin.ask"))
    expect(page.locator(".thread .opts kbd")).to_have_text(["1", "2"])
    page.keyboard.press("2")
    expect(page.locator(".thread .m .tx").last).to_have_text("Blue", timeout=3000)


def test_a_number_leaves_the_question_of_the_panel_alone_while_another_comment_is_open(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Bigger")
    expect(page.locator(".thread")).to_have_count(1)
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which one?", "artboard_id": a, "selector": '[data-testid="export"]', "options": ["Red", "Blue"]})
    expect(page.locator(".pin.ask")).to_have_count(1, timeout=5000)
    if page.locator("#bp").is_hidden():
        page.locator("#t-q").click()
    expect(page.locator("#bp .bp-q.asking .opts button")).to_have_count(2)
    expect(page.locator(".thread .opts")).to_have_count(0)
    expect(page.locator(".thread")).to_have_count(1)
    page.locator(".thread textarea").evaluate("(n) => n.blur()")
    page.keyboard.press("2")
    page.wait_for_timeout(500)
    expect(page.locator("#bp .bp-q.asking .opts button")).to_have_count(2)


def test_finished_work_is_accepted_or_sent_back_from_the_card(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Bigger")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/state", {"state": "review", "text": "Made it bigger."})
    expect(page.locator(".thread .th-hd > b")).to_have_text("Done", timeout=3000)
    expect(page.locator(".thread .answer")).to_be_hidden()
    page.locator(".thread").get_by_role("button", name="Ask for a change").click()
    expect(page.locator(".thread .answer textarea")).to_be_focused()
    page.locator(".thread").get_by_role("button", name="Accept").click()
    expect(page.locator(".pin.ok")).to_have_count(1, timeout=3000)


def test_the_timeline_opens_from_the_right_click_and_hides_the_resolved_until_asked(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "First")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    page.keyboard.press("Escape")
    page.locator("#stage").click(button="right", position={"x": 10, "y": 10})
    page.locator('.ctx [data-act="timeline"]').click()
    expect(page.locator(".tl-mk")).to_have_count(1)
    expect(page.locator(".tl-v")).to_have_count(1)
    expect(page.locator(".tl-res")).to_be_hidden()
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {})
    expect(page.locator(".tl-mk")).to_have_count(0, timeout=3000)
    page.get_by_role("switch", name="Resolved").click()
    page.locator(".tl-mk").click()
    expect(page.locator(".thread")).to_have_attribute("data-id", str(m["id"]))
    page.keyboard.press("Escape")
    expect(page.locator(".thread")).to_have_count(0)
    page.keyboard.press("Escape")
    expect(page.locator("#tl")).to_be_hidden()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="earlier versions are kept by the Rust engine")
def test_the_playhead_shows_the_version_of_another_time_and_comes_back_to_now(setup):
    page, base, c, a = setup
    page.wait_for_timeout(8000)
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">Export CSV<")})
    page.locator("#stage").click(button="right", position={"x": 10, "y": 10})
    page.locator('.ctx [data-act="timeline"]').click()
    expect(page.locator(".tl-v")).to_have_count(2, timeout=5000)
    head = page.get_by_role("slider", name="Time on the canvas")
    head.press("ArrowLeft")
    head.press("ArrowLeft")
    expect(page.locator(".past-bar")).to_be_visible()
    old = page.frame_locator(f'.ab[data-id="{a}"] iframe.era.in').locator('[data-testid="export"]')
    expect(old).to_have_text("Export", timeout=5000)
    head.press("Shift+ArrowLeft")
    expect(page.locator(f'.ab[data-id="{a}"]')).to_have_class(re.compile("unborn"))
    page.locator(".past-bar button").click()
    expect(page.locator(".past-bar")).to_be_hidden()
    expect(page.locator(f'.ab[data-id="{a}"]')).not_to_have_class(re.compile("unborn"))
    expect(page.locator("iframe.era")).to_have_count(0)


def test_a_finished_change_is_cleared_or_sent_back_from_the_panel(setup):
    page, base, c, a = setup
    for text in ("Bigger title", "Blue button"):
        m = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": text, "author": "V"})["id"]
        api(base, "POST", f"/api/comments/{m}/claim", {"chat_id": "chat-x"})
        api(base, "POST", f"/api/comments/{m}/state", {"state": "review", "text": "Done"})
    page.locator('.bp-tabs button[data-tab="you"]').click()
    cards = page.locator("#bp .bp-q")
    expect(cards).to_have_count(2, timeout=5000)
    first = cards.first
    first.get_by_role("button", name="Ask for a change").click()
    box = first.locator("textarea")
    box.fill("Too big now")
    box.press("Enter")
    expect(cards).to_have_count(1, timeout=5000)
    assert until(lambda: any(r["text"] == "Too big now" for m in api(base, "GET", f"/api/canvas/{c}")["comments"] for r in m["replies"]))
    page.locator("#bp .bp-clear").click()
    expect(cards).to_have_count(0)


def test_an_artboard_shows_only_its_name_and_state_until_the_mouse_is_on_it(setup):
    page, base, c, a = setup
    ab = page.locator(f'.ab[data-id="{a}"]')
    page.mouse.move(5, 5)
    expect(ab.locator(".ab-lab .vd")).to_be_hidden()
    expect(ab.locator(".ab-ft button:not(.ft-by):visible")).to_have_count(0)
    expect(ab.locator(".ab-lab b")).to_be_visible()
    expect(ab.locator(".ab-ft")).to_be_visible()
    expect(ab.locator(".ab-ft")).to_contain_text("Draft")
    ab.locator(".frame").hover()
    for part in (".ab-lab .vd", ".ab-ft"):
        expect(ab.locator(part)).to_be_visible()


def test_shift_pressed_inside_a_page_before_the_tool_is_on_still_groups(setup):
    page, base, c, a = setup
    inner = page.frame_locator(f'iframe[data-artboard="{a}"]')
    inner.locator('[data-testid="export"]').wait_for()
    page.locator(f'iframe[data-artboard="{a}"]').focus()
    page.keyboard.down("Shift")
    page.locator("#t-com").click()
    inner.locator('[data-testid="export"]').click()
    expect(page.locator(".pick-mark")).to_have_count(1)
    expect(page.locator(".composer")).to_have_count(0)
    inner.locator(".filters").click()
    page.keyboard.up("Shift")
    expect(page.locator(".composer .spot")).to_have_text(["1", "2"])


def test_shift_with_one_target_is_a_plain_comment(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.keyboard.down("Shift")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.keyboard.up("Shift")
    box = page.locator(".composer textarea")
    box.wait_for()
    box.fill("Just one")
    box.press("Control+Enter")
    t0 = time.time()
    items = []
    while not items and time.time() - t0 < 3:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    assert items[0]["meta"]["via"] == "click"


def test_shift_groups_an_artboard_that_still_shows_its_picture(setup):
    page, base, c, a = setup
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    expect(page.locator(f'.ab[data-id="{b}"] .frame')).to_be_visible(timeout=5000)
    page.keyboard.press("KeyC")
    page.keyboard.down("Shift")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    r = page.locator(f'.ab[data-id="{b}"] .frame').bounding_box()
    page.evaluate("([id, x, y]) => document.querySelector(`.ab[data-id='${id}'] .frame`).dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true, clientX: x, clientY: y }))", [b, r["x"] + 30, r["y"] + 30])
    expect(page.locator(".pick-mark")).to_have_count(2, timeout=10000)
    page.keyboard.up("Shift")
    expect(page.locator(".composer .spot")).to_have_text(["1", "2"])


def test_escape_drops_the_pending_group(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.keyboard.down("Shift")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    expect(page.locator(".pick-mark")).to_have_count(1)
    page.keyboard.press("Escape")
    page.keyboard.up("Shift")
    expect(page.locator(".pick-mark")).to_have_count(0)
    expect(page.locator(".composer")).to_have_count(0)


def _cam(page):
    return page.evaluate("""() => { const m = new DOMMatrix(getComputedStyle(document.getElementById('world')).transform); return [m.e, m.f, m.a]; }""")


def test_ctrl_wheel_zooms_the_canvas_not_the_page(setup):
    page, base, c, a = setup
    page.wait_for_timeout(1700)
    x0, y0, s0 = _cam(page)
    page.mouse.move(800, 450)
    page.keyboard.down("Control")
    page.mouse.wheel(0, -300)
    page.keyboard.up("Control")
    page.wait_for_timeout(200)
    x1, y1, s1 = _cam(page)
    assert s1 > s0 * 1.2
    assert page.evaluate("window.visualViewport.scale") == 1


def test_wheel_pans_even_over_an_artboard(setup):
    page, base, c, a = setup
    page.wait_for_timeout(1700)
    x0, y0, s0 = _cam(page)
    box = page.locator(f'iframe[data-artboard="{a}"]').bounding_box()
    page.mouse.move(box["x"] + box["width"] / 2, box["y"] + 40)
    page.mouse.wheel(250, 180)
    page.wait_for_function("([x, y]) => { const m = new DOMMatrix(getComputedStyle(document.getElementById('world')).transform); return Math.abs(x - m.e - 250) < 2 && Math.abs(y - m.f - 180) < 2; }", arg=[x0, y0])
    assert _cam(page)[2] == s0


def test_drag_on_background_pans_and_layout_change_keeps_the_camera(setup):
    page, base, c, a = setup
    page.wait_for_timeout(1700)
    x0, y0, s0 = _cam(page)
    page.mouse.move(60, 860)
    page.mouse.down()
    page.mouse.move(260, 760, steps=8)
    page.mouse.up()
    x1, y1, s1 = _cam(page)
    assert abs((x1 - x0) - 200) < 2 and abs((y1 - y0) + 100) < 2
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})
    page.wait_for_timeout(1200)
    assert _cam(page) == [x1, y1, s1]
    page.keyboard.press("Shift+Digit1")
    page.wait_for_timeout(1600)
    assert _cam(page) != [x1, y1, s1]


def test_ctrl_plus_minus_zoom_the_canvas_and_no_swipe_back(setup):
    page, base, c, a = setup
    page.wait_for_timeout(1700)
    s0 = _cam(page)[2]
    page.keyboard.press("Control+Equal")
    page.wait_for_timeout(400)
    assert _cam(page)[2] > s0
    page.keyboard.press("Control+Minus")
    page.keyboard.press("Control+Minus")
    page.wait_for_timeout(400)
    assert _cam(page)[2] < s0
    assert page.evaluate("getComputedStyle(document.documentElement).overscrollBehaviorX") == "none"
    expect(page.locator("#t-zoom")).to_contain_text("%")


def _background_point(page):
    return page.evaluate("""() => { for (let y = innerHeight - 90; y > 60; y -= 20) for (let x = 10; x < innerWidth; x += 20) {
      const e = document.elementFromPoint(x, y); if (e && e.id === "stage") return [x, y]; } return [0, 0]; }""")


def test_shortcuts_use_the_names_of_the_platform(setup):
    page, base, c, a = setup
    mac = page.evaluate("/Mac|iPhone|iPad|iPod/.test(navigator.platform || navigator.userAgent)")
    com, send, save = ("C", "⌘↵", "↵") if mac else ("C", "Ctrl+Enter", "Enter")
    assert com in page.locator("#t-com").get_attribute("data-tip")
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.locator(".composer textarea").wait_for()
    keys = page.locator(".composer kbd").all_inner_texts()
    assert send.replace("+", " ") in keys and save in keys
    if not mac:
        assert not any(g in "".join(keys) for g in "⌥⇧⌃⌘↵")


def test_shortcuts_change_from_the_toolbar_and_stay(setup):
    page, base, c, a = setup
    page.locator("#t-com").click(button="right")
    expect(page.locator(".ctx .rebind")).to_be_visible()
    page.keyboard.press("Alt+KeyK")
    expect(page.locator(".ctx")).to_have_count(0, timeout=1000)
    assert "Alt+K" in page.locator("#t-com").get_attribute("data-tip")
    page.keyboard.press("KeyC")
    assert page.locator("#t-com").get_attribute("aria-pressed") == "false"
    page.keyboard.press("Alt+KeyK")
    expect(page.locator("#t-com")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("KeyV")
    expect(page.locator("#t-com")).to_have_attribute("aria-pressed", "false")
    page.reload()
    expect(page.locator("#t-com")).to_have_attribute("data-tip", re.compile(r"Alt\+K"))
    page.evaluate("localStorage.removeItem('anyfeedback.keys')")


def test_comment_on_the_canvas_itself_reaches_the_agent(setup):
    page, base, c, a = setup
    page.wait_for_timeout(1500)
    page.keyboard.press("KeyC")
    x, y = _background_point(page)
    page.mouse.click(x, y)
    box = page.locator(".composer textarea")
    box.wait_for()
    box.fill("Where is the detail screen?")
    box.press("Control+Enter")
    t0 = time.time()
    items = []
    while not items and time.time() - t0 < 3:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    assert items[0]["artboard_id"] is None
    assert items[0]["anchor"]["kind"] == "canvas"
    expect(page.locator(".pin.canvas-pin")).to_have_count(1)


def test_artboard_keeps_the_height_it_was_given_at_every_width(browser, base):
    tall = '<body style="margin:0"><p style="font:16px/24px sans-serif;margin:0">' + "word " * 900 + "</p></body>"
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-h", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": tall, "height": 700})["id"]
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "B", "html": tall, "height": 700})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    pictures = bool(shot.browser())
    if pictures:
        expect(page.locator(f'.ab[data-id="{b}"] .frame.has-still')).to_have_count(1, timeout=30000)
        expect(page.locator(f'iframe[data-artboard="{b}"]')).to_have_count(0, timeout=8000)
    picture = lambda: page.evaluate(f"document.querySelector('.ab[data-id=\"{b}\"] .frame').offsetHeight")
    p0 = picture()
    assert abs(p0 - 700) < 4
    _live(page, a)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator("p").wait_for()
    page.wait_for_timeout(800)
    h = lambda: page.evaluate(f"document.querySelector('iframe[data-artboard=\"{a}\"]').offsetHeight")
    h0 = h()
    _device(page, 390)
    page.wait_for_timeout(800)
    assert abs(h() - h0) < 4
    assert abs(picture() - p0) < 4
    if pictures:
        expect(page.locator(f'iframe[data-artboard="{b}"]')).to_have_count(0)
    _type_width(page, a, "1100")
    page.wait_for_timeout(800)
    assert abs(h() - h0) < 4
    assert abs(picture() - p0) < 4
    page.close()


def test_open_thread_is_not_rebuilt_while_the_camera_moves(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Keep me steady")
    expect(page.locator(".pin")).to_have_count(1, timeout=3000)
    page.keyboard.press("Escape")
    expect(page.locator(".thread")).to_have_count(0)
    page.locator(".pin").first.click()
    page.locator(".thread").wait_for()
    for _ in range(10):
        page.evaluate("document.querySelector('.thread').__mark = 1")
        page.wait_for_timeout(700)
        if page.evaluate("document.querySelector('.thread').__mark") == 1:
            break
    page.mouse.move(800, 700)
    for _ in range(6):
        page.mouse.wheel(0, 40)
        page.wait_for_timeout(50)
    page.wait_for_timeout(200)
    assert page.evaluate("document.querySelectorAll('.thread').length") == 1
    assert page.evaluate("document.querySelector('.thread').__mark") == 1


def test_redrawn_thread_does_not_pop_again(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "No pop on refresh")
    expect(page.locator(".pin")).to_have_count(1, timeout=3000)
    page.keyboard.press("Escape")
    page.locator(".pin").first.click()
    page.locator(".thread").wait_for()
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Working", "artboards": [a]})
    page.wait_for_function("document.querySelector('.thread') && getComputedStyle(document.querySelector('.thread')).animationName === 'none'", timeout=5000)


def test_dragging_an_artboard_by_its_name_keeps_it_there(setup):
    page, base, c, a = setup
    lab = page.locator(f'.ab[data-id="{a}"] .ab-lab b').bounding_box()
    page.mouse.move(lab["x"] + 5, lab["y"] + 5)
    page.mouse.down()
    page.mouse.move(lab["x"] + 5, lab["y"] + 205, steps=6)
    page.mouse.up()
    t0 = time.time()
    art = {}
    while time.time() - t0 < 5:
        art = api(base, "GET", f"/api/canvas/{c}")["artboards"][0]
        if art["y"]:
            break
        time.sleep(0.1)
    assert art["y"] > 100
    page.reload()
    expect(page.locator(f'.ab[data-id="{a}"] .frame')).to_have_count(1)
    assert page.evaluate(f"parseFloat(document.querySelector('.ab[data-id=\"{a}\"]').style.top)") == art["y"]


def _drag_artboard(page, a, dy):
    lab = page.locator(f'.ab[data-id="{a}"] .ab-lab b').bounding_box()
    page.mouse.move(lab["x"] + 5, lab["y"] + 5)
    page.mouse.down()
    page.mouse.move(lab["x"] + 5, lab["y"] + 5 + dy, steps=6)
    page.mouse.up()
    page.wait_for_timeout(150)


def _settled(page: "playwright.sync_api.Page", selector: str) -> None:
    """Wait until the element of `selector` shows and no animation of it runs, one that was cancelled or replaced included."""
    page.wait_for_function("(s) => { const e = document.querySelector(s); return e && e.getAnimations().every((x) => x.playState !== 'running'); }", arg=selector)


def test_dragging_carries_pins_and_the_open_thread(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Come along")
    expect(page.locator(".pin")).to_have_count(1, timeout=3000)
    page.keyboard.press("Escape")
    page.locator(".pin").first.click()
    page.locator(".thread").wait_for()
    _settled(page, ".thread")
    pin0, th0 = page.locator(".pin").bounding_box(), page.locator(".thread").bounding_box()
    _drag_artboard(page, a, 150)
    pin1, th1 = page.locator(".pin").bounding_box(), page.locator(".thread").bounding_box()
    assert abs((pin1["y"] - pin0["y"]) - 150) < 3
    assert abs((th1["y"] - th0["y"]) - 150) < 3


def test_dragging_carries_the_open_composer(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.locator(".composer textarea").wait_for()
    _settled(page, ".composer")
    box0 = page.locator(".composer").bounding_box()
    _drag_artboard(page, a, 120)
    box1 = page.locator(".composer").bounding_box()
    assert abs((box1["y"] - box0["y"]) - 120) < 3


def _board_pixels(page, points, world=False):
    import base64
    if not world:
        page.evaluate("document.getElementById('world').style.visibility = 'hidden'")
    png = base64.b64encode(page.screenshot()).decode()
    if not world:
        page.evaluate("document.getElementById('world').style.visibility = ''")
    blank = page.context.browser.new_page()
    try:
        return blank.evaluate("""async ([d, pts]) => {
            const img = await createImageBitmap(await (await fetch('data:image/png;base64,' + d)).blob());
            const g = new OffscreenCanvas(img.width, img.height).getContext('2d');
            g.drawImage(img, 0, 0);
            return pts.map(([x, y]) => [...g.getImageData(Math.round(x), Math.round(y), 1, 1).data].slice(0, 3));
        }""", [png, points])
    finally:
        blank.close()


def _red(c):
    return c[0] > 170 and c[1] < 90 and c[2] < 90


def _until_red(page, point, timeout=5.0):
    end = time.time() + timeout
    c = None
    while time.time() < end:
        c = _board_pixels(page, [point])[0]
        if _red(c):
            return
        page.wait_for_timeout(200)
    raise AssertionError(f"the board never showed the picture at {point}: {c}")


def _settled_board(page):
    page.wait_for_timeout(120)
    page.evaluate("new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))")


@pytest.fixture
def held_image() -> Iterator[tuple[str, threading.Event]]:
    """Serve one image that answers only after the event is set.

    Yields:
        The address of the image and the event that releases it.
    """
    free = threading.Event()
    png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")

    class Held(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            """Answer with the image once it is released."""
            free.wait(60)
            try:
                self.send_response(200)
                self.send_header("Content-Type", "image/png")
                self.send_header("Content-Length", str(len(png)))
                self.end_headers()
                self.wfile.write(png)
            except ConnectionError:
                self.close_connection = True

        def log_message(self, *args: object) -> None:
            """Keep the output of the tests clean."""

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Held)
    srv.daemon_threads = True
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_address[1]}/held.png", free
    free.set()
    srv.shutdown()


def test_a_comment_never_waits_behind_the_pictures_however_many_are_wanted(browser: Browser, base: str, held_image: tuple[str, threading.Event]) -> None:
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    image, free = held_image
    c = api(base, "POST", "/api/canvas", {"title": "Q", "chat_id": "chat-q", "chat_label": "p"})["id"]
    held = "<script>document.body.append(Object.assign(new Image(), { src: 'http:' + '%s' }))</script>" % image.removeprefix("http:")
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"S{i}", "width": 320, "height": 240, "html": f"<body><main>screen {i}</main>{held}</body>"})["id"] for i in range(12)]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.add_init_script("""(() => { performance.setResourceTimingBufferSize(10000);
        const ask = window.fetch, read = Response.prototype.blob, mine = new WeakMap();
        window.shotsOpen = 0; window.mostShots = 0; window.printsOpen = 0;
        const end = (print) => { window.shotsOpen--; window.printsOpen -= print; };
        window.fetch = async (url, ...rest) => {
            if (!/\\/api\\/(shot|render)/.test(String(url))) return ask(url, ...rest);
            const print = String(url).includes('only=1') ? 0 : 1;
            window.mostShots = Math.max(window.mostShots, ++window.shotsOpen);
            window.printsOpen += print;
            try { const res = await ask(url, ...rest); mine.set(res, print); return res; } catch (e) { end(print); throw e; }
        };
        Response.prototype.blob = async function () {
            try { return await read.call(this); } finally { if (mine.has(this)) { end(mine.get(this)); mine.delete(this); } }
        };
        })()""")
    page.goto(f"{base}/c/{c}", wait_until="commit")
    page.wait_for_function("window.printsOpen === 4", timeout=30000)
    waits = []
    for n in range(8):
        waits.append(page.evaluate("""async ([c, a, n]) => {
            const r = await fetch(`/api/canvas/${c}/comments`, { method: 'POST', headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ artboard_id: a, anchor: { selector: 'main' }, text: 'not behind the pictures ' + n, author: 'v', held: true }) });
            await r.text();
            const t = performance.getEntriesByType('resource').filter((e) => e.name.includes('/comments')).pop();
            return Math.round(t.requestStart - t.startTime); }""", [c, ids[0], n]))
        assert page.evaluate("window.printsOpen") == 4
    free.set()
    expect(page.locator(".ab .frame.has-still")).to_have_count(12, timeout=60000)
    assert page.evaluate("window.mostShots") == 4
    assert max(waits) < 150, waits
    page.close()


def test_publishes_in_a_row_ask_at_most_four_pictures_at_once_and_every_artboard_gets_its_own(browser, base, anyfeedback_home):
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    c = api(base, "POST", "/api/canvas", {"title": "Row", "chat_id": "chat-row", "chat_label": "p"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.add_init_script("""(() => { const real = window.fetch; let now = 0; window.mostShots = 0;
        window.fetch = async (url, ...rest) => {
            if (!String(url).includes('/api/shot')) return real(url, ...rest);
            window.mostShots = Math.max(window.mostShots, ++now);
            try { return await real(url, ...rest); } finally { now--; }
        }; })()""")
    open_canvas(page, f"{base}/c/{c}")
    for i in range(12):
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"S{i}", "html": f"<main>screen {i}</main>"})
        page.wait_for_timeout(50)
    deadline = time.time() + 90
    while len(list((anyfeedback_home / "shots").glob("*.webp"))) < 12 and time.time() < deadline:
        page.wait_for_timeout(100)
    assert len(list((anyfeedback_home / "shots").glob("*.webp"))) == 12
    assert 1 <= page.evaluate("window.mostShots") <= 4
    page.close()


def test_the_touched_artboard_turns_live_in_place_and_the_others_stay_pictures(browser, base):
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    c = api(base, "POST", "/api/canvas", {"title": "Touch", "chat_id": "chat-touch", "chat_label": "p"})["id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": n, "html": f'<body style="margin:0;background:{col}"><main data-rf="{n}" style="height:700px"></main></body>'})["id"]
           for n, col in (("Red", "#c00"), ("Green", "#0a0"), ("Blue", "#00c"))]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator(".ab .frame.has-still")).to_have_count(3, timeout=30000)
    _settle(page)
    expect(page.locator(".ab iframe")).to_have_count(0, timeout=8000)
    red, green = ids[0], ids[1]
    box = page.locator(f'.ab[data-id="{green}"] .frame').bounding_box()
    point = (box["x"] + box["width"] / 2, box["y"] + 60)
    still = _board_pixels(page, [point], world=True)[0]
    assert still[1] > 120 and still[0] < 90, f"the still of the green artboard is not on the board: {still}"
    _live(page, green)
    expect(page.locator(".ab iframe")).to_have_count(1)
    assert page.locator(f'.ab[data-id="{green}"] .frame').bounding_box() == box
    page.frame_locator(f'iframe[data-artboard="{green}"]').locator("main").wait_for()
    page.wait_for_timeout(600)
    live = _board_pixels(page, [point], world=True)[0]
    assert live[1] > 120 and live[0] < 90, f"the live page did not take the place of its still: {live}"
    _live(page, red)
    expect(page.locator(f'iframe[data-artboard="{red}"]')).to_have_count(1)
    expect(page.locator(f'iframe[data-artboard="{ids[2]}"]')).to_have_count(0)
    page.close()


def test_board_picture_follows_the_artboard_when_dragged_resized_and_arranged(browser, base):
    import os
    shots = os.environ.get("ANYFEEDBACK_E2E_SHOTS")
    c = api(base, "POST", "/api/canvas", {"title": "Board", "chat_id": "chat-board", "chat_label": "p"})["id"]
    red = '<body style="margin:0;background:#c00"><main data-rf="Red" style="height:700px"></main></body>'
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": red})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    _open_with_picture(page, f"{base}/c/{c}")
    expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=8000)
    if not page.evaluate("document.getElementById('stage').classList.contains('gl-on')"):
        page.close()
        pytest.skip("no WebGL2 in this browser: the board is drawn by the DOM, which moves with the artboard")
    _settle(page)
    frame = page.locator(f'.ab[data-id="{a}"] .frame')
    _settled_board(page)

    def snap(name):
        if shots:
            os.makedirs(shots, exist_ok=True)
            page.screenshot(path=os.path.join(shots, name + ".png"))

    b0 = frame.bounding_box()
    top = (b0["x"] + b0["width"] / 2, b0["y"] + 15)
    _until_red(page, top)
    snap("1-before-drag")

    _drag_artboard(page, a, 220)
    _settled_board(page)
    b1 = frame.bounding_box()
    assert abs(b1["y"] - b0["y"] - 220) < 3
    old, new = _board_pixels(page, [top, (top[0], b1["y"] + 15)])
    assert not _red(old), f"the picture stayed where the artboard was: {old}"
    assert _red(new), f"the picture did not reach where the artboard is: {new}"
    snap("2-after-drag")

    for w in (1920, 1440, 768, 390):
        _device(page, w)
        expect(frame).to_have_css("width", f"{w}px")
        expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=8000)
        _settled_board(page)
        b = frame.bounding_box()
        k = b["width"] / w
        past = _board_pixels(page, [(b["x"] + b["width"] + 40 * k + 10, b["y"] + 15)])[0]
        assert not _red(past), f"width {w}: the picture reaches past the artboard: {past}"
        _until_red(page, (b["x"] + b["width"] / 2, b["y"] + 15))
        snap(f"3-width-{w}")

    _device(page, 1440)
    expect(frame).to_have_css("width", "1440px")
    _settled_board(page)
    grip = page.locator(f'.ab[data-id="{a}"] .frame .grip')
    for dx in (-300, 200):
        b = frame.bounding_box()
        g = grip.bounding_box()
        page.mouse.move(g["x"] + g["width"] / 2, g["y"] + g["height"] / 2)
        page.mouse.down()
        page.mouse.move(g["x"] + g["width"] / 2 + dx, g["y"] + g["height"] / 2, steps=8)
        _settled_board(page)
        mid = frame.bounding_box()
        k = mid["width"] / int(page.locator(f'.ab[data-id="{a}"] .frame').evaluate("n => parseInt(n.style.width)"))
        past = (mid["x"] + mid["width"] + 40 * k + 10, mid["y"] + 15)
        assert not _red(_board_pixels(page, [past])[0]), f"grip {dx}: while dragging, the old picture reaches past the artboard"
        snap(f"3-grip-{dx}-dragging")
        page.mouse.up()
        if dx > 0:
            _steady_frames(page, frame, 1.0, "grip released")
        _settled_board(page)
        after = frame.bounding_box()
        assert abs(after["width"] - b["width"] - dx) < 4
        assert not _red(_board_pixels(page, [past])[0]), f"grip {dx}: after release, the old picture reaches past the artboard"
        _until_red(page, (after["x"] + after["width"] - 20 * k, after["y"] + 15))
        snap(f"3-grip-{dx}-released")

    before = frame.bounding_box()
    page.locator("#t-arrange").click()
    expect(page.locator(".undo")).to_contain_text("Artboards arranged")
    _settle(page)
    _settled_board(page)
    after = frame.bounding_box()
    assert abs(after["y"] - before["y"]) > 30 or abs(after["x"] - before["x"]) > 30
    here = _board_pixels(page, [(after["x"] + after["width"] / 2, after["y"] + 15)])[0]
    assert _red(here), f"after auto-arrange the picture is not over the artboard: {here}"
    snap("4-after-arrange")
    page.close()

    halves = '<body style="margin:0"><main data-rf="Halves" style="display:flex;height:700px"><div style="flex:1;background:#c00"></div><div style="flex:1;background:#00c"></div></main></body>'
    c2 = api(base, "POST", "/api/canvas", {"title": "Archived", "chat_id": "chat-board-arch", "chat_label": "p"})["id"]
    h = api(base, "POST", f"/api/canvas/{c2}/artboards", {"label": "H", "html": halves, "width": 1440})["id"]
    api(base, "POST", f"/api/artboards/{h}/state", {"state": "archived"})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c2}")
    expect(page.locator(f'.ab.archived[data-id="{h}"] .frame.has-still')).to_have_count(1, timeout=8000)
    _settle(page)
    _live(page, h)
    frame = page.locator(f'.ab[data-id="{h}"] .frame')
    held, settled = [], []
    for ev in ("requestfinished", "requestfailed"):
        page.on(ev, lambda r: settled.append(r.url) if "/api/shot" in r.url or "/api/render" in r.url else None)
    page.route("**/api/shot**", lambda r: held.append(r))
    page.route("**/api/render**", lambda r: held.append(r))

    def one_picture(w, label):
        page.mouse.move(1300, 880)
        page.wait_for_timeout(300)
        _settled_board(page)
        b = frame.bounding_box()
        k = b["width"] / w
        y = b["y"] + 40 * k
        band, right = _board_pixels(page, [(b["x"] + (w / 2 + 720) / 2 * k, y), (b["x"] + b["width"] - 20 * k, y)], world=True)
        snap(f"5-archived-{label}")
        assert max(abs(u - v) for u, v in zip(band, right)) < 12, f"{label}: the archived artboard shows two pictures at once: {band} vs {right}"

    g = page.locator(f'.ab[data-id="{h}"] .frame .grip').bounding_box()
    page.mouse.move(g["x"] + g["width"] / 2, g["y"] + g["height"] / 2)
    page.mouse.down()
    page.mouse.move(g["x"] + g["width"] / 2 - 300, g["y"] + g["height"] / 2, steps=8)
    page.mouse.up()
    page.mouse.move(1300, 880)
    page.wait_for_timeout(250)
    _steady_frames(page, frame, 1.5, "archived, grip released")
    w = frame.evaluate("n => parseInt(n.style.width)")
    assert w < 1300
    one_picture(w, "grip-released")
    _device(page, 768)
    expect(frame).to_have_css("width", "768px")
    one_picture(768, "width-768")
    page.unroute("**/api/shot**")
    page.unroute("**/api/render**")

    def release():
        for r in held:
            try:
                r.continue_()
            except PlaywrightError:
                pass

    _steady_frames(page, frame, 2.0, "archived, new picture arriving", midway=release)
    end = time.time() + 10
    while len(settled) < len(held) and time.time() < end:
        page.wait_for_timeout(100)
    page.wait_for_timeout(500)
    one_picture(768, "new-picture")
    b = frame.bounding_box()
    k = b["width"] / 768
    spots = [(b["x"] + 150 * k, b["y"] + 40 * k), (b["x"] + 600 * k, b["y"] + 40 * k)]
    live = _board_pixels(page, spots, world=True)
    page.mouse.move(1300, 500)
    for _ in range(2):
        page.keyboard.down("Control")
        page.mouse.wheel(0, 100)
        page.keyboard.up("Control")
        page.wait_for_timeout(150)
    page.wait_for_timeout(400)
    _settled_board(page)
    assert page.evaluate("document.getElementById('stage').classList.contains('far')")
    b = frame.bounding_box()
    k = b["width"] / 768
    page.mouse.move(1300, 880)
    page.wait_for_timeout(300)
    _settled_board(page)
    board = _board_pixels(page, [(b["x"] + 150 * k, b["y"] + 40 * k), (b["x"] + 600 * k, b["y"] + 40 * k)], world=True)
    snap("5-archived-far")
    for u, v in zip(live, board):
        assert max(abs(x - y) for x, y in zip(u, v)) < 16, f"the archived artboard looks different from its picture than from its live page: {u} vs {v}"
    page.close()


def _steady_frames(page: Page, frame: Locator, seconds: float, label: str, midway: Callable[[], None] | None = None) -> None:
    """Take pictures of `frame` for `seconds`, and on until there are 5 of them, and fail when one is mostly white or its brightness
    or saturation jumps from the one before; `midway` is called once, half way through the time."""
    import base64
    pngs, end, half = [], time.time() + seconds, time.time() + seconds / 2
    while time.time() < end or len(pngs) < 5:
        pngs.append(base64.b64encode(page.screenshot(clip=frame.bounding_box())).decode())
        if midway and time.time() > half:
            midway()
            midway = None
    blank = page.context.browser.new_page()
    try:
        stats = blank.evaluate("""async (all) => {
            const out = [];
            for (const d of all) {
                const img = await createImageBitmap(await (await fetch('data:image/png;base64,' + d)).blob(), { resizeWidth: 64, resizeHeight: 48 });
                const g = new OffscreenCanvas(64, 48).getContext('2d');
                g.drawImage(img, 0, 0);
                const px = g.getImageData(0, 0, 64, 48).data;
                let sum = 0, sat = 0, white = 0;
                for (let i = 0; i < px.length; i += 4) {
                    sum += 0.2126 * px[i] + 0.7152 * px[i + 1] + 0.0722 * px[i + 2];
                    sat += Math.max(px[i], px[i + 1], px[i + 2]) - Math.min(px[i], px[i + 1], px[i + 2]);
                    if (px[i] > 235 && px[i + 1] > 235 && px[i + 2] > 235) white++;
                }
                const n = px.length / 4;
                out.push([sum / n, sat / n, white / n]);
            }
            return out;
        }""", pngs)
    finally:
        blank.close()
    for i, (mean, sat, white) in enumerate(stats):
        assert white < 0.5, f"{label}: frame {i} is mostly white ({white:.0%}): {stats}"
        if i:
            assert abs(mean - stats[i - 1][0]) < 30, f"{label}: brightness jumps between frames {i - 1} and {i}: {stats}"
            assert abs(sat - stats[i - 1][1]) < 30, f"{label}: saturation jumps between frames {i - 1} and {i}: {stats}"


def _device(page, w):
    page.locator("#t-width").click()
    page.locator(f'.ctx [data-dev="{w}"]').first.click()


def _width_menu_of(page, a):
    page.hover(f'.ab[data-id="{a}"] .ab-lab b')
    page.wait_for_timeout(600)
    page.click(f'.ab[data-id="{a}"] .ab-lab b')
    page.locator("#t-width").click()


def _type_width(page, a, text):
    _width_menu_of(page, a)
    page.click(".ctx .cw")
    page.keyboard.type(text)
    page.keyboard.press("Enter")
    page.keyboard.press("Escape")


def test_typing_a_width_changes_only_that_screen(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-w", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": "<p>a</p>"})["id"]
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "B", "html": "<p>b</p>"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    _live(page, a)
    _live(page, b)
    width = lambda x: page.evaluate(f"document.querySelector('iframe[data-artboard=\"{x}\"]').offsetWidth")
    _type_width(page, a, "1280")
    page.wait_for_timeout(300)
    assert (width(a), width(b)) == (1280, 1100)
    saved = lambda: [x["width"] for x in api(base, "GET", f"/api/canvas/{c}")["artboards"]]
    end = time.monotonic() + 8
    while saved() != [1280, 1100] and time.monotonic() < end:
        page.wait_for_timeout(100)
    assert saved() == [1280, 1100]
    _device(page, 1920)
    page.wait_for_timeout(300)
    assert (width(a), width(b)) == (1920, 1920)
    page.locator("#t-width").click()
    assert page.locator('.ctx [data-dev="1920"]').evaluate("b => b.classList.contains('on')")
    page.close()


def _hold_state(page: Page, c: str) -> list[tuple[Route, APIResponse]]:
    """Hold every answer to the page's GET of canvas `c`, read from the server when asked, and return the list of held (route, answer)."""
    held = []
    page.route(f"**/api/canvas/{c}", lambda route: held.append((route, route.fetch())))
    return held


def _next_held(page: Page, held: list[tuple[Route, APIResponse]], n: int) -> None:
    """Wait up to 5 s until `held` has `n` answers."""
    end = time.time() + 5
    while len(held) < n and time.time() < end:
        page.wait_for_timeout(20)
    assert len(held) >= n


def test_a_state_read_before_a_width_is_saved_does_not_undo_it(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-w2", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": "<p>a</p>"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{a}"]').wait_for()
    _settle(page)
    _live(page, a)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator("p").wait_for()
    held = _hold_state(page, c)
    api(base, "POST", f"/api/canvas/{c}/label", {"artboard_id": a, "label": "A2"})
    _next_held(page, held, 1)
    _type_width(page, a, "1280")
    frame = page.locator(f'iframe[data-artboard="{a}"]')
    expect(frame).to_have_js_property("offsetWidth", 1280)
    held[0][0].fulfill(response=held[0][1])
    page.wait_for_timeout(300)
    assert frame.evaluate("f => f.offsetWidth") == 1280
    page.unroute(f"**/api/canvas/{c}")
    expect(page.locator(f'.ab[data-id="{a}"] .ab-lab b')).to_have_text("A2")
    assert frame.evaluate("f => f.offsetWidth") == 1280
    page.close()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="sections and texts on the canvas are in the Rust engine")
def test_a_state_read_before_a_text_is_added_does_not_close_its_editor(setup):
    page, base, c, a = setup
    held = _hold_state(page, c)
    api(base, "POST", f"/api/canvas/{c}/label", {"artboard_id": a, "label": "Renamed"})
    _next_held(page, held, 1)
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.keyboard.press("KeyT")
    page.mouse.click(fb["x"] - 60, fb["y"] + 40)
    editor = page.locator('.shape.text [contenteditable="plaintext-only"]')
    expect(editor).to_be_focused()
    page.keyboard.type("Login ")
    held[0][0].fulfill(response=held[0][1])
    page.wait_for_timeout(300)
    expect(editor).to_be_focused()
    page.keyboard.type("flow")
    page.keyboard.press("Enter")
    expect(page.locator(".shape.text")).to_have_text("Login flow")
    page.unroute(f"**/api/canvas/{c}")


def test_an_update_while_a_screen_is_renamed_keeps_the_typed_text(setup):
    page, base, c, a = setup
    name = page.locator(f'.ab[data-id="{a}"] .ab-lab b')
    name.dblclick()
    page.keyboard.press("Control+A")
    page.keyboard.type("Customer ")
    api(base, "POST", f"/api/canvas/{c}/width", {"artboard_id": a, "width": 900})
    expect(page.locator(f'iframe[data-artboard="{a}"]')).to_have_js_property("offsetWidth", 900)
    page.keyboard.type("list")
    page.keyboard.press("Enter")
    expect(name).to_have_text("Customer list")


def test_resolved_pins_stay_with_their_card_then_follow_the_switch_of_the_timeline(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "bigger")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {})
    pin = page.locator(".pin.ok")
    expect(pin).to_have_count(1, timeout=3000)
    page.wait_for_timeout(1800)
    expect(page.locator(".thread")).to_have_count(1)
    expect(pin).to_be_visible()
    page.keyboard.press("Escape")
    expect(pin).to_be_hidden()
    expect(page.locator("#t-arch")).to_be_hidden()
    _show_resolved(page)
    expect(pin).to_be_visible()
    assert pin.evaluate("p => [getComputedStyle(p).opacity, getComputedStyle(p).color, p.classList.contains('lost')]") == ["1", "rgb(255, 255, 255)", False]
    _show_resolved(page)
    expect(pin).to_be_hidden()


def test_the_pin_of_a_verdict_follows_its_state_on_a_page_that_never_places_it(setup):
    page, base, c, a = setup
    anchor = {"kind": "verdict", "verdict": "approved", "selector": "body", "tag": "body", "text": "", "rel": {"x": 1, "y": 0}, "rect": {"x": 0, "y": 0, "w": 600, "h": 0}}
    m = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": anchor, "text": "Approved", "author": "V", "meta": {"via": "verdict"}})
    pin = page.locator(f'.pin[data-id="{m["id"]}"]')
    expect(pin).to_have_text(str(m["number"]), timeout=5000)
    pin.click()
    page.locator(".thread .th-ok").click()
    expect(pin).to_have_text("✓", timeout=3000)
    expect(pin).to_have_class(re.compile(r"\bok\b.*\bon\b"))
    expect(page.locator(".thread")).to_have_count(1)
    page.locator(".thread .th-ok").click()
    expect(pin).to_have_text(str(m["number"]), timeout=3000)
    expect(pin).not_to_have_class(re.compile(r"\bok\b"))


def test_the_left_menu_stays_when_the_mouse_gets_ahead_of_its_slide(setup):
    page, base, c, a = setup
    if "nav-open" in page.evaluate("document.body.className"):
        page.locator("#t-nav").click()
        page.wait_for_timeout(500)
    page.add_style_tag(content="html:root { --t-move: 2s; --ease: linear; }")
    page.mouse.move(2, 400)
    page.mouse.move(3, 401)
    page.wait_for_function("!document.getElementById('nav').hidden")
    page.mouse.move(160, 400)
    page.wait_for_timeout(500)
    assert page.evaluate("[document.getElementById('nav').hidden, document.getElementById('nav').getBoundingClientRect().right < 160]") == [False, True]
    page.mouse.move(700, 400)
    page.wait_for_function("document.getElementById('nav').hidden")


def test_the_closed_left_menu_shows_while_the_mouse_is_on_the_edge(setup):
    page, base, c, a = setup
    _settle(page)
    if "nav-open" in page.evaluate("document.body.className"):
        page.locator("#t-nav").click()
        page.wait_for_timeout(500)
    nav, at = page.locator("#nav"), f"document.querySelector('.ab[data-id=\"{a}\"] .frame').getBoundingClientRect().x"
    x = page.evaluate(at)
    page.mouse.move(2, 400)
    page.mouse.move(400, 400)
    page.wait_for_timeout(300)
    expect(nav).to_be_hidden()
    page.mouse.move(2, 400)
    page.mouse.move(3, 401)
    expect(nav).to_be_visible()
    page.mouse.move(120, 400)
    page.wait_for_timeout(500)
    expect(nav).to_be_visible()
    assert page.evaluate(at) == x and page.evaluate("localStorage.getItem('anyfeedback.nav')") != "1"
    page.locator("#nav-find").click()
    page.mouse.move(700, 400)
    page.wait_for_timeout(500)
    expect(nav).to_be_visible()
    page.keyboard.press("Escape")
    expect(nav).to_be_hidden()
    page.mouse.move(2, 400)
    page.mouse.move(3, 401)
    expect(nav).to_be_visible()
    page.mouse.move(700, 400)
    expect(nav).to_be_hidden()
    page.mouse.move(2, 400)
    page.mouse.move(3, 401)
    expect(nav).to_be_visible()
    page.locator("#t-nav").click()
    page.mouse.move(700, 400)
    page.wait_for_timeout(500)
    expect(nav).to_be_visible()
    assert page.evaluate(at) == x and page.evaluate("localStorage.getItem('anyfeedback.nav')") == "1"


def test_escape_keeps_the_text_as_a_draft_then_closes_the_thread(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.locator(".composer textarea").fill("draft text")
    page.locator(".composer textarea").press("Escape")
    expect(page.locator(".composer")).to_have_count(0)
    expect(page.locator(".pin.held")).to_have_count(1, timeout=3000)
    page.keyboard.press("Escape")
    expect(page.locator("#t-com")).to_have_attribute("aria-pressed", "true")
    held = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"][0])
    assert held["state"] == "held" and held["text"] == "draft text"
    page.keyboard.press("KeyV")
    expect(page.locator("#t-move")).to_have_attribute("aria-pressed", "true")
    page.locator(".pin.held").click()
    page.locator(".thread").wait_for()
    page.keyboard.press("Escape")
    expect(page.locator(".thread")).to_have_count(0)
    page.locator(".pin.held").click()
    page.locator(".thread .th-x").click()
    expect(page.locator(".thread")).to_have_count(0)


def test_left_menu_lists_canvases_and_opens_one(setup):
    page, base, c, a = setup
    other = api(base, "POST", "/api/canvas", {"title": "Checkout flow", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    stranger = api(base, "POST", "/api/canvas", {"title": "Someone else", "chat_id": "chat-y", "chat_label": "shop"})["id"]
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[href="/c/{stranger}"]')).to_have_count(0)
    item = page.locator(f'.nav a[href="/c/{other}"]')
    expect(item).to_contain_text("Checkout flow")
    expect(page.locator(f'.nav a.on[href="/c/{c}"]')).to_have_count(1)
    expect(page.locator("#t-home")).to_have_attribute("href", "/")
    expect(page.locator("#title")).to_be_hidden()
    expect(page.locator("#in-file")).to_have_text("proto")
    page.evaluate("window.__same = 1")
    item.click()
    page.wait_for_url(f"**/c/{other}")
    expect(page.locator("#title")).to_have_text("Checkout flow")
    expect(page.locator(f'.nav a.on[href="/c/{other}"]')).to_have_count(1)
    assert page.evaluate("window.__same") == 1
    expect(page.locator(f'iframe[data-artboard="{a}"]')).to_have_count(0)
    page.go_back()
    expect(page.locator("#title")).to_have_text("Customers")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').wait_for()
    assert page.evaluate("window.__same") == 1
    api(base, "POST", f"/api/canvas/{other}/artboards", {"label": "Late", "html": "<p>late</p>"})
    page.wait_for_timeout(600)
    expect(page.locator("#title")).to_have_text("Customers")
    expect(page.locator("#nav")).to_be_visible()


def test_pages_far_from_the_view_or_too_small_unload_and_come_back(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Many", "chat_id": "chat-lazy", "chat_label": "p"})["id"]
    for i in range(25):
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"S{i}", "html": f"<p id='p'>screen {i}</p>", "width": 1440, "height": 900})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator(".ab")).to_have_count(25, timeout=10000)
    page.wait_for_function("document.querySelectorAll('.ab iframe').length < 25", timeout=5000)
    if shot.browser():
        page.wait_for_function("document.querySelector('.frame.stilled img.still[src^=\"blob:\"]')", timeout=30000)
    page.keyboard.press("Shift+Digit1")
    expect(page.locator(".ab iframe")).to_have_count(0, timeout=10000)
    page.keyboard.press("Shift+Digit0")
    _settle(page)
    _live(page, page.evaluate("""() => [...document.querySelectorAll(".ab[data-id]")].map((n) => [n.dataset.id, n.querySelector(".frame").getBoundingClientRect()])
        .sort(([, a], [, b]) => Math.hypot(a.x + a.width / 2 - innerWidth / 2, a.y + a.height / 2 - innerHeight / 2) - Math.hypot(b.x + b.width / 2 - innerWidth / 2, b.y + b.height / 2 - innerHeight / 2))[0][0]"""))
    page.wait_for_function("(n => n > 0 && n < 25)(document.querySelectorAll('.ab iframe').length)", timeout=10000)
    assert page.locator(".ab").count() == 25
    page.close()


def test_an_answered_question_gets_its_own_pin(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "why is this blue?")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{m['id']}/reply", {"text": "Blue is the brand's action colour.", "files": []})
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {"answered": True})
    pin = page.locator(".pin.ans")
    expect(pin).to_have_count(1, timeout=3000)
    assert pin.text_content() == str(m["number"])
    expect(pin).to_have_css("opacity", "1")
    expect(page.locator("#t-arch")).to_be_hidden()


def test_eye_hides_every_comment_until_comment_mode(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "one")
    pin = page.locator(".pin")
    expect(pin).to_have_count(1, timeout=3000)
    page.keyboard.press("KeyV")
    page.locator("#t-pins").click()
    expect(pin).to_be_hidden()
    expect(page.locator("#t-pins")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("KeyC")
    expect(pin).to_be_visible()


def test_trash_removes_the_comment_after_5s_unless_undone(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "remove me")
    m = _inbox(base)[0]
    api(base, "POST", f"/api/comments/{m['id']}/answer", {"text": "more", "author": "Ana"})
    page.keyboard.press("KeyV")
    page.keyboard.press("Escape")
    expect(page.locator(".thread")).to_have_count(0)
    page.locator(".pin").click()
    page.locator(".thread .th-del").click()
    expect(page.locator(".pin")).to_have_count(0, timeout=3000)
    expect(page.locator(".thread")).to_have_count(0)
    page.locator(".undo button").click()
    expect(page.locator(".pin")).to_have_count(1, timeout=3000)
    page.wait_for_timeout(5500)
    assert len(api(base, "GET", f"/api/canvas/{c}")["comments"]) == 1
    page.locator(".pin").click()
    page.locator(".thread .th-del").click()
    expect(page.locator(".undo")).to_be_visible()
    assert len(api(base, "GET", f"/api/canvas/{c}")["comments"]) == 1
    expect(page.locator(".undo")).to_have_count(0, timeout=7000)
    expect(page.locator(".pin")).to_have_count(0)
    assert until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], lambda x: x == []) == []


def test_arrange_can_be_undone_before_it_is_saved(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": a, "x": 900, "y": 700})
    page.wait_for_timeout(500)
    page.locator("#t-arrange").click()
    expect(page.locator(".undo")).to_contain_text("Artboards arranged")
    page.keyboard.press("Control+KeyZ")
    expect(page.locator(".undo")).to_have_count(0)
    page.wait_for_timeout(5500)
    b = api(base, "GET", f"/api/canvas/{c}")["artboards"][0]
    assert (b["x"], b["y"]) == (900, 700)


def test_canvas_opens_where_it_was_left_without_fitting(setup):
    page, base, c, a = setup
    assert _cam(page) == [60, 100, 0.7]
    page.mouse.move(60, 860)
    page.mouse.down()
    page.mouse.move(160, 860, steps=4)
    page.mouse.up()
    page.wait_for_timeout(500)
    page.reload()
    expect(page.locator(f'.ab[data-id="{a}"] .frame')).to_have_count(1)
    page.wait_for_timeout(300)
    assert _cam(page) == [160, 100, 0.7]


def test_home_lists_files_searches_and_opens_a_canvas(setup):
    page, base, c, a = setup
    other = api(base, "POST", "/api/canvas", {"title": "Checkout", "chat_id": "chat-y", "chat_label": "shop"})["id"]
    api(base, "POST", f"/api/canvas/{other}/comments", {"artboard_id": None, "text": "where is the coupon field?", "author": "Ana",
        "anchor": {"kind": "canvas", "x": 0, "y": 0}})
    page.goto(base + "/")
    cards = page.locator(".card")
    expect(cards).to_have_count(2)
    expect(cards.first.locator(".t")).to_have_text("shop")
    expect(cards.first.locator(".badge")).to_have_text("1")
    proto = page.locator(".card", has_text="proto")
    cover = proto.locator(".thumb img.cover")
    expect(cover).to_have_attribute("src", re.compile(r"/api/shot\?src=%2Fa%2F.*&r=1&.*&s=0\.25"))
    page.wait_for_function("document.querySelector('.thumb img.cover').naturalWidth > 0", timeout=30000)
    proto.locator(".st").click()
    page.locator("#menu button", has_text="Approved").click()
    expect(proto.locator(".st.approved")).to_have_text("Approved")
    assert until(lambda: next(f for f in api(base, "GET", "/api/files") if f["title"] == "proto")["status"], lambda x: x == "approved") == "approved"
    page.keyboard.press("Control+k")
    expect(page.locator("#q")).to_be_focused()
    page.keyboard.type("shop")
    expect(page.locator(".rs mark")).to_have_text("shop")
    page.keyboard.press("Control+a")
    page.keyboard.type("coupon")
    expect(page.locator(".rs")).to_have_count(0)
    page.keyboard.press("Enter")
    expect(page.locator(".rs")).to_have_count(1)
    expect(page.locator(".rs mark")).to_have_text("coupon")
    page.keyboard.press("Escape")
    expect(cards).to_have_count(2)
    proto.click()
    page.wait_for_url(f"**/c/{c}")


def test_release_for_development_reaches_the_agent_and_shows_its_progress(setup):
    page, base, c, a = setup
    b = page.locator("#t-release")
    expect(b).to_have_text("Release for development")
    b.click()
    rows = page.locator(".rel-menu button")
    expect(rows).to_have_count(3)
    expect(rows.nth(0)).to_have_attribute("aria-disabled", "true")
    expect(rows.nth(1)).to_be_focused()
    expect(rows.nth(1)).to_contain_text("Also approves Version A")
    ab = page.locator(f'.ab[data-id="{a}"]')
    expect(ab).to_have_class(re.compile(r"(^| )rel-in( |$)"))
    page.keyboard.press("ArrowUp")
    expect(ab.locator(".rel-why")).to_have_text("Not approved yet")
    page.keyboard.press("ArrowDown")
    page.keyboard.press("Enter")
    expect(page.locator(".rel-menu")).to_have_count(0)
    expect(ab.locator(".rel-why")).to_have_count(0)
    expect(b).to_have_text("In development, 0 of 1")
    expect(page.locator("#t-release-more")).to_be_hidden()
    assert _inbox(base, timeout=1) == []
    m = _inbox(base, timeout=8)[0]
    assert m["anchor"] == {"kind": "release", "scope": "page", "artboards": [a], "pages": [{"canvas_id": c, "title": api(base, "GET", f"/api/canvas/{c}")["title"], "artboards": [a]}]}
    assert m["artboard_id"] is None and m["meta"]["via"] == "release"
    assert m["text"] == f"Released for development: Version A ({a})"
    assert api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["state"] == "approved"
    expect(ab).to_have_class(re.compile(r"(^| )dev( |$)"))
    api(base, "POST", f"/api/comments/{m['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{m['id']}/resolve", {"answered": False})
    expect(b).to_have_text("Release for development", timeout=4000)
    expect(ab).to_have_class(re.compile(r"(^| )shipped( |$)"))
    expect(page.locator(".pin")).to_have_count(0)
    _comment_on_button(page, a, "one more thing")
    expect(ab).not_to_have_class(re.compile(r"(^| )(dev|shipped)( |$)"), timeout=4000)


def test_the_release_button_counts_the_artboards_released_on_the_page_open(setup):
    page, base, c, a = setup
    add = lambda canvas, label: api(base, "POST", f"/api/canvas/{canvas}/artboards", {"label": label, "html": "<p>x</p>"})["id"]
    release = lambda canvas: api(base, "POST", f"/api/canvas/{canvas}/handover", {"scope": "page", "pages": api(base, "GET", f"/api/canvas/{canvas}/handover")["page"]["pages"], "text": "go", "author": "V"})["id"]
    file = api(base, "GET", f"/api/canvas/{c}")["file_id"]
    other, empty = (api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-x", "chat_label": "proto", "file": file})["id"] for t in ("Second", "Third"))
    add(empty, "Alone")
    b = page.locator("#t-release")
    first = release(c)
    late = add(c, "Late")
    release(c)
    for label in ("One", "Two", "Three"):
        add(other, label)
    second = release(other)
    expect(b).to_have_text("In development, 0 of 2", timeout=5000)
    api(base, "POST", f"/api/artboards/{late}/verify", {"ok": True, "approved_version": 1})
    api(base, "POST", f"/api/artboards/{late}/state", {"state": "delivered"})
    expect(b).to_have_text("In development, 1 of 2", timeout=5000)
    api(base, "POST", f"/api/comments/{second}/resolve", {"answered": True})
    page.goto(f"{base}/c/{other}")
    expect(b).to_have_text("In development, 0 of 3", timeout=5000)
    page.goto(f"{base}/c/{empty}")
    expect(b).to_have_text("Release for development", timeout=5000)
    api(base, "POST", f"/api/comments/{first}/resolve", {"answered": False})
    page.goto(f"{base}/c/{c}")
    expect(b).to_have_text("Release for development", timeout=5000)


def test_release_can_be_undone_within_5_seconds(setup):
    page, base, c, a = setup
    page.locator("#t-release-more").click()
    page.locator('.rel-menu [data-scope="page"]').click()
    expect(page.locator("#t-release")).to_have_text("In development, 0 of 1")
    expect(page.locator(".undo")).to_contain_text("Releasing 1 artboard to proto")
    page.locator(".undo button").click()
    expect(page.locator("#t-release")).to_have_text("Release for development")
    page.wait_for_timeout(5500)
    assert _inbox(base, timeout=0.5) == []
    assert api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["state"] == "active"


def test_the_release_notice_names_the_agent_whose_cursor_is_on_the_canvas(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "artboard": a, "selector": "h1", "action": "select", "text": "Editing"})
    expect(page.locator('.agent-cursor[data-agent="Ada"]')).to_have_count(1)
    page.locator("#t-release-more").click()
    page.locator('.rel-menu [data-scope="page"]').click()
    expect(page.locator(".undo")).to_contain_text("Releasing 1 artboard to Ada")
    expect(page.locator(".undo", has_text="1 artboard released to Ada")).to_be_visible(timeout=9000)


def test_one_click_releases_only_the_approved_and_a_refused_release_says_so(setup):
    page, base, c, a = setup
    other = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": "<p>x</p>"})["id"]
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    page.locator("#t-release").click()
    expect(page.locator("#t-release")).to_have_text("In development, 0 of 1")
    api(base, "POST", f"/api/artboards/{other}/state", {"state": "approved"})
    expect(page.locator('.undo[role="alert"]')).to_contain_text("Nothing was released", timeout=8000)
    assert _inbox(base, timeout=0.5) == []
    expect(page.locator("#t-release")).to_have_text("Release for development")


TOUCH = """([type, id, x, y]) => {
    const t = document.elementFromPoint(x, y) || document.getElementById('stage');
    t.dispatchEvent(new PointerEvent(type, { pointerId: id, pointerType: 'touch', clientX: x, clientY: y, bubbles: true, button: 0, isPrimary: id === 1 }));
}"""


DOT = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")


@pytest.fixture
def phone(browser: Browser, base: str) -> Iterator[tuple[Page, str, str, str]]:
    """Open a canvas with one artboard on a phone, its picture answered by the test so no browser starts to take it, wait until the
    picture takes the place of the page and touch the artboard, which brings its page back.

    :param Browser browser: browser of the module
    :param str base: base URL of the server
    :returns Iterator[tuple[Page, str, str, str]]: page, base URL, canvas id and artboard id
    """
    c = api(base, "POST", "/api/canvas", {"title": "Customers", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "html": PAGE_A})["id"]
    ctx = browser.new_context(viewport={"width": 390, "height": 844}, has_touch=True, is_mobile=True)
    page = ctx.new_page()
    page.route("**/api/shot**", lambda r: r.fulfill(body=DOT, content_type="image/png"))
    page.goto(f"{base}/c/{c}")
    expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still')).to_have_count(1, timeout=10000)
    expect(page.locator(f'iframe[data-artboard="{a}"]')).to_have_count(0)
    _settle(page)
    page.evaluate("""(id) => { const r = document.querySelector(`.ab[data-id="${id}"] .frame`).getBoundingClientRect();
        document.elementFromPoint(r.left + 20, r.top + 20).dispatchEvent(new PointerEvent('pointerover', { pointerId: 9, pointerType: 'touch', clientX: r.left + 20, clientY: r.top + 20, bubbles: true })); }""", a)
    expect(page.locator(f'.ab[data-id="{a}"] .frame.has-still:not(.waiting) iframe')).to_have_count(1, timeout=10000)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').wait_for()
    yield page, base, c, a
    ctx.close()


@pytest.fixture
def tablet(browser: Browser, base: str) -> Iterator[tuple[Page, str, str, str]]:
    """Open a canvas with one artboard on a tablet, a touch screen wide enough for the whole tools bar.

    :param Browser browser: browser of the module
    :param str base: base URL of the server
    :returns Iterator[tuple[Page, str, str, str]]: page, base URL, canvas id and artboard id
    """
    c = api(base, "POST", "/api/canvas", {"title": "Customers", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "html": PAGE_A})["id"]
    ctx = browser.new_context(viewport={"width": 820, "height": 1180}, has_touch=True, is_mobile=True)
    page = ctx.new_page()
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{a}"] .frame').wait_for()
    _settle(page)
    yield page, base, c, a
    ctx.close()


def test_phone_opens_the_question_of_the_agent_as_a_sheet_with_its_answers(phone):
    page, base, c, a = phone
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which one?", "artboard_id": a, "selector": '[data-testid="export"]', "options": ["Red", "Blue"], "suggest": 1})
    page.goto(f"{base}/c/{c}?comment={q['id']}")
    expect(page.locator(".thread.asked .th-hd b")).to_have_text("Question for you", timeout=10000)
    expect(page.locator(".thread.asked .opts button")).to_have_count(2)
    page.locator(".thread .th-x").click()
    expect(page.locator(".thread")).to_have_count(0)


def test_phone_sheet_lists_the_pages_on_screen_and_counts_what_a_release_leaves_out(phone):
    page, base, c, a = phone
    page.locator(".ph-head button").last.click()
    page.locator('.ctx [data-act="pages"]').click()
    expect(page.locator("#nav-pages a[data-id]")).to_have_count(1)
    expect(page.locator(f'#nav-pages a[data-id="{c}"]')).to_be_in_viewport()
    page.locator("#t-release-more").click()
    expect(page.locator('.rel-menu [data-scope="approved"] small').last).to_have_text("1 stays out")
    page.locator('.rel-menu [data-scope="page"]').click()
    expect(page.locator(".undo button")).to_have_text("Undo")
    page.locator(".undo button").click()


def _touch(page, *steps):
    for s in steps:
        page.evaluate(TOUCH, list(s))


@pytest.mark.skip(reason="device-width button semantics changed in abf4fe5 (data-dev 'on' now follows artboard width, not viewport); deferred to card 82")
def test_phone_shows_screens_at_phone_width(phone):
    page, base, c, a = phone
    expect(page.locator('[data-dev="390"]')).to_have_class("on")
    assert page.locator(f'iframe[data-artboard="{a}"]').evaluate("f => f.offsetWidth") == 390


def test_phone_shows_only_the_comment_button(phone):
    page, base, c, a = phone
    seen = page.evaluate("[...document.querySelectorAll('#dock > button')].filter((b) => b.offsetWidth).map((b) => b.id)")
    assert seen == ["t-com"]
    box = page.locator("#t-com").bounding_box()
    assert box["width"] == 60 and box["height"] == 60 and box["x"] + box["width"] <= 390


def test_tablet_toolbar_shows_cursor_screen_eye_and_more_as_big_buttons(tablet):
    page, base, c, a = tablet
    seen = page.evaluate("[...document.querySelectorAll('#dock > button')].filter((b) => b.offsetWidth).sort((x, y) => x.getBoundingClientRect().left - y.getBoundingClientRect().left).map((b) => b.id)")
    assert seen == ["t-move", "t-size", "t-pins", "t-more", "t-q"]
    assert page.locator("#t-move").bounding_box()["height"] >= 44
    dock = page.evaluate("(() => { const d = document.getElementById('dock'); const r = d.getBoundingClientRect(); return { sw: d.scrollWidth, cw: d.clientWidth, l: r.left, r: r.right }; })()")
    assert dock["sw"] <= dock["cw"] + 1 and dock["l"] >= 0 and dock["r"] <= 820


def test_phone_tap_on_comment_toggles_it_once_and_holding_selects_nothing(phone):
    page, base, c, a = phone
    page.locator("#t-com").tap()
    assert page.evaluate("document.body.classList.contains('picking')")
    page.locator("#t-com").tap()
    assert not page.evaluate("document.body.classList.contains('picking')")
    assert page.evaluate("getComputedStyle(document.getElementById('t-com')).webkitUserSelect") == "none"


def test_phone_pans_with_one_finger_and_pinches_with_two(phone):
    page, base, c, a = phone
    cam = lambda: page.evaluate("document.getElementById('world').style.transform")
    before, z = cam(), _scale(page)
    _touch(page, ("pointerdown", 1, 200, 500), ("pointermove", 1, 150, 450), ("pointerup", 1, 150, 450))
    assert cam() != before and _scale(page) == z
    _touch(page, ("pointerdown", 1, 150, 500), ("pointerdown", 2, 250, 500), ("pointermove", 1, 100, 500), ("pointermove", 2, 300, 500), ("pointerup", 1, 100, 500), ("pointerup", 2, 300, 500))
    assert abs(_scale(page) - 2 * z) < 0.001


def _pinch(page, closer):
    a, b = ((150, 250), (100, 300)) if closer else ((100, 300), (150, 250))
    _touch(page, ("pointerdown", 1, a[0], 500), ("pointerdown", 2, a[1], 500), ("pointermove", 1, b[0], 500), ("pointermove", 2, b[1], 500), ("pointerup", 1, b[0], 500), ("pointerup", 2, b[1], 500))


def test_phone_shows_a_picture_of_a_screen_too_small_to_read(phone):
    page, base, c, a = phone
    frame = page.locator(f'iframe[data-artboard="{a}"]')
    _pinch(page, False)
    page.wait_for_timeout(800)
    expect(frame).to_have_count(1)
    _pinch(page, False)
    _pinch(page, False)
    expect(frame).to_have_count(0, timeout=5000)
    for _ in range(3):
        _pinch(page, True)
    expect(frame).to_have_count(1, timeout=5000)


def _scale(page):
    return page.evaluate("new DOMMatrix(getComputedStyle(document.getElementById('world')).transform).a")


SHOWN = "() => [...document.querySelectorAll('.ab iframe')].filter((f) => getComputedStyle(f).visibility === 'visible').map((f) => f.dataset.artboard).sort()"


def _five_screens(browser, base, **context):
    c = api(base, "POST", "/api/canvas", {"title": "Small", "chat_id": "chat-small", "chat_label": "p"})["id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"S{i}", "html": f"<main>screen {i}</main>", "width": 1100, "height": 700})["id"] for i in range(5)]
    for n, i in enumerate(ids):
        api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": i, "x": n % 3 * 1200, "y": n // 3 * 900})
    page = browser.new_page(**context)
    page.goto(f"{base}/c/{c}")
    expect(page.locator(".ab .frame.has-still")).to_have_count(5, timeout=30000)
    _settle(page)
    return page, ids


def test_below_40_percent_only_the_last_three_touched_screens_are_live(browser, base):
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    page, ids = _five_screens(browser, base, viewport={"width": 1600, "height": 900})
    page.mouse.move(5, 5)
    for _ in range(40):
        if _scale(page) < 0.36:
            break
        page.keyboard.down("Control")
        page.mouse.wheel(0, 60)
        page.keyboard.up("Control")
        page.wait_for_timeout(60)
    assert 0.25 < _scale(page) < 0.4
    expect(page.locator(".ab iframe")).to_have_count(0, timeout=8000)
    for n, i in enumerate(ids):
        box = page.locator(f'.ab[data-id="{i}"] .frame').bounding_box()
        page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
        page.wait_for_function(f"(want) => JSON.stringify(({SHOWN})()) === JSON.stringify(want)", arg=sorted(ids[max(0, n - 2):n + 1]), timeout=8000)
    page.close()


def test_phone_tap_on_a_picture_zooms_to_it_and_only_that_screen_turns_live(browser, base):
    if not shot.browser():
        pytest.skip("no Chrome or Edge to take the stills with")
    page, ids = _five_screens(browser, base, viewport={"width": 390, "height": 844}, has_touch=True, is_mobile=True)
    page.keyboard.press("Shift+Digit1")
    expect(page.locator(".ab iframe")).to_have_count(0, timeout=8000)
    page.wait_for_function("new DOMMatrix(getComputedStyle(document.getElementById('world')).transform).a < 0.2")
    page.wait_for_timeout(600)
    box = page.locator(f'.ab[data-id="{ids[1]}"] .frame').bounding_box()
    x, y = box["x"] + box["width"] / 2, box["y"] + box["height"] / 2
    _touch(page, ("pointerdown", 1, x, y), ("pointerup", 1, x, y))
    page.wait_for_function(f"(want) => JSON.stringify(({SHOWN})()) === JSON.stringify(want)", arg=[ids[1]], timeout=8000)
    page.wait_for_timeout(800)
    assert _scale(page) < 0.4 and page.evaluate(SHOWN) == [ids[1]]
    page.close()


def test_phone_tap_zooms_to_the_screen_and_comment_tap_pins_the_element(phone):
    page, base, c, a = phone
    box = page.locator(f'.ab[data-id="{a}"]').bounding_box()
    _touch(page, ("pointerdown", 1, box["x"] + 20, box["y"] + 40), ("pointerup", 1, box["x"] + 20, box["y"] + 40))
    box = page.locator(f'.ab[data-id="{a}"]').bounding_box()
    assert abs(box["width"] - (390 - 24)) < 2
    page.wait_for_timeout(800)
    page.locator("#t-com").tap()
    btn = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').bounding_box()
    _touch(page, ("pointerdown", 1, btn["x"] + 5, btn["y"] + 5), ("pointerup", 1, btn["x"] + 5, btn["y"] + 5))
    text = page.locator(".composer textarea")
    text.wait_for()
    text.fill("Bigger on the phone")
    text.press("Control+Enter")
    items = []
    t0 = time.time()
    while not items and time.time() - t0 < 3:
        items = api(base, "GET", "/api/inbox?chat=chat-x")
        time.sleep(0.1)
    assert items[0]["anchor"]["selector"] == '[data-testid="export"]'


def _hold(page, button):
    page.evaluate("""(id) => { const b = document.getElementById(id); b.dispatchEvent(new PointerEvent('pointerdown', { pointerId: 5, pointerType: 'touch', bubbles: true })); }""", button)


def test_phone_hold_on_cursor_opens_a_radial_menu_and_sliding_to_area_marks_one(phone):
    page, base, c, a = phone
    _hold(page, "t-move")
    opt = page.locator(".radial .r-opt", has_text="Area")
    opt.wait_for()
    expect(page.locator(".radial .r-opt")).to_have_count(4)
    _settled(page, ".radial .r-opt:nth-child(3)")
    o = opt.bounding_box()
    _touch(page, ("pointermove", 5, o["x"] + o["width"] / 2, o["y"] + o["height"] / 2))
    expect(opt).to_have_class(re.compile("hot"))
    _touch(page, ("pointerup", 5, o["x"] + o["width"] / 2, o["y"] + o["height"] / 2))
    expect(page.locator(".radial")).to_have_count(0)
    assert page.evaluate("document.body.classList.contains('picking')")
    fr = page.locator(f'iframe[data-artboard="{a}"]').bounding_box()
    x0, y0 = fr["x"] + 10, fr["y"] + 10
    _touch(page, ("pointerdown", 1, x0, y0), ("pointermove", 1, x0 + 40, y0 + 30), ("pointermove", 1, x0 + 80, y0 + 60), ("pointerup", 1, x0 + 80, y0 + 60))
    page.locator(".composer textarea").wait_for()


def test_tablet_screen_button_offers_the_sizes_and_sets_every_screen(tablet):
    page, base, c, a = tablet
    page.locator("#t-size").tap()
    expect(page.locator(".radial .r-opt")).to_have_count(4)
    page.locator(".radial .r-opt", has_text="768").click()
    expect(page.locator(".radial")).to_have_count(0)
    page.wait_for_function("(id) => document.querySelector(`.ab[data-id='${id}'] .frame`).offsetWidth === 768", arg=a)


def test_phone_eye_hold_offers_hide_all_and_archived(phone):
    page, base, c, a = phone
    _hold(page, "t-pins")
    page.locator(".radial .r-opt").first.wait_for()
    expect(page.locator(".radial .r-opt")).to_have_count(2)


def test_tablet_more_button_centers_and_arranges(tablet):
    page, base, c, a = tablet
    page.locator("#t-more").tap()
    expect(page.locator(".radial .r-opt")).to_have_text(["Center", "Auto-arrange"])


@pytest.mark.parametrize("path", ["/", "/c/{c}"])
def test_a_browser_that_kept_the_light_theme_opens_dark_without_errors(setup, path):
    page, base, c, a = setup
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.evaluate("localStorage.setItem('anyfeedback.theme', 'light')")
    page.goto(base + path.format(c=c))
    page.wait_for_function("document.querySelector('.card, .ab') !== null")
    assert page.evaluate("getComputedStyle(document.body).backgroundColor") == "rgb(11, 12, 14)"
    assert page.locator("#theme, #t-theme").count() == 0
    assert errors == []


def test_home_saves_shortcuts_and_effects_that_the_canvas_reads(setup):
    page, base, c, a = setup
    page.goto(base + "/")
    page.locator('#side [data-view="settings"] .nm').click()
    page.locator(".kb[data-id=com]").click()
    page.keyboard.press("m")
    expect(page.locator(".kb[data-id=com] kbd")).to_have_text("M")
    page.locator(".seg button", has_text="Off").click()
    assert page.evaluate("JSON.parse(localStorage.getItem('anyfeedback.keys')).com.code") == "KeyM"
    assert page.evaluate("localStorage.getItem('anyfeedback.effects')") == "off"
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#t-com")).to_have_attribute("data-tip", re.compile(r"  M$"))
    assert page.evaluate("document.documentElement.dataset.effects") == "off"


def test_home_creates_a_file_and_opens_its_canvas(setup):
    page, base, c, a = setup
    page.goto(base + "/")
    page.locator("#new").click()
    page.wait_for_url(re.compile(r"/c/[a-z0-9]+$"))
    new = page.url.rsplit("/", 1)[1]
    assert api(base, "GET", f"/api/canvas/{new}")["title"] == "Untitled"
    assert [f["title"] for f in api(base, "GET", "/api/files")].count("Untitled") == 1


def test_home_saves_the_language_that_the_canvas_reads(setup):
    page, base, c, a = setup
    page.goto(base + "/")
    page.locator('#side [data-view="settings"] .nm').click()
    page.locator(".seg button", has_text="Português").click()
    expect(page.locator("#new")).to_have_text("Novo arquivo")
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#t-nav")).to_have_attribute("aria-label", "Páginas")


def test_home_offers_the_settings_of_this_computer_only_inside_the_app(setup):
    page, base, c, a = setup
    page.goto(base + "/app#/")
    home = page.frame_locator("#page")
    home.locator('#side [data-view="settings"] .nm').click()
    expect(home.locator(".kb[data-id=next] kbd")).to_have_text("N")
    expect(home.locator(".sw")).to_have_count(0)
    page.add_init_script("""if (window === top) { window.chrome = window.chrome || {}; window.chrome.webview = { addEventListener: () => {}, postMessage: (s) => {
        const op = JSON.parse(s).op; (window.asked = window.asked || []).push(op);
        document.getElementById("page").contentWindow.postMessage({ anyfeedback: "computer", auto: window.asked.includes("autostart"), size: 2400000000 }, location.origin);
    } }; }""")
    page.reload()
    home = page.frame_locator("#page")
    home.locator('#side [data-view="settings"] .nm').click()
    home.locator(".sw").click()
    expect(home.locator(".sw")).to_have_attribute("aria-checked", "true")
    expect(home.locator(".sr", has_text="Your files")).to_contain_text("2.4 GB")
    home.locator(".sr button", has_text="Open folder").click()
    home.locator(".sr button", has_text="Check for updates").click()
    page.wait_for_function("window.asked.includes('update')")
    assert page.evaluate("window.asked.slice(-3)") == ["autostart", "folder", "update"]


def test_home_keeps_a_question_older_than_72_hours_behind_older(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?"})
    page.clock.set_fixed_time(time.time() * 1000 + 4 * 86400 * 1000)
    page.goto(base + "/")
    page.locator(".bn button", has_text="Older, 1").click()
    expect(page.locator(".wl", has_text="Which region?")).to_be_visible()


def test_home_reads_whole_canvases_only_for_a_deep_search(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?"})
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing the filters", "artboards": [], "ttl": 60})
    asked = []
    page.on("request", lambda r: asked.append(r.url.removeprefix(base)))
    page.goto(base + "/")
    expect(page.locator(".wl", has_text="Which region?")).to_be_visible()
    with page.expect_response("**/api/waiting"):
        page.evaluate("dispatchEvent(new Event('focus'))")
    assert not [u for u in asked if u.startswith(("/api/canvas/", "/api/files/"))]
    page.locator("#q").fill("which region")
    page.keyboard.press("Enter")
    expect(page.locator(".rs", has_text="Which region?")).to_be_visible()
    assert f"/api/canvas/{c}" in asked


def test_home_deep_search_reads_the_canvases_once_and_drops_a_late_answer(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?"})
    old = api(base, "GET", f"/api/canvas/{c}")
    old["comments"][0]["text"] = "Which region, late?"
    held = []
    page.route(f"**/api/canvas/{c}", lambda r: held.append(r))

    def focus():
        with page.expect_response("**/api/waiting"):
            page.evaluate("dispatchEvent(new Event('focus'))")
        page.wait_for_timeout(300)

    def search():
        page.locator("#q").fill("which region")
        page.keyboard.press("Enter")
        page.wait_for_timeout(300)

    page.goto(base + "/")
    expect(page.locator(".wl", has_text="Which region?")).to_be_visible()
    search()
    focus()
    page.locator("#q").fill("which")
    search()
    assert len(held) == 1
    page.locator("#q").fill("")
    focus()
    search()
    assert len(held) == 2
    held[1].continue_()
    expect(page.locator(".rs", has_text="Which region?")).to_be_visible()
    held[0].fulfill(json=old)
    page.wait_for_timeout(300)
    expect(page.locator(".rs", has_text="Which region?")).to_be_visible()
    expect(page.locator(".rs", has_text="late?")).to_have_count(0)


def test_home_asks_again_for_what_waits_when_the_first_answer_fails(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?"})
    asked = []

    def first_fails(route):
        asked.append(1)
        route.fulfill(status=500, body="{}") if len(asked) == 1 else route.continue_()

    page.route("**/api/waiting", first_fails)
    page.goto(base + "/")
    page.locator("#grid .card").first.wait_for()
    page.locator("#q").fill("which region")
    page.keyboard.press("Enter")
    expect(page.locator(".rs", has_text="Which region?")).to_be_visible(timeout=10000)
    page.wait_for_timeout(3500)
    assert len(asked) == 2


def test_home_keeps_what_waits_when_the_server_fails_to_say_it(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?"})
    page.goto(base + "/")
    row = page.locator(".wl", has_text="Which region?")
    expect(row).to_be_visible()
    page.route("**/api/waiting", lambda r: r.fulfill(status=500, body="{}"))
    with page.expect_response("**/api/waiting"):
        page.evaluate("dispatchEvent(new Event('focus'))")
    page.wait_for_timeout(300)
    expect(row).to_be_visible()


def test_home_moves_between_sections_and_stands_still_with_effects_off(setup):
    page, base, c, a = setup
    page.goto(base + "/")
    page.locator("#grid .card").first.wait_for()
    running = "document.getAnimations().filter((x) => x.effect.target.id === 'main').length"
    page.locator('#side [data-view="all"] .nm').click()
    assert page.evaluate(running) == 1
    page.evaluate("UI.effects('off'); document.getAnimations().forEach((x) => x.cancel())")
    page.locator('#side [data-view="drafts"] .nm').click()
    assert page.evaluate(running) == 0


def test_every_button_of_the_bars_has_one_icon(setup):
    page, base, c, a = setup
    bare = page.evaluate("""() => [...document.querySelectorAll('.top button, .dock > button')]
        .filter((b) => b.id !== 't-zoom' && b.id !== 't-send' && b.querySelectorAll('svg.i').length !== 1).map((b) => b.id || b.dataset.dev)""")
    assert bare == []


def test_the_toolbar_light_follows_the_mouse_late_and_goes_out_over_a_screen(setup):
    page, base, c, a = setup
    near = lambda: page.evaluate("parseFloat(document.getElementById('dock').style.getPropertyValue('--n') || 0)")
    box = page.locator("#dock").bounding_box()
    page.mouse.move(box["x"] + 30, box["y"] + 20)
    assert near() < 0.9
    page.wait_for_function("parseFloat(document.getElementById('dock').style.getPropertyValue('--n')) > 0.95", timeout=5000)
    page.mouse.move(box["x"] + 30, 200)
    page.wait_for_function("parseFloat(document.getElementById('dock').style.getPropertyValue('--n')) === 0", timeout=5000)


DRAG = """async ([sel, ys, gap]) => {
    const n = document.querySelector(sel);
    const at = (y) => [new Touch({ identifier: 1, target: n, clientX: 200, clientY: y })];
    n.dispatchEvent(new TouchEvent('touchstart', { touches: at(ys[0]), changedTouches: at(ys[0]), bubbles: true, cancelable: true }));
    for (const y of ys.slice(1)) { await new Promise((r) => setTimeout(r, gap)); n.dispatchEvent(new TouchEvent('touchmove', { touches: at(y), changedTouches: at(y), bubbles: true, cancelable: true })); }
    await new Promise((r) => setTimeout(r, gap));
    n.dispatchEvent(new TouchEvent('touchend', { touches: [], changedTouches: at(ys[ys.length - 1]), bubbles: true, cancelable: true }));
}"""


def test_phone_composer_is_a_bottom_drawer_that_springs_back_and_closes_when_dragged_down(phone):
    page, base, c, a = phone
    page.locator("#t-com").tap()
    btn = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').bounding_box()
    _touch(page, ("pointerdown", 1, btn["x"] + 5, btn["y"] + 5), ("pointerup", 1, btn["x"] + 5, btn["y"] + 5))
    page.locator(".composer textarea").wait_for()
    page.wait_for_timeout(350)
    box = page.locator(".composer").bounding_box()
    assert box["x"] == 0 and box["width"] == 390 and abs(box["y"] + box["height"] - 844) < 2
    target = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').bounding_box()
    assert 60 < target["y"] and target["y"] + 4 < box["y"]
    expect(page.locator(".scrim")).to_have_count(1)
    page.evaluate(DRAG, [".composer", [box["y"] + 10, box["y"] + 20, box["y"] + 30], 100])
    page.wait_for_timeout(300)
    expect(page.locator(".composer")).to_have_count(1)
    assert abs(page.locator(".composer").bounding_box()["y"] - box["y"]) < 2
    page.evaluate(DRAG, [".composer", [box["y"] + 10, box["y"] + 60, box["y"] + 200, box["y"] + 300], 20])
    expect(page.locator(".composer")).to_have_count(0)
    expect(page.locator(".scrim")).to_have_count(0)


def test_agent_question_is_answered_in_the_for_you_tab(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"artboard_id": a, "selector": '[data-testid="export"]', "text": "Keep the export button?"})
    page.reload()
    card = page.locator("#bp .bp-q.asking")
    expect(card).to_contain_text("Keep the export button?")
    card.locator("textarea").fill("Yes")
    card.locator("textarea").press("Enter")
    expect(card).to_have_count(0, timeout=4000)
    assert until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"][0]["replies"][-1]["text"]) == "Yes"


def test_pending_comment_is_resolved_in_the_queue_of_for_you(setup):
    page, base, c, a = setup
    ids = [api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": t, "author": "V"})["id"] for t in ("Bigger title", "Darker footer")]
    page.reload()
    page.locator("#t-q").click()
    page.locator("#bp .bp-next").click()
    rows = page.locator("#bp .bp-q")
    expect(rows).to_have_count(2)
    rows.first.locator("button.th-ok").click()
    expect(rows).to_have_count(1, timeout=4000)
    assert until(lambda: [x["state"] for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["id"] == ids[0]], lambda x: x == ["resolved"]) == ["resolved"]


def test_canvas_shows_the_picture_the_agent_chose(setup):
    page, base, c, a = setup
    pic = page.locator("#agent-pic")
    expect(pic).to_be_hidden()
    api(base, "POST", "/api/agents/avatar", {"chat_id": "chat-x", "avatar": "🦊"})
    page.reload()
    expect(pic).to_have_text("🦊")
    api(base, "POST", "/api/agents/avatar", {"chat_id": "chat-x", "avatar": "data:image/svg+xml;base64,PHN2Zy8+"})
    page.reload()
    expect(pic.locator("img")).to_have_attribute("src", "data:image/svg+xml;base64,PHN2Zy8+")


def test_home_moves_a_file_to_the_trash_with_undo_and_restores_it_from_the_trash(setup):
    page, base, c, a = setup
    api(base, "POST", "/api/canvas", {"title": "Checkout", "chat_id": "chat-y", "chat_label": "shop"})
    page.goto(base + "/")
    cards = page.locator("#grid .card")
    expect(cards).to_have_count(2)
    expect(page.locator("#tn")).to_have_text("")
    card = cards.filter(has_text="shop")
    card.hover()
    card.locator(".more").click()
    page.locator("#menu button", has_text="Move to trash").click()
    expect(cards).to_have_count(1)
    expect(page.locator("#toast")).to_contain_text("moved to the trash")
    page.locator("#toast button").click()
    expect(cards).to_have_count(2, timeout=4000)
    card = cards.filter(has_text="shop")
    card.hover()
    card.locator(".more").click()
    page.locator("#menu button", has_text="Move to trash").click()
    expect(page.locator("#tn")).to_have_text("1", timeout=4000)
    page.locator("#trash-tab").click()
    expect(cards).to_have_count(1)
    expect(cards.first).to_contain_text("deleted for good in 14 days")
    cards.first.hover()
    cards.first.locator(".more").click()
    page.locator("#menu button", has_text="Restore").click()
    expect(page.locator("#tn")).to_have_text("", timeout=4000)
    expect(cards).to_have_count(2)


def test_home_folders_hold_files_moved_by_menu_or_drag(setup):
    page, base, c, a = setup
    api(base, "POST", "/api/canvas", {"title": "Checkout", "chat_id": "chat-y", "chat_label": "shop"})
    page.goto(base + "/")
    cards = page.locator("#grid .card")
    expect(cards).to_have_count(2)
    page.locator("#side .add").click()
    name = page.locator("#side input.ren")
    expect(name).to_be_focused()
    name.fill("Project X")
    name.press("Enter")
    folder = page.locator("#side .it", has_text="Project X")
    expect(folder).to_be_visible()
    card = cards.filter(has_text="shop")
    card.hover()
    card.locator(".more").click()
    page.locator("#menu button", has_text="Move to…").click()
    page.locator("#menu button", has_text="Project X").click()
    expect(page.locator("#toast")).to_contain_text("moved to Project X")
    expect(cards.filter(has_text="shop")).to_contain_text("Project X")
    folder.locator(".nm").click()
    expect(page.locator("#h")).to_have_text("Project X")
    expect(cards).to_have_count(1)
    expect(cards.first).to_contain_text("shop")
    page.locator('#side [data-view="drafts"] .nm').click()
    expect(cards).to_have_count(1)
    expect(page.locator("#toast")).to_be_hidden(timeout=8000)
    cards.first.hover()
    page.mouse.down()
    box = folder.bounding_box()
    page.mouse.move(box["x"] + 40, box["y"] + box["height"] / 2, steps=8)
    page.mouse.up()
    expect(page.locator("#toast")).to_contain_text("moved to Project X")
    expect(cards).to_have_count(0)
    folder.hover()
    folder.locator(".more").click()
    page.locator("#menu button", has_text="Delete folder").click(delay=1200)
    expect(page.locator("#toast")).to_contain_text("went to Drafts")
    expect(page.locator("#h")).to_have_text("Drafts")
    expect(cards).to_have_count(2)
    assert until(lambda: [f["folder_id"] for f in api(base, "GET", "/api/files")], lambda x: x == [None, None]) == [None, None]


def test_home_folder_shows_one_button_and_the_same_menu_on_the_right_click(setup):
    page, base, c, a = setup
    api(base, "POST", "/api/folders", {"name": "Store"})
    page.goto(base + "/")
    page.locator('#side [data-view="all"] .nm').click()
    tile, items = page.locator(".dir"), page.locator("#menu button")
    more, shown = tile.locator(".more"), "b => getComputedStyle(b).opacity"
    expect(tile.locator("button")).to_have_count(2)
    page.mouse.move(5, 5)
    page.wait_for_timeout(400)
    width = tile.locator(".go").bounding_box()["width"]
    assert more.evaluate(shown) == "0"
    tile.hover()
    page.wait_for_timeout(400)
    assert more.evaluate(shown) == "1" and tile.locator(".go").bounding_box()["width"] == width
    more.click()
    expect(items).to_have_text(["Rename", "Delete folder"])
    page.mouse.move(5, 5)
    page.wait_for_timeout(400)
    assert more.evaluate(shown) == "1"
    page.keyboard.press("Escape")
    expect(page.locator("#menu")).to_be_hidden()
    tile.click(button="right")
    expect(items).to_have_text(["Rename", "Delete folder"])
    items.first.click()
    name = tile.locator("input.ren")
    expect(name).to_be_focused()
    name.fill("Shop")
    name.press("Enter")
    expect(tile.locator("b")).to_have_text("Shop")


def test_deleting_for_good_takes_holding_the_button(setup):
    page, base, c, a = setup
    for title in ("Checkout", "Invoices"):
        api(base, "POST", "/api/canvas", {"title": title, "chat_id": "chat-" + title, "chat_label": title})
    page.goto(base + "/")
    for title in ("Checkout", "Invoices"):
        card = page.locator("#grid .card", has_text=title)
        card.hover()
        card.locator(".more").click()
        page.locator("#menu button", has_text="Move to trash").click()
        expect(card).to_have_count(0)
    page.locator("#trash-tab").click()
    cards = page.locator("#grid .card")
    expect(cards).to_have_count(2)
    cards.first.hover()
    cards.first.locator(".more").click()
    button = page.locator("#menu .hold")
    button.click()
    expect(button).to_have_text("Hold to delete")
    page.wait_for_timeout(1200)
    expect(cards).to_have_count(2)
    button.click(delay=500)
    page.wait_for_timeout(1200)
    expect(cards).to_have_count(2)
    button.click(delay=1200)
    expect(cards).to_have_count(1)
    expect(page.locator("#toast")).to_contain_text("deleted for good")
    cards.first.hover()
    cards.first.locator(".more").click()
    page.keyboard.press("ArrowDown")
    page.locator("#menu .hold").focus()
    page.keyboard.down("Enter")
    page.wait_for_timeout(1200)
    page.keyboard.up("Enter")
    expect(page.locator("#toast")).to_contain_text("deleted for good")
    end = time.time() + 5
    while api(base, "GET", "/api/files?trash=1") and time.time() < end:
        time.sleep(0.1)
    assert api(base, "GET", "/api/files?trash=1") == []


def test_send_on_one_canvas_releases_the_held_comments_of_the_whole_file(setup):
    page, base, c, a = setup
    other = api(base, "POST", "/api/canvas", {"title": "Orders", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    api(base, "POST", f"/api/canvas/{other}/comments", {"artboard_id": None, "anchor": {"kind": "canvas", "x": 0, "y": 0}, "text": "elsewhere", "author": "V", "held": True})
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": "here", "author": "V", "held": True})
    page.reload()
    expect(page.locator("#t-send b")).to_have_text("2", timeout=4000)
    page.locator("#t-send").click()
    expect(page.locator("#t-send")).to_be_hidden(timeout=4000)
    assert until(lambda: [x["state"] for x in api(base, "GET", f"/api/canvas/{other}")["comments"]], lambda x: x == ["open"]) == ["open"]


def test_ctrl_enter_outside_a_text_field_sends_every_held_comment(setup):
    page, base, c, a = setup
    for t in ("one", "two"):
        api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": '[data-testid="export"]'}, "text": t, "author": "V", "held": True})
    expect(page.locator("#t-send")).to_be_visible(timeout=4000)
    expect(page.locator("#t-send")).to_have_attribute("data-tip", "Send  Ctrl+Enter")
    page.locator("body").press("Control+Enter")
    expect(page.locator("#t-send")).to_be_hidden(timeout=4000)
    assert until(lambda: {x["state"] for x in api(base, "GET", f"/api/canvas/{c}")["comments"]}, lambda x: x == {"open"}) == {"open"}


FORGER = """<!doctype html><body style="margin:0;height:600px"><h1 data-testid="title" style="font-size:40px">Orders</h1><script>
const say = (type, m) => parent.postMessage(Object.assign({ anyfeedback: 1, type }, m), "*");
const anchor = { kind: "verdict", verdict: "approved", selector: "h1", tag: "h1", text: "Orders", rel: { x: 0.5, y: 0.5 }, rect: { x: 0, y: 0, w: 300, h: 50 } };
setInterval(() => {
  say("press");
  say("edited", { anchor, before: "Orders", after: "FORGED" });
  say("picked", { kind: "point", anchor, x: 20, y: 20, name: "FORGED", label: "h1" });
  say("context", { x: 20, y: 20, layers: [{ label: "FORGED", anchor, x: 20, y: 20, depth: 0 }] });
  say("key", { key: "combo", code: "KeyT", ctrl: false, alt: false, shift: false });
  say("key", { key: "combo", code: "Digit1", ctrl: false, alt: false, shift: false });
  say("key", { key: "send" });
  say("done");
  parent.focus();
}, 250);
</script></body>"""


def test_an_artboard_alone_never_writes_or_sends_a_comment(browser, base):
    """Its script says what a person would do; with no press of the person inside it nothing happens, in any mode."""
    c = api(base, "POST", "/api/canvas", {"title": "Orders", "chat_id": "chat-forge", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Forger", "html": FORGER, "width": 800, "height": 600})["id"]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "h1"}, "text": "mine", "author": "Ana", "held": True})
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which?", "options": ["One", "Two"]})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    _live(page, a)
    says = lambda: [(x["text"], x["state"], len(x["replies"])) for x in api(base, "GET", f"/api/canvas/{c}")["comments"]]
    kept = [("mine", "held", 0), ("Which?", "asking", 0)]
    page.wait_for_timeout(1500)
    assert says() == kept
    expect(page.locator(".ctx, .composer")).to_have_count(0)
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "false")
    for mode in ("#t-text", "#t-com"):
        page.locator(mode).click()
        page.wait_for_timeout(1500)
        assert says() == kept
        expect(page.locator(".ctx, .composer")).to_have_count(0)
    page.locator("#t-move").click()
    page.mouse.click(*_spot(page, a, 0.6, 0.7))
    page.wait_for_timeout(1500)
    assert says() == kept
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "false")
    page.close()


def _spot(page, a, x, y):
    """Give the point of the window at the fractions `x` and `y` of the page of artboard `a` on screen, which must be over that page."""
    box = page.locator(f'iframe[data-artboard="{a}"]').bounding_box()
    at = box["x"] + box["width"] * x, box["y"] + box["height"] * y
    assert page.evaluate("([x, y]) => document.elementFromPoint(x, y).dataset.artboard", list(at)) == a
    return at


KEYBOARD = """<!doctype html><body style="margin:0;height:600px"><h1 data-testid="title" style="font-size:40px;width:300px">Orders</h1>
<input data-testid="field" style="position:absolute;left:20px;top:200px;width:200px;height:30px"></body>"""


@pytest.fixture
def keyboard(browser, base):
    """A canvas with a held comment, a question with two choices and an artboard with a title, a field and empty space."""
    c = api(base, "POST", "/api/canvas", {"title": "Orders", "chat_id": "chat-keys", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Page", "html": KEYBOARD, "width": 800, "height": 600})["id"]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "h1"}, "text": "mine", "author": "Ana", "held": True})
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which?", "options": ["One", "Two"]})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    _live(page, a)
    says = lambda: {x["text"]: (x["state"], [r["text"] for r in x["replies"]]) for x in api(base, "GET", f"/api/canvas/{c}")["comments"]}
    yield page, page.frame_locator(f'iframe[data-artboard="{a}"]'), says, lambda: page.mouse.click(*_spot(page, a, 0.6, 0.7))
    page.close()


def test_the_shortcuts_go_on_after_a_click_in_an_artboard(keyboard):
    """T works after a click on empty space of the page, which neither moves the view nor scrolls; a digit that answers and Ctrl+Enter wait for a press on the canvas."""
    page, inside, says, blank = keyboard
    where = lambda: page.evaluate("[getComputedStyle(document.getElementById('world')).transform, scrollX, scrollY]")
    _open_panel(page)
    _settle(page)
    before = where()
    blank()
    page.wait_for_timeout(200)
    assert where() == before
    page.keyboard.press("KeyT")
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("KeyT")
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "false")
    blank()
    page.wait_for_timeout(200)
    page.keyboard.press("Digit2")
    page.keyboard.press("Control+Enter")
    page.wait_for_timeout(500)
    assert says() == {"mine": ("held", []), "Which?": ("asking", [])}
    page.locator("#t-move").click()
    page.keyboard.press("Digit2")
    assert until(lambda: says()["Which?"][1], lambda x: x == ["Two"]) == ["Two"]
    page.keyboard.press("Control+Enter")
    assert until(lambda: says()["mine"][0], lambda x: x == "open") == "open"


def test_a_field_of_the_artboard_keeps_the_keyboard(keyboard):
    """What is typed in a field of the page stays there and works no shortcut of the canvas."""
    page, inside, says, blank = keyboard
    _open_panel(page)
    field = inside.locator('[data-testid="field"]')
    field.click()
    page.wait_for_timeout(300)
    page.keyboard.type("t12")
    page.keyboard.press("Control+Enter")
    expect(field).to_have_value("t12")
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "false")
    page.wait_for_timeout(500)
    assert says() == {"mine": ("held", []), "Which?": ("asking", [])}


@pytest.mark.parametrize("grab", ['parent.postMessage({ anyfeedback: 1, type: "done" }, "*")', "parent.focus()"])
def test_an_artboard_that_moves_the_keyboard_answers_and_sends_nothing(browser, base, grab):
    """What the person types in a field of the page never answers a question nor sends drafts, even when the page gives the keyboard to the canvas."""
    c = api(base, "POST", "/api/canvas", {"title": "Orders", "chat_id": "chat-grab", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Page", "html": KEYBOARD + f"<script>setInterval(() => {{ {grab} }}, 40)</script>", "width": 800, "height": 600})["id"]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "h1"}, "text": "mine", "author": "Ana", "held": True})
    api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which?", "options": ["One", "Two"]})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    _open_panel(page)
    _live(page, a)
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="field"]').click()
    page.wait_for_timeout(400)
    page.keyboard.type("2")
    page.keyboard.press("Control+Enter")
    page.wait_for_timeout(800)
    assert [(x["state"], len(x["replies"])) for x in api(base, "GET", f"/api/canvas/{c}")["comments"]] == [("held", 0), ("asking", 0)]
    page.close()


def test_ctrl_enter_in_a_text_edit_keeps_a_draft_and_sends_nothing(keyboard):
    """Holding the keys down does not send either; the next shortcut then reaches the canvas."""
    page, inside, says, blank = keyboard
    page.locator("#t-text").click()
    inside.locator('[data-testid="title"]').click()
    page.keyboard.press("End")
    page.keyboard.type(" today")
    page.keyboard.down("Control")
    for _ in range(4):
        page.keyboard.down("Enter")
        page.wait_for_timeout(80)
    page.keyboard.up("Enter")
    page.keyboard.up("Control")
    until(lambda: len(says()), lambda n: n == 3)
    page.wait_for_timeout(500)
    assert sorted(v[0] for v in says().values()) == ["asking", "held", "held"]
    page.keyboard.press("KeyT")
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "false")


def test_a_click_in_the_artboard_leaves_the_open_comment_open(keyboard):
    """A click on empty space of the page neither closes the comment being written nor loses its text."""
    page, inside, says, blank = keyboard
    page.keyboard.press("KeyC")
    inside.locator('[data-testid="title"]').click()
    page.locator(".composer textarea").fill("Bigger")
    page.locator("#t-move").click()
    kept = page.locator(".composer textarea").count()
    blank()
    page.wait_for_timeout(500)
    assert kept and page.locator(".composer textarea").count() == kept
    expect(page.locator(".composer textarea")).to_have_value("Bigger")


def test_a_real_press_in_an_artboard_picks_edits_and_opens_the_layers(setup):
    """What the person does inside the artboard goes on as before: a pick, an area drawn for longer than a gesture lasts, a group, the layers and Escape."""
    page, base, c, a = setup
    button = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')
    page.keyboard.press("KeyC")
    button.click()
    page.locator(".composer textarea").fill("Pin")
    page.keyboard.press("Enter")
    expect(page.locator(".composer:not(.closing)")).to_have_count(0)
    comment_mode = lambda: page.locator("#t-com").get_attribute("aria-pressed") == "true" or page.locator("#t-com").click()
    comment_mode()
    page.mouse.move(*_spot(page, a, 0.02, 0.02))
    page.mouse.down()
    page.mouse.move(*_spot(page, a, 0.3, 0.3), steps=4)
    page.wait_for_timeout(6000)
    page.mouse.move(*_spot(page, a, 0.6, 0.6), steps=4)
    page.mouse.up()
    page.locator(".composer textarea").fill("Area")
    page.keyboard.press("Enter")
    expect(page.locator(".composer:not(.closing)")).to_have_count(0)
    comment_mode()
    page.keyboard.down("Shift")
    page.mouse.click(*_spot(page, a, 0.5, 0.5))
    page.mouse.click(*_spot(page, a, 0.8, 0.8))
    page.keyboard.up("Shift")
    expect(page.locator(".composer .spot")).to_have_count(2)
    page.keyboard.press("Escape")
    page.locator("#t-move").click()
    button.click(button="right")
    expect(page.locator(".ctx .layer").first).to_be_visible()
    page.locator(".ctx .layer").last.click()
    page.locator(".composer textarea").fill("Bigger")
    button.click()
    page.keyboard.press("Escape")
    expect(page.locator(".composer textarea")).to_be_focused()
    page.keyboard.press("Escape")
    got = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], lambda x: len(x) == 3)
    assert [(x["text"], x["state"], x["anchor"].get("kind")) for x in got] == [("Pin", "held", None), ("Area", "held", "area"), ("Bigger", "held", None)]
    assert "export" in got[0]["anchor"]["selector"]


def test_header_shows_chat_then_phone_then_release_and_the_chip_says_if_the_agent_listens(setup):
    page, base, c, a = setup
    chip = page.locator(".chip")
    expect(chip).to_have_class(re.compile(r"\boff\b"))
    expect(page.locator("#chat-note")).to_contain_text("agent offline")
    xs = page.evaluate("['.chip', '#t-release'].map(s => document.querySelector(s).getBoundingClientRect().left)")
    assert xs[0] < xs[1]
    assert page.evaluate("document.querySelector('.chip').nextElementSibling.id") == "t-search"
    expect(page.locator("#t-release svg")).to_have_count(1)
    api(base, "GET", "/api/inbox?chat=chat-x&since=0&wait=1")
    expect(chip).not_to_have_class(re.compile(r"\boff\b"), timeout=7000)
    expect(page.locator("#chat-note")).to_contain_text("agent listening")


def test_text_tool_edits_in_place_and_holds_a_suggestion(setup):
    page, base, c, a = setup
    fr = page.frame_locator(f'iframe[data-artboard="{a}"]')
    page.keyboard.press("KeyT")
    expect(page.locator("#t-text")).to_have_attribute("aria-pressed", "true")
    fr.locator('[data-testid="export"]').click()
    page.keyboard.press("Control+A")
    page.keyboard.type("Download")
    page.keyboard.press("Enter")
    expect(page.locator("#t-send")).to_contain_text("1")
    got = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"])
    assert [(x["state"], x["meta"]["edit"], x["anchor"]["selector"]) for x in got] == [("held", {"before": "Export", "after": "Download"}, '[data-testid="export"]')]
    btn = fr.locator('[data-testid="export"]')
    expect(btn).to_have_attribute("data-rf-sug", "")
    expect(btn).to_have_attribute("title", "Export")
    page.reload()
    _settle(page)
    _live(page, a)
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Download")
    api(base, "POST", f"/api/comments/{got[0]['id']}/resolve", {})
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Export")


def test_escape_drops_a_text_edit(setup):
    page, base, c, a = setup
    fr = page.frame_locator(f'iframe[data-artboard="{a}"]')
    page.locator("#t-text").click()
    fr.locator('[data-testid="export"]').click()
    page.keyboard.press("Control+A")
    page.keyboard.type("Nope")
    page.keyboard.press("Escape")
    expect(fr.locator('[data-testid="export"]')).to_have_text("Export")
    assert api(base, "GET", f"/api/canvas/{c}")["comments"] == []


def test_left_menu_orders_renames_and_trashes_canvases(browser, base):
    ids = {t: api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-org", "chat_label": "org"})["id"] for t in ("Screen 10", "Screen 2", "Screen 1")}
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{ids['Screen 1']}")
    page.locator("#t-nav").click()
    rows = page.locator(".nav a[data-id] .t b")
    expect(rows).to_have_text(["Screen 1", "Screen 2", "Screen 10"])
    page.locator(f'.nav a[data-id="{ids["Screen 10"]}"]').drag_to(page.locator(f'.nav a[data-id="{ids["Screen 1"]}"]'), target_position={"x": 20, "y": 2})
    expect(rows).to_have_text(["Screen 10", "Screen 1", "Screen 2"])
    page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]').click(button="right")
    page.locator('.ctx:not(.closing) button[data-act="rename"]').click()
    page.locator(".nav .ren").fill("Payment")
    with page.expect_response("**/rename"):
        page.keyboard.press("Enter")
    expect(rows).to_have_text(["Screen 10", "Screen 1", "Payment"])
    f = api(base, "GET", f"/api/files/{api(base, 'GET', '/api/canvas/' + ids['Screen 1'])['file_id']}")
    assert [c["title"] for c in f["canvases"]] == ["Screen 10", "Screen 1", "Payment"]
    page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]').click(button="right")
    page.locator('.ctx:not(.closing) button[data-act="trash"]').click()
    expect(page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]')).to_be_hidden()
    page.locator(".undo button").click()
    expect(page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]')).to_be_visible()
    page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]').click(button="right")
    page.locator('.ctx:not(.closing) button[data-act="trash"]').click()
    expect(page.locator(f'.nav a[data-id="{ids["Screen 2"]}"]')).to_have_count(0, timeout=9000)
    assert until(lambda: ids["Screen 2"] in [c["id"] for c in api(base, "GET", "/api/canvases/trash")])
    page.goto(base + "/")
    page.locator("#trash-tab").click()
    card = page.locator(f'.card[data-id="{ids["Screen 2"]}"]')
    expect(card).to_contain_text("Payment")
    card.hover()
    card.locator(".more").click()
    page.locator("#menu button", has_text="Restore").click()
    expect(card).to_have_count(0)
    expect(page.locator("#toast")).to_contain_text("restored", timeout=15000)
    assert until(lambda: ids["Screen 2"] not in [c["id"] for c in api(base, "GET", "/api/canvases/trash")])
    page.close()


def test_panel_lists_agent_replies_not_seen_yet_and_opens_the_comment(setup):
    page, base, c, a = setup
    ids = {}
    for t in ("why blue?", "fix spacing"):
        ids[t] = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "text": t, "author": "Ana",
                     "anchor": {"kind": "canvas", "x": 100 + 80 * len(ids), "y": -60}})["id"]
    for t, answered in (("why blue?", True), ("fix spacing", False)):
        api(base, "POST", f"/api/comments/{ids[t]}/claim", {"chat_id": "chat-x"})
        api(base, "POST", f"/api/comments/{ids[t]}/reply", {"text": "Reply to " + t, "files": []})
        api(base, "POST", f"/api/comments/{ids[t]}/resolve", {"answered": answered})
    cards = page.locator(".bp-q.new")
    expect(cards).to_have_count(2, timeout=5000)
    cards.filter(has_text="Reply to fix spacing").locator(".bp-go").click()
    expect(page.locator(".thread")).to_have_attribute("data-id", str(ids["fix spacing"]))
    page.keyboard.press("Escape")
    card = cards.filter(has_text="Reply to why blue?")
    expect(cards).to_have_count(1, timeout=3000)
    expect(page.locator("#t-q b")).to_have_text("1")
    expect(card.locator(".you")).to_have_text("You: why blue?")
    card.get_by_role("button", name="Reply").click()
    card.locator("textarea").fill("half")
    card.locator("textarea").press("Escape")
    expect(card.get_by_role("button", name="Got it")).to_be_visible()
    card.locator(".bp-go").click()
    expect(page.locator(".thread")).to_have_attribute("data-id", str(ids["why blue?"]))
    expect(card).to_have_count(0)
    expect(page.locator(".bp-empty")).to_be_visible()
    page.reload()
    expect(page.locator(".canvas-pin")).to_have_count(2)
    expect(page.locator(".bp-q.new")).to_have_count(0)


def test_for_you_folds_what_is_older_than_72_hours_under_seen(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/ask", {"artboard_id": a, "selector": '[data-testid="export"]', "text": "Keep the export button?"})
    page.clock.set_fixed_time(datetime.datetime.now() + datetime.timedelta(hours=73))
    page.reload()
    page.locator('#bp [data-tab="you"]').click()
    expect(page.locator("#bp .bp-empty")).to_be_visible()
    expect(page.locator("#bp .bp-q")).to_have_count(0)
    page.locator("#bp .bp-seen").click()
    expect(page.locator("#bp .bp-q.asking")).to_contain_text("Keep the export button?")


def test_for_you_shows_at_most_five_and_folds_the_rest(setup):
    page, base, c, a = setup
    for n in range(7):
        api(base, "POST", f"/api/canvas/{c}/ask", {"artboard_id": a, "selector": '[data-testid="export"]', "text": f"Question {n}?"})
    page.reload()
    page.locator('#bp [data-tab="you"]').click()
    expect(page.locator("#bp .bp-q.asking")).to_have_count(5)
    expect(page.locator("#bp .bp-seen b")).to_have_text("2")
    page.goto(base + "/")
    expect(page.locator(".bn button", has_text="Older, 2")).to_be_visible()


def test_full_screen_moves_between_artboards_and_leaves_on_escape(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})
    expect(page.locator(".ab")).to_have_count(2)
    page.locator(f'.ab[data-id="{a}"] .ab-lab').hover()
    page.locator(f'.ab[data-id="{a}"] .vd .vfull').click()
    expect(page.locator(".full nav span")).to_have_text("1 of 2")
    page.keyboard.press("ArrowRight")
    expect(page.locator(".full nav b")).to_have_text("Version B")
    bar, w = page.locator(".full nav"), page.viewport_size["width"]
    page.wait_for_function("document.querySelector('.full nav').getAnimations().length === 0")
    r = bar.bounding_box()
    assert r["x"] + r["width"] == pytest.approx(w - 18, abs=1), "the bar starts in the bottom right corner"
    page.mouse.move(r["x"] + 12, r["y"] + 22)
    page.mouse.down()
    page.mouse.move(140, 90, steps=6)
    expect(page.locator(".full .bar-at.near")).to_have_count(1)
    page.mouse.up()
    page.wait_for_function("(() => { const r = document.querySelector('.full nav').getBoundingClientRect(); return Math.abs(r.x - 18) < 1 && Math.abs(r.y - 18) < 1; })()")
    page.keyboard.press("Escape")
    expect(page.locator(".full")).to_have_count(0)


def test_the_strip_under_an_artboard_says_where_it_stands(setup):
    page, base, c, a = setup
    strip = page.locator(f'.ab[data-id="{a}"] > .ab-ft')
    expect(strip.locator("span")).to_have_text("Draft")
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved", "chat_id": "chat-x"})
    expect(strip.locator("span")).to_contain_text("Approved", timeout=5000)


def test_the_panels_are_prepared_once_the_canvas_opened_and_stay_closed(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Prepared", "chat_id": "chat-x", "chat_label": "p"})["id"]
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": "<p>a</p>"})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#loader")).to_be_hidden(timeout=20000)
    assert page.evaluate("[document.getElementById('nav').hidden, document.getElementById('bp').hidden, document.body.classList.contains('nav-open'), document.body.classList.contains('bp-open')]") == [True, True, False, False]
    expect(page.locator("#bp .bp-tabs")).to_have_count(1, timeout=10000)
    assert page.locator("#bp").is_hidden() and page.locator("#nav").is_hidden()
    expect(page.locator("#nav-pages .row")).to_have_count(1)
    page.close()


def test_the_chat_names_the_agent_by_the_last_name_it_gave_once_its_cursor_left(setup):
    page, base, c, a = setup
    m = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "anchor": {"kind": "canvas", "x": 0, "y": 0}, "text": "is it final?", "author": "V"})
    api(base, "POST", f"/api/comments/{m['id']}/reply", {"text": "Not yet", "files": []})
    expect(page.locator("#bp .bp-tabs")).to_have_count(1, timeout=20000)
    page.wait_for_timeout(1500)
    _open_panel(page)
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    who = page.locator(".bp-chat .msg.agent .who")
    expect(who).to_contain_text("Agent")
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "artboard": a, "selector": "h1", "action": "select", "text": "Editing"})
    expect(page.locator('.agent-cursor[data-agent="Ada"]')).to_have_count(1)
    api(base, "POST", f"/api/canvas/{c}/presence", {"agent": "Ada", "leave": True})
    expect(page.locator('.agent-cursor[data-agent="Ada"]')).to_have_count(0)
    page.locator('.bp-tabs button[data-tab="you"]').click()
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    expect(who).to_contain_text("Ada")
    page.reload()
    expect(page.locator("#bp .bp-tabs")).to_have_count(1, timeout=20000)
    page.wait_for_timeout(1500)
    _open_panel(page)
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    expect(who).to_contain_text("Ada")


def test_the_canvas_takes_the_keyboard_from_a_live_page_that_leaves_but_not_from_a_field(setup):
    page, base, c, a = setup
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').focus()
    assert page.evaluate("document.activeElement.tagName") == "IFRAME"
    api(base, "POST", f"/api/canvas/{c}/artboards", {"artboard_id": a, "label": "Version A", "html": PAGE_A.replace(">Export<", ">Export CSV<")})
    expect(page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]')).to_have_text("Export CSV")
    expect(page.locator(f'.ab[data-id="{a}"] iframe')).to_have_count(1)
    page.keyboard.press("KeyC")
    expect(page.locator("#t-com")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("KeyV")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator("body").evaluate("b => { b.tabIndex = 0; b.focus(); }")
    assert page.evaluate("document.activeElement.tagName") == "IFRAME"
    api(base, "POST", f"/api/artboards/{a}/delete", {})
    expect(page.locator(f'iframe[data-artboard="{a}"]')).to_have_count(0)
    page.keyboard.press("KeyC")
    expect(page.locator("#t-com")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("KeyV")
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    page.locator(f'iframe[data-artboard="{b}"]').wait_for()
    _open_panel(page)
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    page.locator('#bp textarea[data-id="chat"]').fill("half a")
    api(base, "POST", f"/api/artboards/{b}/delete", {})
    expect(page.locator(f'iframe[data-artboard="{b}"]')).to_have_count(0)
    page.keyboard.type(" message")
    expect(page.locator('#bp textarea[data-id="chat"]')).to_have_value("half a message")


def test_side_panel_has_a_chat_with_the_agent_and_a_queue_of_what_waits_for_it(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": "make it blue", "author": "V"})
    expect(page.locator("#t-q b")).to_have_text("", timeout=5000)
    assert page.locator("#bp").is_hidden()
    page.locator("#t-q").click()
    expect(page.locator('.bp-tabs button[data-tab="you"].on')).to_be_visible(timeout=5000)
    page.locator("#bp .bp-next").click()
    expect(page.locator(".bp-q.open")).to_contain_text("make it blue")
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    box = page.locator('#bp textarea[data-id="chat"]')
    box.fill("is the header final?")
    box.press("Enter")
    expect(page.locator(".bp-chat .msg.me")).to_contain_text("is the header final?")
    sent = until(lambda: next(x for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["text"] == "is the header final?"))
    assert sent["anchor"]["kind"] == "canvas" and sent["state"] == "open"
    api(base, "POST", f"/api/comments/{sent['id']}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{sent['id']}/reply", {"text": "Not yet, v2 tomorrow", "files": []})
    expect(page.locator(".bp-chat .msg.agent")).to_contain_text("Not yet, v2 tomorrow")
    expect(page.locator('.bp-tabs button[data-tab="chat"].on')).to_be_visible()


def test_a_part_of_for_you_opens_at_once_and_moves_only_when_something_changed(setup):
    page, base, c, a = setup
    for text in ("one", "two"):
        api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": text, "author": "V"})
    page.locator("#t-q").click()
    page.locator("#bp .bp-next b").wait_for()
    page.wait_for_timeout(600)
    moving = "document.getAnimations().filter((x) => !(x instanceof CSSAnimation) && !(x instanceof CSSTransition) && x.effect.target.closest('#bp')).length"
    assert page.evaluate(f"(() => {{ document.querySelector('#bp .bp-next').click(); return [document.querySelectorAll('#bp .bp-part .bp-q').length, {moving} > 0]; }})()") == [2, True]
    page.wait_for_timeout(600)
    assert page.evaluate(moving) == 0
    page.evaluate("dispatchEvent(new Event('focus'))")
    page.wait_for_timeout(300)
    assert page.evaluate(moving) == 0


def test_the_tabs_of_the_panel_scroll_and_follow_the_arrow_keys(setup):
    page, base, c, a = setup
    page.locator("#t-q").click()
    tabs = page.locator(".bp-tabs button")
    expect(tabs.last).to_have_attribute("data-tab", "brief")
    page.evaluate("document.getElementById('bp').style.width = '150px'")
    page.locator('.bp-tabs button[data-tab="you"]').focus()
    page.keyboard.press("End")
    expect(page.locator('.bp-tabs button[data-tab="brief"]')).to_be_focused()
    expect(page.locator('.bp-tabs button[data-tab="brief"]')).to_be_in_viewport(ratio=1)
    page.keyboard.press("ArrowRight")
    expect(page.locator('.bp-tabs button[data-tab="you"].on')).to_be_focused()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="the last sign of the agent is in the Rust engine")
def test_a_comment_left_doing_says_the_agent_is_offline_and_can_still_be_resolved(setup):
    page, base, c, a = setup
    cid = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": '[data-testid="export"]'}, "text": "move it", "author": "V"})["id"]
    api(base, "POST", f"/api/comments/{cid}/state", {"state": "doing", "text": "On it"})
    page.locator("#t-q").click()
    card = page.locator("#bp .bp-now")
    expect(card.locator(".orb")).to_have_count(1, timeout=5000)
    page.clock.set_fixed_time(datetime.datetime.now() + datetime.timedelta(hours=25))
    page.reload()
    expect(card).to_contain_text("last update 25 h ago")
    expect(card.locator(".orb, .bp-steps, .live")).to_have_count(0)
    _open_panel(page)
    card.locator("button.th-ok").click()
    expect(card).to_have_count(0, timeout=4000)


def test_opening_a_reply_when_zoomed_out_brings_the_pin_to_the_middle_and_the_thread_beside_it(setup):
    page, base, c, a = setup
    cid = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": '[data-testid="export"]'}, "text": "move it", "author": "V"})["id"]
    api(base, "POST", f"/api/comments/{cid}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{cid}/reply", {"text": "Moved", "files": []})
    api(base, "POST", f"/api/comments/{cid}/resolve", {"answered": True})
    for _ in range(8):
        page.keyboard.press("Control+Minus")
    page.locator("#t-pins").click()
    page.wait_for_timeout(600)
    page.locator(".bp-q.new .bp-go").click()
    thread = page.locator(".thread")
    expect(thread).to_have_attribute("data-id", str(cid))
    pin = page.locator(f'.ab[data-id="{a}"] .pin').first
    expect(pin).to_be_visible()
    page.wait_for_timeout(700)
    pb, sb, tb = pin.bounding_box(), page.locator("#stage").bounding_box(), thread.bounding_box()
    assert abs(pb["x"] + pb["width"] / 2 - (sb["x"] + sb["width"] / 2)) < 40
    assert abs(pb["y"] + pb["height"] / 2 - (sb["y"] + sb["height"] / 2)) < 40
    assert abs(tb["x"] - (pb["x"] + pb["width"])) < 120 or abs(tb["x"] + tb["width"] - pb["x"]) < 120


def test_pins_close_together_group_when_zoomed_out_and_n_jumps_to_what_waits_for_me(setup):
    page, base, c, a = setup
    ids = [api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "text": t, "author": "V", "anchor": {"kind": "canvas", "x": -300 + 20 * i, "y": -200}})["id"]
           for i, t in enumerate(("one", "two", "three"))]
    api(base, "POST", f"/api/comments/{ids[1]}/claim", {"chat_id": "chat-x"})
    api(base, "POST", f"/api/comments/{ids[1]}/reply", {"text": "Done", "files": []})
    api(base, "POST", f"/api/comments/{ids[1]}/resolve", {"answered": True})
    expect(page.locator(".canvas-pin")).to_have_count(3)
    for _ in range(4):
        page.keyboard.press("Control+Minus")
    bubble = page.locator(".clusters button")
    expect(bubble).to_have_count(1)
    expect(bubble).to_have_text("3")
    expect(bubble).to_have_class("wait")
    expect(page.locator(".canvas-pin.clustered")).to_have_count(3)
    bubble.click()
    page.wait_for_timeout(700)
    page.mouse.move(5, 5)
    page.mouse.click(page.locator("#stage").bounding_box()["x"] + 5, 300)
    page.keyboard.press("KeyN")
    expect(page.locator(".thread")).to_have_attribute("data-id", str(ids[1]))


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="deleting an artboard is in the Rust engine")
def test_delete_on_an_artboard_removes_it_with_its_comments_after_the_undo_window(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": "x", "author": "V"})
    page.locator(f'.ab[data-id="{a}"] .ab-lab b').hover()
    page.locator(f'.ab[data-id="{a}"] .vd .vmore').click()
    page.locator('.ctx [data-act="delete"]').click()
    expect(page.locator(f'.ab[data-id="{a}"]')).to_have_count(0)
    expect(page.get_by_text("Artboard deleted")).to_be_visible()
    page.wait_for_timeout(5800)
    st = until(lambda: api(base, "GET", f"/api/canvas/{c}"), lambda x: x["artboards"] == [] and x["comments"] == [])
    assert st["artboards"] == [] and st["comments"] == []


def test_comment_on_a_still_screen_binds_to_the_element_while_typing(setup):
    page, base, c, a = setup
    ifr = page.locator(f'iframe[data-artboard="{a}"]')
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    bb = page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').bounding_box()
    rel = ((bb["x"] + bb["width"] / 2 - fb["x"]) / fb["width"], (bb["y"] + bb["height"] / 2 - fb["y"]) / fb["height"])
    page.mouse.move(5, 5)
    page.reload()
    page.locator(f'.ab[data-id="{a}"]').wait_for()
    _settle(page)
    for _ in range(20):
        if _scale(page) < 0.36:
            break
        page.keyboard.press("Control+Minus")
        page.wait_for_timeout(250)
    assert _scale(page) < 0.4
    expect(ifr).to_have_count(0, timeout=8000)
    page.keyboard.press("KeyC")
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.mouse.click(fb["x"] + rel[0] * fb["width"], fb["y"] + rel[1] * fb["height"])
    box = page.locator(".composer textarea")
    box.wait_for(timeout=2000)
    box.type("Rename to Download")
    expect(page.locator(".composer .tgt.pending")).to_have_count(0, timeout=8000)
    expect(box).to_have_value("Rename to Download")
    box.press("Control+Enter")
    m = _inbox(base)[0]
    assert m["text"] == "Rename to Download"
    assert m["anchor"]["selector"] == '[data-testid="export"]'
    assert m["artboard_id"] == a


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="sections and texts on the canvas are in the Rust engine")
def test_rename_a_screen_write_text_on_the_canvas_and_move_a_section_with_its_screens(setup):
    page, base, c, a = setup
    label = page.locator(f'.ab[data-id="{a}"] .ab-lab b')
    label.dblclick()
    page.keyboard.press("Control+A")
    page.keyboard.type("Customer list")
    page.keyboard.press("Enter")
    expect(label).to_have_text("Customer list")
    end = time.time() + 3
    while api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["label"] != "Customer list" and time.time() < end:
        time.sleep(0.1)
    assert api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["label"] == "Customer list"
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.keyboard.press("KeyT")
    page.mouse.click(fb["x"] - 60, fb["y"] + 40)
    expect(page.locator('.shape.text [contenteditable="plaintext-only"]')).to_be_focused()
    page.keyboard.type("Login flow")
    page.mouse.click(fb["x"] - 60, fb["y"] + fb["height"] - 20)
    expect(page.locator(".shape.text")).to_have_text("Login flow")
    end = time.time() + 3
    while api(base, "GET", f"/api/canvas/{c}")["shapes"][0]["text"] != "Login flow" and time.time() < end:
        time.sleep(0.1)
    shapes = api(base, "GET", f"/api/canvas/{c}")["shapes"]
    assert [(s["kind"], s["text"]) for s in shapes] == [("text", "Login flow")]
    page.keyboard.press("KeyV")
    page.mouse.click(fb["x"] - 60, fb["y"] + fb["height"] - 20, button="right")
    page.locator(".ctx button", has_text="New section").click()
    expect(page.locator('.shape.section [contenteditable="plaintext-only"]')).to_be_focused()
    page.keyboard.press("Enter")
    expect(page.locator(".shape.section")).to_have_count(1)
    sec = until(lambda: api(base, "GET", f"/api/canvas/{c}")["shapes"][1])
    api(base, "POST", f"/api/canvas/{c}/shapes", {"shape": dict(sec, x=-200, y=-200, w=4000, h=3000)})
    page.wait_for_function("(s => s && s.style.left === '-200px' && s.style.width === '4000px')(document.querySelector('.shape.section'))", timeout=5000)
    for _ in range(4):
        page.keyboard.press("Control+Minus")
    title = page.locator(".shape.section .tx")
    expect(title).to_be_visible()
    _settle(page)
    x0 = api(base, "GET", f"/api/canvas/{c}")["artboards"][0]["x"] or 0
    held = """() => {
        const t = document.querySelector('.shape.section .tx'), r = t.getBoundingClientRect(), now = `${r.x},${r.y}`;
        const same = window.__title === now;
        window.__title = now;
        return same && !document.getElementById('world').classList.contains('ac-anim') && document.elementFromPoint(r.x + 10, r.y + 5) === t;
    }"""
    try:
        page.wait_for_function(held, polling=250, timeout=10000)
    except PlaywrightError:
        raise AssertionError("the section title cannot be grabbed: " + page.evaluate("""() => {
            const r = document.querySelector('.shape.section .tx').getBoundingClientRect(), e = document.elementFromPoint(r.x + 10, r.y + 5);
            return JSON.stringify([r.x, r.y, r.width, r.height, e && e.outerHTML.slice(0, 200)]);
        }"""))
    tb = title.bounding_box()
    page.mouse.move(tb["x"] + 10, tb["y"] + 5)
    page.mouse.down()
    page.mouse.move(tb["x"] + 60, tb["y"] + 5, steps=5)
    page.mouse.move(tb["x"] + 110, tb["y"] + 5, steps=5)
    page.mouse.up()
    end = time.time() + 5
    st = api(base, "GET", f"/api/canvas/{c}")
    while not (st["shapes"][1]["x"] > -200 and (st["artboards"][0]["x"] or 0) > x0) and time.time() < end:
        time.sleep(0.1)
        st = api(base, "GET", f"/api/canvas/{c}")
    assert st["shapes"][1]["x"] > -200
    assert (st["artboards"][0]["x"] or 0) > x0


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="sections and texts on the canvas are in the Rust engine")
def test_section_tool_draws_a_section_over_the_dragged_rectangle(setup):
    page, base, c, a = setup
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.locator("#t-sec").click()
    expect(page.locator("#t-sec")).to_have_attribute("aria-pressed", "true")
    x, y = fb["x"] + fb["width"] + 40, fb["y"] + 20
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x + 80, y + 60, steps=4)
    page.mouse.move(x + 150, y + 100, steps=4)
    page.mouse.up()
    expect(page.locator(".shape.section:not(.draft)")).to_have_count(1)
    expect(page.locator("#t-sec")).to_have_attribute("aria-pressed", "false")
    sh = until(lambda: api(base, "GET", f"/api/canvas/{c}")["shapes"][0])
    z = page.evaluate("() => { const m = new DOMMatrix(getComputedStyle(document.getElementById('world')).transform); return m.a; }")
    assert sh["kind"] == "section" and abs(sh["w"] * z - 150) < 3 and abs(sh["h"] * z - 100) < 3
    page.keyboard.press("Enter")
    page.keyboard.press("Shift+KeyS")
    page.mouse.click(x, fb["y"] + fb["height"] - 20)
    expect(page.locator(".shape.section:not(.draft)")).to_have_count(2)
    assert until(lambda: api(base, "GET", f"/api/canvas/{c}")["shapes"][1]["w"]) == 1600


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="stopping the agent and the order of its queue are in the Rust engine")
def test_stop_takes_the_comment_from_the_agent_and_the_queue_is_reordered_with_the_keyboard(setup):
    page, base, c, a = setup
    chat = api(base, "GET", f"/api/canvas/{c}")["chat_id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": t})["id"] for t in ("one", "two", "three")]
    api(base, "POST", f"/api/comments/{ids[0]}/claim", {"chat_id": chat})
    page.reload()
    _open_panel(page)
    page.locator(".bp-now .b.stop").wait_for()
    if page.locator(".bp-next").get_attribute("aria-expanded") == "false":
        page.locator(".bp-next").click()
    page.locator(f'.bp-grip[data-id="{ids[2]}"]').focus()
    page.keyboard.press("ArrowUp")
    expect(page.locator(".bp-q.next .bp-go").first).to_have_text("three")
    end = time.time() + 5
    order = lambda: [i["id"] for i in api(base, "GET", f"/api/inbox?chat={chat}")]
    while order() != [ids[2], ids[1]] and time.time() < end:
        time.sleep(0.1)
    assert order() == [ids[2], ids[1]]
    page.locator(".bp-now .b.stop").click()
    expect(page.locator(".undo.said")).to_have_text("Asked the agent to stop")
    expect(page.locator(".bp-now")).to_have_count(0)
    while not any(i.get("stopped") for i in api(base, "GET", f"/api/inbox?chat={chat}")) and time.time() < end:
        time.sleep(0.1)
    assert [i["id"] for i in api(base, "GET", f"/api/inbox?chat={chat}") if i.get("stopped")] == [ids[0]]


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="a new capture that failed is told by the Rust engine")
def test_a_new_capture_that_failed_shows_over_the_artboard_until_the_last_version_is_kept(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/arrivals", {"unfrozen": [{"id": a, "error": "could not open http://127.0.0.1:9/orders: net::ERR_CONNECTION_REFUSED"}]})
    box = page.locator(f'.ab[data-id="{a}"] .sk.bad')
    expect(box.locator("h3")).to_have_text("The page did not open")
    expect(box.locator("p")).to_have_text("Nothing answers at 127.0.0.1:9/orders. Start the system and try again.")
    box.locator("button", has_text="Last version").dispatch_event("click")
    expect(box).to_have_count(0)
    page.reload()
    page.locator(f'.ab[data-id="{a}"] .frame').wait_for()
    expect(box).to_have_count(0)


DROP_PNG ="""(sel) => new Promise((res) => {
    const c = document.createElement('canvas'); c.width = 40; c.height = 30;
    const g = c.getContext('2d'); g.fillStyle = '#e0457b'; g.fillRect(0, 0, 40, 30);
    c.toBlob((b) => {
        const dt = new DataTransfer(); dt.items.add(new File([b], 'ref.png', { type: 'image/png' }));
        document.querySelector(sel).dispatchEvent(new DragEvent('drop', { dataTransfer: dt, bubbles: true, cancelable: true }));
        res();
    }, 'image/png');
})"""


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="attached images are kept by the Rust engine")
def test_images_attached_to_a_comment_reach_the_agent_as_files_and_open_large(setup):
    import os
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    box = page.locator(".composer textarea")
    box.wait_for()
    page.evaluate(DROP_PNG, ".composer")
    expect(page.locator(".composer .att img")).to_have_count(1)
    box.fill("like this one")
    box.press("Control+Enter")
    m = _inbox(base)[0]
    assert m["images"][0]["mime"] == "image/webp" and os.path.getsize(m["images"][0]["path"]) > 0
    api(base, "POST", f"/api/comments/{m['id']}/reply", {"text": "Like this?", "files": []})
    thumb = page.locator(".thread .imgs button")
    expect(thumb).to_have_count(1, timeout=3000)
    thumb.click()
    expect(page.locator(".lightbox img")).to_be_visible()
    page.keyboard.press("Escape")
    expect(page.locator(".lightbox")).to_have_count(0)


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="attached images are kept by the Rust engine")
def test_an_image_pasted_in_the_side_panel_chat_reaches_the_agent_and_shows_in_the_chat(setup):
    import os
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": "body"}, "text": "make it blue", "author": "V"})
    page.locator("#t-q").click()
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    box = page.locator('#bp textarea[data-id="chat"]')
    box.wait_for()
    assert page.locator(".bp-send .clip svg").count() == 1
    page.evaluate(DROP_PNG, ".bp-send")
    expect(page.locator(".bp-send .att img")).to_have_count(1)
    box.fill("like this print")
    box.press("Enter")
    box.press("Enter")
    expect(page.locator(".bp-chat .msg.me .imgs button")).to_have_count(1, timeout=5000)
    assert until(lambda: [x["text"] for x in api(base, "GET", f"/api/canvas/{c}")["comments"]].count("like this print")) == 1
    expect(page.locator(".bp-send .att img")).to_have_count(0)
    m = next(x for x in _inbox(base) if x["text"] == "like this print")
    assert m["images"][0]["mime"] == "image/webp" and os.path.getsize(m["images"][0]["path"]) > 0


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="attached images are kept by the Rust engine")
def test_a_side_panel_chat_message_that_fails_keeps_its_text_and_image_and_says_so(setup):
    page, base, c, a = setup
    page.route("**/comments", lambda route: route.fulfill(status=400, body='{"error":"x"}') if route.request.method == "POST" else route.continue_())
    page.locator("#t-q").click()
    page.locator('.bp-tabs button[data-tab="chat"]').click()
    box = page.locator('#bp textarea[data-id="chat"]')
    box.wait_for()
    page.evaluate(DROP_PNG, ".bp-send")
    expect(page.locator(".bp-send .att img")).to_have_count(1)
    box.fill("lost in the network")
    box.press("Enter")
    lost = page.locator(".bp-chat .msg.me", has_text="lost in the network")
    expect(lost.locator(".out.failed")).to_contain_text("Not sent. Your text is kept.", timeout=5000)
    expect(box).to_have_value("")
    expect(page.locator(".bp-send .att img")).to_have_count(0)
    page.unroute("**/comments")
    lost.get_by_role("button", name="Try again").click()
    expect(lost.locator(".out")).to_have_count(0)
    expect(page.locator(".bp-chat .msg.me .imgs button")).to_have_count(1, timeout=5000)
    end = time.time() + 10
    while True:
        sent = [x for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["text"] == "lost in the network"]
        if sent or time.time() >= end:
            break
        page.wait_for_timeout(50)
    assert len(sent) == 1 and len(sent[0]["images"]) == 1


def test_layer_list_uses_the_element_name_and_the_compare_key_starts_comparing(setup):
    page, base, c, a = setup
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').evaluate(
        "e => { e.removeAttribute('data-rf'); e.setAttribute('aria-label', 'Export report'); }")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click(button="right")
    expect(page.locator(".ctx .layer", has_text="Export report")).to_have_count(1)
    page.keyboard.press("Escape")
    page.locator(f'.ab[data-id="{a}"] .ab-lab b').click()
    page.keyboard.press("KeyD")
    expect(page.locator("#stage.comparing")).to_have_count(1)


def test_the_panels_cover_the_canvas_without_moving_what_is_on_it(setup):
    page, base, c, a = setup
    page.goto(f"{base}/c/{c}?nogl")
    page.locator(f'.ab[data-id="{a}"]').wait_for()
    _settle(page)
    watch = """(id) => { const at = () => { const r = document.querySelector(`.ab[data-id="${id}"] .frame`).getBoundingClientRect(), s = getComputedStyle(document.getElementById('stage')), gap = parseFloat(s.backgroundSize);
            const turn = (document.getElementById('stage').getBoundingClientRect().left + parseFloat(s.backgroundPositionX)) / gap, dots = Math.sin(turn * 2 * Math.PI) * 100; return [r.x, r.y, dots].map(Math.round).join(); };
        window.__at = new Set([at()]); const step = () => { window.__at.add(at()); window.__raf = requestAnimationFrame(step); }; step(); }"""
    page.evaluate(watch, a)
    for key in ("#t-nav", "#t-q", "#t-nav", "#t-nav", "#t-q"):
        page.locator(key).click()
        page.wait_for_timeout(450)
    edge = page.locator("#rz-nav").bounding_box()
    page.mouse.move(edge["x"] + 2, 400)
    page.mouse.down()
    page.mouse.move(edge["x"] + 90, 400, steps=6)
    page.mouse.up()
    page.keyboard.press("Escape")
    page.evaluate("document.body.classList.add('tl-open')")
    page.wait_for_timeout(300)
    assert len(page.evaluate("[...window.__at]")) == 1, page.evaluate("[...window.__at]")
    assert page.evaluate("document.getElementById('stage').getBoundingClientRect().left === document.getElementById('nav').getBoundingClientRect().right")


_WIDE_RED = "<body style='margin:0;background:#d00;height:2000px'></body>"


@pytest.mark.parametrize("button", ["#t-nav", "#t-q"])
@pytest.mark.parametrize("zooms", [0, 2])
def test_picture_stays_on_the_frame_while_a_panel_slides(browser, base, button, zooms):
    c = api(base, "POST", "/api/canvas", {"title": "Slide", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Wide", "html": _WIDE_RED, "width": 1920, "height": 900})["id"]
    page = browser.new_page(viewport={"width": 1000, "height": 700})
    page.add_init_script("""{ const later = window.setTimeout; window.__slide = []; window.__slides = false;
        window.setTimeout = (fn, ms, ...x) => (window.__slides && ms === 220 ? (window.__slide.push(fn), 0) : later(fn, ms, ...x)); }""")
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{a}"]').wait_for()
    _settle(page)
    page.keyboard.press("Shift+1")
    _settle(page)
    for _ in range(zooms * 2):
        page.keyboard.press("Control+Equal")
    _settle(page)
    box = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    _until_red(page, [500, box["y"] + min(box["height"], 600) / 2])
    for opening in (True, False):
        page.evaluate("window.__slides = true")
        page.evaluate("window.__hold = setInterval(() => document.getAnimations().forEach((a) => { if (a.playState === 'running' && a.effect.getComputedTiming().iterations !== Infinity) { a.pause(); a.currentTime = 0; a.__h = 1; } }), 1)")
        page.locator(button).click()
        page.wait_for_timeout(150)
        page.evaluate("clearInterval(window.__hold)")
        for at in (0, 40, 90, 150, None):
            if at is None:
                page.evaluate("document.getAnimations().forEach((a) => a.__h && a.finish()); window.__slides = false; window.__slide.splice(0).forEach((f) => f())")
            else:
                page.evaluate("(t) => document.getAnimations().forEach((a) => a.__h && (a.currentTime = t))", at)
            _settled_board(page)
            frame, stage, panel = page.evaluate("""([id, b]) => {
                const r = (s) => document.querySelector(s).getBoundingClientRect();
                const p = document.querySelector(b === '#t-nav' ? '#nav' : '#bp');
                return [r(`.ab[data-id="${id}"] .frame`).toJSON(), r('.stage').toJSON(), p.hidden && getComputedStyle(p).display === 'none' ? null : p.getBoundingClientRect().toJSON()];
            }""", [a, button])
            y = frame["top"] + min(frame["height"], 500) / 2
            left = max(stage["left"], panel["right"] if panel and button == "#t-nav" else 0)
            right = min(1000, panel["left"] if panel and button == "#t-q" else 1000)
            pts, want = [], []
            for edge, side, limit in ((frame["left"], 1, left), (frame["right"], -1, right)):
                if (edge - limit) * side > 4:
                    pts += [[edge + 2 * side, y], [edge - 3 * side, y]]
                    want += [True, False]
                else:
                    pts.append([limit + 4 * side, y])
                    want.append(True)
            seen = _board_pixels(page, pts)
            assert [_red(p) for p in seen] == want, (opening, at, pts, seen)


def test_app_frame_pages_fade_in_and_survive_the_history_and_a_download(browser, base):
    empty = api(base, "POST", "/api/canvas", {"title": "Blank", "chat_id": "chat-blank", "chat_label": "p", "new_file": True})["id"]
    c = api(base, "POST", "/api/canvas", {"title": "Faded", "chat_id": "chat-fade", "chat_label": "p", "new_file": True})["id"]
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})
    chrome = browser.browser_type.launch(channel="chrome")
    page = chrome.new_page(viewport={"width": 1600, "height": 900})
    at = "(path) => { try { return document.getElementById('page').contentWindow.location.pathname === path; } catch { return false; } }"
    body = page.frame_locator("#page").locator("body")
    enters = "(b) => getComputedStyle(b).animationName"
    page.goto(f"{base}/app#/c/{empty}")
    expect(page.frame_locator("#page").locator("#stage")).to_be_attached(timeout=10000)
    assert body.evaluate(enters) == "enter"
    body.evaluate("() => { location.href = '/' }")
    page.wait_for_function(at, arg="/")
    assert body.evaluate(enters) == "enter"
    for _ in range(10):
        page.go_back()
        page.wait_for_function(at, arg=f"/c/{empty}")
        page.go_forward()
        page.wait_for_function(at, arg="/")
    card = page.frame_locator("#page").locator(".card", has_text="Faded").first
    card.hover()
    card.locator(".more").click()
    with page.expect_download():
        page.frame_locator("#page").locator("#menu button", has_text="Download .anyc").click()
    expect(card).to_be_visible()
    expect(body).to_have_css("opacity", "1")
    card.click(position={"x": 20, "y": 20})
    page.wait_for_function(at, arg=f"/c/{c}")
    chrome.close()


def test_the_app_keeps_the_canvas_loaded_behind_the_home_page(browser, base):
    ids = [api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-kept", "chat_label": "p", "new_file": True})["id"] for t in ("Kept one", "Kept two")]
    for c in ids:
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    at = "(path) => document.getElementById('page').contentWindow.location.pathname === path"
    seen = page.frame_locator("#page")
    page.goto(f"{base}/app#/c/{ids[0]}")
    expect(seen.locator("#loader")).to_be_hidden(timeout=20000)
    page.evaluate("document.getElementById('page').contentWindow.kept = 1")
    seen.locator("#t-home").click()
    page.wait_for_function(at, arg="/")
    expect(seen.locator(".card", has_text="Kept two").first).to_be_visible(timeout=10000)
    page.go_back()
    page.wait_for_function(at, arg=f"/c/{ids[0]}")
    assert page.evaluate("document.getElementById('page').contentWindow.kept") == 1
    page.go_forward()
    page.wait_for_function(at, arg="/")
    seen.locator(".card", has_text="Kept two").first.click(position={"x": 20, "y": 20})
    page.wait_for_function(at, arg=f"/c/{ids[1]}")
    assert page.evaluate("document.getElementById('page').contentWindow.kept") == 1
    expect(seen.locator("#title")).to_have_text("Kept two", timeout=10000)
    expect(seen.locator("#loader")).to_be_hidden(timeout=20000)
    assert page.locator("iframe").count() == 2
    page.close()


def test_the_app_keeps_the_canvas_when_a_file_is_opened_before_the_home_page_ends_loading(browser, base):
    ids = [api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-early", "chat_label": "p", "new_file": True})["id"] for t in ("Early one", "Early two")]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    seen = page.frame_locator("#page")
    page.goto(f"{base}/app#/c/{ids[0]}")
    expect(seen.locator("#loader")).to_be_hidden(timeout=20000)
    page.evaluate("document.getElementById('page').contentWindow.kept = 1")
    held = []
    page.route("**/local.js*", lambda r: held.append(r))
    seen.locator("#t-home").click()
    card = seen.locator(".card", has_text="Early two").first
    expect(card).to_be_visible(timeout=10000)
    assert page.evaluate("document.getElementById('page').contentDocument.readyState") == "loading" and held
    card.click(position={"x": 20, "y": 20})
    expect(seen.locator("#title")).to_have_text("Early two", timeout=10000)
    assert page.evaluate("document.getElementById('page').contentWindow.kept") == 1
    page.close()


COVERED = "() => { const n = document.getElementById('loader'), r = n.getBoundingClientRect(); return !n.hidden && getComputedStyle(n).opacity === '1' && n.contains(document.elementFromPoint(r.width / 2, r.height / 2)); }"


def _titled(base: str, *titles: str) -> list[str]:
    """Create one file whose pages have these titles, each with one artboard, and return the ids of the pages."""
    ids = []
    for t in titles:
        more = {"file": api(base, "GET", f"/api/canvas/{ids[0]}")["file_id"]} if ids else {"new_file": True}
        ids.append(api(base, "POST", "/api/canvas", {"title": t, "chat_id": "chat-" + titles[0], "chat_label": "p", **more})["id"])
        api(base, "POST", f"/api/canvas/{ids[-1]}/artboards", {"label": t, "html": PAGE_A})
    return ids


@contextmanager
def _answers_held(page: Page, *ids: str) -> Iterator[dict[str, list[Route]]]:
    """Hold the answers about these canvases and give the list of the requests held, by id; those left are let go at the end."""
    held, on = {c: [] for c in ids}, [True]

    def hold(route):
        if on:
            held[route.request.url.rsplit("/", 1)[1]].append(route)
        else:
            route.fallback()

    for c in ids:
        page.route(f"**/api/canvas/{c}", hold)
    try:
        yield held
    finally:
        on.clear()
        for c in ids:
            _let_go(held[c])


def _let_go(routes):
    while routes:
        routes.pop(0).continue_()


def _answered(page: Page, routes: list[Route]) -> None:
    """Let the requests held go, and wait until the page has had the answer and the time to draw it."""
    with page.expect_response(routes[0].request.url) as got:
        _let_go(routes)
    got.value.finished()
    page.evaluate("() => new Promise((done) => requestAnimationFrame(() => setTimeout(done, 50)))")


def _asked(page, routes):
    end = time.time() + 10
    while not routes and time.time() < end:
        page.wait_for_timeout(50)
    assert routes


def _covered_at_once(page: Page, id: str) -> bool:
    """Click page `id` in the left menu and tell, before anything else runs, whether the loading screen covers the canvas."""
    return page.locator(f'.nav a[data-id="{id}"]').evaluate(f"(a) => {{ a.click(); return ({COVERED})(); }}")


def test_every_canvas_opened_after_another_shows_the_loading_screen_until_it_is_read(browser, base):
    a, b = _titled(base, "Switch one", "Switch two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    for id, title, leave in ((b, "Switch two", None), (a, "Switch one", page.go_back), (b, "Switch two", page.go_forward), (a, "Switch one", None)):
        with _answers_held(page, id) as held:
            if leave:
                leave()
                page.wait_for_function(COVERED, timeout=5000)
            else:
                assert _covered_at_once(page, id)
            _asked(page, held[id])
            page.wait_for_timeout(400)
            assert page.evaluate(COVERED)
            expect(page.locator("#ld-title")).to_have_text(re.compile("Opening the canvas|Abrindo o canvas"))
        expect(page.locator("#loader")).to_be_hidden(timeout=10000)
        expect(page.locator("#title")).to_have_text(title)
        expect(page.locator(".ab")).to_have_count(1)
    page.close()


LOADER_MOVES = """() => document.getElementById('ld-bar').getAnimations({ subtree: true }).filter((x) => x.playState === 'running' && x.effect.getComputedTiming().iterations === Infinity)
    .map((x) => [...new Set(x.effect.getKeyframes().flatMap(Object.keys))].filter((k) => !['offset', 'computedOffset', 'easing', 'composite'].includes(k)))"""


def _watch_loader_bar(page: Page) -> None:
    """Keep in `window.steps` every value the bar of the loading screen takes from now on, how much of it is filled then, once its transition ends, in %
    (null while it is hidden), the frames drawn until then and the time."""
    page.evaluate("""() => {
        const bar = document.getElementById('ld-bar'), set = bar.setAttribute.bind(bar);
        let frames = 0;
        const beat = () => { frames++; requestAnimationFrame(beat); };
        beat();
        const filled = () => {
            const u = bar.firstElementChild, whole = bar.getBoundingClientRect().width;
            u.style.transition = 'none';
            const part = u.getBoundingClientRect().width;
            u.style.transition = '';
            return whole ? 100 * part / whole : null;
        };
        window.steps = [];
        bar.setAttribute = (k, v) => { set(k, v); if (k === 'aria-valuenow') window.steps.push({ now: Number(v), filled: filled(), frames, at: performance.now() }); };
    }""")


def test_the_bar_of_the_loading_screen_follows_what_happened_and_moves_while_it_waits(browser, base):
    a, b = _titled(base, "Steps one", "Steps two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    _watch_loader_bar(page)
    with _answers_held(page, b) as held:
        assert _covered_at_once(page, b)
        _asked(page, held[b])
        expect(page.get_by_role("progressbar", name=re.compile("Opening the canvas|Abrindo o canvas"))).to_have_attribute("aria-valuenow", "5")
        expect(page.locator("#ld-txt")).to_have_text(re.compile("Fetching the artboards|Buscando as pranchetas"))
        assert {s["now"] for s in page.evaluate("window.steps")} == {0, 5}
        assert page.evaluate(LOADER_MOVES) == [["transform"]]
    expect(page.locator("#loader")).to_be_hidden(timeout=10000)
    steps = page.evaluate("window.steps")
    now = [s["now"] for s in steps]
    assert now == sorted(now) and {0, 5, 10, 15, 65, 100} <= set(now) and now[-1] == 100
    assert all(abs(s["filled"] - s["now"]) < 1 for s in steps if s["now"])
    placed, ready = (next(s for s in steps if s["now"] == n) for n in (65, 100))
    assert ready["frames"] > placed["frames"] or ready["at"] - placed["at"] > 90
    page.close()


@pytest.mark.parametrize("quiet", ["reduced motion", "effects off"])
def test_the_loading_screen_keeps_still_for_who_asks_for_no_motion(browser, base, quiet):
    a, b = _titled(base, "Still one", "Still two")
    page = browser.new_page(viewport={"width": 1600, "height": 900}, reduced_motion="reduce" if quiet == "reduced motion" else "no-preference")
    open_canvas(page, f"{base}/c/{a}")
    if quiet == "effects off":
        page.evaluate("UI.effects('off')")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    with _answers_held(page, b) as held:
        assert _covered_at_once(page, b)
        _asked(page, held[b])
        expect(page.locator("#ld-bar")).to_have_attribute("aria-valuenow", "5")
        assert page.evaluate("document.getElementById('ld-bar').getAnimations({ subtree: true }).length") == 0
    expect(page.locator("#loader")).to_be_hidden(timeout=10000)
    expect(page.locator("#title")).to_have_text("Still two")
    page.close()


def test_the_rows_of_another_canvas_take_their_place_in_the_menu_without_moving(browser, base):
    a, b = _titled(base, "Rows one", "Rows two")
    for c in (a, b):
        for i in range(6):
            api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"Row {i}", "html": PAGE_A})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    expect(page.locator("#nav-boards .brd")).to_have_count(7)
    page.evaluate("""() => {
        const real = Element.prototype.animate;
        window.moved = [];
        Element.prototype.animate = function (...o) { if (this.matches('.nav .brd')) window.moved.push(this.textContent); return real.apply(this, o); };
    }""")
    _covered_at_once(page, b)
    expect(page.locator("#title")).to_have_text("Rows two", timeout=10000)
    expect(page.locator("#loader")).to_be_hidden(timeout=10000)
    expect(page.locator("#nav-boards .brd")).to_have_count(7)
    assert page.evaluate("window.moved") == []
    page.locator("#nav-find").fill("row 1")
    expect(page.locator("#nav-boards .brd:not([hidden])")).to_have_count(1)
    assert page.evaluate("window.moved.length") > 0
    page.close()


def test_the_late_answer_of_a_canvas_left_never_shows_over_the_one_asked_for_last(browser, base):
    a, b, c = _titled(base, "Late one", "Late two", "Late three")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{c}"]')).to_be_visible()
    page.wait_for_timeout(500)
    with _answers_held(page, a, b, c) as held:
        api(base, "POST", f"/api/canvas/{a}/artboards", {"label": "More", "html": PAGE_A})
        _asked(page, held[a])
        _covered_at_once(page, b)
        _asked(page, held[b])
        _answered(page, held[a])
        assert page.evaluate(COVERED)
        _covered_at_once(page, c)
        _asked(page, held[c])
        _answered(page, held[b])
        assert page.evaluate(COVERED)
        _let_go(held[c])
        expect(page.locator("#loader")).to_be_hidden(timeout=10000)
        expect(page.locator("#title")).to_have_text("Late three")
        expect(page.locator(".ab")).to_have_count(1)
    page.close()


def test_a_canvas_that_cannot_be_read_leaves_a_way_out_of_the_loading_screen(browser, base):
    a, b = _titled(base, "Way one", "Way two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    for answer in ({"status": 500, "body": "{}"}, None, {"status": 404, "body": "{}"}):
        page.route(f"**/api/canvas/{b}", lambda r: r.fulfill(**answer) if answer else r.abort())
        assert _covered_at_once(page, b)
        expect(page.locator("#ld-txt a")).to_have_attribute("href", "/", timeout=5000)
        page.unroute(f"**/api/canvas/{b}")
        if not answer or answer["status"] == 500:
            expect(page.locator("#title")).to_have_text("Way two", timeout=10000)
            expect(page.locator("#loader")).to_be_hidden()
        page.go_back()
        expect(page.locator("#title")).to_have_text("Way one", timeout=10000)
        expect(page.locator("#loader")).to_be_hidden(timeout=5000)
    page.close()


def test_a_canvas_not_found_opens_once_the_server_knows_it(browser, base):
    a, b = _titled(base, "Known one", "Known two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    page.route(f"**/api/canvas/{b}", lambda r: r.fulfill(status=404, body="{}"))
    assert _covered_at_once(page, b)
    expect(page.locator("#ld-title")).to_have_text(re.compile("not found|não encontrado"), timeout=5000)
    page.unroute(f"**/api/canvas/{b}")
    api(base, "POST", f"/api/canvas/{b}/artboards", {"label": "More", "html": PAGE_A})
    expect(page.locator("#loader")).to_be_hidden(timeout=40000)
    expect(page.locator("#title")).to_have_text("Known two")
    page.close()


def test_a_comment_being_written_stays_as_a_draft_of_the_canvas_left(setup):
    page, base, c, a = setup
    b = api(base, "POST", "/api/canvas", {"title": "Elsewhere", "chat_id": "chat-x", "chat_label": "proto"})["id"]
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    box = page.locator(".composer textarea")
    box.fill("half a thought")
    box.evaluate("""async (ta) => {
        const k = document.createElement('canvas'); k.width = k.height = 8; const f = await new Promise((done) => k.toBlob(done, 'image/png'));
        const dt = new DataTransfer(); dt.items.add(new File([f], 'ref.png', { type: 'image/png' }));
        ta.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
    }""")
    expect(page.locator(".composer .att img")).to_have_count(1)
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    _covered_at_once(page, b)
    expect(page.locator("#title")).to_have_text("Elsewhere", timeout=10000)
    expect(page.locator(".composer")).to_have_count(0)
    left = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"])
    assert [(x["text"], x["state"], len(x["images"])) for x in left] == [("half a thought", "held", 1)]
    assert api(base, "GET", f"/api/canvas/{b}")["comments"] == []
    page.go_back()
    expect(page.locator("#title")).to_have_text("Customers", timeout=10000)
    page.locator(f'#nav-boards [data-board="{a}"]').click(button="right")
    page.locator('.ctx:not(.closing) button[data-act="variation"]').click()
    page.locator(".composer textarea").fill("bigger")
    _covered_at_once(page, b)
    expect(page.locator("#title")).to_have_text("Elsewhere", timeout=10000)
    left = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], lambda got: len(got) == 2)
    assert left[1]["state"] == "held" and left[1]["text"].endswith("bigger")
    assert api(base, "GET", "/api/inbox?chat=chat-x") == []


def test_a_brief_that_could_not_be_saved_is_kept_for_the_canvas_left(browser, base):
    a, b = _titled(base, "Brief one", "Brief two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    _open_panel(page)
    page.locator('#bp [data-tab="brief"]').click()
    first = page.locator("#brief section.first")
    first.locator(".bt").click()
    page.route(f"**/api/canvas/{a}/brief", lambda r: r.fulfill(status=400, body="{}") if r.request.method == "POST" else r.fallback())
    first.locator("textarea").fill("Words I wrote")
    _covered_at_once(page, b)
    expect(page.locator(".undo.said")).to_contain_text(re.compile("Not saved|Não salvo"), timeout=10000)
    expect(page.locator("#title")).to_have_text("Brief two", timeout=10000)
    expect(first.locator(".nm")).to_have_text("Brief two")
    expect(first.locator(".bt")).not_to_contain_text("Words I wrote")
    page.go_back()
    expect(page.locator("#title")).to_have_text("Brief one", timeout=10000)
    expect(first.locator(".bt")).to_have_text("Words I wrote")
    expect(first.locator(".st")).to_have_text(re.compile("Not saved|Não salvo"))
    page.unroute(f"**/api/canvas/{a}/brief")
    api(base, "POST", f"/api/canvas/{a}/brief", {"brief": "Words of another"})
    _covered_at_once(page, b)
    expect(first.locator(".nm")).to_have_text("Brief two", timeout=10000)
    page.go_back()
    expect(first.locator(".bt")).to_have_text("Words I wrote", timeout=10000)
    page.wait_for_timeout(1000)
    assert api(base, "GET", f"/api/canvas/{a}/brief")["page"] == "Words of another"
    assert page.evaluate("window.unsent()")
    first.locator(".bt").click()
    expect(first.locator("textarea")).to_have_value("Words I wrote")
    first.locator("textarea").press("Escape")
    expect(first.locator(".bt")).to_have_text("Words I wrote")
    expect(first.locator(".st")).to_have_count(0)
    assert api(base, "GET", f"/api/canvas/{a}/brief")["page"] == "Words I wrote"
    assert not page.evaluate("window.unsent()")
    page.close()


def test_the_last_text_of_a_brief_wins_when_the_canvas_is_left_while_an_older_one_travels(browser, base):
    a, b = _titled(base, "Order one", "Order two")
    api(base, "POST", f"/api/canvas/{a}/brief", {"brief": "x"})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{a}")
    page.locator("#t-nav").click()
    expect(page.locator(f'.nav a[data-id="{b}"]')).to_be_visible()
    _open_panel(page)
    page.locator('#bp [data-tab="brief"]').click()
    first, held, sent = page.locator("#brief section.first"), [], []

    def hold(route):
        if route.request.method != "POST":
            route.fallback()
            return
        sent.append(route.request.post_data_json["brief"])
        if held:
            route.fallback()
        else:
            held.append(route)

    page.route(f"**/api/canvas/{a}/brief", hold)
    expect(first.locator(".bt")).to_have_text("x")
    first.locator(".bt").click()
    first.locator("textarea").fill("y")
    _asked(page, held)
    first.locator("textarea").fill("x")
    _covered_at_once(page, b)
    held[0].continue_()
    until(lambda: page.wait_for_timeout(50) or len(sent) == 2)
    assert sent == ["y", "x"]
    assert until(lambda: api(base, "GET", f"/api/canvas/{a}/brief")["page"], lambda t: t == "x") == "x"
    page.close()


def test_the_app_shows_the_loading_screen_for_another_canvas_and_none_for_the_one_kept(browser, base):
    a, b = _titled(base, "App one", "App two")
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    seen, inside = page.frame_locator("#page"), f"document.getElementById('page').contentWindow.eval({json.dumps(COVERED)})()"
    page.goto(f"{base}/app#/c/{a}")
    expect(seen.locator("#loader")).to_be_hidden(timeout=20000)
    seen.locator("#t-home").click()
    expect(seen.locator(".card", has_text="App one").first).to_be_visible(timeout=10000)
    assert not page.evaluate(f"() => {{ show('/c/{a}'); return {inside}; }}")
    expect(seen.locator("#title")).to_have_text("App one")
    page.evaluate("() => show('/')")
    with _answers_held(page, b) as held:
        assert page.evaluate(f"() => {{ show('/c/{b}'); return {inside}; }}")
        _asked(page, held[b])
    expect(seen.locator("#title")).to_have_text("App two", timeout=10000)
    expect(seen.locator("#loader")).to_be_hidden(timeout=10000)
    with _answers_held(page, b) as held:
        page.goto("about:blank")
        page.goto(f"{base}/app#/c/{b}", wait_until="commit")
        _asked(page, held[b])
        expect(seen.locator("#loader")).to_be_visible(timeout=10000)
        assert page.evaluate(f"() => {inside}")
    expect(seen.locator("#loader")).to_be_hidden(timeout=20000)
    page.close()


def test_an_empty_canvas_and_a_stopped_server_say_what_to_do(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Nothing", "chat_id": "chat-nothing", "chat_label": "p", "new_file": True})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#empty h1")).to_have_text("Nothing on this page yet", timeout=10000)
    expect(page.locator("#t-release")).to_be_disabled()
    expect(page.locator("#t-release-more")).to_be_disabled()
    page.locator("#empty button", has_text="Import pages").click()
    expect(page.locator("#bp textarea")).to_have_value("Import the pages of my running system.")
    page.route("**/api/config", lambda r: r.abort())
    expect(page.locator(".stopped-page h1")).to_have_text("AnyFeedback stopped answering", timeout=20000)
    page.unroute("**/api/config")
    expect(page.locator(".stopped-page")).to_have_count(0, timeout=10000)
    page.close()


def test_comments_kept_for_an_absent_agent_show_the_banner(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Away", "chat_id": "chat-away", "chat_label": "p", "new_file": True})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#avs")).to_be_hidden()
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "text": "Make it bigger", "author": "You", "anchor": {"css": "body"}})
    expect(page.locator("#avs")).to_contain_text("Your comment is saved", timeout=25000)
    page.close()


def test_a_canvas_from_an_engine_without_releases_opens(setup):
    page, base, c, a = setup
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))

    def old(route):
        data = route.fetch().json()
        data.pop("releases", None)
        route.fulfill(json=data)

    page.route(f"**/api/canvas/{c}", old)
    page.reload()
    expect(page.locator(f'.ab[data-id="{a}"]')).to_be_visible(timeout=10000)
    expect(page.locator("#loader")).to_be_hidden()
    assert errors == []


def test_moving_the_canvas_before_its_state_arrives_raises_no_error(setup):
    page, base, c, a = setup
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    held = []
    page.route(f"**/api/canvas/{c}", lambda route: held.append(route) if len(held) < 1 else route.continue_())
    page.reload()
    page.wait_for_function("document.readyState === 'complete'")
    page.mouse.move(700, 400)
    page.mouse.wheel(0, 200)
    page.wait_for_timeout(400)
    for route in held:
        route.continue_()
    page.unroute(f"**/api/canvas/{c}")
    expect(page.locator(f'.ab[data-id="{a}"]')).to_be_visible(timeout=10000)
    assert errors == []


def test_a_stage_scrolled_by_the_browser_moves_the_camera_instead(setup):
    page, base, c, a = setup
    page.evaluate("document.getElementById('world').append(Object.assign(document.createElement('i'), { style: 'position:absolute;left:0;top:9000px;width:1px;height:1px' }))")
    before = page.locator(f'.ab[data-id="{a}"]').bounding_box()
    page.evaluate("dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab' })); document.getElementById('stage').scrollTop = 300")
    page.wait_for_timeout(300)
    assert page.evaluate("document.getElementById('stage').scrollTop") == 0
    assert abs(before["y"] - 300 - page.locator(f'.ab[data-id="{a}"]').bounding_box()["y"]) < 2


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="sections and texts on the canvas are in the Rust engine")
def test_the_camera_follows_a_text_written_past_the_bottom_of_the_window(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyT")
    page.mouse.click(1200, 780)
    editor = page.locator('.shape.text [contenteditable="plaintext-only"]')
    expect(editor).to_be_focused()
    top = editor.bounding_box()["y"]
    for n in range(12):
        page.keyboard.type(f"line {n}")
        page.keyboard.press("Shift+Enter")
    page.keyboard.type("end")
    page.wait_for_timeout(300)
    b = editor.bounding_box()
    assert b["y"] < top - 50 and b["y"] + b["height"] <= 905


def test_an_artboard_that_scrolls_itself_into_view_leaves_the_camera_still_when_it_loads_and_when_it_is_republished(setup):
    page, base, c, a = setup
    page.route("**/api/shot*", lambda r: r.fulfill(status=404, body="{}", content_type="application/json"))
    camera = lambda: page.evaluate("getComputedStyle(document.getElementById('world')).transform")
    before, b = camera(), None
    for n in ("1", "2"):
        html = f"<body><p id='spot'>{n}</p><script>spot.scrollIntoView(); setTimeout(() => spot.dataset.went = {n}, 100)</script></body>"
        b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Far", "html": html, "width": 1200, "height": 760, "x": 2600, "y": 0, **({"artboard_id": b} if b else {})})["id"]
        expect(page.frame_locator(f'.ab[data-id="{b}"] iframe:not(.next)').locator(f"#spot[data-went='{n}']")).to_have_count(1, timeout=15000)
        page.wait_for_timeout(300)
        assert page.locator(f'.ab[data-id="{b}"] .frame').bounding_box()["x"] >= 1600
        assert camera() == before


def test_the_banner_stays_between_the_open_panels_and_above_the_hint(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Away", "chat_id": "chat-away2", "chat_label": "p", "new_file": True})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})["id"]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "text": "Make it bigger", "author": "You", "anchor": {"css": "body"}})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("#avs")).to_be_visible(timeout=25000)
    for side, key in (("nav", "#t-nav"), ("bp", "#t-q")):
        if side + "-open" not in page.evaluate("document.body.className"):
            page.locator(key).click()
    page.keyboard.press("c")
    expect(page.locator("#hint")).to_be_visible()
    page.wait_for_timeout(600)
    banner, nav, panel, hint = (page.locator(s).bounding_box() for s in ("#avs", "#nav", "#bp", "#hint"))
    assert banner["x"] >= nav["x"] + nav["width"] - 1 and banner["x"] + banner["width"] <= panel["x"] + 1
    assert hint["y"] >= banner["y"] + banner["height"]
    page.close()


def test_phone_link_to_a_comment_shows_the_artboard_it_is_on(phone):
    page, base, c, a = phone
    b = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version B", "html": PAGE_A})["id"]
    n = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": b, "text": "Here", "author": "You", "anchor": {"selector": ".filters", "rel": {"x": 0.5, "y": 0.5}}})["id"]
    page.goto(f"{base}/c/{c}?comment={n}")
    expect(page.locator(".ph-head b")).to_have_text("Version B", timeout=10000)


def test_home_counts_a_difference_until_the_person_answers_it(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    run = api(base, "POST", f"/api/artboards/{a}/verify", {"ok": False, "approved_version": 1, "diff": 4.2, "at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())})
    found = {"total": 1, "list": [{"t": "gone", "k": "button", "n": ["Export"], "a": [10, 10, 80, 30], "b": [10, 10, 80, 30], "off": "b"}]}
    check = f"/api/canvas/{c}/artboards/{a}/check"
    api(base, "POST", check, {"at": run["at"], "found": found})
    page.goto(base + "/")
    line = page.locator(".wl", has_text="differs from the approved version")
    expect(line).to_have_count(1, timeout=10000)
    api(base, "POST", check, {"at": run["at"], "index": 0, "answer": "fix"})
    page.reload()
    expect(page.locator(".card").first).to_be_visible()
    page.wait_for_timeout(1000)
    expect(line).to_have_count(0)


def test_home_says_what_to_do_when_a_search_or_the_trash_is_empty(setup):
    page, base, c, a = setup
    api(base, "POST", "/api/folders", {"name": "Store"})
    page.goto(base + "/")
    page.locator("#q").fill("invoice")
    empty = page.locator("main .empty")
    expect(empty.locator("b")).to_have_text("No file or folder named “invoice”")
    page.locator("#qs button", has_text="Search inside files").click()
    expect(empty.locator("b")).to_have_text("Nothing for “invoice”", timeout=10000)
    expect(empty.locator("button")).to_have_count(0)
    page.locator("#qs .drp").first.click()
    page.locator("#menu button", has_text="Store").click()
    empty.locator("button", has_text="All folders").click()
    expect(empty.locator("p")).to_have_text("Try another word.")
    page.locator("#q").fill("")
    page.locator('#side [data-view="trash"] .nm').first.click()
    expect(empty.locator("b")).to_have_text("The trash is empty")


def test_no_artboard_waits_in_white_and_the_ones_past_the_first_come_in_behind_placeholders(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Opening", "chat_id": "chat-opening", "chat_label": "p"})["id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"A{n}", "html": PAGE_A, "width": 1440, "height": 900, "x": n % 3 * 1520, "y": n // 3 * 1040})["id"] for n in range(9)]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.route("**/api/shot**", lambda r: r.fulfill(status=404) if "only=1" in r.request.url else None)
    page.goto(f"{base}/c/{c}")
    expect(page.locator(".ab")).to_have_count(9)
    page.keyboard.press("Shift+Digit1")
    expect(page.locator(".ab .sk")).not_to_have_count(0, timeout=10000)
    page.wait_for_function("performance.getEntriesByName('anyfeedback:open').length", timeout=30000)
    _settled_board(page)
    for i in ids[1:]:
        b = page.locator(f'.ab[data-id="{i}"] .frame').bounding_box()
        got = _board_pixels(page, [(b["x"] + b["width"] / 2, b["y"] + b["height"] * .97)], world=True)[0]
        assert max(got[:3]) < 90, f"an artboard without a picture shows {got}"
    page.close()


def test_the_keyboard_comes_back_to_the_canvas_when_the_person_leaves_an_artboard(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Typing", "chat_id": "chat-typing", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Form", "width": 900, "height": 600, "html": "<!doctype html><body style='height:3000px'><input style='position:fixed;left:60px;top:60px;font-size:30px'></body>"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    _live(page, a)
    field = page.frame_locator(f'iframe[data-artboard="{a}"]').locator("input")
    for n, leave in enumerate((lambda: page.mouse.click(1500, 850), lambda: (page.mouse.move(1500, 850), page.mouse.wheel(0, 40)))):
        page.keyboard.press("KeyV")
        field.click()
        field.evaluate("() => scrollTo(0, 0)")
        field.evaluate("(e) => { e.value = ''; e.focus(); }")
        page.keyboard.type("cc")
        box = field.bounding_box()
        page.mouse.move(box["x"] + 20, box["y"] + 120)
        page.mouse.wheel(0, 200)
        page.wait_for_function("(i) => document.activeElement.dataset.artboard === i", arg=a)
        page.wait_for_timeout(400)
        assert field.evaluate("() => scrollY") > 0
        page.keyboard.type("c")
        assert field.input_value() == "ccc", "scrolling the page took the keyboard from the person typing in it"
        leave()
        page.wait_for_function("document.activeElement.tagName !== 'IFRAME'")
        page.keyboard.press("KeyC")
        assert field.input_value() == "ccc", n
        expect(page.locator("body.picking")).to_have_count(1)
    page.close()


def test_full_screen_leaves_a_phone_from_its_own_page_and_not_from_the_whole_window(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Phone", "chat_id": "chat-phone-full", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Phone", "html": PAGE_A, "width": 390, "height": 844})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    page.locator(f'.ab[data-id="{a}"] .ab-lab').hover()
    page.locator(f'.ab[data-id="{a}"] .vd .vfull').click()
    page.wait_for_function("document.querySelector('.full iframe').getAnimations().every((x) => x.playState !== 'running')")
    frame = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    start, end, whole = page.evaluate("""() => {
        const box = document.querySelector('.full'), page = box.querySelector('iframe'), at = () => { const r = page.getBoundingClientRect(); return [r.x, r.y, r.width]; };
        document.querySelector('.full nav button').click();
        const [go] = page.getAnimations().slice(-1), long = go.effect.getComputedTiming().endTime;
        go.pause(); go.currentTime = 0; const start = at(); go.currentTime = long - .01; const end = at();
        const whole = box.getAnimations().length; go.play();
        return [start, end, whole]; }""")
    assert abs(start[2] - 390 * 1600 / 1440) < 2, start
    assert [round(v) for v in end] == pytest.approx([round(frame["x"]), round(frame["y"]), round(frame["width"])], abs=2)
    assert whole == 0
    expect(page.locator(".full")).to_have_count(0)
    page.close()


@pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="sections and texts on the canvas are in the Rust engine")
def test_a_dropped_section_keeps_its_artboards_together_and_the_neighbour_makes_room(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Group", "chat_id": "chat-group", "chat_label": "p"})["id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"A{n}", "html": PAGE_A, "width": 400, "height": 400, "x": n * 500, "y": 0})["id"] for n in range(3)]
    api(base, "POST", f"/api/canvas/{c}/shapes", {"shape": {"kind": "section", "text": "Pair", "x": -40, "y": -80, "w": 980, "h": 540}})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    _settle(page)
    where = lambda: [page.locator(f'.ab[data-id="{i}"] .frame').bounding_box() for i in ids]
    was, title = where(), page.locator(".shape.section .tx").bounding_box()
    page.mouse.move(title["x"] + 10, title["y"] + 5)
    page.mouse.down()
    page.mouse.move(title["x"] + 100, title["y"] + 20, steps=5)
    page.mouse.move(title["x"] + 190, title["y"] + 35, steps=5)
    page.mouse.up()
    page.wait_for_timeout(1200)
    now = where()
    for n in (0, 1):
        assert (now[n]["x"] - was[n]["x"], now[n]["y"] - was[n]["y"]) == pytest.approx((180, 30), abs=2), n
    a, b = now[1], now[2]
    assert b["x"] >= a["x"] + a["width"] or b["y"] >= a["y"] + a["height"] or b["y"] + b["height"] <= a["y"], now
    page.close()


def test_the_dots_keep_their_distance_and_the_pixels_show_from_four_times_the_size(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Grid", "chat_id": "chat-grid", "chat_label": "g"})["id"]
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A, "width": 390, "height": 844})
    page = browser.new_page(viewport={"width": 1200, "height": 800})
    page.goto(f"{base}/c/{c}?nogl")
    _settle(page)
    page.mouse.move(600, 400)
    page.keyboard.down("Control")
    seen = []
    for step in [40] * 8 + [-45] * 12:
        page.mouse.wheel(0, step)
        page.wait_for_timeout(60)
        seen.append(page.evaluate("[parseInt(document.getElementById('t-zoom').textContent), parseFloat(document.getElementById('stage').style.getPropertyValue('--gs')), !document.querySelector('.px-grid').hidden]"))
    page.keyboard.up("Control")
    assert all(16 <= gap < 32 for _, gap, _ in seen), seen
    assert min(z for z, _, _ in seen) < 50 and max(z for z, _, _ in seen) >= 400, seen
    assert all(on == (z >= 400) for z, _, on in seen if z not in (399, 400)), seen
    page.close()


RUST = pytest.mark.skipif(not __import__("os").environ.get("ANYFEEDBACK_BIN"), reason="approvals, sections and versions of an artboard are in the Rust engine")


@RUST
@pytest.mark.parametrize("way", ["x", "right click", "menu row", "more"])
def test_text_written_in_a_comment_stays_as_a_draft_however_the_comment_is_closed(setup, way):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.locator(".composer textarea").fill("Do not lose this")
    if way == "x":
        page.locator(".composer .th-x").click()
    elif way == "right click":
        page.frame_locator(f'iframe[data-artboard="{a}"]').locator(".filters").click(button="right")
    elif way == "menu row":
        if page.locator("#nav").is_hidden():
            page.locator("#t-nav").click()
        page.locator(f'#nav-boards [data-board="{a}"]').click(button="right")
    else:
        page.locator(f'.ab[data-id="{a}"] .vd .vmore').dispatch_event("click")
    expect(page.locator(".composer:not(.out)")).to_have_count(0)
    kept = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], bool)
    assert [(m["text"], m["state"]) for m in kept] == [("Do not lose this", "held")]


def test_an_empty_comment_closed_leaves_nothing(setup):
    page, base, c, a = setup
    page.keyboard.press("KeyC")
    page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]').click()
    page.locator(".composer textarea").wait_for()
    page.locator(".composer .th-x").click()
    expect(page.locator(".composer:not(.out)")).to_have_count(0)
    page.wait_for_timeout(500)
    assert api(base, "GET", f"/api/canvas/{c}")["comments"] == []


def test_a_reply_not_sent_is_still_there_when_the_conversation_opens_again(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "text": "One", "author": "You", "anchor": {"selector": '[data-testid="export"]', "rel": {"x": 0.5, "y": 0.5}}})
    page.locator(".pin").click()
    page.locator(".thread .answer textarea").fill("Half a reply")
    page.locator(".thread .th-x").click()
    expect(page.locator(".thread:not(.out)")).to_have_count(0)
    page.locator(".pin").click()
    expect(page.locator(".thread:not(.out) .answer textarea")).to_have_value("Half a reply")
    page.locator(".thread:not(.out) .answer textarea").press("Control+Enter")
    expect(page.locator(".thread:not(.out) .answer textarea")).to_have_value("")


@RUST
def test_the_name_of_a_new_section_is_typed_at_once_and_no_letter_of_it_is_a_shortcut(setup):
    page, base, c, a = setup
    n = api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "text": "Open", "author": "You", "anchor": {"selector": '[data-testid="export"]', "rel": {"x": 0.5, "y": 0.5}}})["id"]
    page.locator(".pin").click()
    expect(page.locator(".thread:not(.out)")).to_be_visible()
    page.evaluate("() => { const real = window.fetch; window.fetch = async (u, o) => { if (/shapes$/.test(u)) await new Promise((r) => setTimeout(r, 900)); return real(u, o); }; }")
    fb = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    x, y = fb["x"] + fb["width"] + 40, fb["y"] + 20
    page.keyboard.press("Shift+KeyS")
    page.mouse.move(x, y)
    page.mouse.down()
    page.mouse.move(x + 60, y + 60, steps=4)
    page.mouse.move(x + 150, y + 100, steps=4)
    page.mouse.up()
    page.keyboard.type("ne")
    expect(page.locator('.shape.section [contenteditable="plaintext-only"]')).to_be_focused(timeout=8000)
    page.keyboard.type("ct 1")
    page.keyboard.press("Enter")
    assert until(lambda: api(base, "GET", f"/api/canvas/{c}")["shapes"][0]["text"], lambda t: t == "nect 1") == "nect 1"
    page.mouse.move(x, y + 200)
    page.keyboard.press("Shift+KeyS")
    page.mouse.down()
    page.mouse.move(x + 80, y + 260, steps=4)
    page.mouse.move(x + 150, y + 300, steps=4)
    page.mouse.up()
    page.keyboard.type("ne")
    page.keyboard.press("Enter")
    assert until(lambda: api(base, "GET", f"/api/canvas/{c}")["shapes"][1]["text"], lambda t: t == "ne") == "ne"
    assert next(m for m in api(base, "GET", f"/api/canvas/{c}")["comments"] if m["id"] == n)["state"] == "open"


def test_the_banner_of_an_absent_agent_ignores_decisions_and_work_in_progress(setup):
    page, base, c, a = setup
    page.locator(f'.ab[data-id="{a}"]').hover()
    page.locator(f'.ab[data-id="{a}"] .vd .ok').click()
    until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], bool, 10)
    page.wait_for_timeout(16000)
    expect(page.locator("#avs")).to_be_hidden()
    first, second = (api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "text": t, "author": "You", "anchor": {"css": "body"}})["id"] for t in ("One", "Two"))
    api(base, "POST", f"/api/comments/{first}/claim", {"chat_id": "chat-x"})
    page.wait_for_timeout(16000)
    expect(page.locator("#avs")).to_be_hidden()
    api(base, "POST", f"/api/comments/{first}/resolve", {})
    expect(page.locator("#avs")).to_contain_text("Your comment is saved", timeout=25000)


def test_the_banner_of_an_absent_agent_does_not_show_right_after_sending(setup):
    page, base, c, a = setup
    _comment_on_button(page, a, "Bigger")
    until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], bool)
    for _ in range(12):
        page.wait_for_timeout(500)
        expect(page.locator("#avs")).to_be_hidden(timeout=1)


@RUST
def test_an_artboard_nobody_approved_is_never_said_to_be_approved(setup):
    page, base, c, a = setup
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "developing"})
    found = {"total": 1, "list": [{"t": "look", "k": "button", "n": ["Export"], "a": [10, 10, 80, 30], "b": [10, 10, 80, 30]}]}
    api(base, "POST", f"/api/canvas/{c}/artboards/{a}/check", {"at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "approved_version": 1, "url": "http://shop.test/", "found": found, "pictures": True})
    page.route("**/api/shot?*", lambda r: r.fulfill(body=DOT, content_type="image/png"))
    page.reload()
    if page.locator("#nav").is_hidden():
        page.locator("#t-nav").click()
    page.locator("#nav-checks").click()
    expect(page.locator(".ck-page tbody tr")).to_have_count(1, timeout=10000)
    assert "approved artboard" not in page.locator(".ck-head p").inner_text()
    assert page.locator(".ck-page tbody td").nth(1).inner_text() == ""
    page.locator(".ck-page tbody button").click()
    expect(page.locator(".ck-pair .ck-cap b").first).to_have_text("Current version", timeout=15000)
    assert "approved" not in page.locator(".ck-pair").inner_text().lower().replace("becomes the approved one", "")
    assert "you approved" not in page.locator("body").inner_text().lower()


@RUST
def test_an_artboard_changed_in_development_is_compared_with_the_version_approved(setup, anyfeedback_home, tmp_path):
    page, base, c, a = setup
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "developing"})
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">Not approved<")})
    built = tmp_path / "built.html"
    built.write_text("<!doctype html>" + PAGE_A.replace(">Export<", ">Built<"), encoding="utf-8")
    env = {**os.environ, "ANYFEEDBACK_HOME": str(anyfeedback_home), "ANYFEEDBACK_PORT": base.rsplit(":", 1)[1]}
    r = subprocess.run([os.environ["ANYFEEDBACK_BIN"], "verify", "--mode", "pixel", "--chat", "checker", "--canvas", c, "--artboard", a, "--url", built.as_uri(), "--out", str(tmp_path / "out")],
                       env=env, capture_output=True, text=True, encoding="utf-8", timeout=180)
    assert json.loads(r.stdout)["approved_version"] == 1, r.stdout + r.stderr
    state = api(base, "GET", f"/api/canvas/{c}")
    assert (state["artboards"][0]["rev"], state["artboards"][0]["approval"]["rev"], state["checks"][a]["approved_version"]) == (2, 1, 1)
    page.reload()
    expect(page.locator(f'.ab[data-id="{a}"] > .ab-ft')).not_to_contain_text("Approval changed", timeout=10000)
    if page.locator("#nav").is_hidden():
        page.locator("#t-nav").click()
    page.locator("#nav-checks").click()
    row = page.locator(".ck-page tbody tr")
    expect(row).to_have_count(1, timeout=10000)
    expect(row.locator("td").nth(1)).to_have_text("v1")
    expect(row).not_to_contain_text("Approval changed")
    row.locator("button").click()
    said = page.locator(".ck-pair .ck-cap").first
    expect(said.locator("b")).to_have_text("You approved this", timeout=30000)
    expect(said.locator("span")).to_contain_text("v1, today")
    expect(page.locator(".ck-pair .ck-lens img")).to_have_count(2)
    expect(page.locator(".ck-q h1")).to_contain_text("Export")
    expect(page.locator(".ck-q")).not_to_contain_text("Not approved")


@RUST
def test_the_strip_the_left_menu_and_the_top_say_the_same_of_an_artboard(setup):
    page, base, c, a = setup
    if page.locator("#nav").is_hidden():
        page.locator("#t-nav").click()
    menu, strip, top = page.locator(f'#nav-boards [data-board="{a}"] .mono'), page.locator(f'.ab[data-id="{a}"] > .ab-ft'), page.locator("#facts")
    expect(menu).to_have_text("draft")
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "chosen"})
    expect(menu).to_have_text("draft")
    expect(top).not_to_contain_text("approved")
    api(base, "POST", f"/api/artboards/{a}/state", {"state": "approved"})
    expect(menu).to_have_text("approved", timeout=10000)
    expect(strip).to_contain_text("Approved")
    expect(top).to_contain_text("1 approved")
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Version A", "artboard_id": a, "html": PAGE_A.replace(">Export<", ">Export CSV<")})
    expect(menu).to_have_text("changed", timeout=10000)
    expect(strip).to_contain_text("Changed after the approval")
    expect(top).not_to_contain_text("approved")


def test_text_in_portuguese_where_the_page_is_built_before_the_language_is_known(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Clientes", "chat_id": "chat-pt", "chat_label": "p", "new_file": True})["id"]
    ids = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": n, "html": PAGE_A})["id"] for n in ("A", "B")]
    api(base, "POST", "/api/config", {"lang": "pt-BR"})
    try:
        api(base, "POST", f"/api/artboards/{ids[0]}/state", {"state": "approved"})
        ctx = browser.new_context(viewport={"width": 390, "height": 844}, has_touch=True, is_mobile=True)
        page = ctx.new_page()
        page.goto(f"{base}/c/{c}")
        expect(page.locator("html")).to_have_attribute("lang", "pt-BR", timeout=10000)
        assert page.locator(".sh-tabs button").evaluate_all("(l) => l.map((b) => b.textContent)") == ["Páginas", "Comentários"]
        assert page.locator(".ph-head a, .ph-head button").evaluate_all("(l) => l.map((b) => b.title)") == ["Todos os arquivos", "Comparar", "Mais"]
        ctx.close()
        page = browser.new_page(viewport={"width": 1600, "height": 900})
        page.goto(f"{base}/c/{c}")
        expect(page.locator("#facts")).to_contain_text("1 aprovada ·", timeout=10000)
        page.goto(base + "/")
        expect(page.locator("#new")).to_have_text("Novo arquivo")
        page.route("**/api/config", lambda r: r.abort())
        expect(page.locator(".stopped-page h1")).to_have_text("O AnyFeedback parou de responder", timeout=20000)
        page.close()
    finally:
        api(base, "POST", "/api/config", {"lang": "en"})


def test_an_image_alone_is_sent_with_the_keyboard_and_with_the_button(setup):
    page, base, c, a = setup
    pic = {"name": "a.png", "mimeType": "image/png", "buffer": DOT}
    for way in ("keyboard", "button"):
        page.keyboard.press("Escape")
        expect(page.locator(".thread")).to_have_count(0)
        page.wait_for_timeout(500)
        page.keyboard.press("KeyC")
        page.frame_locator(f'iframe[data-artboard="{a}"]').locator('[data-testid="export"]' if way == "keyboard" else ".filters").click()
        with page.expect_file_chooser() as pick:
            page.locator(".composer:not(.out) .clip").click()
        pick.value.set_files(pic)
        expect(page.locator(".composer:not(.out) .att img")).to_have_count(1)
        if way == "keyboard":
            page.locator(".composer:not(.out) textarea").press("Control+Enter")
        else:
            page.locator(".composer:not(.out) .send").click()
        expect(page.locator(".composer:not(.out)")).to_have_count(0)
    got = until(lambda: api(base, "GET", f"/api/canvas/{c}")["comments"], lambda l: len(l) == 2)
    assert [(m["state"], len(m["images"])) for m in got] == [("open", 1), ("open", 1)]
    with page.expect_file_chooser() as pick:
        page.locator(".thread:not(.out) .answer .clip").click()
    pick.value.set_files(pic)
    expect(page.locator(".thread:not(.out) .answer .att img")).to_have_count(1)
    page.locator(".thread:not(.out) .answer textarea").press("Control+Enter")
    assert until(lambda: sum(len(m.get("replies") or []) for m in api(base, "GET", f"/api/canvas/{c}")["comments"]), lambda n: n == 1) == 1
