"""Run the CI part that holds MIX_TARGET with 10 runs of that test spread among its neighbours, and keep what the page showed."""
import base64
import json
import os
import time
from pathlib import Path

import pytest
from parts import TIMES, split

TARGET, OUT = os.environ["MIX_TARGET"], Path(os.environ["MIX_OUT"])
CAST, INJECT, RUNS = os.environ.get("MIX_CAST") == "1", os.environ.get("MIX_INJECT") == "1", int(os.environ.get("MIX_RUNS", "10"))
SAVE, COUNT = {}, [0]

GL = """const got = ctx.call(this, k, k === "webgl2" ? { ...o, preserveDrawingBuffer: true } : o);
  if (k === "webgl2" && got && !this.seenGl) {
    this.seenGl = true;
    (window.__gls = window.__gls || []).push({ gl: got, node: this });
    const clear = got.clear, draw = got.drawArrays;
    got.clear = function (...a) { const l = window.__draws = window.__draws || []; l.push({ clear: performance.now(), draws: 0, cls: this.canvas.className }); if (l.length > 400) l.shift(); return clear.apply(this, a); };
    got.drawArrays = function (...a) { const l = window.__draws || []; if (l.length) l[l.length - 1].draws++; return draw.apply(this, a); };
    this.addEventListener("webglcontextlost", () => (window.__lost = window.__lost || []).push(performance.now()));
    this.addEventListener("webglcontextrestored", () => (window.__back = window.__back || []).push(performance.now()));
  }
  return got; };"""

BLACK = """
      const px = g.getImageData(x, y, 1, 1).data;
      if (px[0] + px[1] + px[2] < 60 && (window.__black = window.__black || []).length < 60) {
        const e = (window.__gls || []).find((q) => q.node === board), one = new Uint8Array(4), again = new OffscreenCanvas(c.width, c.height).getContext("2d");
        if (e) e.gl.readPixels(x, board.height - 1 - y, 1, 1, e.gl.RGBA, e.gl.UNSIGNED_BYTE, one);
        again.drawImage(board, 0, 0);
        const all = g.getImageData(0, 0, c.width, c.height).data;
        let full = 0;
        for (let i = 3; i < all.length; i += 4) if (all[i]) full++;
        window.__black.push({ id: n.dataset.id, now, at: performance.now(), wall: Date.now(), x, y, copied: [...px], buffer: [...one], copiedAgain: [...again.getImageData(x, y, 1, 1).data],
          share: full / (c.width * c.height), size: [board.width, board.height], css: [n.className, n.querySelector(".frame").className], lost: e ? e.gl.isContextLost() : null, attrs: e ? e.gl.getContextAttributes().preserveDrawingBuffer : null, last: (window.__draws || []).slice(-6) });
      }
"""

EVENTS = """(() => {
  const log = window.__fades = [];
  const note = (row) => { log.push({ at: Date.now(), ...row }); if (log.length > 600) log.shift(); };
  for (const t of ["transitionrun", "transitionstart", "transitionend", "transitioncancel"]) addEventListener(t, (e) => { if (e.target.matches && e.target.matches(".ab")) note({ t, p: e.propertyName }); }, true);
  for (const t of ["pointerup", "pointermove"]) addEventListener(t, (e) => note({ t, x: e.clientX, y: e.clientY }), true);
  window.__fadeLog = () => { const out = window.__tone = []; const f = () => { const a = document.querySelector(".ab"); if (!a) return; const s = getComputedStyle(a); out.push([Date.now(), +s.opacity, s.filter, a.matches(":hover")]); if (window.__tone === out && out.length < 3000) requestAnimationFrame(f); }; requestAnimationFrame(f); };
})();"""


def once(text, old, new):
    """Replace the only `old` of `text` by `new`."""
    assert text.count(old) == 1, (text.count(old), old)
    return text.replace(old, new)


def wrap_flow(m):
    """Make the page of the cascade say what the board held whenever a watched pixel is dark, and film the page when MIX_CAST is 1."""
    s = once(m.FAKE_SHOTS, 'return ctx.call(this, k, k === "webgl2" ? { ...o, preserveDrawingBuffer: true } : o); };', GL)
    s = once(s, "      (window.__t.seen[n.dataset.id] =", BLACK + "      (window.__t.seen[n.dataset.id] =")
    if INJECT:
        s = once(s, "    c.width = board.width; c.height = board.height;", "    if (!window.__did && window.__t.asked.length > 3) { window.__did = true; const q = window.__gls.find((v) => v.node === board).gl; q.clearColor(0, 0, 0, 0); q.clear(q.COLOR_BUFFER_BIT); }\n    c.width = board.width; c.height = board.height;")
    m.FAKE_SHOTS = s
    edit = m._edit_header

    def edit_header(page, *a, **k):
        film, cdp = [], None
        if CAST:
            cdp = page.context.new_cdp_session(page)

            def shot(e):
                film.append((e["metadata"].get("timestamp"), e["data"]))
                cdp.send("Page.screencastFrameAck", {"sessionId": e["sessionId"]})
            cdp.on("Page.screencastFrame", shot)
            cdp.send("Page.startScreencast", {"format": "png", "maxWidth": 800, "maxHeight": 450})
        try:
            return edit(page, *a, **k)
        finally:
            SAVE.update(film=film, log=page.evaluate("({ black: window.__black || [], lost: window.__lost || [], back: window.__back || [], draws: (window.__draws || []).slice(-80), seen: window.__t.seen, asked: window.__t.asked })"))
            if cdp:
                cdp.send("Page.stopScreencast")
    m._edit_header = edit_header


