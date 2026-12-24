import base64
import urllib.request
from collections.abc import Iterator

import pytest
from playwright.sync_api import Browser, Page, expect, sync_playwright

from conftest import api

HTML = """<!doctype html><link rel="stylesheet" href="/style.css"><style>
#view { position: fixed; inset: 0; overflow: hidden; } .f { position: absolute; width: 200px; height: 140px; background: #fff; }</style>
<div id="view"></div><script src="/motion.js"></script><script src="/ui.js"></script><script src="/waves.js"></script><script>
const view = document.getElementById("view"), swaps = [];
const picture = (color) => { const c = document.createElement("canvas"); c.width = 100; c.height = 70; const g = c.getContext("2d"); g.fillStyle = color; g.fillRect(0, 0, 100, 70); return c; };
const frame = (id, x, y) => { const n = document.createElement("div"); n.className = "f"; n.id = id; n.style.left = x + "px"; n.style.top = y + "px"; view.append(n); return n; };
const change = (id) => Waves.change(document.getElementById(id), { from: picture("#fff"), to: picture("#24a"), swap: () => swaps.push(id) });
window.wave = Waves.mount(view, () => ({ slow: "Effects are light now", back: "Go back", one: "Importing 1 page", many: "Importing {n} pages", count: "{a} of {n}" }));
</script>"""

CLOCK = """window.STEP = 16; let at = 1000;
window.requestAnimationFrame = (f) => setTimeout(() => f(at += window.STEP));
window.cancelAnimationFrame = clearTimeout;"""


@pytest.fixture(scope="module")
def browser() -> Iterator[Browser]:
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


@pytest.fixture
def page(browser: Browser, base: str) -> Iterator[Page]:
    """A page with only the waves, whose frames come STEP ms apart whatever the machine takes to draw them."""
    p = browser.new_page(viewport={"width": 1200, "height": 800})
    p.route("**/waves-only", lambda r: r.fulfill(content_type="text/html", body=HTML))
    p.add_init_script(CLOCK)
    p.goto(f"{base}/waves-only")
    p.evaluate("wave")
    yield p
    p.close()


def _frames(page: Page, n: int) -> None:
    page.evaluate("(n) => { for (let i = 0; i < n; i++) frame('f' + i, 20 + 230 * (i % 5), 60 + 200 * Math.floor(i / 5)); }", n)


def _full_wave(page: Page, frame: str) -> None:
    """Run a wave on `frame`, which must be full, to its end."""
    assert page.evaluate("(id) => change(id) && !!document.querySelector('#' + id + ' > canvas.wave')", frame)
    expect(page.locator(".wave")).to_have_count(0)


def test_the_waves_script_is_served(base):
    with urllib.request.urlopen(base + "/waves.js", timeout=5) as r:
        assert r.headers["Content-Type"] == "text/javascript; charset=utf-8" and r.headers["ETag"] and len(r.read()) > 1000
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "x", "chat_label": "p"})["id"]
    with urllib.request.urlopen(f"{base}/c/{c}", timeout=5) as r:
        assert b'<script src="/waves.js"></script>' in r.read()


def test_only_one_full_wave_runs_at_a_time(page):
    _frames(page, 4)
    assert page.evaluate("[0, 1, 2, 3].map((i) => change('f' + i))") == [True] * 4
    assert page.evaluate("[document.querySelectorAll('canvas.wave').length, document.querySelectorAll('.wave.light').length]") == [1, 3]
    expect(page.locator(".wave")).to_have_count(0)
    assert sorted(page.evaluate("swaps")) == ["f0", "f1", "f2", "f3"]


def test_the_fourth_full_wave_in_a_row_is_light(page):
    _frames(page, 4)
    for f in ("f0", "f1", "f2"):
        _full_wave(page, f)
    assert page.evaluate("change('f3') && document.querySelector('#f3 > .wave').className") == "wave light"


def test_a_wave_on_a_frame_that_has_one_takes_its_place(page):
    _frames(page, 1)
    assert page.evaluate("[change('f0'), change('f0'), document.querySelectorAll('.wave').length]") == [True, True, 1]
    expect(page.locator(".wave")).to_have_count(0)
    assert page.evaluate("swaps") == ["f0", "f0"]


def test_the_wave_is_light_while_the_full_one_is_not_compiled(page):
    page.add_init_script("""const get = WebGL2RenderingContext.prototype.getProgramParameter;
      WebGL2RenderingContext.prototype.getProgramParameter = function (p, k) { return k === 0x91B1 ? false : get.call(this, p, k); };
      const extension = WebGL2RenderingContext.prototype.getExtension;
      WebGL2RenderingContext.prototype.getExtension = function (n) { return n === "KHR_parallel_shader_compile" ? { COMPLETION_STATUS_KHR: 0x91B1 } : extension.call(this, n); };""")
    page.reload()
    _frames(page, 1)
    assert page.evaluate("change('f0') && document.querySelector('#f0 > .wave').className") == "wave light"


def test_losing_the_gpu_ends_the_wave_with_the_new_page_and_the_next_ones_are_light(page):
    _frames(page, 2)
    assert page.evaluate("""() => { STEP = 0; change('f0');
      document.querySelector('canvas.wave').getContext('webgl2').getExtension('WEBGL_lose_context').loseContext(); return true; }""")
    expect(page.locator(".wave")).to_have_count(0)
    assert page.evaluate("swaps") == ["f0"]
    assert page.evaluate("change('f1') && document.querySelector('#f1 > .wave').className") == "wave light"


