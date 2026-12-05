import json
from pathlib import Path
from typing import Iterator

import pytest
from playwright.sync_api import Page, expect, sync_playwright

EXT = Path(__file__).resolve().parents[1]
STUB = """
window.chrome = { storage: { local: {
  get: async (k) => { const v = localStorage.getItem('store:' + k); return v ? { [k]: JSON.parse(v) } : {}; },
  set: async (o) => { for (const [k, v] of Object.entries(o)) localStorage.setItem('store:' + k, JSON.stringify(v)); },
} } };
"""
PAGE = "<html><head><title>Shop</title></head><body><h1>Shop</h1><div id='pay'><button>Pay now</button></div></body></html>"
HAS_NOTES = "(document.querySelector('anyfeedback-layer').dataset.notes || '[]') !== '[]'"


@pytest.fixture()
def page() -> Iterator[Page]:
    """Yield a Chromium page of a fake shop at http://shop.test/cart, with chrome.storage.local kept in localStorage."""
    with sync_playwright() as p:
        b = p.chromium.launch()
        ctx = b.new_context()
        ctx.add_init_script(STUB)
        ctx.route("http://shop.test/**", lambda r: r.fulfill(body=PAGE, content_type="text/html"))
        pg = ctx.new_page()
        pg.goto("http://shop.test/cart?x=1")
        yield pg
        b.close()


def open_layer(page: Page) -> None:
    """Inject lib.js, noter.js and content.js into `page` in that order, as the toolbar button does; a second call closes the layer.
    noter.js goes in with data-manual, since an injected content script has no document.currentScript to mount from."""
    for f in ("lib.js", "noter.js", "content.js"):
        page.evaluate("""([src, manual]) => { const s = document.createElement('script');
          if (manual) s.setAttribute('data-manual', ''); s.textContent = src; document.head.append(s); s.remove(); }""",
                      [(EXT / f).read_text(encoding="utf-8"), f == "noter.js"])


def test_a_comment_reaches_the_prompt_and_stays_after_closing(page: Page) -> None:
    open_layer(page)
    page.click("#pay button")
    page.locator("noter-overlay .card.new textarea").fill("Make it green")
    page.keyboard.press("Control+Enter")
    layer = page.locator("anyfeedback-layer")
    page.wait_for_function(HAS_NOTES)
    notes = json.loads(layer.get_attribute("data-notes"))
    assert notes == [{"selector": notes[0]["selector"], "quote": "Pay now", "text": "Make it green"}]
    prompt = layer.get_attribute("data-prompt")
    assert "Make it green" in prompt and "http://shop.test/cart" in prompt and "x=1" not in prompt
    open_layer(page)
    assert page.locator("anyfeedback-layer").count() == 0 and page.locator("noter-overlay").count() == 0
    open_layer(page)
    page.wait_for_function(HAS_NOTES)


def test_comments_saved_by_the_old_version_open_as_threads(page: Page) -> None:
    page.evaluate("""localStorage.setItem('store:anynote:http://shop.test/cart',
      JSON.stringify([{ selector: '#pay > button', quote: 'Pay now', text: 'Old note', fx: 0.5, fy: 0.5 }]))""")
    open_layer(page)
    page.wait_for_function(HAS_NOTES)
    assert json.loads(page.locator("anyfeedback-layer").get_attribute("data-notes"))[0]["text"] == "Old note"
    expect(page.locator("noter-overlay .pin")).to_have_count(1)
