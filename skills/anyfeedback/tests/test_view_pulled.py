import json
import os

import pytest
from playwright.sync_api import sync_playwright

from conftest import api

FILL = "<!doctype html><title>{0}</title><body style='margin:0;height:760px;background:#fff'><h1>{0}</h1>{1}</body>"
AT = "style='position:absolute;left:500px;top:400px'"
PULLS = {
    "quiet": f"<input {AT}>",
    "autofocus": f"<input autofocus {AT}>",
    "late focus": f"<input id=i {AT}><script>setTimeout(() => i.focus(), 800)</script>",
    "late focus, preventScroll": f"<input id=i {AT}><script>setTimeout(() => i.focus({{preventScroll: true}}), 800)</script>",
    "showModal": "<dialog id=d><button>Ok</button></dialog><script>setTimeout(() => d.showModal(), 800)</script>",
    "scrollIntoView": f"<p id=p {AT}>here</p><script>setTimeout(() => p.scrollIntoView(), 800)</script>",
}
WATCH = """
window.__scrolls = [];
addEventListener("scroll", (e) => {
  const n = e.target === document ? document.scrollingElement : e.target;
  if (n.id !== "stage" && n !== document.scrollingElement) return;
  if (n.scrollLeft || n.scrollTop) __scrolls.push({ on: n.id || n.tagName, x: Math.round(n.scrollLeft), y: Math.round(n.scrollTop), active: document.activeElement.tagName });
}, true);
"""
GUARD = """
let tabAt = -1e4;
addEventListener("keydown", (e) => { if (e.key === "Tab") tabAt = performance.now(); }, true);
addEventListener("scroll", (e) => {
  const stage = e.target;
  if (stage.id !== "stage" || (!stage.scrollLeft && !stage.scrollTop) || performance.now() - tabAt < 500) return;
  stage.scrollTo(0, 0);
  e.stopImmediatePropagation();
}, true);
"""


@pytest.fixture(scope="module")
def browser():
    with sync_playwright() as p:
        b = p.chromium.launch(channel=os.environ.get("VISTA_CHANNEL") or None)
        print("\nbrowser", b.version)
        yield b
        b.close()


def _cam(page):
    return page.evaluate("(() => { const m = new DOMMatrix(getComputedStyle(document.getElementById('world')).transform); return [m.e, m.f, m.a].map((v) => Math.round(v * 1000) / 1000); })()")


def _rest(page):
    last = None
    for _ in range(40):
        page.wait_for_timeout(250)
        now = _cam(page)
        if now == last:
            return now
        last = now
    return last


def _open(browser, base, arts, slow=None):
    c = api(base, "POST", "/api/canvas", {"title": "Made up", "chat_id": "chat-v", "chat_label": "v"})["id"]
    ids = {}
    for name, (html, x, y) in arts.items():
        ids[name] = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": name, "html": FILL.format(name, html), "width": 1200, "height": 760, "x": x, "y": y})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.add_init_script(WATCH)
    if os.environ.get("VISTA_FIX"):
        page.add_init_script(GUARD)
    page.route("**/api/shot*", lambda r: r.fulfill(status=404, body="{}", content_type="application/json"))
    if slow:
        page.add_init_script("window.__slow = 1")
        held = []
        page.route(f"**/a/{ids[slow]}?*", lambda r: held.append(r))
        page.held = held
    page.goto(f"{base}/c/{c}")
    page.locator(".ab").first.wait_for()
    _rest(page)
    return page, c, ids


def _look_closer(page, a):
    b = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    page.mouse.move(b["x"] + b["width"] / 2, b["y"] + b["height"] / 2)
    page.keyboard.down("Control")
    for _ in range(12):
        if _cam(page)[2] > 0.95:
            break
        page.mouse.wheel(0, -60)
        page.wait_for_timeout(120)
    page.keyboard.up("Control")
    return _rest(page)


def _off_view(page, a):
    b = page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    return b["x"] >= 1600 or b["y"] >= 900 or b["x"] + b["width"] <= 0 or b["y"] + b["height"] <= 0


