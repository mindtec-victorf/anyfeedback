import base64
import gzip
import json
import os
import platform
import re
import time
import traceback
import urllib.request
from collections.abc import Iterator
from pathlib import Path

import pytest
from playwright.sync_api import Browser, Frame, Page, sync_playwright

SCREENS, ARROWS, BUDGET, SWITCHES, QUIET = 56, 34, 165, 2, 25
SIZES = ((1440, 900), (390, 844))
ASSETS = "skills/anyfeedback/assets/"
CATEGORIES = ["-*", "devtools.timeline", "disabled-by-default-devtools.timeline", "toplevel", "cc", "gpu", "viz", "blink", "blink.user_timing", "v8", "base", "disabled-by-default-gpu.service"]
VARIANTS = ("atual", "a: sem WebGL", "c: fotos prontas antes", "b: sem focus e boxSides")
Span = dict[str, object]

PROBE = """<script>
window.PROVA = (() => {
  const calls = [], now = () => performance.now();
  let run = { id: location.pathname.split("/")[2], marks: {} };
  const watch = (on, names) => { for (const n of names) {
    const real = on[n];
    on[n] = function (...a) {
      const t = now(), src = a[a.length - 1];
      try { return real.apply(this, a); }
      finally { calls.push([n, t, now() - t, n === "texImage2D" ? (src && src.width ? src.width * src.height : (a[3] || 0) * (a[4] || 0)) : 0]); }
    };
  } };
  watch(WebGL2RenderingContext.prototype, ["texImage2D", "generateMipmap", "readPixels", "drawArrays", "getProgramParameter"]);
  watch(CanvasRenderingContext2D.prototype, ["drawImage", "getImageData"]);
  watch(window, ["createImageBitmap"]);
  return {
    begin: (id) => { run = { id, marks: { begin: now() } }; performance.mark("prova:begin"); },
    mark: (k) => { if (!(k in run.marks)) { run.marks[k] = now(); performance.mark("prova:" + k); } },
    has: (id, k) => run.id === id && k in run.marks,
    read: () => ({ ...run, calls }),
    forget: () => { calls.length = 0; },
  };
})();
</script>
"""

NO_WEBGL = """<script>
{ const real = HTMLCanvasElement.prototype.getContext; HTMLCanvasElement.prototype.getContext = function (kind, ...a) { return /webgl/.test(kind) ? null : real.call(this, kind, ...a); }; }
</script>
"""


def _swap(text: str, pairs: list[tuple[str, str]]) -> str:
    """Return `text` with each first item, which has to be there exactly once, replaced by the second, and every line ending as `\\n`."""
    text = text.replace("\r\n", "\n")
    for old, new in pairs:
        assert text.count(old) == 1, f"{text.count(old)} times in the page: {old}"
        text = text.replace(old, new)
    return text


def _probed(page: str, variant: str) -> str:
    """Return the HTML of the canvas with the marks of the measure, changed as `variant` says."""
    first = PROBE + (NO_WEBGL if variant.startswith("a:") else "")
    pairs = [
        ("<script>window.EARLY", first + "<script>window.EARLY"),
        ("if (!id || (id === ID && !again)) return;", "if (!id || (id === ID && !again)) return;\n    PROVA.begin(id);"),
        ("        if (!S) openStep(0.05);\n", '        if (!S) { openStep(0.05); PROVA.mark("fetch"); }\n'),
        ('box.classList.add("gone");', 'box.classList.add("gone");\n      PROVA.mark("gone");'),
    ]
    if variant.startswith("b:"):
        sides = "({ l: stage.offsetLeft, r: innerWidth - stage.offsetLeft - stage.offsetWidth })"
        pairs.append((f"const boxSides = () => {sides};", f"const boxSides = () => (boxSides.kept = boxSides.kept || {sides});"))
    return _swap(page, pairs)


def _shell(page: str, variant: str) -> str:
    """Return the HTML of the app, which gives no focus to the page it shows in the variant without it."""
    return _swap(page, [("    page.focus();\n", "")] if variant.startswith("b:") else [])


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


def _forget_pictures(home: Path) -> None:
    """Delete every picture the server keeps."""
    for p in (home / "shots").glob("*"):
        try:
            p.unlink()
        except OSError:
            pass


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


def _table(head: list[str], rows: list[list[str]]) -> str:
    """Return a Markdown table."""
    return "\n".join("| " + " | ".join(str(c).replace("|", "/") for c in x) + " |" for x in [head, ["---"] * len(head), *rows])


