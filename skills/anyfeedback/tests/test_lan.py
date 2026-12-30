import json
import os
import urllib.error
import urllib.request

import pytest

from conftest import api

pytestmark = pytest.mark.skipif(not os.environ.get("ANYFEEDBACK_BIN"), reason="the local network access is served by the Rust engine")


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a, **k):
        return None


def get(url, cookie=""):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect)
    req = urllib.request.Request(url, headers={"Cookie": cookie} if cookie else {})
    try:
        with opener.open(req, timeout=5) as r:
            return r.status, {k.lower(): v for k, v in r.headers.items()}, r.read()
    except urllib.error.HTTPError as e:
        return e.code, {k.lower(): v for k, v in e.headers.items()}, e.read()


def test_phone_opens_the_canvas_only_through_the_link_with_the_key(base, anyfeedback_home):
    assert api(base, "GET", "/api/lan?path=/")["on"] is False
    on = api(base, "POST", "/api/lan", {"on": True})
    assert on["on"] and on["qr"].startswith("<?xml")
    lan = f"http://127.0.0.1:{on['port']}"
    key = on["url"].split("k=")[1]
    assert get(lan + "/api/files")[0] == 403
    code, headers, _ = get(lan + "/c/x?k=" + key + "&y=1")
    assert code == 302 and headers["location"] == "/c/x?y=1" and f"afk={key}" in headers["set-cookie"]
    assert get(lan + "/api/files")[0] == 200
    assert get(lan + "/api/lan")[0] == 403
    info = api(base, "GET", "/api/lan?path=/c/abc")
    assert info["url"].endswith(f":{on['port']}/c/abc?k={key}")
    assert json.loads((anyfeedback_home / "lan.json").read_text())["on"] is True
    assert api(base, "POST", "/api/lan", {"on": False})["on"] is False
    with pytest.raises(OSError):
        urllib.request.build_opener(urllib.request.ProxyHandler({})).open(lan + "/api/files", timeout=2)


def test_the_phone_comments_but_never_publishes_deletes_or_speaks_as_the_agent(base):
    on = api(base, "POST", "/api/lan", {"on": True})
    lan, key = f"http://127.0.0.1:{on['port']}", on["url"].split("k=")[1]
    c = api(base, "POST", "/api/canvas", {"title": "Orders", "chat_id": "chat-lan"})
    get(f"{lan}/?k={key}")

    def post(path, body, at=lan, **headers):
        req = urllib.request.Request(at + path, data=json.dumps(body).encode(), headers={"Content-Type": "application/json", **headers})
        try:
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=5) as r:
                return r.status, json.loads(r.read())
        except urllib.error.HTTPError as e:
            return e.code, None

    code, mine = post(f"/api/canvas/{c['id']}/comments", {"text": "bigger", "author": "agent", "anchor": {"kind": "canvas"}, "meta": {"via": "agent"}})
    assert code == 200 and mine["author"] == "" and mine["meta"] == {}
    assert post(f"/api/comments/{mine['id']}/answer", {"text": "and red", "author": "Ana"})[0] == 200
    for path, body in ((f"/api/canvas/{c['id']}/artboards", {"label": "x", "html": "x", "base": "C:/"}), (f"/api/comments/{mine['id']}/delete", {}), (f"/api/comments/{mine['id']}/reply", {"text": "done"}),
                       (f"/api/files/{c['file_id']}/purge", {}), ("/api/files/import", {"data": ""}), ("/api/config", {"lang": "en"}), ("/api/lan", {"on": False})):
        assert post(path, body)[0] == 403, path
    assert get(f"{lan}/api/files/{c['file_id']}/download")[0] == 403 and get(f"{lan}/api/inbox?chat=chat-lan")[0] == 403
    assert post("/api/lan", {"on": False}, at=base, Origin="https://site.example")[0] == 403
    assert api(base, "GET", "/api/lan?path=/")["on"] is True
    api(base, "POST", "/api/lan", {"on": False})


def _local_site():
    import http.server
    import threading

    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = {"/style.css": b"body{color:rgb(1,2,3)} .x{background:url(/img.png)}", "/img.png": b"PNG"}.get(self.path)
            self.send_response(200 if body else 404)
            self.send_header("Content-Type", "text/css" if self.path.endswith(".css") else "image/png")
            self.end_headers()
            self.wfile.write(body or b"")

        def log_message(self, *a):
            pass

    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def test_phone_gets_the_styles_a_screen_loads_from_localhost(base, tmp_path):
    site = _local_site()
    port = site.server_address[1]
    try:
        on = api(base, "POST", "/api/lan", {"on": True})
        lan = f"http://127.0.0.1:{on['port']}"
        key = on["url"].split("k=")[1]
        html = f'<link rel="stylesheet" href="http://localhost:{port}/style.css"><img src="http://127.0.0.1:{port}/img.png"><p>Hi</p>'
        (tmp_path / "s.html").write_text(html, encoding="utf-8")
        (tmp_path / "flow.json").write_text(json.dumps({"version": 1, "screens": [{"id": "s", "label": "S", "file": "s.html"}], "edges": []}), encoding="utf-8")
        (tmp_path / "shared" / "assets").mkdir(parents=True)
        (tmp_path / "shared" / "assets" / "f.otf").write_bytes(b"OTTO")
        c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "x"})["id"]
        assert get(f"{lan}/lh/{port}/style.css")[0] == 403
        get(f"{lan}/?k={key}")
        assert get(f"{lan}/f/{c}/shared/assets/f.otf")[1]["access-control-allow-origin"] == "*"
        assert get(f"{lan}/lh/{port}/style.css")[0] == 403
        page = get(f"{lan}/f/{c}/s.html")[2].decode()
        assert f'href="/lh/{port}/style.css"' in page and f'src="/lh/{port}/img.png"' in page
        code, headers, css = get(f"{lan}/lh/{port}/style.css")
        assert code == 200 and headers["content-type"].startswith("text/css")
        assert css.decode() == f"body{{color:rgb(1,2,3)}} .x{{background:url(/lh/{port}/img.png)}}"
        assert get(f"{lan}/lh/{port}/img.png")[2] == b"PNG"
        assert f"localhost:{port}" in urllib.request.urlopen(f"{base}/f/{c}/s.html").read().decode()
        a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": html})["src"]
        frozen = get(f"{lan}{a}")[2].decode()
        assert "<style data-frozen>body{color:rgb(1,2,3)}" in frozen and f":{port}/" not in frozen
    finally:
        site.shutdown()