@pytest.mark.parametrize("case", list(PULLS))
def test_an_artboard_that_loads_off_view_leaves_the_camera_where_the_person_put_it(browser, base, case):
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0), "Loading": (PULLS[case], 1800, 500)}, slow="Loading")
    waiting = page.evaluate("(id) => { const n = document.querySelector(`.ab[data-id=\"${id}\"] iframe`); return !!n; }", ids["Loading"])
    before = _look_closer(page, ids["Seen"])
    off = _off_view(page, ids["Loading"])
    page.evaluate("__scrolls.length = 0")
    for r in page.held:
        r.continue_()
    page.unroute_all(behavior="ignoreErrors")
    page.wait_for_timeout(3000)
    after = _rest(page)
    live = [f.url for f in page.frames if ids["Loading"] in f.url]
    saw = page.evaluate("__scrolls")
    print("RESULT", json.dumps({"case": case, "loading before": waiting, "requests held": len(page.held), "off view": off, "page live": bool(live), "before": before, "after": after,
                                "moved": [round(after[i] - before[i], 1) for i in (0, 1)], "scrolls": saw, "active after": page.evaluate("document.activeElement.tagName")}))
    page.close()
    assert off and live, "the case was not set up"
    assert after == before


@pytest.mark.parametrize("placed", [True, False])
@pytest.mark.parametrize("change", ["republished", "taller", "wider", "new artboard"])
def test_the_camera_stays_when_an_artboard_changes_after_the_person_moved_it(browser, base, change, placed):
    page, c, ids = _open(browser, base, {"First": ("", 0 if placed else None, 0 if placed else None), "Second": ("", 1300 if placed else None, 0 if placed else None)})
    fitted = _cam(page)
    before = _look_closer(page, ids["Second"])
    box = page.locator(f'.ab[data-id="{ids["Second"]}"] .frame').bounding_box()
    body = {"label": "First", "artboard_id": ids["First"], "html": FILL.format("First", "<p>again</p>"), "width": 1200, "height": 760}
    if change == "new artboard":
        body = {"label": "Third", "html": FILL.format("Third", ""), "width": 1200, "height": 760}
    api(base, "POST", f"/api/canvas/{c}/artboards", {**body, **{"taller": {"height": 1600}, "wider": {"width": 1900}}.get(change, {})})
    page.wait_for_timeout(1500)
    after = _rest(page)
    now = page.locator(f'.ab[data-id="{ids["Second"]}"] .frame').bounding_box()
    print("RESULT", json.dumps({"change": change, "placed": placed, "first fit": fitted, "before": before, "after": after, "what the person saw moved": [round(now[k] - box[k], 1) for k in ("x", "y")]}))
    page.close()
    assert after == before


def test_the_keyboard_still_brings_what_it_focuses_into_view(browser, base):
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0), "Far": ("", 1800, 500)})
    page.evaluate("""(id) => { const b = document.createElement('button'); b.id = 'far-one'; b.textContent = 'far'; b.style.cssText = 'position:absolute;left:0;top:0'; document.querySelector(`.ab[data-id="${id}"]`).append(b);
        const n = document.createElement('button'); n.id = 'near-one'; b.before(n); }""", ids["Far"])
    before = _look_closer(page, ids["Seen"])
    page.evaluate("document.getElementById('near-one').focus({ preventScroll: true }); __scrolls.length = 0")
    page.keyboard.press("Tab")
    page.wait_for_timeout(600)
    after = _rest(page)
    b = page.locator("#far-one").bounding_box()
    print("RESULT", json.dumps({"tab": True, "before": before, "after": after, "scrolls": page.evaluate("__scrolls"), "active": page.evaluate("document.activeElement.id"), "at": b}))
    found = page.evaluate("(() => { document.activeElement.blur(); getSelection().removeAllRanges(); const s = __scrolls.length; const ok = window.find('Seen'); return [ok, s]; })()")
    page.wait_for_timeout(600)
    print("RESULT", json.dumps({"window.find": found, "camera": _cam(page), "scrolls": page.evaluate("__scrolls")}))
    page.close()
    assert after != before and 0 <= b["x"] < 1600 and 0 <= b["y"] < 900