def _what(e: dict) -> str:
    """Return the name of trace event `e` with the function its arguments name, when they name one."""
    args = e.get("args") if isinstance(e.get("args"), dict) else {}
    data = args.get("data") if isinstance(args.get("data"), dict) else {}
    where = args.get("src_func") or data.get("functionName") or data.get("type") or ""
    return f"{e.get('name', '?')}" + (f" ({where})" if isinstance(where, str) and where else "")


def _spans(events: list[dict]) -> dict[tuple, list[Span]]:
    """Return the events of a trace that last, by process and thread, each with its name, start, end and time on the processor in ms, None when the
    trace does not tell it. An event that never ended lasts until the last one."""
    out, opened, last = {}, {}, max((e.get("ts", 0) + e.get("dur", 0) for e in events if e.get("ph") != "M"), default=0)
    add = lambda k, e, end, cpu: out.setdefault(k, []).append({"name": _what(e), "start": e["ts"] / 1000, "end": end / 1000, "cpu": None if cpu is None else cpu / 1000})
    for e in sorted((e for e in events if e.get("ph") in ("X", "B", "E") and "ts" in e), key=lambda e: e["ts"]):
        k = (e.get("pid"), e.get("tid"))
        if e["ph"] == "X":
            add(k, e, e["ts"] + e.get("dur", 0), e.get("tdur"))
        elif e["ph"] == "B":
            opened.setdefault(k, []).append(e)
        elif opened.get(k):
            b = opened[k].pop()
            add(k, b, e["ts"], e["tts"] - b["tts"] if "tts" in e and "tts" in b else None)
    for k, left in opened.items():
        for b in left:
            add(k, b, last, None)
    return out


def _within(spans: list[Span], t0: float, t1: float) -> list[Span]:
    """Return the spans that touch the time from `t0` to `t1`, cut to it, in order, the outer ones first; one that was cut has no processor time."""
    cut = [{**s, "start": max(s["start"], t0), "end": min(s["end"], t1), "cpu": s["cpu"] if s["start"] >= t0 and s["end"] <= t1 else None} for s in spans if s["end"] > t0 and s["start"] < t1]
    return sorted(cut, key=lambda s: (s["start"], -s["end"]))


def _outer(spans: list[Span]) -> list[Span]:
    """Return the spans, given in order, that are inside no other."""
    out = []
    for s in spans:
        if not out or s["start"] >= out[-1]["end"]:
            out.append(s)
    return out


def _own(spans: list[Span]) -> dict[str, float]:
    """Return the ms each name took by itself, without what ran inside it, for spans given in order."""
    out, stack = {}, []
    for s in spans:
        while stack and s["start"] >= stack[-1]["end"]:
            stack.pop()
        ms = s["end"] - s["start"]
        out[s["name"]] = out.get(s["name"], 0) + ms
        if stack:
            out[stack[-1]["name"]] -= min(ms, stack[-1]["end"] - s["start"])
        stack.append(s)
    return out


def _chain(spans: list[Span]) -> list[Span]:
    """Return the longest outer span, then the longest one straight inside it, and so on, at most 14."""
    out, rest = [], spans
    while rest and len(out) < 14:
        best = max(_outer(rest), key=lambda s: s["end"] - s["start"])
        out.append(best)
        at = next(i for i, s in enumerate(rest) if s is best)
        rest = [s for s in rest[at + 1:] if s["start"] >= best["start"] and s["end"] <= best["end"]]
    return out


def _say(s: Span, t0: float) -> str:
    """Return span `s` in words: its name, how long it took, its time on the processor and when it began after `t0`."""
    return f"{s['name']} {s['end'] - s['start']:.1f} (CPU {'?' if s['cpu'] is None else format(s['cpu'], '.1f')}, em +{s['start'] - t0:.0f})"


def _events(raw: bytes) -> list[dict]:
    """Return the events of the trace file `raw`, whether it is a list of them or an object that holds it."""
    data = json.loads(raw)
    return data["traceEvents"] if isinstance(data, dict) else data


