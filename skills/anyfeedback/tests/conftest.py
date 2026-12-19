import sys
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
def base(anyfeedback_home):
    import os
    import subprocess
    import time
    import urllib.request
    if os.environ.get("ANYFEEDBACK_BIN"):
        port = free_port()
        p = subprocess.Popen([os.environ["ANYFEEDBACK_BIN"], "serve", "--port", str(port)], env=dict(os.environ))
        url = f"http://127.0.0.1:{port}"
        for _ in range(100):
            try:
                urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url + "/api/health", timeout=1).read()
                break
            except OSError:
                time.sleep(0.05)
        yield url
        p.kill()
        p.wait()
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
