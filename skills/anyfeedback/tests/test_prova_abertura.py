import base64
import json
import os
import platform
import re
import time
import urllib.request
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path

import pytest
from playwright.sync_api import Browser, Error as PlaywrightError, Frame, Page, sync_playwright

SCREENS, ARROWS, BUDGET = 56, 34, 330
SIZES = ((1440, 900), (390, 844))
CASES = [(True, 1, True), (True, 4, True), (False, 1, True), (False, 1, False), (False, 4, True), (False, 4, False), (True, 1, False), (True, 4, False)]

PROBE = """<script>
window.PROVA = (() => {
  const runs = [], longs = [], now = () => performance.now();
  let run = null, inside = false;
  performance.setResourceTimingBufferSize(5000);
  new PerformanceObserver((list) => { for (const e of list.getEntries()) longs.push([e.startTime, e.duration]); }).observe({ type: "longtask", buffered: true });
  const P = {
    photos: () => [0, 0],
    begin: (id) => { run = { id, begin: now(), marks: {}, parts: {}, timed: {}, renders: [], seen: null }; runs.push(run); },
    mark: (k) => { if (run && !(k in run.marks)) run.marks[k] = now(); },
    timed: (k, fn) => { const t = now(); fn(); run.timed[k] = now() - t; },
    part: (k, fn) => {
      if (!inside) return fn();
      const t = now();
      try { return fn(); } finally { const p = run.parts[k] = run.parts[k] || [0, 0]; p[0] += now() - t; p[1]++; }
    },
    first: (is, fn) => {
      if (!is) return fn();
      P.mark("render0");
      inside = true;
      try { fn(); } finally { inside = false; }
      P.mark("render1");
    },
    rendered: (t) => { if (run && run.marks.render1) run.renders.push([t, now() - t]); },
    board: () => { if (run && run.marks.gone) P.mark("board"); },
    left: () => {
      const mine = run;
      P.mark("gone");
      mine.seen = P.photos();
      requestAnimationFrame(() => setTimeout(() => { mine.marks.frame = now(); }));
      const look = () => {
        if (run !== mine) return;
        mine.seen = P.photos();
        if (mine.seen[1] && mine.seen[0] === mine.seen[1]) { mine.marks.photos = now(); return; }
        setTimeout(look, 50);
      };
      look();
    },
    done: (limit) => !!run && !!run.marks.frame && (!!run.marks.photos || now() - run.marks.gone > limit),
    read: () => {
      const all = performance.getEntriesByType("resource"), end = run.marks.photos || now();
      const f = all.find((e) => new URL(e.name).pathname === "/api/canvas/" + run.id && e.startTime >= run.begin - 1);
      return { ...run, end, longs: longs.filter(([t, d]) => t + d > run.begin && t < end),
        fetch: f && { start: f.startTime, sent: f.requestStart, first: f.responseStart, end: f.responseEnd },
        busy: f ? all.filter((e) => e !== f && e.startTime < f.requestStart && e.responseEnd > f.startTime).length : null };
    },
  };
  if (location.pathname.startsWith("/c/")) P.begin(location.pathname.split("/")[2]);
  return P;
})();
</script>
"""

PHOTOS = """  PROVA.photos = () => { const seen = byRank().filter(({ f, tier }) => tier < 2 && !f.waits); return [seen.filter(({ f }) => (gl ? f.base : f.still) || pageShows(f)).length, seen.length]; };
  { const set = cv.set; cv.set = (next) => PROVA.part("cv.set", () => set(next)); }
"""

GPU = """() => {
  const gl = document.createElement("canvas").getContext("webgl2"), more = gl && gl.getExtension("WEBGL_debug_renderer_info");
  return { on: document.getElementById("stage").classList.contains("gl-on"), who: gl ? String(gl.getParameter(more ? more.UNMASKED_RENDERER_WEBGL : gl.RENDERER)) : "none" };
}"""


