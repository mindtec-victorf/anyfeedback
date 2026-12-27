import json

import pytest

from conftest import api, open_canvas
from test_canvas_e2e import browser
from test_flow import flow_dir, write_flow


@pytest.mark.parametrize("how", ["mouse", "tab", "keys"])
def test_reach(browser, base, flow_dir, how):
    write_flow(flow_dir)
    c = api(base, "POST", "/api/flows", {"dir": str(flow_dir), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    page.wait_for_timeout(800)
    f = page.locator('.ab[data-id="new-b"] .frame').bounding_box()
    ve, tabs = page.locator('.ab[data-id="new-b"] .ve'), 0
    out = {"how": how, "frame": [round(f[k]) for k in ("x", "y", "width", "height")]}
    if how == "mouse":
        page.mouse.move(f["x"] + 60, f["y"] + 200, steps=8)
        page.wait_for_timeout(300)
        out["visible"] = ve.is_visible()
        b = ve.bounding_box()
        out["at"] = b and [round(b["x"]), round(b["y"])]
        if b:
            page.mouse.move(b["x"] + 10, b["y"] + 10, steps=8)
            page.mouse.down()
            page.mouse.up()
    elif how == "tab":
        for tabs in range(1, 90):
            page.keyboard.press("Tab")
            page.wait_for_timeout(40)
            if page.evaluate("document.activeElement.matches('.ab[data-id=\"new-b\"] .ve')"):
                break
        out["tabs"] = tabs
        b = ve.bounding_box()
        out["at"] = b and [round(b["x"]), round(b["y"])]
        page.keyboard.press("Enter")
    else:
        page.locator('.ab[data-id="new-b"] .ab-lab b').click()
        page.keyboard.press("KeyS")
    page.wait_for_timeout(800)
    out["artboards"] = page.locator(".ab").count()
    print("REACH", json.dumps(out))
    page.close()
