import json
import os
import signal
import subprocess
import sys
import time
import urllib.request
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))


@pytest.fixture(autouse=True)
def anyfeedback_home(tmp_path, monkeypatch):
    home = tmp_path / "home"
    monkeypatch.setenv("ANYFEEDBACK_HOME", str(home))
    return home


class Clock:
    def __init__(self, start=1_000_000.0):
        self.t = start

    def __call__(self):
        return self.t

    def advance(self, seconds):
        self.t += seconds


@pytest.fixture
def clock():
    return Clock()


def free_port():
    import socket
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


@pytest.fixture
def env(anyfeedback_home: Path, monkeypatch: pytest.MonkeyPatch) -> Iterator[dict[str, str]]:
    """Give the environment of the test with a free port for the server its commands start, and stop that server at the end."""
    port = free_port()
    monkeypatch.setenv("ANYFEEDBACK_PORT", str(port))
    yield dict(os.environ)
    sj = anyfeedback_home / "server.json"
    if sj.exists():
        try:
            os.kill(json.loads(sj.read_text())["pid"], signal.SIGTERM)
        except OSError:
            pass


@contextmanager
def rust_server(home, timeout=30.0, cmd=None):
    """Run the server of ANYFEEDBACK_BIN on a port the system picks, with its state in `home`, and kill it at the end. The
    address comes from the server.json the server writes. When the server ends or does not answer /api/health in time, the test
    fails with the reason and the output of the server.

    :param pathlib.Path home: state directory, created when missing
    :param float timeout: seconds to wait for the first answer
    :param list[str] | None cmd: command that starts another server in its place
    :returns Iterator[str]: base URL of the server
    """
    home.mkdir(parents=True, exist_ok=True)
    out = home / "serve.out"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with out.open("wb") as f:
        p = subprocess.Popen(cmd or [os.environ["ANYFEEDBACK_BIN"], "serve", "--port", "0"], env={**os.environ, "ANYFEEDBACK_HOME": str(home)},
                             stdout=f, stderr=subprocess.STDOUT)
    try:
        url, last, end = None, "no server.json", time.monotonic() + timeout
        while url is None:
            if p.poll() is not None:
                pytest.fail(f"the server ended with code {p.returncode}; its output:\n{out.read_text(errors='replace')}", pytrace=False)
            if time.monotonic() > end:
                pytest.fail(f"the server did not answer in {timeout:g} s ({last}); its output:\n{out.read_text(errors='replace')}", pytrace=False)
            try:
                at = f"http://127.0.0.1:{json.loads((home / 'server.json').read_text())['port']}"
                opener.open(at + "/api/health", timeout=1).read()
                url = at
            except (OSError, ValueError) as e:
                last = repr(e)
                time.sleep(0.05)
        yield url
    finally:
        p.kill()
        p.wait()


@pytest.fixture
def base(anyfeedback_home):
    if os.environ.get("ANYFEEDBACK_BIN"):
        with rust_server(anyfeedback_home) as url:
            yield url
        return
    import threading
    import server
    from store import Store, home
    srv = server.make_server(Store(home() / "anyfeedback.db"), free_port())
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_address[1]}"
    srv.shutdown()
    srv.server_close()


def open_canvas(page, url):
    from playwright.sync_api import expect
    page.goto(url)
    expect(page.locator("#loader")).to_be_hidden(timeout=20000)


def api(base, method, path, body=None):
    import json
    import urllib.request
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(base + path, data=data, method=method, headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=10) as r:
        return json.loads(r.read())


def until(read, ok=bool, timeout=5.0):
    """Read again until what the page sent has reached the server: the page shows a change before the server has it.

    :param Callable read: reads the value; an IndexError, a KeyError or a StopIteration means it is not there yet
    :param Callable ok: tells whether the value read is the one waited for, any true value unless given
    :param float timeout: seconds to go on reading
    :returns Any: the first value `ok` accepts, or the last one read when the time ends
    :raises IndexError, KeyError or StopIteration: the time ended and the value was never there
    """
    import time
    end = time.monotonic() + timeout
    while True:
        try:
            got = read()
            if ok(got) or time.monotonic() > end:
                return got
        except (IndexError, KeyError, StopIteration):
            if time.monotonic() > end:
                raise
        time.sleep(0.05)


