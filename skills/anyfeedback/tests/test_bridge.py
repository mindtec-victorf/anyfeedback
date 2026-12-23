import asyncio
import time
from concurrent.futures import ThreadPoolExecutor

import pytest
from playwright.async_api import async_playwright
from playwright.sync_api import sync_playwright

from conftest import api

HARNESS = """
<iframe id="f" src="{src}" sandbox="allow-scripts" style="width:1100px;height:700px;border:0"></iframe>
<script>
window.__m = [];
addEventListener('message', e => {{ if (e.data && e.data.anyfeedback === 1) window.__m.push(e.data); }});
window.send = m => document.getElementById('f').contentWindow.postMessage(Object.assign({{anyfeedback: 1}}, m), '*');
</script>
"""


@pytest.fixture(scope="module")
def browser():
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


def _open(browser, base, html):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "x", "chat_label": "l"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": html})["id"]
    page = browser.new_page()
    page.set_content(HARNESS.format(src=f"{base}/a/{a}"))
    _wait(page, "ready")
    return page, page.frame_locator("#f"), a


def _wait(page, kind, timeout=5):
    t0 = time.time()
    while time.time() - t0 < timeout:
        got = page.evaluate(f"window.__m.filter(m => m.type === '{kind}')")
        if got:
            return got[-1]
        time.sleep(0.05)
    raise AssertionError(f"no {kind} message")


def test_pick_emits_anchor_with_testid_selector(browser, base):
    page, f, a = _open(browser, base, '<body><div><button data-testid="export">Export</button></div></body>')
    page.evaluate("send({type: 'pick', on: true})")
    f.locator('[data-testid="export"]').click()
    m = _wait(page, "picked")
    assert m["anchor"]["selector"] == '[data-testid="export"]'
    assert m["anchor"]["text"] == "Export"
    assert m["name"] == "Export"


def test_anchor_falls_back_to_text(browser, base):
    page, f, a = _open(browser, base, '<body><section><p>x</p><button>Export</button></section></body>')
    page.evaluate("""send({type: 'anchors', items: [{id: 1, anchor: {selector: 'div:nth-of-type(9) > button', text: 'Export',
                     tag: 'button', rel: {x: .5, y: .5}, rect: {x: 0, y: 0, w: 10, h: 10}}}]})""")
    m = _wait(page, "positions")
    assert m["items"][0]["found"] == "text"


def test_anchor_none_keeps_last_point(browser, base):
    page, f, a = _open(browser, base, '<body><p>nada</p></body>')
    page.evaluate("""send({type: 'anchors', items: [{id: 7, anchor: {selector: '#nope', text: 'zzz', tag: 'p',
                     rel: {x: .5, y: .5}, rect: {x: 10, y: 20, w: 100, h: 40}}}]})""")
    it = _wait(page, "positions")["items"][0]
    assert it["found"] == "none"
    assert (it["x"], it["y"]) == (60, 40)


def test_link_chip_on_hover_and_twin(browser, base):
    page, f, a = _open(browser, base, '<body><div class="filters" style="margin:40px;height:60px">Filters</div></body>')
    page.evaluate("send({type: 'links', items: [{key: 'A', selector: '.filters'}]})")
    f.locator(".filters").hover()
    m = _wait(page, "hover-link")
    assert (m["key"], m["on"]) == ("A", True)
    assert f.locator(".rf-chip").first.inner_text().strip().startswith("🔗")
    assert "A" in f.locator(".rf-chip").first.inner_text()


def test_page_css_does_not_hide_chip(browser, base):
    css = "<style>.app * {display:none !important} button{all:unset} div{color:transparent !important}</style>"
    page, f, a = _open(browser, base, css + '<body><div class="app"><span>x</span></div><div class="filters" style="height:50px">F</div></body>')
    page.evaluate("send({type: 'links', items: [{key: 'A', selector: '.filters'}]})")
    page.evaluate("send({type: 'twin', key: 'A', on: true})")
    time.sleep(0.2)
    assert f.locator(".rf-chip").first.is_visible()


def test_anchor_selector_with_other_text_is_changed(browser, base):
    page, f, a = _open(browser, base, '<body><button id="b">Other label</button></body>')
    page.evaluate("""send({type: 'anchors', items: [{id: 3, anchor: {selector: '#b', text: 'Export', tag: 'button',
                     rel: {x: .5, y: .5}, rect: {x: 0, y: 0, w: 10, h: 10}}}]})""")
    assert _wait(page, "positions")["items"][0]["found"] == "changed"


