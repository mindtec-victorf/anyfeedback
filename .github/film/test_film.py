import base64
import json
import os
import shutil
import time
from pathlib import Path

import pytest
from holes import holes

import test_flow
from test_canvas_e2e import browser
from test_flow import flow_dir

OUT = Path(os.environ["FILM_OUT"])
RECTS = """() => Object.fromEntries([...document.querySelectorAll('.ab[data-id]')].map((n) => { const r = n.querySelector('.frame').getBoundingClientRect(); return [n.dataset.id, [r.left, r.top, r.right, r.bottom]]; }))"""


@pytest.mark.parametrize("n", range(int(os.environ.get("FILM_RUNS", "20"))))
def test_film(browser, base, flow_dir, n):
    film, held = [], {}

    class Filmed:
        def new_page(self, **k):
            p = held["page"] = browser.new_page(**k)
            cdp = p.context.new_cdp_session(p)

            def shot(e):
                film.append((e["metadata"].get("timestamp"), e["data"]))
                cdp.send("Page.screencastFrameAck", {"sessionId": e["sessionId"]})
            cdp.on("Page.screencastFrame", shot)
            cdp.send("Page.startScreencast", {"format": "png", "maxWidth": 800, "maxHeight": 450})
            return p
    page = test_flow._open_cascade(Filmed(), base, flow_dir)[0]
    page.wait_for_function("!document.querySelector('.ab .sk')", timeout=20000)
    page.wait_for_timeout(600)
    rects = page.evaluate(RECTS)
    rects = {k: v for k, v in rects.items() if k not in ("s8", "s14")}
    page.close()
    at = OUT / f"{n:02}"
    at.mkdir(parents=True)
    hits, opening = [], 0
    for i, (t, d) in enumerate(film):
        f = at / f"{i:03}.png"
        f.write_bytes(base64.b64decode(d))
        h = holes(f, rects)
        if h:
            hits.append({"frame": i, "ms": round((t - film[0][0]) * 1000), "in": h})
    print("\nFILM", json.dumps({"n": n, "frames": len(film), "bad": len(hits), "hits": hits}))
    if n and not hits:
        shutil.rmtree(at)
