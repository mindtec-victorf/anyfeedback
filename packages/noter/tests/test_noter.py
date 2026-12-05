import functools
import http.server
import threading
from pathlib import Path
from typing import Iterator

import pytest
from playwright.sync_api import Page, expect, sync_playwright

ROOT = Path(__file__).resolve().parents[1]


@pytest.fixture(scope="module")
def base() -> Iterator[str]:
    """Serve the package folder on a free local port and yield its URL."""
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(ROOT))
    handler.log_message = lambda *a: None
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_address[1]}"
    srv.shutdown()


@pytest.fixture()
def page(base: str) -> Iterator[Page]:
    """Yield a Chromium page on the demo with Noter mounted."""
    with sync_playwright() as p:
        b = p.chromium.launch()
        pg = b.new_page()
        pg.goto(base + "/demo.html")
        pg.wait_for_function("window.Noter && window.Noter.current")
        yield pg
        b.close()


def comment_on(page: Page, selector: str, text: str) -> None:
    """Enter comment mode with C, click the element and send a comment with Ctrl+Enter."""
    page.keyboard.press("c")
    page.click(selector)
    page.locator("noter-overlay .card.new textarea").fill(text)
    page.keyboard.press("Control+Enter")


def test_on_change_reports_the_threads_and_unmount_leaves_the_page_clean(page):
    page.evaluate("""() => { window.Noter.current.unmount();
      window.seen = []; window.Noter.mount({ key: "t2", store: window.Noter.local(), onChange: (t) => window.seen.push(t.length) }); }""")
    page.wait_for_function("window.seen.length === 1")
    comment_on(page, "#pay button", "Bigger")
    page.wait_for_function("window.seen[window.seen.length - 1] === 1")
    page.evaluate("window.Noter.current.unmount()")
    assert page.locator("noter-overlay").count() == 0 and page.evaluate("window.Noter.current") is None
    page.keyboard.press("c")
    page.click("#pay button")
    assert page.locator("noter-overlay").count() == 0


def test_a_comment_pins_to_the_element_and_survives_a_reload(page):
    comment_on(page, "#pay button", "Make it green")
    expect(page.locator("noter-overlay .pin")).to_have_count(1)
    expect(page.locator("noter-overlay .card.thread .msg")).to_have_text("YouMake it green")
    page.reload()
    page.wait_for_function("window.Noter.current && window.Noter.current.threads().length === 1")
    box, btn = page.locator("noter-overlay .pin").bounding_box(), page.locator("#pay button").bounding_box()
    assert btn["x"] <= box["x"] <= btn["x"] + btn["width"]
    assert box["y"] + 26 == pytest.approx(btn["y"] + btn["height"] / 2, abs=2)


def test_the_pin_follows_its_element_when_the_page_changes(page):
    comment_on(page, "#pay button", "Bigger")
    before = page.locator("noter-overlay .pin").bounding_box()["y"]
    page.evaluate("document.getElementById('intro').style.height = '300px'")
    page.wait_for_function(f"document.querySelector('noter-overlay').shadowRoot.querySelector('.pin').getBoundingClientRect().y > {before + 200}")


def test_replies_and_resolve_hide_the_pin_until_shown(page):
    comment_on(page, "h1", "Rename")
    page.locator("noter-overlay .card.thread textarea").fill("Checkout, then?")
    page.locator("noter-overlay .card.thread button.go").click()
    expect(page.locator("noter-overlay .card.thread .msg")).to_have_count(2)
    page.locator("noter-overlay .card.thread button", has_text="Resolve").click()
    expect(page.locator("noter-overlay .pin")).to_have_count(0)
    page.locator("noter-overlay button.done").click()
    expect(page.locator("noter-overlay .pin.resolved")).to_have_count(1)
    assert page.evaluate("Noter.current.threads()[0].status") == "resolved"


def test_escape_leaves_comment_mode_and_typing_c_in_a_field_does_not_enter_it(page):
    page.click("#pay input")
    page.keyboard.type("c")
    expect(page.locator("noter-overlay button.mode")).to_have_attribute("aria-pressed", "false")
    page.locator("body").click(position={"x": 5, "y": 5})
    page.keyboard.press("c")
    expect(page.locator("noter-overlay button.mode")).to_have_attribute("aria-pressed", "true")
    page.keyboard.press("Escape")
    expect(page.locator("noter-overlay button.mode")).to_have_attribute("aria-pressed", "false")