def test_pick_uses_nearest_named_ancestor(browser, base):
    html = '<body><div data-rf="Customers table"><table><tr><td>a</td><td id="x2">b</td></tr><tr><td>c</td><td class="target">08.QWE</td></tr></table></div></body>'
    page, f, a = _open(browser, base, html)
    page.evaluate("send({type: 'pick', on: true})")
    f.locator("td.target").click()
    m = _wait(page, "picked")
    assert m["anchor"]["selector"].startswith('[data-rf="Customers table"] > ')
    assert m["name"] == "Customers table"
    page.evaluate("send({type: 'anchors', items: [{id: 1, anchor: %s}]})" % __import__("json").dumps(m["anchor"]))
    assert _wait(page, "positions")["items"][0]["found"] == "selector"


TABLE = '<body style="margin:0"><div data-rf="Table"><table style="width:400px;height:200px;margin:40px;border-collapse:collapse"><tr><td>a</td><td class="target">b</td></tr><tr><td>c</td><td>d</td></tr></table></div></body>'


def test_letter_keys_forwarded_unless_typing(browser, base):
    page, f, a = _open(browser, base, TABLE + '<input id="t">')
    f.locator("td.target").click()
    page.keyboard.press("Alt+Shift+KeyC")
    combos = "window.__m.filter(m => m.type === 'key' && m.key === 'combo')"
    page.wait_for_function(f"{combos}.length === 1", timeout=5000)
    m = page.evaluate(combos)[0]
    assert m["code"] == "KeyC" and m["alt"] and m["shift"] and not m["ctrl"]
    f.locator("#t").click()
    page.keyboard.press("KeyC")
    page.wait_for_timeout(300)
    assert len(page.evaluate(combos)) == 1


def test_drag_area_anchor_resolves_proportionally(browser, base):
    page, f, a = _open(browser, base, TABLE)
    page.evaluate("send({type: 'pick', on: true})")
    tb = f.locator("table").bounding_box()
    x0, y0 = tb["x"] + tb["width"] * 0.25, tb["y"] + tb["height"] * 0.25
    x1, y1 = tb["x"] + tb["width"] * 0.75, tb["y"] + tb["height"] * 0.75
    page.mouse.move(x0, y0)
    page.mouse.down()
    page.mouse.move((x0 + x1) / 2, (y0 + y1) / 2, steps=5)
    page.mouse.move(x1, y1, steps=5)
    page.mouse.up()
    m = _wait(page, "picked")
    assert m["kind"] == "area"
    assert m["anchor"]["base"]["tag"] == "table"
    box = m["anchor"]["box"]
    assert abs(box["x0"] - 0.25) < 0.03 and abs(box["x1"] - 0.75) < 0.03
    page.frame_locator("#f").locator("table").evaluate("t => t.style.width = '800px'")
    page.evaluate("send({type: 'anchors', items: [{id: 1, anchor: %s}]})" % __import__("json").dumps(m["anchor"]))
    it = _wait(page, "positions")["items"][0]
    assert abs(it["w"] - 400) < 12


def test_context_menu_lists_layers(browser, base):
    page, f, a = _open(browser, base, TABLE)
    page.evaluate("send({type: 'pick', on: true})")
    f.locator("td.target").click(button="right")
    m = _wait(page, "context")
    labels = [l["label"] for l in m["layers"]]
    assert labels[0] == "td.target"
    assert any(l["name"] == "Table" for l in m["layers"])
    assert all("selector" in l["anchor"] for l in m["layers"])


GRID = ('<body style="margin:0"><div id="g" style="display:grid;grid-template-columns:repeat(4,200px);gap:16px;padding:20px">'
        '<div class="f" id="fa" style="height:60px;background:#eee">A</div><div class="f" id="fb" style="height:60px;background:#eee">B</div>'
        '<div class="f" id="fc" style="height:60px;background:#eee">C</div><div class="f" id="fd" style="height:60px;background:#eee">D</div></div></body>')