def pan_by(page, dx, dy):
    """Pan the canvas with the wheel, as a person does, with the mouse on an empty point of it, and wait until the camera has moved that much.

    :param Page page: the canvas
    :param float dx: pixels to the right
    :param float dy: pixels down
    """
    def at():
        return page.evaluate("(() => { const m = new DOMMatrix(getComputedStyle(document.getElementById('world')).transform); return [m.e, m.f]; })()")

    spot = page.evaluate("""() => {
        const v = document.getElementById("stage").getBoundingClientRect();
        for (let y = v.top + 20; y < v.bottom; y += 20) for (let x = v.left + 20; x < v.right; x += 20) {
            const n = document.elementFromPoint(x, y);
            if (n && n.closest("#stage") && !n.closest(".ab, .ac-node, .shape, button")) return [x, y];
        }
        return null;
    }""")
    assert spot, "the canvas has no empty point in view"
    page.mouse.move(*spot)
    x, y = at()
    page.mouse.wheel(dx, dy)
    left = until(lambda: [b - a for a, b in zip((x - dx, y - dy), at())], lambda d: max(map(abs, d)) < 2)
    assert max(map(abs, left)) < 2, f"the wheel left the camera {left} px from where it was going"


def pan_to(page, a):
    """Pan the canvas until the middle of an artboard is in the middle of the window (see `pan_by`).

    :param Page page: the canvas
    :param str a: artboard id
    """
    size, b = page.viewport_size, page.locator(f'.ab[data-id="{a}"] .frame').bounding_box()
    pan_by(page, b["x"] + b["width"] / 2 - size["width"] / 2, b["y"] + b["height"] / 2 - size["height"] / 2)


def click_still(loc):
    """Click the middle of an element that pulses, once the view stopped moving it and drew it: its place stayed the same for
    400 ms and the mouse over it reaches it, not the artboard page behind it, which gets the mouse until the browser draws the element.
    An element of the canvas that the window or a side panel cuts is first brought 40 px inside (see `pan_by`).

    :param Locator loc: the element
    """
    cut = loc.evaluate("""(e) => {
        const stage = e.closest("#stage");
        if (!stage) return [0, 0];
        const v = stage.getBoundingClientRect(), r = e.getBoundingClientRect();
        const past = (a, b, from, to) => (a < from ? a - from - 40 : b > to ? b - to + 40 : 0);
        return [past(r.left, r.right, v.left, v.right), past(r.top, r.bottom, v.top, v.bottom)];
    }""")
    if any(cut):
        pan_by(loc.page, *cut)
    loc.evaluate("""(e) => new Promise((done) => {
        let at = "", since = 0;
        const look = (now) => {
            const r = e.getBoundingClientRect(), is = Math.round((r.left + r.right) / 4) + " " + Math.round((r.top + r.bottom) / 4);
            if (is !== at) { at = is; since = now; }
            if (now - since >= 400) done(); else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
    })""")
    until(lambda: loc.hover(force=True) or loc.evaluate("(e) => e.matches(':hover')"))
    loc.click(force=True)


def menu_still(menu):
    """Wait until an open menu ends its entrance: while it grows, its rows slide under a mouse that stands still, and leaving a row closes the submenu.

    :param Locator menu: the menu
    """
    menu.evaluate("(m) => Promise.all(m.getAnimations({ subtree: true }).filter((a) => a.effect.getComputedTiming().endTime !== Infinity).map((a) => a.finished.catch(() => 0))).then(() => 0)")


def live(page, a):
    from playwright.sync_api import expect
    page.locator(f'.ab[data-id="{a}"] .frame').wait_for()
    x, y = page.evaluate("""(id) => {
        const r = document.querySelector(`.ab[data-id="${id}"] .frame`).getBoundingClientRect();
        for (const fy of [0.5, 0.25, 0.1, 0.75]) for (const fx of [0.5, 0.25, 0.75, 0.1, 0.9]) {
            const x = Math.min(innerWidth - 2, Math.max(1, r.left + r.width * fx)), y = Math.min(innerHeight - 2, Math.max(1, r.top + r.height * fy));
            const hit = document.elementFromPoint(x, y);
            if (hit && hit.closest(".ab") && hit.closest(".ab").dataset.id === id) return [x, y];
        }
        return [r.left + r.width / 2, r.top + r.height / 2];
    }""", a)
    page.mouse.move(x, y + 1)
    page.mouse.move(x, y)
    page.wait_for_timeout(450)
    expect(page.locator(f'.ab[data-id="{a}"] .frame:not(.waiting) iframe[data-artboard="{a}"]:not(.next)')).to_have_count(1, timeout=8000)
