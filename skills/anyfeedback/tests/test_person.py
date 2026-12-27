import json

import pytest
from playwright.sync_api import expect

from conftest import api, open_canvas, pan_by
from test_backend import backend_flow
from test_canvas_e2e import browser

RECT = "(q) => { const n = document.querySelector(q); if (!n) return null; const r = n.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom].map(Math.round); }"


@pytest.mark.parametrize("how", ["mouse on the visible edge", "for you card", "key N", "tab and enter", "search"])
def test_person(browser, base, tmp_path, how):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/ask", {"node": "db", "text": "Postgres or SQLite?", "options": ["Postgres", "SQLite"], "suggest": 2})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    seen = []
    page.on("console", lambda m: seen.append(m.text) if m.text.startswith("UNSCROLL") else None)
    open_canvas(page, f"{base}/c/{c}")
    page.locator(".canvas-pin.ask").wait_for()
    page.locator('.bp-tabs button[data-tab="you"]').click()
    page.wait_for_timeout(700)
    stage, pin = page.evaluate(RECT, "#stage"), page.evaluate(RECT, ".canvas-pin.ask")
    out = {"how": how, "stage": stage, "pin": pin}
    target = ".canvas-pin.ask"
    if how == "mouse on the visible edge":
        assert pin[0] < stage[2] < pin[2]
        hits = page.evaluate("([a, b, y]) => { const o = {}; for (let x = a; x < b; x++) { const n = document.elementFromPoint(x, y); o[x] = n.id || n.className; } return o; }", [pin[0], stage[2], (pin[1] + pin[3]) / 2])
        out["what is under the mouse"] = hits
        free = [int(x) for x, n in hits.items() if "canvas-pin" in n]
        out["free"] = free
        if not free:
            pan_by(page, 100, 0)
            pin = page.evaluate(RECT, ".canvas-pin.ask")
            free = [pin[2] - 2]
        page.mouse.move(pin[0] - 60, pin[1] + 40, steps=5)
        page.mouse.move(free[len(free) // 2], (pin[1] + pin[3]) / 2, steps=5)
        page.mouse.down()
        page.mouse.up()
    elif how == "tab and enter":
        for _ in range(120):
            page.keyboard.press("Tab")
            if page.evaluate("document.activeElement.matches('.canvas-pin.ask')"):
                break
        page.wait_for_timeout(300)
        out["focused"] = page.evaluate(RECT, target)
        page.keyboard.press("Enter")
    else:
        pan_by(page, -3000, 0)
        assert page.evaluate(RECT, target)[0] > 1600
        if how == "for you card":
            page.locator("#bp .bp-q .bp-go").first.click()
        elif how == "key N":
            page.evaluate("document.activeElement.blur()")
            page.keyboard.press("n")
        else:
            target = '.ab[data-id="list"] .frame'
            page.keyboard.press("Control+K")
            page.keyboard.type("List")
            page.locator('[data-board="list"]').first.click()
    if how != "search":
        expect(page.locator(".thread .opts button")).to_have_count(2, timeout=8000)
    page.wait_for_timeout(1200)
    stage, r = page.evaluate(RECT, "#stage"), page.evaluate(RECT, target)
    out.update({"end": r, "stage end": stage, "scrolls": seen})
    print("PERSON", json.dumps(out))
    page.close()
    if how not in ("mouse on the visible edge", "tab and enter"):
        assert stage[0] <= (r[0] + r[2]) / 2 <= stage[2] and stage[1] <= (r[1] + r[3]) / 2 <= stage[3]
