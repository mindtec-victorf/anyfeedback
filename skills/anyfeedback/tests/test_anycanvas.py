from pathlib import Path

import pytest
from playwright.sync_api import sync_playwright

LIB = Path(__file__).resolve().parents[1] / "assets" / "anycanvas.js"
NODES = "[{id: 'a', width: 1440, height: 900, srcdoc: '<p>a'}, {id: 'b', width: 1440, height: 900, srcdoc: '<p>b'}, {id: 'c', width: 1440, height: 900, srcdoc: '<p>c'}]"


@pytest.fixture(scope="module")
def browser():
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


@pytest.fixture
def page(browser):
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.set_content('<body style="margin:0"><div id="s" style="position:fixed;inset:0;overflow:hidden"></div></body>')
    page.add_script_tag(path=str(LIB))
    page.evaluate(f"window.c = AnyCanvas.mount(document.getElementById('s'), {{nodes: {NODES}}}); c.fit();")
    yield page
    page.close()


def test_fit_shows_all_nodes(page):
    boxes = page.evaluate("[...document.querySelectorAll('.ac-node')].map(n => { const r = n.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; })")
    assert len(boxes) == 3
    for l, t, r, b in boxes:
        assert l >= 0 and t >= 0 and r <= 1600 and b <= 900


def test_nodes_sit_in_a_row_with_the_gap(page):
    assert page.evaluate("[c.box('a').x, c.box('b').x, c.box('c').x]") == [0, 1520, 3040]


def test_ctrl_wheel_zooms_at_cursor(page):
    before = page.evaluate("[c.cam.s, c.toWorld(800, 450)]")
    after = page.evaluate("c.wheel(0, -100, true, 800, 450); [c.cam.s, c.toWorld(800, 450)]")
    assert after[0] > before[0]
    assert abs(after[1]["x"] - before[1]["x"]) * after[0] < 1
    assert abs(after[1]["y"] - before[1]["y"]) * after[0] < 1


def test_zoom_stays_between_2_and_800_percent(page):
    assert page.evaluate("for (let i = 0; i < 60; i++) c.zoomAt(2, 0, 0); c.cam.s") == 8
    assert page.evaluate("for (let i = 0; i < 60; i++) c.zoomAt(0.5, 0, 0); c.cam.s") == 0.02


def test_wheel_pans(page):
    y0 = page.evaluate("c.cam.y")
    assert page.evaluate("c.userCam") is False
    assert page.evaluate("c.wheel(0, 120, false, 10, 10); c.cam.y") == y0 - 120
    assert page.evaluate("c.userCam") is True


def test_shortcuts(page):
    assert page.evaluate("AnyCanvas.shortcut({code: 'Digit1', ctrl: false, shift: true})") == "fit"
    assert page.evaluate("AnyCanvas.shortcut({code: 'Equal', ctrl: true, shift: false})") == "in"
    assert page.evaluate("AnyCanvas.shortcut({code: 'Digit0', ctrl: false, shift: true})") == "100"
    assert page.evaluate("AnyCanvas.shortcut({code: 'KeyA', ctrl: false, shift: false})") is None
    assert page.evaluate("c.key('100'); c.cam.s") == 1
    fit = page.evaluate("c.key('fit'); [c.cam.s, c.userCam]")
    assert fit[0] < 1 and fit[1] is False


def test_to_screen_round_trip(page):
    p = page.evaluate("const s = c.toScreen('b', 10, 20); c.toWorld(s.x, s.y)")
    assert abs(p["x"] - 1530) < 1e-6 and abs(p["y"] - 20) < 1e-6


def test_set_keeps_camera_after_user_pan(page):
    cam = page.evaluate("c.panBy(50, 30); ({...c.cam})")
    page.evaluate(f"c.set({{nodes: {NODES}.concat([{{id: 'd', width: 800, height: 600, srcdoc: '<p>d'}}])}})")
    page.wait_for_timeout(400)
    assert page.evaluate("({...c.cam})") == cam
    assert page.evaluate("document.querySelectorAll('.ac-node').length") == 4


def test_set_refits_when_layout_changes_and_camera_is_untouched(page):
    s0 = page.evaluate("c.cam.s")
    page.evaluate(f"c.set({{nodes: {NODES}.concat([{{id: 'd', width: 1440, height: 900, srcdoc: '<p>d'}}])}})")
    page.wait_for_timeout(400)
    assert page.evaluate("c.cam.s") < s0


def test_set_removes_missing_nodes(page):
    page.evaluate("c.set({nodes: [{id: 'a', width: 1440, height: 900, srcdoc: '<p>a'}]})")
    assert page.evaluate("[...document.querySelectorAll('.ac-node')].map(n => n.dataset.id)") == ["a"]


def test_default_node_has_label_and_sandboxed_iframe(page):
    page.evaluate("c.set({nodes: [{id: 'a', label: 'Home <b>', width: 400, height: 300, srcdoc: '<p>a'}]})")
    assert page.evaluate("document.querySelector('.ac-node .ac-label').textContent") == "Home <b>"
    assert page.evaluate("document.querySelector('.ac-node iframe').getAttribute('sandbox')") == "allow-scripts"


def test_render_node_hook(page):
    calls = page.evaluate("""() => {
        const calls = [];
        const s = document.createElement('div'); s.style.cssText = 'position:fixed;inset:0'; document.body.append(s);
        const k = AnyCanvas.mount(s, {nodes: [{id: 'x', width: 100, height: 100}], renderNode: (n, el, isNew) => calls.push([n.id, isNew, el.dataset.id])});
        k.set({nodes: [{id: 'x', width: 100, height: 100}]});
        calls.push(s.querySelectorAll('iframe').length);
        return calls;
    }""")
    assert calls == [["x", True, "x"], ["x", False, "x"], 0]


def test_camera_event(page):
    assert page.evaluate("let got = null; c.on('camera', (cam) => { got = cam; }); c.panBy(5, 0); got.x === c.cam.x && got.s === c.cam.s")
