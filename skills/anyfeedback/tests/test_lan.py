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