@pytest.mark.parametrize("case", ["autofocus", "late focus", "showModal", "scrollIntoView"])
@pytest.mark.parametrize("how", ["clicked another", "clicked it, then republished"])
def test_the_camera_stays_after_the_person_clicked_into_an_artboard(browser, base, case, how):
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0), "Loading": (PULLS[case] if how == "clicked another" else "", 1800, 500)}, slow="Loading" if how == "clicked another" else None)
    if how == "clicked another":
        before = _look_closer(page, ids["Seen"])
        page.mouse.click(800, 450)
        page.wait_for_timeout(600)
        active = page.evaluate("document.activeElement.tagName")
        page.evaluate("__scrolls.length = 0")
        for r in page.held:
            r.continue_()
        page.unroute_all(behavior="ignoreErrors")
    else:
        _look_closer(page, ids["Loading"])
        page.mouse.click(800, 450)
        page.wait_for_timeout(600)
        active = page.evaluate("document.activeElement.tagName")
        page.mouse.move(800, 5)
        page.evaluate("(() => { const s = document.getElementById('stage'), r = s.getBoundingClientRect(); s.dispatchEvent(new WheelEvent('wheel', { deltaX: -1500, deltaY: -300, clientX: 5, clientY: r.top + 5, bubbles: true, cancelable: true })); })()")
        before = _rest(page)
        page.evaluate("__scrolls.length = 0")
        api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Loading", "artboard_id": ids["Loading"], "html": FILL.format("Loading", PULLS[case]), "width": 1200, "height": 760})
    off = _off_view(page, ids["Loading"])
    page.wait_for_timeout(3000)
    after = _rest(page)
    print("RESULT", json.dumps({"case": case, "how": how, "active before": active, "off view": off, "before": before, "after": after, "moved": [round(after[i] - before[i], 1) for i in (0, 1)], "scrolls": page.evaluate("__scrolls"), "active after": page.evaluate("document.activeElement.tagName")}))
    page.close()
    assert after == before


@pytest.mark.parametrize("person", ["never moved", "moved", "moved, then fit all"])
def test_what_an_arriving_artboard_does_to_the_camera(browser, base, person):
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0)})
    if person != "never moved":
        _look_closer(page, ids["Seen"])
    if person == "moved, then fit all":
        page.keyboard.press("Shift+Digit1")
    before = _rest(page)
    api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "Late", "html": FILL.format("Late", ""), "width": 1200, "height": 760, "x": 1800, "y": 500})
    page.wait_for_timeout(1500)
    print("RESULT", json.dumps({"arrives": person, "before": before, "after": _rest(page)}))
    page.close()


def test_what_tab_does_inside_an_artboard_that_is_partly_off_view(browser, base):
    fields = "<button style='position:absolute;left:20px;top:200px'>one</button><button style='position:absolute;left:1100px;top:200px'>two</button>"
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0), "Fields": (fields, 1300, 0)})
    _look_closer(page, ids["Fields"])
    page.mouse.move(800, 450)
    page.mouse.click(800, 450)
    page.wait_for_timeout(600)
    b = page.locator(f'.ab[data-id="{ids["Fields"]}"] .frame').bounding_box()
    frame = next(f for f in page.frames if ids["Fields"] in f.url)
    seen = []
    for _ in range(3):
        before = _cam(page)
        page.evaluate("__scrolls.length = 0")
        page.keyboard.press("Tab")
        page.wait_for_timeout(500)
        seen.append({"in": frame.evaluate("document.activeElement.textContent.slice(0, 5)"), "before": before, "after": _rest(page), "scrolls": page.evaluate("__scrolls")})
    print("RESULT", json.dumps({"tab inside": seen, "frame": b}))
    page.close()


def test_a_focused_pin_off_view_does_not_open_the_way(browser, base):
    page, c, ids = _open(browser, base, {"Seen": ("", 0, 0), "Loading": (PULLS["scrollIntoView"], 1800, 500)}, slow="Loading")
    page.evaluate("(id) => { const b = document.createElement('button'); b.id = 'kept'; b.style.cssText = 'position:absolute;left:900px;top:0'; document.querySelector(`.ab[data-id=\"${id}\"]`).append(b); }", ids["Loading"])
    before = _look_closer(page, ids["Seen"])
    page.evaluate("document.getElementById('kept').focus({ preventScroll: true })")
    for r in page.held:
        r.continue_()
    page.unroute_all(behavior="ignoreErrors")
    page.wait_for_timeout(3000)
    after = _rest(page)
    print("RESULT", json.dumps({"focused pin": True, "before": before, "after": after}))
    page.close()
    assert after == before