def test_area_follows_contained_elements_on_reflow(browser, base):
    page, f, a = _open(browser, base, GRID)
    page.evaluate("send({type: 'pick', on: true})")
    ra = f.locator("#fa").bounding_box()
    rb = f.locator("#fb").bounding_box()
    page.mouse.move(ra["x"] - 6, ra["y"] - 6)
    page.mouse.down()
    page.mouse.move(rb["x"] + rb["width"] + 6, rb["y"] + rb["height"] + 6, steps=8)
    page.mouse.up()
    m = _wait(page, "picked")
    assert sorted(x["selector"] for x in m["anchor"]["members"]) == ["#fa", "#fb"]
    page.frame_locator("#f").locator("#g").evaluate("g => g.style.gridTemplateColumns = '200px'")
    page.evaluate("window.__m = []")
    page.evaluate("send({type: 'anchors', items: [{id: 1, anchor: %s}]})" % __import__("json").dumps(m["anchor"]))
    it = _wait(page, "positions")["items"][0]
    na = page.frame_locator("#f").locator("#fa").evaluate("e => e.getBoundingClientRect().toJSON()")
    nb = page.frame_locator("#f").locator("#fb").evaluate("e => e.getBoundingClientRect().toJSON()")
    assert it["found"] == "members"
    assert abs(it["x"] - (na["x"] - 6)) < 4 and abs(it["y"] - (na["y"] - 6)) < 4
    assert abs(it["h"] - (nb["bottom"] - na["top"] + 12)) < 6
    assert abs(it["w"] - (na["width"] + 12)) < 6

CARD = ('<body style="margin:0"><main id="root" style="padding:80px;height:600px">'
        '<div class="card" style="padding:40px;width:500px"><h2 style="margin:0">Title</h2><button id="save" style="margin-left:300px">Save</button></div>'
        '</main></body>')


def _overlay_on(page):
    return page.frame_locator("#f").locator("anyfeedback-overlay").evaluate("h => h.shadowRoot.getElementById('hover').classList.contains('on')")


def test_click_inside_a_container_without_text_of_its_own_pins_the_container(browser, base):
    page, f, a = _open(browser, base, CARD)
    page.evaluate("send({type: 'pick', on: true})")
    box = f.locator("#save").bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2, box["y"] + box["height"] + 20)
    m = _wait(page, "picked")
    assert m["anchor"]["selector"] == "#root > div:nth-of-type(1)" and m["label"] == "div.card"
    assert m["anchor"]["trail"][0] == {"selector": "#root", "label": "main#root"}


def test_click_on_page_background_pins_the_whole_artboard(browser, base):
    page, f, a = _open(browser, base, '<body style="margin:0;height:600px"><p id="note" style="margin:200px 0 0 40px">Hi</p></body>')
    page.evaluate("send({type: 'pick', on: true})")
    page.mouse.click(600, 500)
    m = _wait(page, "picked")
    assert m["board"] and m["anchor"]["board"] and m["anchor"]["selector"] == "" and m["anchor"]["trail"] == []
    page.evaluate("send({type: 'anchors', items: [{id: 1, anchor: %s}]})" % __import__("json").dumps(m["anchor"]))
    assert _wait(page, "positions")["items"][0] == {"id": 1, "x": 14, "y": 14, "found": "board", "off": False}


def test_right_click_lists_the_artboard_and_ancestors_above_and_children_under_the_pointer_below(browser, base):
    page, f, a = _open(browser, base, CARD)
    page.evaluate("send({type: 'pick', on: true})")
    box = f.locator("#save").bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2, box["y"] + box["height"] + 20, button="right")
    m = _wait(page, "context")
    got = [(ly["depth"], ly["label"], ly["anchor"]["selector"]) for ly in m["layers"]]
    assert got[:3] == [(0, "div.card", "#root > div:nth-of-type(1)"), (1, "main#root", "#root"), (2, "artboard", "")]
    page.evaluate("window.__m = []")
    page.mouse.click(box["x"] + 5, box["y"] + 5, button="right")
    m = _wait(page, "context")
    assert [(ly["depth"], ly["label"]) for ly in m["layers"]] == [(0, "button#save"), (1, "div.card"), (2, "main#root"), (3, "artboard")]
    page.evaluate("window.__m = []")
    page.frame_locator("#f").locator("#root").evaluate("r => r.style.pointerEvents = 'auto'")
    page.frame_locator("#f").locator(".card").evaluate("c => c.style.pointerEvents = 'none'")
    page.mouse.click(box["x"] + 5, box["y"] + 5, button="right")
    m = _wait(page, "context")
    assert [(ly["depth"], ly["label"]) for ly in m["layers"]] == [(0, "main#root"), (1, "artboard"), (-1, "div.card"), (-2, "button#save")]
    page.evaluate("send({type: 'hilite', anchor: %s})" % __import__("json").dumps(m["layers"][2]["anchor"]))
    page.wait_for_timeout(100)
    assert _overlay_on(page)
    page.evaluate("send({type: 'hilite', anchor: null})")
    page.wait_for_timeout(100)
    assert not _overlay_on(page)