def _swap(text: str, pairs: list[tuple[str, str]]) -> str:
    """Return `text` with each first item, which has to be there exactly once, replaced by the second, and every line ending as `\\n`."""
    text = text.replace("\r\n", "\n")
    for old, new in pairs:
        assert text.count(old) == 1, f"{text.count(old)} times in the page: {old}"
        text = text.replace(old, new)
    return text


def _probed(page: str, stops: bool) -> str:
    """Return the HTML of the canvas with the marks of the measure; without `stops` the canvas left goes on loading, as before `abandon`."""
    page = _swap(page, [
        ("<script>window.EARLY", PROBE + "<script>window.EARLY"),
        ("if (!id || (id === ID && !again)) return;", "if (!id || (id === ID && !again)) return;\n    PROVA.begin(id);"),
        ("if (id !== ID) abandon();", "if (id !== ID) PROVA.timed(\"abandon\", " + ("abandon" if stops else "() => {}") + ");"),
        ('    refresh();\n    fetchAgents();\n  };\n  addEventListener("message"', '    refresh();\n    fetchAgents();\n    PROVA.mark("went");\n  };\n  addEventListener("message"'),
        ("if (!S) openStep(0.1);", 'if (!S) { PROVA.mark("asked"); openStep(0.1); }'),
        ("if (!S && r.ok && id === ID) openStep(0.4);", 'if (!S && r.ok && id === ID) { PROVA.mark("answered"); openStep(0.4); }'),
        ("await painted(); }", 'PROVA.mark("parsed"); await painted(); PROVA.mark("painted"); }'),
        ("diffLog(); render();", "diffLog(); PROVA.first(!prev, render);"),
        ("drawArtboard(n.a, sec)) });", 'PROVA.part("cv.set > drawArtboard", () => drawArtboard(n.a, sec))) });'),
        ("drawPixels({ x, y, s });", "drawPixels({ x, y, s });\n    PROVA.board();"),
        ('openStep(1);\n      box.classList.add("gone");', 'openStep(1);\n      box.classList.add("gone");\n      PROVA.left();'),
    ])
    at = page.index("  const render = () => {")
    end = page.index("\n  };\n", at)
    body = re.sub(r"^    ((?!kickBoard)[a-zA-Z.]+)\(\);$", r'    PROVA.part("\1", () => \1());', page[at:end], flags=re.M)
    body = _swap(body, [
        ("  const render = () => {", "  const render = () => { const t = performance.now(); try { renderNow(); } finally { PROVA.rendered(t); } };\n  const renderNow = () => {"),
        ("    if (!settling) lazyCheck();", '    if (!settling) PROVA.part("lazyCheck", lazyCheck);'),
        ("    for (const id of frames.keys()) { askPositions(id); sendLinks(id); }", '    PROVA.part("askPositions", () => { for (const id of frames.keys()) { askPositions(id); sendLinks(id); } });'),
    ])
    body, n = re.subn(r"^    (for \(const id of \[\.\.\.frames\.keys\(\)\]\) if .*)$", r'    PROVA.part("remove old frames", () => { \1 });', body, flags=re.M)
    assert n == 1
    return page[:at] + PHOTOS + body + page[end:]


def _probed_library(text: str) -> str:
    """Return anycanvas.js with the parts of `set` measured."""
    return _swap(text, [
        ("const pos = layout();", 'const probe = window.PROVA ? window.PROVA.part : (k, fn) => fn(), pos = probe("cv.set > layout", layout);'),
        ("      drawGroups();\n      drawEdges();\n      const key", '      probe("cv.set > drawGroups", drawGroups);\n      probe("cv.set > drawEdges", drawEdges);\n      const key'),
    ])


