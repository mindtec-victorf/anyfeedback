"""Keep what the open pages showed when a test failed: a picture, the DOM and the last clicks of every frame, one folder per test under FAILURES_OUT."""
import collections
import json
import os
import re
from collections.abc import Iterator
from pathlib import Path

import pytest

OUT = Path(os.environ.get("FAILURES_OUT", "failures"))
CONTEXTS = collections.deque(maxlen=20)
CLICKS = """(() => {
  const list = window.__clicks = [], name = (n) => n && n.tagName ? n.tagName.toLowerCase() + (n.id ? '#' + n.id : '') + (typeof n.className === 'string' && n.className ? '.' + n.className.trim().split(/\\s+/).join('.') : '') : String(n);
  const note = (row) => { list.push(row); if (list.length > 200) list.shift(); };
  addEventListener('animationstart', (e) => { if (e.target.matches && e.target.matches('.pin, .canvas-pin')) note({ at: Date.now(), shown: name(e.target) }); }, true);
  const cards = () => [...document.querySelectorAll('.thread')].map(name);
  for (const type of ['pointerdown', 'pointerup', 'pointercancel', 'click']) addEventListener(type, (e) => {
    note({ at: Date.now(), type, target: name(e.target), under: name(document.elementFromPoint(e.clientX, e.clientY)), x: e.clientX, y: e.clientY });
    if (type === 'click') for (const ms of [0, 100, 1000]) setTimeout(() => note({ at: Date.now(), after: ms, threads: cards() }), ms);
  }, true);
})();"""


def pytest_configure(config: pytest.Config) -> None:
    """Record the clicks of every page the tests open from here on, and when each pin first shows, in wall time, and remember its context."""
    from playwright.sync_api import Browser
    page, context = Browser.new_page, Browser.new_context

    def new_page(self, *args, **kwargs):
        p = page(self, *args, **kwargs)
        p.add_init_script(CLICKS)
        CONTEXTS.append(p.context)
        return p

    def new_context(self, *args, **kwargs):
        c = context(self, *args, **kwargs)
        c.add_init_script(CLICKS)
        CONTEXTS.append(c)
        return c

    Browser.new_page, Browser.new_context = new_page, new_context


@pytest.hookimpl(hookwrapper=True)
def pytest_runtest_makereport(item: pytest.Item, call: pytest.CallInfo) -> Iterator[None]:
    """Save every page still open when the body of a test fails, before its fixtures close them. The result of the test stays as it is."""
    report = (yield).get_result()
    if report.when != "call" or not report.failed:
        return
    base = OUT / re.sub(r"[^\w.-]+", "_", item.name)[:120]
    at = next(base / str(n) for n in range(1, 1000) if not (base / str(n)).exists())
    number = 0
    for context in list(CONTEXTS):
        try:
            pages = context.pages
        except Exception:
            continue
        for page in pages:
            number += 1
            at.mkdir(parents=True, exist_ok=True)
            for name, save in (("clicks.json", lambda f: f.write_text(json.dumps([{"frame": x.url, "clicks": x.evaluate("window.__clicks || []")} for x in page.frames], indent=1), encoding="utf-8")),
                               ("dom.html", lambda f: f.write_text(page.content(), encoding="utf-8")),
                               ("screen.png", lambda f: page.screenshot(path=str(f), timeout=10000))):
                try:
                    save(at / f"{number}-{name}")
                except Exception as e:
                    (at / f"{number}-{name}.txt").write_text(repr(e), encoding="utf-8")