def _analysis(events: list[dict]) -> str:
    """Return, for the time between the marks prova:begin and prova:fetch, or for the whole trace when one is missing, how busy each thread was, and
    for the main thread and the compositor of the page and the threads of the GPU: the longest events, the names that took the most by themselves and what the longest event was made of."""
    marks = {e["name"]: e for e in events if str(e.get("name", "")).startswith("prova:") and "ts" in e}
    spans, names, procs = _spans(events), {}, {}
    for e in events:
        if e.get("ph") == "M" and e.get("name") in ("thread_name", "process_name"):
            (names if e["name"] == "thread_name" else procs)[(e.get("pid"), e.get("tid")) if e["name"] == "thread_name" else e.get("pid")] = e["args"]["name"]
    out = [f"{len(events)} eventos no trace"]
    if "prova:begin" in marks and "prova:fetch" in marks:
        first, t0, t1 = marks["prova:begin"], marks["prova:begin"]["ts"] / 1000, marks["prova:fetch"]["ts"] / 1000
        main = (first["pid"], first["tid"])
    else:
        t0, t1 = min((s["start"] for x in spans.values() for s in x), default=0), max((s["end"] for x in spans.values() for s in x), default=0)
        main = max((k for k in spans if "RendererMain" in names.get(k, "")), key=lambda k: sum(s["end"] - s["start"] for s in _outer(_within(spans[k], t0, t1))), default=None)
        out.append(f"SEM AS MARCAS no trace (achei {sorted(marks)}): o trecho e o trace inteiro")
    cut = {k: x for k, x in ((k, _within(v, t0, t1)) for k, v in spans.items()) if x}
    title = lambda k: f"{procs.get(k[0], '?')} {k[0]} / {names.get(k, '?')} {k[1]}" + (" <- a pagina" if k == main else "")
    busy = {k: sum(s["end"] - s["start"] for s in _outer(x)) for k, x in cut.items()}
    rank = sorted(busy, key=lambda k: -busy[k])
    rows = [[title(k), f"{busy[k]:.0f}", f"{sum(s['cpu'] or 0 for s in _outer(cut[k])):.0f}"] for k in rank[:12]]
    out += [f"trecho de {t1 - t0:.0f} ms", _table(["thread", "ocupada, ms", "CPU medida, ms"], rows)]
    wanted = [k for k in rank if k == main or (main and k[0] == main[0] and names.get(k) == "Compositor") or re.search("Gpu|VizCompositor", names.get(k, ""))]
    for k in wanted[:6]:
        long = sorted(cut[k], key=lambda s: s["start"] - s["end"])[:14]
        own = sorted(_own(cut[k]).items(), key=lambda x: -x[1])[:10]
        out += [f"**{title(k)}**", "- mais longos: " + "; ".join(_say(s, t0) for s in long), "- tempo proprio: " + "; ".join(f"{n} {ms:.0f}" for n, ms in own),
                "- por dentro do mais longo: " + " > ".join(_say(s, t0) for s in _chain(cut[k]))]
    return "\n\n".join(out)


def _calls(calls: list[list], t0: float, t1: float) -> str:
    """Return how many times each watched function of the page was called from `t0` to `t1`, with the ms spent in them and the megapixels sent to textures."""
    all_of = {}
    for name, at, ms, px in calls:
        if t0 <= at < t1:
            n, spent, size = all_of.get(name, (0, 0.0, 0))
            all_of[name] = (n + 1, spent + ms, size + px)
    return ", ".join(f"{k} {n}x {ms:.0f} ms" + (f" {px / 1e6:.0f} Mpx" if px else "") for k, (n, ms, px) in sorted(all_of.items())) or "nenhuma"


def _get(base: str, path: str) -> tuple[str, dict[str, str]]:
    """Return the page the server gives at `path` and the headers a copy of it needs."""
    with urllib.request.urlopen(base + path, timeout=30) as r:
        return r.read().decode("utf-8"), {k: v for k, v in r.headers.items() if k.lower() in ("content-type", "content-security-policy")}


def _quiet(page: Page, waiting: set) -> str:
    """Wait until no picture was being taken for a second and a half, up to QUIET s, and return how it went."""
    start = calm = time.monotonic()
    while time.monotonic() - start < QUIET:
        page.wait_for_timeout(100)
        if waiting:
            calm = time.monotonic()
        elif time.monotonic() - calm > 1.5:
            return f"esperou {time.monotonic() - start:.0f} s"
    return f"desistiu apos {QUIET} s com {len(waiting)} fotos no caminho"