def _ask(base: str, path: str, body: dict | None = None) -> bytes:
    """Return the answer of the server at `path`, to a POST of `body` when given, waiting up to 60 s."""
    req = urllib.request.Request(base + path, data=None if body is None else json.dumps(body).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.read()


def _screen(n: int) -> str:
    """Return a page of about 30 KB like the ones of a real system: a style sheet, a form and a table."""
    css = "".join(f".c{i} {{ display: flex; gap: {i % 9 + 4}px; padding: {i % 7 + 6}px 12px; border-radius: 6px; color: #2{i % 9}3344; background: linear-gradient(#fff, #f{i % 9}f6fa); box-shadow: 0 1px {i % 5}px #0002; }}\n" for i in range(110))
    form = "".join(f'<label class="c{i}"><span>Campo {i}</span><input value="Valor {n}-{i}"><small>Texto de ajuda do campo {i}</small></label>' for i in range(24))
    rows = "".join("<tr>" + "".join(f'<td class="c{(i + k) % 110}">Linha {i}, coluna {k}</td>' for k in range(6)) + "</tr>" for i in range(30))
    return (f'<!doctype html><html><head><meta charset="utf-8"><style>html, body {{ height: 100%; margin: 0; overflow: hidden; font: 14px sans-serif; }} main {{ display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; padding: 20px; }}\n{css}</style></head>'
            f'<body><header class="c3"><h1>Tela {n}</h1><button>Salvar</button></header><main>{form}</main><table>{rows}</table></body></html>')


def _canvas(base: str, key: str, file: str = "") -> dict:
    """Create a flow canvas of SCREENS screens and ARROWS arrows with names, with ids that start with `key`, and return its state."""
    at = lambda i: {"width": SIZES[i % 2][0], "height": SIZES[i % 2][1], "x": (i % 4) * 1600, "y": (i // 4) * 1120}
    screens = [{"id": f"{key}{i}", "label": f"Tela {key}{i}", "file": f"screens/{key}{i}.html", **at(i)} for i in range(SCREENS)]
    edges = [{"id": f"{key}e{i}", "from": f"{key}{i}", "to": f"{key}{i + 4 if i % 3 else i + 1}", "label": "Preencheu e avancou"} for i in range(ARROWS)]
    files = {"flow.json": json.dumps({"version": 1, "title": f"Prova {key}", "screens": screens, "edges": edges}), **{f"screens/{key}{i}.html": _screen(i) for i in range(SCREENS)}}
    more = {"file": file} if file else {"new_file": True}
    c = json.loads(_ask(base, "/api/flows", {"title": f"Prova {key}", "chat_id": "chat-prova", "chat_label": "p", "files": {k: base64.b64encode(v.encode()).decode() for k, v in files.items()}, **more}))["id"]
    state = json.loads(_ask(base, f"/api/canvas/{c}"))
    assert len(state["artboards"]) == SCREENS and len(state["edges"]) == ARROWS and not state["flow_error"], state["flow_error"]
    return state


def _pictures(browser: Browser, base: str, state: dict) -> dict[int, str]:
    """Return one picture of a screen for each width of SIZES, at half its size as the app keeps them, in base64."""
    out = {}
    for a in state["artboards"][:2]:
        page = browser.new_page(viewport={"width": a["width"], "height": a["height"]}, device_scale_factor=0.5)
        page.goto(base + a["src"])
        out[a["width"]] = base64.b64encode(page.screenshot(type="jpeg", quality=80)).decode()
        page.close()
    return out


def _set_pictures(base: str, home: Path, states: list[dict], pictures: dict[int, str] | None) -> None:
    """Forget every picture of the screens, then keep `pictures` for all of them when given."""
    for p in (home / "shots").glob("*"):
        try:
            p.unlink()
        except OSError:
            pass
    for a in (a for s in states for a in s["artboards"]) if pictures else ():
        _ask(base, "/api/shot", {"src": a["src"], "r": str(a["rev"]), "w": a["width"], "h": a["height"], "s": 0.5, "data": pictures[a["width"]]})


@contextmanager
def _measured_page(browser: Browser, html: str, library: str, headers: dict[str, str], cpu: int) -> Iterator[Page]:
    """Give a page of its own where every canvas loads with the marks of the measure and the processor is `cpu` times slower."""
    context = browser.new_context(viewport={"width": 1600, "height": 900})
    page = context.new_page()
    page.set_default_timeout(45000)
    page.route(re.compile(r"^[^#?]+/c/[a-z0-9]+$"), lambda r: r.fulfill(status=200, headers=headers, body=html))
    page.route("**/anycanvas.js", lambda r: r.fulfill(status=200, content_type="text/javascript; charset=utf-8", body=library))
    context.new_cdp_session(page).send("Emulation.setCPUThrottlingRate", {"rate": cpu})
    try:
        yield page
    finally:
        context.close()


def _result(at: Page | Frame, cpu: int) -> dict:
    """Wait until the canvas opened and its pictures in view show, or some seconds more, and return what was measured."""
    at.wait_for_function("(limit) => window.PROVA && PROVA.done(limit)", arg=6000 + 1500 * cpu, polling=100)
    at.wait_for_timeout(300)
    return at.evaluate("() => PROVA.read()")


def _work(page: Page) -> None:
    """Move the canvas around for about two seconds, as a person looking at its screens."""
    page.mouse.move(800, 450)
    for dy in (300, 300, 300, -200, 300, 300):
        page.mouse.wheel(0, dy)
        page.wait_for_timeout(300)


def _in_the_app(page: Page) -> Frame:
    """Return the frame of the app that holds the canvas, once it is there."""
    end = time.monotonic() + 30
    while time.monotonic() < end:
        for f in page.frames:
            if "/c/" in f.url and f != page.main_frame:
                return f
        page.wait_for_timeout(50)
    raise AssertionError("the app has no canvas")


def _openings(page: Page, base: str, a: str, b: str, cpu: int, app: bool) -> Iterator[tuple[str, dict]]:
    """Open the canvases one after the other and give the name and the measure of each opening: in the browser, or in the frame of the app."""
    if app:
        page.goto(f"{base}/app#/c/{a}")
        frame = _in_the_app(page)
        yield "app: 1a abertura", _result(frame, cpu)
        page.unroute_all(behavior="ignoreErrors")
        _work(page)
        page.evaluate("() => show('/')")
        page.wait_for_timeout(1500)
        page.evaluate("(path) => show(path)", f"/c/{b}")
        yield "app: Inicio para B", _result(_in_the_app(page), cpu)
        return
    page.goto(f"{base}/c/{a}")
    yield "1a abertura (A)", _result(page, cpu)
    page.unroute_all(behavior="ignoreErrors")
    page.locator("#t-nav").click()
    page.locator(f'.nav a[data-id="{b}"]').wait_for()
    for name, to in (("menu: A para B", b), ("menu: B para A", a)):
        _work(page)
        page.locator(f'.nav a[data-id="{to}"]').evaluate("(n) => n.click()")
        yield name, _result(page, cpu)


def _ms(end: float | None, start: float | None) -> str:
    """Return the ms between two moments, or a dash when one is missing."""
    return "-" if end is None or start is None else f"{end - start:.0f}"


COLUMNS = ["caso", "abertura", "TOTAL ate sair", "go()", "abandon", "ordem>fetch", "fila", "em voo", "resposta", "resposta>lida", "painted", "render()", "render>sair", "sair>quadro", "sair>board", "sair>fotos", "fotos", "tarefas longas ate sair", "maior ate sair", "maior depois", "renders depois"]


def _row(case: str, name: str, r: dict) -> list[str]:
    """Return the line of the table for the opening measured in `r`, by COLUMNS."""
    m, f, t0 = r["marks"], r["fetch"] or {}, r["begin"]
    gone = m["gone"]
    before = [d for t, d in r["longs"] if t < gone]
    after = [d for t, d in r["longs"] if t >= gone]
    return [case, name, _ms(gone, t0), _ms(m.get("went"), t0), f"{r['timed'].get('abandon', 0):.0f}", _ms(f.get("start"), t0), _ms(f.get("sent"), f.get("start")), str(r["busy"]), _ms(f.get("end"), f.get("sent")),
            _ms(m.get("parsed"), f.get("end")), _ms(m.get("painted"), m.get("parsed")), _ms(m.get("render1"), m.get("render0")), _ms(gone, m.get("render1")), _ms(m.get("frame"), gone), _ms(m.get("board"), gone),
            _ms(m.get("photos"), gone), "{}/{}".format(*r["seen"]), f"{len(before)} = {sum(before):.0f}", f"{max(before, default=0):.0f}", f"{max(after, default=0):.0f}", f"{len(r['renders'])} = {sum(d for _, d in r['renders']):.0f}"]


def _table(head: list[str], rows: list[list[str]]) -> str:
    """Return a Markdown table."""
    return "\n".join("| " + " | ".join(x) + " |" for x in [head, ["---"] * len(head), *rows])


def test_prova_abertura(base: str, anyfeedback_home: Path) -> None:
    """Measure each phase of the opening of a canvas of 56 screens, with the pictures kept or to take, the processor at full speed or four
    times slower, and with or without `abandon`, then fail with the table, also written to the summary of the job."""
    start, rows, parts, notes = time.monotonic(), [], [], []
    a = _canvas(base, "a")
    b = _canvas(base, "b", a["file_id"])
    with urllib.request.urlopen(f"{base}/c/{a['id']}", timeout=30) as r:
        html, headers = r.read().decode(), {k: v for k, v in r.headers.items() if k.lower() in ("content-type", "content-security-policy")}
    library = _probed_library(_ask(base, "/anycanvas.js").decode())
    with sync_playwright() as p:
        browser = p.chromium.launch()
        pictures = _pictures(browser, base, a)
        try:
            _ask(base, f"/api/shot?src={a['artboards'][0]['src']}&r=0&w=500&h=500&s=0.5")
        except OSError as e:
            notes.append(f"o servidor nao tira fotos aqui: {e}")
        gpu = None
        for kept, cpu, stops in CASES:
            case = f"fotos {'em cache' if kept else 'por tirar'}, CPU {cpu}x, {'com' if stops else 'SEM'} abandon"
            page_html = _probed(html, stops)
            for app in (False, True) if stops else (False,):
                if time.monotonic() - start > BUDGET:
                    notes.append(f"sem tempo para: {case}{', app' if app else ''}")
                    continue
                _set_pictures(base, anyfeedback_home, [a, b], pictures if kept else None)
                try:
                    with _measured_page(browser, page_html, library, headers, cpu) as page:
                        for name, r in _openings(page, base, a["id"], b["id"], cpu, app):
                            gpu = gpu or (page.evaluate(GPU) if not app else None)
                            rows.append(_row(case, name, r))
                            top = sorted(r["parts"].items(), key=lambda x: -x[1][0])[:9]
                            parts.append([case, name, "; ".join(f"{k} {ms:.0f} ({n}x)" for k, (ms, n) in top)])
                except PlaywrightError as e:
                    notes.append(f"parou em {case}{', app' if app else ''}: {str(e).splitlines()[0]}")
        version = browser.version
        browser.close()
    soft = gpu and any(k in gpu["who"].lower() for k in ("swiftshader", "llvmpipe", "basic render", "warp"))
    text = "\n\n".join([
        f"## Abertura de um canvas de {SCREENS} pranchetas e {ARROWS} setas (ms)",
        f"{platform.platform()}, {os.cpu_count()} CPUs, Chromium {version}, WebGL no canvas: {gpu and gpu['on']}, {'por software' if soft else 'nao reconhecido como software'}: {gpu and gpu['who']}. Levou {time.monotonic() - start:.0f} s.",
        _table(COLUMNS, rows), "### Partes do primeiro render() (as de cv.set estao dentro de cv.set)", _table(["caso", "abertura", "partes, da mais cara"], parts), *notes])
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write(text + "\n\n")
    pytest.fail("\n" + text, pytrace=False)
