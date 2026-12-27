"""Replace the 3 s wait for the resolved pin by one of up to 30 s, and say when each step from the resolve to the pin happened."""
import json
import os
import time
from pathlib import Path

LOG = """(() => {
  const log = window.__log = [], note = (what, more) => log.push([Date.now(), what, more]);
  const Real = window.EventSource;
  window.EventSource = class extends Real {
    constructor(...a) {
      super(...a);
      note("stream asked", String(a[0]).slice(-30));
      super.addEventListener("open", () => note("stream open"));
      super.addEventListener("error", () => note("stream error", this.readyState));
      for (const t of ["artboard", "comment", "status", "link", "hello", "message"]) super.addEventListener(t, (e) => note("event " + t, String(e.data).slice(0, 160)));
    }
  };
  const get = window.fetch;
  window.fetch = async function (u, o) {
    const path = new URL(u && u.url || u, location.href).pathname, mine = /^\\/api\\/canvas\\/[^/]+$/.test(path), post = o && o.method === "POST" && /comment/.test(path);
    if (mine || post) note((mine ? "read" : "post") + " asked", path.slice(-40));
    try {
      const r = await get.apply(this, arguments);
      if (mine) r.clone().json().then((d) => note("read answered", (d.comments || []).map((c) => c.state)), () => {});
      if (post) note("post answered", r.status);
      return r;
    } catch (e) { if (mine || post) note("failed", String(e)); throw e; }
  };
  addEventListener("DOMContentLoaded", () => {
    let had = "";
    new MutationObserver(() => {
      const now = [...document.querySelectorAll(".pin")].map((p) => p.className).join("|");
      if (now !== had) { had = now; note("pins", now); }
    }).observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["class"] });
  });
})();"""
COUNT = [0]


def resolve(call):
    """Resolve the comment with `call` and return when it was asked and answered, in ms."""
    a = time.time() * 1000
    call()
    return a, time.time() * 1000


def arrives(page, pin, at):
    """Wait up to 30 s for the resolved pin, print the log since the resolve, and fail when it never came."""
    end = time.time() + 30
    while time.time() < end and pin.count() != 1:
        page.wait_for_timeout(20)
    COUNT[0] += 1
    log = page.evaluate("window.__log")
    first = lambda ok: next((round(t - at[1]) for t, w, m in log if t >= at[0] - 5 and ok(w, m)), None)
    out = {"pin": first(lambda w, m: w == "pins" and " ok" in m), "event": first(lambda w, m: w == "event comment"), "read": first(lambda w, m: w == "read answered" and "resolved" in m),
           "came": pin.count() == 1, "resolve took": round(at[1] - at[0]), "errors": sum(w == "stream error" for _, w, _ in log)}
    print("\nPIN", COUNT[0], json.dumps(out))
    if out["pin"] is None or out["pin"] > 1500 or not out["came"]:
        print("\nLOG", COUNT[0], json.dumps([[round(t - at[1]), w, m] for t, w, m in log if t > at[0] - 4000])[:6000])
        d = Path(os.environ["MIX_OUT"]) / f"pin-{COUNT[0]}"
        d.mkdir(parents=True, exist_ok=True)
        page.screenshot(path=str(d / "screen.png"))
        (d / "log.json").write_text(json.dumps({"at": at, "log": log}), encoding="utf-8")
    assert out["came"], "the resolved pin never came in 30 s"


def edit(path):
    """Put the long wait and the log in the test file at `path`."""
    s = Path(path).read_text(encoding="utf-8")
    i = s.index("def test_resolved_pins_stay_with_their_card_then_follow_the_switch_of_the_timeline(")
    j = s.index("\ndef ", i + 5)
    body = s[i:j]
    for a, b in (("    api(base, \"POST\", f\"/api/comments/{m['id']}/resolve\", {})\n", "    at = arrive.resolve(lambda: api(base, \"POST\", f\"/api/comments/{m['id']}/resolve\", {}))\n"),
                 ("    expect(pin).to_have_count(1, timeout=3000)\n", "    arrive.arrives(page, pin, at)\n"),
                 ("    page, base, c, a = setup\n", "    import arrive\n    page, base, c, a = setup\n")):
        assert body.count(a) == 1, a
        body = body.replace(a, b)
    Path(path).write_text(s[:i] + body + s[j:], encoding="utf-8")


def pytest_configure(config):
    """Log every page from its first script on."""
    from playwright.sync_api import Browser
    page = Browser.new_page

    def new_page(self, *a, **k):
        p = page(self, *a, **k)
        p.add_init_script(LOG)
        return p
    Browser.new_page = new_page


if __name__ == "__main__":
    import sys
    edit(sys.argv[1])
