import os

from playwright.sync_api import Browser, BrowserContext


def _note(m):
    if m.text.startswith("UNSCROLL"):
        with open("unscroll.txt", "a", encoding="utf-8") as f:
            f.write(f"{os.environ.get('PYTEST_CURRENT_TEST')} | {m.text}\n")


def _wrap(cls):
    old = cls.new_page

    def new_page(self, **k):
        p = old(self, **k)
        p.on("console", _note)
        return p
    cls.new_page = new_page


_wrap(Browser)
_wrap(BrowserContext)