def test_a_full_wave_over_a_live_page_uncovers_the_page_itself(page):
    _frames(page, 1)
    kind = page.evaluate("""() => new Promise((done) => { const f = document.getElementById('f0');
      Waves.change(f, { from: picture('#fff'), soft: true, swap: () => { f.style.background = '#00aa44'; let n = 0; const tick = () => { if (++n < 62) return requestAnimationFrame(tick); STEP = 0; done(f.querySelector('.wave').className); }; tick(); } }); })""")
    assert kind == "wave"
    page.wait_for_timeout(200)
    shot = base64.b64encode(page.locator("#f0").screenshot()).decode()
    assert page.evaluate("""async (b) => { const i = new Image(); i.src = 'data:image/png;base64,' + b; await i.decode();
      const c = document.createElement('canvas'); c.width = i.width; c.height = i.height; const g = c.getContext('2d'); g.drawImage(i, 0, 0);
      const d = g.getImageData(0, 0, c.width, c.height).data; let n = 0;
      for (let k = 0; k < d.length; k += 4) if (d[k] === 0 && d[k + 1] === 170 && d[k + 2] === 68) n++;
      return n; }""", shot) > 100


def test_the_full_wave_draws_a_bounded_surface_on_a_huge_frame(page):
    page.evaluate("void Object.assign(frame('big', -3000, -9000).style, { width: '8000px', height: '20000px' })")
    w, h = page.evaluate("(() => { change('big'); const c = document.querySelector('canvas.wave'); return [c.width, c.height]; })()")
    assert max(w, h) <= 2048 and w > 0


def test_slow_frames_change_to_light_once_and_the_person_can_go_back(page):
    _frames(page, 2)
    page.evaluate("STEP = 40")
    _full_wave(page, "f0")
    notice = page.locator(".notice")
    expect(notice).to_contain_text("Effects are light now")
    assert page.evaluate("[UI.effects(), localStorage.getItem('anyfeedback.effects')]") == ["light", "light"]
    notice.get_by_role("button", name="Go back").click()
    expect(notice).to_have_count(0)
    assert page.evaluate("[UI.effects(), localStorage.getItem('anyfeedback.effects')]") == ["full", "full"]
    page.reload()
    _frames(page, 2)
    page.evaluate("STEP = 40")
    _full_wave(page, "f1")
    expect(notice).to_have_count(0)
    assert page.evaluate("UI.effects()") == "full"


def test_fast_frames_keep_the_full_effects(page):
    _frames(page, 1)
    _full_wave(page, "f0")
    expect(page.locator(".notice")).to_have_count(0)
    assert page.evaluate("UI.effects()") == "full"


@pytest.mark.parametrize("how", ["reduced motion", "effects off", "out of view", "picture not loaded"])
def test_no_wave_runs_and_the_caller_changes_the_page_itself(page, how):
    _frames(page, 1)
    if how == "reduced motion":
        page.emulate_media(reduced_motion="reduce")
    elif how == "effects off":
        page.evaluate("UI.effects('off')")
    elif how == "out of view":
        page.evaluate("f0.style.left = '3000px'")
    source = "new Image()" if how == "picture not loaded" else "picture('#fff')"
    assert page.evaluate(f"Waves.change(f0, {{ from: {source}, swap: () => swaps.push('f0') }})") is False
    assert page.evaluate("[swaps.length, document.querySelectorAll('.wave').length]") == [0, 0]


def test_the_lit_corners_of_the_light_wave_stay_small_on_a_small_frame(page):
    page.evaluate("UI.effects('light'); Object.assign(frame('small', 20, 60).style, { width: '100px', height: '60px' }); frame('large', 200, 60).style.cssText += 'width: 900px; height: 600px'")
    page.evaluate("change('small'); change('large')")
    assert page.evaluate("['small', 'large'].map((id) => document.querySelector(`#${id} > .wave`).style.getPropertyValue('--c'))") == ["18px", "110px"]


def test_a_wave_ends_when_its_frame_leaves_the_view(page):
    _frames(page, 1)
    assert page.evaluate("STEP = 0, change('f0')")
    page.evaluate("f0.style.left = '3000px'")
    expect(page.locator(".wave")).to_have_count(0)
    assert page.evaluate("swaps") == ["f0"]


def test_arriving_frames_come_in_from_the_centre_outwards(page):
    page.evaluate("""() => { UI.effects('light');
      for (const [id, x] of [['far', 20], ['centre', 500], ['near', 740]]) Waves.arrive(frame(id, x, 330), { from: picture('#444'), swap: () => swaps.push(id) }); }""")
    page.wait_for_function("swaps.length === 3")
    assert page.evaluate("swaps") == ["centre", "near", "far"]


def test_the_glow_of_a_frame_being_worked_on_moves_only_in_view(page):
    _frames(page, 1)
    page.evaluate("Waves.glow(f0, true); Waves.glow(f0, true)")
    glow = page.locator("#f0 > .glow")
    expect(glow).to_have_count(1)
    expect(glow).to_have_class("glow on")
    page.evaluate("f0.style.left = '3000px'")
    expect(glow).to_have_class("glow")
    assert page.evaluate("getComputedStyle(document.querySelector('.glow i')).animationPlayState") == "paused"
    page.evaluate("Waves.glow(f0, false)")
    expect(glow).to_have_count(0)


def test_the_import_bar_counts_the_pages_that_arrived_and_leaves_with_the_last(page):
    page.evaluate("Waves.importing(['a', 'b', 'c'])")
    expect(page.locator(".importing b")).to_have_text("Importing 3 pages")
    page.evaluate("Waves.importing(['c'])")
    expect(page.locator(".importing .count")).to_have_text("2 of 3")
    page.evaluate("Waves.importing([])")
    expect(page.locator(".importing")).to_have_count(0)
