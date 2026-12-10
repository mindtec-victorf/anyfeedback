import os
import json
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

CLI = Path(__file__).resolve().parents[1] / "scripts" / "anyfeedback.py"
CMD = [os.environ["ANYFEEDBACK_BIN"]] if os.environ.get("ANYFEEDBACK_BIN") else [sys.executable, str(CLI)]
ROWS = "".join(f'<p class="row">Line {i}</p>' for i in range(60))
FILES = {
    "/page.html": ("text/html", f'<!doctype html><html><head><link rel="stylesheet" href="/s.css"><script type="module" src="/app.js"></script></head>'
                                f'<body><div class="app"><aside id="side"></aside><main><input id="n">{ROWS}</main></div>'
                                f'<img src="img/i.png" alt="logo"></body></html>'),
    "/s.css": ("text/css", "@font-face { font-family: T; src: url(/f.woff2) format('woff2'), url(/f.ttf) format('truetype'); } body { margin: 0; font-family: T; }"
                           " .app { height: 100vh; display: flex; } main { overflow-y: auto; flex: 1; } .row { height: 30px; margin: 0; }"
                           " aside { width: 200px; background: url(img/i.png); }"),
    "/app.js": ("text/javascript", "document.getElementById('side').innerHTML = '<svg class=\"lucide\" width=\"16\" height=\"16\"><path d=\"M0 0h16\"/></svg> Menu';"
                                   " document.getElementById('n').value = 'abc';"),
    "/drop.html": ("text/html", '<!doctype html><body><button onclick="m.hidden = false">Open menu</button><ul id="m" hidden><li>Archive column</li></ul></body>'),
    "/f.woff2": ("font/woff2", "wOF2fake"),
    "/f.ttf": ("font/ttf", "TTFfake"),
    "/img/i.png": ("image/png", "\x89PNGfake"),
}


@pytest.fixture
def site():
    class H(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/login":
                self.send_response(200)
                self.send_header("Set-Cookie", "sess=ok; Path=/")
                self.send_header("Content-Length", "2")
                self.end_headers()
                self.wfile.write(b"ok")
                return
            if self.path == "/menu.html":
                logged = "sess=ok" in (self.headers.get("Cookie") or "")
                data = f'<!doctype html><body><nav>{"Real menu" if logged else ""}</nav></body>'.encode()
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)
                return
            ctype, body = FILES.get(self.path, ("text/plain", None))
            data = (body or "").encode("latin-1")
            self.send_response(200 if body is not None else 404)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *a):
            pass

    srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_address[1]}"
    srv.shutdown()


def test_snapshot_freezes_the_rendered_screen_into_one_file(site, tmp_path):
    out = tmp_path / "screen.html"
    r = subprocess.run([*CMD, "snapshot", "--url", f"{site}/page.html", "--out", str(out), "--width", "1100"],
                       capture_output=True, text=True, check=True)
    info = json.loads(r.stdout)
    html = out.read_text(encoding="utf-8")
    assert "<script" not in html.lower()
    assert 'class="lucide"' in html
    assert 'value="abc"' in html
    assert "@font-face" in html and "data:font/woff2;base64," in html and "data:font/ttf" not in html
    assert 'src="data:image/png;base64,' in html
    assert "url(data:image/png;base64," in html.replace('"', "").replace("'", "")
    assert info["height"] >= 60 * 30
    assert info["file"] == str(out)


def test_snapshot_opens_before_urls_in_the_same_session(site, tmp_path):
    out = tmp_path / "menu.html"
    subprocess.run([*CMD, "snapshot", "--url", f"{site}/menu.html", "--before", f"{site}/login", "--out", str(out)],
                   capture_output=True, text=True, check=True)
    assert "Real menu" in out.read_text(encoding="utf-8")


def test_snapshot_clicks_before_freezing_and_waits_for_the_state(site, tmp_path):
    out = tmp_path / "drop.html"
    subprocess.run([*CMD, "snapshot", "--url", f"{site}/drop.html", "--click", "Open menu", "--wait", "#m:not([hidden])", "--out", str(out)],
                   capture_output=True, text=True, check=True)
    html = out.read_text(encoding="utf-8")
    assert "Archive column" in html
    assert "hidden" not in html.split('id="m"')[1].split(">")[0]


def test_snapshot_into_a_flow_folder_shares_the_css(site, tmp_path):
    import shutil
    from snapshot import command
    if "--css-dir" not in subprocess.run([*command(), "--help"], capture_output=True, text=True, shell=False).stdout:
        pytest.skip("the installed AnySnap has no --css-dir")
    for name in ("a", "b"):
        subprocess.run([*CMD, "snapshot", "--url", f"{site}/page.html", "--out", str(tmp_path / "screens" / f"{name}.html"),
                        "--css-dir", str(tmp_path / "shared")], capture_output=True, text=True, check=True)
    css = list((tmp_path / "shared").glob("*.css"))
    assert len(css) == 1
    assert f'href="../shared/{css[0].name}"' in (tmp_path / "screens" / "a.html").read_text(encoding="utf-8")


def test_compare_counts_differing_pixels_and_draws_them_side_by_side(tmp_path):
    import shot
    a = bytes([255, 255, 255, 255]) * 4
    b = bytes([255, 255, 255, 255]) * 3 + bytes([0, 0, 0, 255])
    pa, pb = shot.png_write(2, 2, a), shot.png_write(2, 2, b)
    assert shot.png_read(pa) == (2, 2, bytearray(a))
    assert shot.compare(pa, pa, tmp_path / "same.png") == 0.0
    assert shot.compare(pa, pb, tmp_path / "sbs.png") == 0.25
    w, h, px = shot.png_read((tmp_path / "sbs.png").read_bytes())
    assert (w, h) == (4, 2) and px[(1 * 4 + 3) * 4:(1 * 4 + 3) * 4 + 4] == bytearray([127, 0, 0, 255])
    assert shot.compare(pa, shot.png_write(1, 2, bytes([255]) * 8), tmp_path / "x.png") == 0.5