def test_text_edit_still_takes_only_an_element_with_text(browser, base):
    page, f, a = _open(browser, base, CARD)
    page.evaluate("send({type: 'text', on: true})")
    box = f.locator("#save").bounding_box()
    page.mouse.click(box["x"] + box["width"] / 2, box["y"] + box["height"] + 20)
    page.wait_for_timeout(100)
    editing = page.frame_locator("#f").locator("[data-rf-editing]")
    assert editing.count() == 1 and editing.evaluate("e => e.id") == "save"
    assert page.frame_locator("#f").locator(".card").get_attribute("contenteditable") is None


def test_interacting_with_the_page_tells_the_canvas_once(browser, base):
    page, f, a = _open(browser, base, TABLE)
    f.locator("td.target").click()
    f.locator("td.target").click()
    _wait(page, "touched")
    page.wait_for_timeout(400)
    assert len(page.evaluate("window.__m.filter(m => m.type === 'touched')")) == 1


HANGS_ON_WHEEL = """<html><head><style>body{overflow:hidden}.logo svg{width:34px;height:27px;color:#fff;stroke:none;filter:drop-shadow(0 1px 3px rgba(0,0,0,.45))}</style></head>
<body><button class="logo"><svg><svg height="100%" viewBox="0 0 30 24" width="100%" x="0" y="0"><rect height="6" opacity=".45" width="8"></rect></svg></svg></button></body></html>"""


async def _late(route):
    """Let the request of `route` go on after 1 s.

    :param playwright.async_api.Route route: the intercepted request
    :returns None:
    """
    await asyncio.sleep(1)
    await route.continue_()


async def _responsive_after_wheel(base, html, click):
    """Publish `html` as an artboard, show it in the harness iframe with the bridge script arriving 1 s late (so the browser
    paints the page before the bridge runs), click into it first when `click` is set (so the bridge lets the page scroll
    itself), wheel over it once at the same point and tell whether the harness page and the artboard frame still answer
    within 3 s each.

    :param str base: server base URL
    :param str html: page of the artboard
    :param bool click: whether to click into the artboard before the wheel; the wheel is then horizontal
    :returns bool: True when both answer and, after a click, the element with overflow-x of the page scrolled sideways;
        False when the wheel or either answer times out, or the clicked page did not scroll
    """
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "x", "chat_label": "l"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": html})["id"]
    async with async_playwright() as p:
        b = await p.chromium.launch()
        try:
            page = await b.new_page()
            await page.route("**/bridge.js", _late)
            await page.set_content(HARNESS.format(src=f"{base}/a/{a}"))
            await page.wait_for_function("window.__m.some(m => m.type === 'ready')", timeout=5000)
            if click:
                await page.mouse.click(500, 150)
            await page.mouse.move(500, 150)
            await asyncio.wait_for(page.mouse.wheel(150, 0) if click else page.mouse.wheel(0, -150), 3)
            await page.wait_for_timeout(1500)
            await asyncio.wait_for(page.evaluate("1"), 3)
            scrolled = await asyncio.wait_for(page.frames[1].evaluate("document.querySelector('[style*=overflow-x]')?.scrollLeft > 0"), 3)
            return scrolled or not click
        except asyncio.TimeoutError:
            return False
        finally:
            await b.close()


WIDE = '<div style="overflow-x:auto;height:200px"><div style="width:4000px;height:10px"></div></div></body>'


@pytest.mark.parametrize("html,click", [
    (HANGS_ON_WHEEL, False),
    (HANGS_ON_WHEEL.replace("<style>", "<style>html{overscroll-behavior:none !important}"), False),
    (HANGS_ON_WHEEL.replace("</body>", WIDE), True),
])
def test_wheel_over_a_page_keeps_it_responsive(base, html, click):
    with ThreadPoolExecutor(1) as pool:
        assert pool.submit(asyncio.run, _responsive_after_wheel(base, html, click)).result()
