import base64
import json
import os
import platform
import re
import statistics
import subprocess
import time
import urllib.request
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from pathlib import Path

import pytest
from playwright.sync_api import Browser, CDPSession, Error as PlaywrightError, Frame, Page, sync_playwright

SCREENS, ARROWS, BUDGET, SWITCHES = 56, 34, 840, 3
SIZES = ((1440, 900), (390, 844))
CASES = [(False, 1), (True, 1), (False, 4), (True, 4)]
ASSETS = "skills/anyfeedback/assets/"
SCRIPTS = ("anycanvas.js", "motion.js", "waves.js")

PROBE = """<script>
window.PROVA = (() => {
  const runs = [], longs = [], slow = [], now = () => performance.now();
  let run = null, inside = false;
  performance.setResourceTimingBufferSize(5000);
  new PerformanceObserver((list) => { for (const e of list.getEntries()) longs.push([e.startTime, e.duration]); }).observe({ type: "longtask", buffered: true });
  if (PerformanceObserver.supportedEntryTypes.includes("long-animation-frame")) new PerformanceObserver((list) => {
    for (const e of list.getEntries()) slow.push({ at: e.startTime, ms: e.duration, render: e.renderStart, layout: e.styleAndLayoutStart,
      scripts: e.scripts.map((s) => ({ what: s.invoker, fn: s.sourceFunctionName, url: s.sourceURL.split("/").pop(), ms: s.duration, layout: s.forcedStyleAndLayoutDuration })) });
  }).observe({ type: "long-animation-frame", buffered: true });
  const P = {
    photos: () => [0, 0],
    begin: (id) => { run = { id, begin: now(), waves: document.querySelectorAll(".wave").length, marks: {}, parts: {}, renders: [], seen: null }; runs.push(run); },
    mark: (k) => { if (run && !(k in run.marks)) run.marks[k] = now(); },
    part: (k, fn) => {
      if (!inside) return fn();
      const t = now();
      try { return fn(); } finally { run.parts[k] = (run.parts[k] || 0) + now() - t; }
    },
    first: (is, fn) => {
      if (!is) return fn();
      P.mark("render0");
      inside = true;
      try { fn(); } finally { inside = false; }
      P.mark("render1");
    },
    rendered: (t) => { if (run && run.marks.render1) run.renders.push([t, now() - t]); },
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
    done: (limit, id) => !!run && run.id === id && !!run.marks.frame && (!!run.marks.photos || now() - run.marks.gone > limit),
    read: () => {
      const all = performance.getEntriesByType("resource"), end = run.marks.photos || now(), over = (t, d) => t + d > run.begin && t < end;
      const f = all.find((e) => new URL(e.name).pathname === "/api/canvas/" + run.id && e.startTime >= run.begin - 1), font = all.find((e) => e.name.includes("fonts.googleapis.com"));
      return { ...run, end, longs: longs.filter(([t, d]) => over(t, d)), slow: slow.filter((e) => over(e.at, e.ms)), font: runs.length === 1 && font ? font.responseEnd - font.startTime : null,
        fetch: f && { start: f.startTime, sent: f.requestStart, end: f.responseEnd } };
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


def _probed(page: str) -> str:
    """Return the HTML of the canvas, of before or of now, with the marks of the measure."""
    page = _swap(page, [
        ("<script>window.EARLY", PROBE + "<script>window.EARLY"),
        ("if (!id || (id === ID && !again)) return;", "if (!id || (id === ID && !again)) return;\n    PROVA.begin(id);"),
        ('    refresh();\n    fetchAgents();\n  };\n  addEventListener("message"', '    refresh();\n    fetchAgents();\n    PROVA.mark("went");\n  };\n  addEventListener("message"'),
        ("data.releases = data.releases || [];", 'data.releases = data.releases || [];\n        if (!S) PROVA.mark("parsed");'),
        ("diffLog(); render();", "diffLog(); PROVA.first(!prev, render);"),
        ("drawArtboard(n.a, sec)) });", 'PROVA.part("drawArtboard", () => drawArtboard(n.a, sec))) });'),
        ('box.classList.add("gone");', 'box.classList.add("gone");\n      PROVA.left();'),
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
        ("const pos = layout();", 'const probe = window.PROVA ? window.PROVA.part : (k, fn) => fn(), pos = probe("layout", layout);'),
        ("      drawGroups();\n      drawEdges();\n      const key", '      probe("drawGroups", drawGroups);\n      probe("drawEdges", drawEdges);\n      const key'),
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


def _texts(root: Path, before: bool) -> dict[str, str]:
    """Return the page of the canvas and the scripts it shares its motion with, by name, as they are in the main branch, or in this checkout."""
    def read(name: str) -> str:
        """Return the text of asset `name`."""
        if not before:
            return (root / ASSETS / name).read_text(encoding="utf-8")
        return subprocess.run(["git", "show", f"FETCH_HEAD:{ASSETS}{name}"], cwd=root, check=True, capture_output=True, timeout=60).stdout.decode()

    if before:
        subprocess.run(["git", "fetch", "--depth", "1", "origin", "main"], cwd=root, check=True, capture_output=True, timeout=120)
    out = {name: read(name) for name in SCRIPTS}
    out["anycanvas.js"] = _probed_library(out["anycanvas.js"])
    out["canvas.html"] = _probed(read("canvas.html"))
    return out


@contextmanager
def _measured_page(browser: Browser, texts: dict[str, str], headers: dict[str, str], cpu: int) -> Iterator[tuple[Page, CDPSession]]:
    """Give a page of its own, and its DevTools session, where the first canvas loads from `texts` and the processor is `cpu` times slower."""
    context = browser.new_context(viewport={"width": 1600, "height": 900})
    page = context.new_page()
    page.set_default_timeout(45000)
    page.route(re.compile(r"^[^#?]+/c/[a-z0-9]+$"), lambda r: r.fulfill(status=200, headers=headers, body=texts["canvas.html"]))
    for name in SCRIPTS:
        page.route(f"**/{name}", lambda r, _, body=texts[name]: r.fulfill(status=200, content_type="text/javascript; charset=utf-8", body=body))
    tools = context.new_cdp_session(page)
    tools.send("Emulation.setCPUThrottlingRate", {"rate": cpu})
    try:
        yield page, tools
    finally:
        context.close()


def _result(at: Page | Frame, cpu: int, to: str) -> dict:
    """Wait until canvas `to` opened and its pictures in view show, or some seconds more, and return what was measured."""
    at.wait_for_function("([limit, id]) => window.PROVA && PROVA.done(limit, id)", arg=[4000 + 1000 * cpu, to], polling=100)
    at.wait_for_timeout(200)
    return at.evaluate("() => PROVA.read()")


def _work(page: Page) -> None:
    """Move the canvas around for about a second and a half, as a person looking at its screens."""
    page.mouse.move(800, 450)
    for dy in (300, 300, -200, 300, 300):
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


def _costly(profile: dict, ms: float) -> str:
    """Return the ten functions that took the most time by themselves in the first `ms` of a DevTools profile."""
    names, spent, at = {n["id"]: n["callFrame"] for n in profile["nodes"]}, {}, 0.0
    for node, delta in zip(profile["samples"], profile["timeDeltas"]):
        at += delta / 1000
        if at > ms:
            break
        c = names[node]
        key = (c["functionName"] or "(sem nome)") + (f" {c['url'].split('/')[-1]}:{c['lineNumber'] + 1}" if c["url"] else "")
        spent[key] = spent.get(key, 0) + delta / 1000
    return "; ".join(f"{k} {v:.0f}" for k, v in sorted(spent.items(), key=lambda x: -x[1])[:10])


def _openings(page: Page, tools: CDPSession, base: str, ids: list[str], cpu: int, app: bool, forget: Callable[[], None]) -> Iterator[tuple[str, dict]]:
    """Open the first canvas and go SWITCHES times to each of the others and back, by the left menu, or by the home page in the app, where
    each change is also profiled; give the name and the measure of each opening. `forget` runs before every change."""
    if app:
        page.goto(f"{base}/app#/c/{ids[0]}")
        yield "app: 1a abertura", _result(_in_the_app(page), cpu, ids[0])
        page.unroute_all(behavior="ignoreErrors")
        tools.send("Profiler.enable")
        tools.send("Profiler.setSamplingInterval", {"interval": 1000})
        for n in range(SWITCHES):
            _work(page)
            page.evaluate("() => show('/')")
            page.wait_for_timeout(1500)
            forget()
            tools.send("Profiler.start")
            page.evaluate("(path) => show(path)", f"/c/{ids[(n + 1) % 2]}")
            r = _result(_in_the_app(page), cpu, ids[(n + 1) % 2])
            r["profile"] = tools.send("Profiler.stop")["profile"]
            yield "app: Inicio para outro", r
        return
    page.goto(f"{base}/c/{ids[0]}")
    yield "1a abertura", _result(page, cpu, ids[0])
    page.unroute_all(behavior="ignoreErrors")
    page.locator("#t-nav").click()
    page.locator(f'.nav a[data-id="{ids[1]}"]').wait_for()
    for _ in range(SWITCHES):
        for name, to in (("menu: A para B", ids[1]), ("menu: B para A", ids[0])):
            _work(page)
            forget()
            page.locator(f'.nav a[data-id="{to}"]').evaluate("(n) => n.click()")
            yield name, _result(page, cpu, to)


def _values(r: dict) -> dict[str, float | None]:
    """Return the ms of each phase of the opening measured in `r`, by the name of its column, None for what was not seen."""
    m, f, p, t0 = r["marks"], r["fetch"] or {}, r["parts"], r["begin"]
    gap = lambda end, start: None if end is None or start is None else end - start
    return {"TOTAL ate sair": gap(m["gone"], t0), "go()": gap(m.get("went"), t0), "ordem>fetch": gap(f.get("start"), t0), "fila": gap(f.get("sent"), f.get("start")), "resposta": gap(f.get("end"), f.get("sent")),
            "resposta>lida": gap(m.get("parsed"), f.get("end")), "lida>render": gap(m.get("render0"), m.get("parsed")), "render()": gap(m.get("render1"), m.get("render0")),
            "drawBoards": p.get("drawBoards"), "drawEdges": p.get("drawEdges"), "drawArtboard": p.get("drawArtboard"), "render>sair": gap(m["gone"], m.get("render1")),
            "maior bloqueio ate sair": max((d for t, d in r["longs"] if t < m["gone"]), default=0), "maior depois": max((d for t, d in r["longs"] if t >= m["gone"]), default=0),
            "sair>fotos": gap(m.get("photos"), m["gone"]), "ondas ao trocar": r["waves"], "CSS da fonte": r["font"]}


def _both(all_values: list[dict[str, float | None]], key: str) -> str:
    """Return the median and the worst of phase `key`, a dash when it was never seen, and how many times it was missing."""
    seen = [v[key] for v in all_values if v[key] is not None]
    return "-" if not seen else f"{statistics.median(seen):.0f} / {max(seen):.0f}" + (f" (faltou {len(all_values) - len(seen)})" if len(seen) < len(all_values) else "")


def _slowest(r: dict) -> str:
    """Return the longest animation frame before the loading screen left: when its scripts and its drawing began, and its scripts, the longest first."""
    e = max((x for x in r["slow"] if x["at"] < r["marks"]["gone"]), key=lambda x: x["ms"], default=None)
    if not e:
        return "-"
    scripts = sorted(e["scripts"], key=lambda s: -s["ms"])[:4]
    drawing = f"desenho comeca em {e['render'] - e['at']:.0f}, layout em {e['layout'] - e['at']:.0f}" if e["render"] else "sem desenho"
    return f"{e['ms']:.0f} ms, comeca {e['at'] - r['begin']:.0f} apos a ordem, {drawing}; " + "; ".join(f"{s['what']} {s['fn']} {s['url']}: {s['ms']:.0f}, layout forcado {s['layout']:.0f}" for s in scripts)


def _table(head: list[str], rows: list[list[str]]) -> str:
    """Return a Markdown table."""
    return "\n".join("| " + " | ".join(str(c).replace("|", "/") for c in x) + " |" for x in [head, ["---"] * len(head), *rows])


def test_prova_abertura(base: str, anyfeedback_home: Path) -> None:
    """Measure each phase of the opening of a canvas of 56 screens with the page of the main branch and with the one of this checkout, with the
    pictures kept or to take and the processor at full speed or four times slower, then fail with the medians, also written to the summary."""
    start, found, details, notes, root = time.monotonic(), {}, [], [], Path(__file__).resolve().parents[3]
    versions = {"ANTES": _texts(root, True), "DEPOIS": _texts(root, False)}
    a = _canvas(base, "a")
    b = _canvas(base, "b", a["file_id"])
    ids = [a["id"], b["id"]]
    with urllib.request.urlopen(f"{base}/c/{a['id']}", timeout=30) as r:
        headers = {k: v for k, v in r.headers.items() if k.lower() in ("content-type", "content-security-policy")}
    gpu = None
    with sync_playwright() as p:
        browser = p.chromium.launch()
        pictures = _pictures(browser, base, a)
        try:
            _ask(base, f"/api/shot?src={a['artboards'][0]['src']}&r=0&w=500&h=500&s=0.5")
        except OSError as e:
            notes.append(f"o servidor nao tira fotos aqui: {e}")
        for kept, cpu in CASES:
            case = f"fotos {'em cache' if kept else 'por tirar'}, CPU {cpu}x"
            for app in (True, False):
                for version, texts in versions.items():
                    if time.monotonic() - start > BUDGET:
                        notes.append(f"sem tempo para: {version}, {case}{', app' if app else ''}")
                        continue
                    _set_pictures(base, anyfeedback_home, [a, b], pictures if kept else None)
                    forget = (lambda: None) if kept else (lambda: _set_pictures(base, anyfeedback_home, [a, b], None))
                    try:
                        with _measured_page(browser, texts, headers, cpu) as (page, tools):
                            for name, r in _openings(page, tools, base, ids, cpu, app, forget):
                                gpu = gpu or (page.evaluate(GPU) if not app else None)
                                found.setdefault((case, name), {}).setdefault(version, []).append(_values(r))
                                if "profile" in r:
                                    sent, gone = (r["fetch"] or {}).get("start", r["begin"]) - r["begin"], r["marks"]["gone"] - r["begin"]
                                    until = sent if sent > 300 else gone
                                    details.append([case, version, f"{gone:.0f}", f"{sent:.0f}", str(r["waves"]), _slowest(r), f"ate {until:.0f} ms: {_costly(r['profile'], until)}"])
                        for _ in range(0 if app else 2):
                            with _measured_page(browser, texts, headers, cpu) as (page, tools):
                                page.goto(f"{base}/c/{ids[0]}")
                                found.setdefault((case, "1a abertura"), {}).setdefault(version, []).append(_values(_result(page, cpu, ids[0])))
                    except PlaywrightError as e:
                        notes.append(f"parou em {version}, {case}{', app' if app else ''}: {str(e).splitlines()[0]}")
        chromium = browser.version
        browser.close()
    keys = list(next(iter(next(iter(found.values())).values()))[0]) if found else []
    rows = [[case, name, version, str(len(v)), *(_both(v, k) for k in keys)] for (case, name), by in found.items() for version, v in by.items()]
    each = [[case, name, version, ", ".join(f"{x['TOTAL ate sair']:.0f}" for x in v), ", ".join("-" if x["ordem>fetch"] is None else f"{x['ordem>fetch']:.0f}" for x in v)] for (case, name), by in found.items() for version, v in by.items()]
    text = "\n\n".join([
        f"## Abertura de um canvas de {SCREENS} pranchetas e {ARROWS} setas: mediana / pior, em ms",
        f"{platform.platform()}, {os.cpu_count()} CPUs, Chromium {chromium}, WebGL no canvas: {gpu and gpu['on']}, desenhado por {gpu and gpu['who']}. Levou {time.monotonic() - start:.0f} s.",
        _table(["caso", "abertura", "versao", "vezes", *keys], rows),
        "### Cada abertura, na ordem", _table(["caso", "abertura", "versao", "TOTAL ate sair", "ordem>fetch"], each),
        "### Do Inicio para outro canvas: o quadro mais longo e as funcoes mais caras (com o Profiler ligado)", _table(["caso", "versao", "TOTAL", "ordem>fetch", "ondas ao trocar", "quadro mais longo", "tempo proprio"], details), *notes])
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write(text + "\n\n")
    pytest.fail("\n" + text, pytrace=False)