def wrap_canvas(m):
    """Log the fade of the artboard next to the time of every picture `_steady_frames` takes."""
    steady = m._steady_frames

    def steady_frames(page, frame, seconds, label, midway=None):
        shots, real = [], page.screenshot

        def screenshot(**k):
            a = time.time() * 1000
            png = real(**k)
            shots.append((a, time.time() * 1000, png))
            return png
        page.evaluate("window.__fadeLog()")
        page.screenshot = screenshot
        try:
            steady(page, frame, seconds, label, midway)
        finally:
            del page.screenshot
            log = page.evaluate("({ fades: window.__fades, tone: window.__tone })")
            page.evaluate("window.__tone = null")
            if label == "archived, grip released":
                out = [e["at"] for e in log["fades"] if e["t"] == "transitionrun" and e["p"] == "opacity"]
                a, b = shots[0][:2]
                near = [t for t in log["tone"] if t[0] <= b][-1:] or log["tone"][:1]
                print("\nTONE", json.dumps({"first shot after the fade began ms": [round(a - out[-1]), round(b - out[-1])] if out else None, "opacity": near[0][1] if near else None, "hover": near[0][3] if near else None, "shots": len(shots)}))
            SAVE.update(label=label, log=log, shots=shots)
    m._steady_frames = steady_frames


def pytest_configure(config):
    """Watch the fades of every page."""
    from playwright.sync_api import Browser
    page = Browser.new_page

    def new_page(self, *a, **k):
        p = page(self, *a, **k)
        p.add_init_script(EVENTS)
        return p
    Browser.new_page = new_page


@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(config, items):
    """Keep the part of 4 that holds the target, as the CI splits it, and spread the copies of the target among the tests of its file."""
    ids = [i.nodeid for i in items]
    part = next(p for p in split(ids, json.loads(TIMES.read_text(encoding="utf-8")), 4) if any(i.endswith("::" + TARGET) for i in p))
    mine = [i for i in items if i.nodeid in part]
    goal = next(i for i in mine if i.name == TARGET)
    if RUNS == 1:
        mine = [goal]
    same = [i for i in mine if i.fspath == goal.fspath and i is not goal]
    first = next((n for n, i in enumerate(mine) if i.fspath == goal.fspath), 0)
    step, block = len(same) / RUNS, []
    for n in range(RUNS):
        block += same[round(n * step):round((n + 1) * step)] + [goal]
    mine = mine[:first] + block + [i for i in mine[first:] if i.fspath != goal.fspath]
    items[:] = mine
    module = goal.module
    (wrap_flow if module.__name__ == "test_flow" else wrap_canvas)(module)


def pytest_runtest_setup(item):
    """Forget the log of the test before."""
    SAVE.clear()


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_makereport(item, call):
    """Print the result of each run of the target and write its log and pictures when it failed."""
    report = (yield).get_result()
    if item.name != TARGET or report.when != "call":
        return
    COUNT[0] += 1
    log = SAVE.get("log") or {}
    print("\nMIX", COUNT[0], report.outcome, round(report.duration, 1), "black", len(log.get("black", [])), "lost", len(log.get("lost", [])), "film", len(SAVE.get("film", [])))
    if not report.failed:
        return
    print("\nWHY", str(call.excinfo.value).splitlines()[0][:300])
    at = OUT / str(COUNT[0])
    at.mkdir(parents=True, exist_ok=True)
    (at / "log.json").write_text(json.dumps({"label": SAVE.get("label"), "log": log, "shots": [s[:2] for s in SAVE.get("shots", [])], "film": [t for t, _ in SAVE.get("film", [])]}), encoding="utf-8")
    for n, s in enumerate(SAVE.get("shots", [])[:12]):
        (at / f"shot-{n:02}.png").write_bytes(s[2])
    for n, (_, d) in enumerate(SAVE.get("film", [])):
        (at / f"film-{n:03}.png").write_bytes(base64.b64decode(d))
