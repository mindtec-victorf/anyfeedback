import json
import os
import sys
import time
import urllib.request

sys.path.insert(0, "skills/anyfeedback/scripts")
from playwright.sync_api import sync_playwright

AF = [sys.executable, "skills/anyfeedback/scripts/anyfeedback.py"]
PAGE = '<body style="margin:0;font-family:sans-serif"><main data-rf="Test screen" style="padding:10px"><div class="filters" style="margin:30px;height:50px;background:#eee">Filters</div></main></body>'


def api(base: str, method: str, path: str, body: dict | None = None) -> dict:
    """Call the local AnyFeedback API without proxies and return the JSON answer."""
    req = urllib.request.Request(base + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers={"Content-Type": "application/json"})
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=10) as r:
        return json.loads(r.read())


def main() -> None:
    """Start a server, open a canvas, drag an area inside the artboard and print every bridge message and pointer event seen in the frame."""
    import subprocess
    os.environ["ANYFEEDBACK_HOME"] = os.path.join(os.environ.get("RUNNER_TEMP", "/tmp"), "diag-home")
    os.environ["ANYFEEDBACK_PORT"] = "4811"
    out = subprocess.run([*AF, "create-canvas", "--title", "T", "--chat", "d", "--label", "l"], capture_output=True, text=True)
    c = json.loads(out.stdout)["id"]
    base = "http://127.0.0.1:" + str(json.loads(open(os.path.join(os.environ["ANYFEEDBACK_HOME"], "server.json")).read())["port"])
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE})["id"]
    with sync_playwright() as p:
        b = p.chromium.launch()
        page = b.new_page(viewport={"width": 1600, "height": 900})
        page.goto(f"{base}/c/{c}")
        fr = page.frame_locator(f'iframe[data-artboard="{a}"]')
        fr.locator(".filters").wait_for()
        page.wait_for_timeout(2500)
        page.evaluate("window.__m = []; addEventListener('message', e => { if (e.data && e.data.anyfeedback) __m.push(JSON.stringify(e.data).slice(0, 160)); });")
        frame = page.frame(url=lambda u: "/a/" in u)
        frame.evaluate("window.__ev = []; ['pointerdown','mousedown','mousemove','mouseup','pointerup','click'].forEach(t => addEventListener(t, e => __ev.push(t + ' ' + e.clientX + ',' + e.clientY + ' b' + e.buttons), true));")
        page.keyboard.press("Alt+Shift+KeyC")
        page.wait_for_timeout(300)
        bb = fr.locator(".filters").bounding_box()
        print("box", bb, "picking", page.evaluate("document.body.classList.contains('picking')"))
        page.mouse.move(bb["x"] + 10, bb["y"] + 5)
        page.mouse.down()
        page.mouse.move(bb["x"] + bb["width"] * 0.5, bb["y"] + bb["height"] - 5, steps=6)
        page.mouse.up()
        page.wait_for_timeout(800)
        print("frame events", frame.evaluate("__ev")[:20])
        print("messages", page.evaluate("__m"))
        print("composer", page.locator(".composer").count())
        b.close()


if __name__ == "__main__":
    main()