def _switches(browser: Browser, base: str, home: Path, ids: list[str], variant: str, late: float) -> Iterator[str]:
    """Open the first canvas in the app and go from the home page to the other and back, SWITCHES times in all, each inside a trace of the whole browser that
    ends when the canvas is asked for; give what each showed. The traces of the page as it is are kept with the files of the failures."""
    canvas, headers = _get(base, f"/c/{ids[0]}")
    canvas = _probed((Path(__file__).resolve().parents[3] / ASSETS / "canvas.html").read_text(encoding="utf-8"), variant)
    app, app_headers = _get(base, "/app")
    app = _shell(app, variant)
    waiting = set()
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.set_default_timeout(45000)
    page.on("request", lambda r: waiting.add(r) if "/api/shot" in r.url else None)
    for event in ("requestfinished", "requestfailed"):
        page.on(event, lambda r: waiting.discard(r))
    page.route(re.compile(r"^[^#?]+/c/[a-z0-9]+$"), lambda r: r.fulfill(status=200, headers=headers, body=canvas))
    page.route(re.compile(r"^[^#?]+/app(#.*)?$"), lambda r: r.fulfill(status=200, headers=app_headers, body=app))
    page.goto(f"{base}/app#/c/{ids[0]}")
    frame = _in_the_app(page)
    frame.wait_for_function("(id) => window.PROVA && PROVA.has(id, 'gone')", arg=ids[0], polling=100)
    page.unroute_all(behavior="ignoreErrors")
    webgl = frame.evaluate("() => document.getElementById('stage').classList.contains('gl-on')")
    for n in range(SWITCHES):
        if time.monotonic() > late:
            yield f"{variant}, troca {n + 1}: sem tempo"
            break
        to = ids[(n + 1) % 2]
        frame.wait_for_function("() => PROVA.read().marks.gone", polling=100)
        _work(page)
        frame.evaluate("() => PROVA.forget()")
        page.evaluate("() => show('/')")
        page.wait_for_timeout(1500)
        waited = _quiet(page, waiting) if variant.startswith("c:") else "nao esperou"
        _forget_pictures(home)
        shots = len(waiting)
        browser.start_tracing(categories=list(CATEGORIES))
        try:
            page.evaluate("(path) => show(path)", f"/c/{to}")
            _in_the_app(page).wait_for_function("(id) => PROVA.has(id, 'fetch')", arg=to, polling=100)
        finally:
            raw = browser.stop_tracing()
        frame = _in_the_app(page)
        r = frame.evaluate("() => PROVA.read()")
        m = r["marks"]
        frame.wait_for_function("(id) => PROVA.has(id, 'gone')", arg=to, polling=100)
        gone = frame.evaluate("() => PROVA.read().marks.gone")
        yield (f"### {variant}, troca {n + 1}: ordem>fetch {m['fetch'] - m['begin']:.0f} ms, ate sair {gone - m['begin']:.0f} ms\n\n"
                   f"WebGL no canvas: {webgl}. Fotos: {waited}; {shots} no caminho na hora da ordem.\n\n"
                   f"- chamadas atras do Inicio: {_calls(r['calls'], 0, m['begin'])}\n- chamadas de ordem a fetch: {_calls(r['calls'], m['begin'], m['fetch'])}")
        if variant == "atual":
            folder = Path(os.environ.get("FAILURES_OUT", "failures")) / "prova"
            folder.mkdir(parents=True, exist_ok=True)
            (folder / f"troca-{n + 1}.json.gz").write_bytes(gzip.compress(raw, 4))
        try:
            text = _analysis(_events(raw))
        except Exception:
            text = "a analise do trace falhou:\n\n```\n" + traceback.format_exc()[-1500:] + "\n```"
        yield text
    page.close()


def test_prova_abertura(base: str, anyfeedback_home: Path) -> None:
    """Trace what the browser does between the order to open another canvas from the home page of the app and the request for it, with the pictures to take, in
    the page of this checkout and in the ones changed to tell the causes apart, then fail with what each showed, also written to the summary as it comes."""
    start, parts = time.monotonic(), []

    def tell(text: str) -> None:
        """Keep `text` for the end and write it to the summary now."""
        parts.append(text)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
                f.write(text + "\n\n")

    a = _canvas(base, "a")
    ids = [a["id"], _canvas(base, "b", a["file_id"])["id"]]
    tell(f"## Do Inicio para outro canvas, fotos por tirar, CPU 1x: {platform.platform()}, {os.cpu_count()} CPUs")
    with sync_playwright() as p:
        for variant in VARIANTS:
            if time.monotonic() - start > BUDGET:
                tell(f"sem tempo para: {variant}")
                continue
            _forget_pictures(anyfeedback_home)
            browser = p.chromium.launch()
            try:
                for text in _switches(browser, base, anyfeedback_home, ids, variant, start + BUDGET):
                    tell(text)
            except Exception:
                tell(f"parou em {variant}:\n\n```\n{traceback.format_exc()[-1500:]}\n```")
            finally:
                browser.close()
    tell(f"Levou {time.monotonic() - start:.0f} s.")
    pytest.fail("\n" + "\n\n".join(parts), pytrace=False)
