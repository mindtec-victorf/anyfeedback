import base64
from collections.abc import Iterator
from pathlib import Path

import pytest
from playwright.sync_api import Browser, Page, sync_playwright

ASSETS = Path(__file__).parents[1] / "assets"
READ = (Path(__file__).parents[3] / "src" / "pieces.js").read_text("utf-8")
STYLE = """* { box-sizing: border-box; } body { margin: 0; font: 15px/1.4 sans-serif; } header { display: flex; gap: 10px; padding: 20px; }
h1 { margin: 0 auto 0 0; font-size: 28px; } u { border: 1px solid #ccc; padding: 8px 15px; text-decoration: none; } .p { background: #24539c; color: #fff; }
.k { display: grid; grid-auto-flow: column; grid-auto-columns: 1fr; margin: 20px; border: 1px solid #ddd; } .k div { padding: 14px; } .k b { display: block; font-size: 25px; }
table { width: calc(100% - 40px); margin: 20px; border-collapse: collapse; } th { text-align: left; } td { padding: var(--rp, 11px) 8px; border-bottom: 1px solid #eee; }"""


def _screen(buttons: str = '<u>Export</u><u class="p">New order</u>', late: bool = True, pad: int = 11, who: str = "Ana Lima", rows: int = 8) -> str:
    """A list screen: a title with `buttons`, a band of figures with the late orders when `late`, and a table of `rows` with `pad` px cells."""
    band = "".join(f"<div>{a}<b>{b}</b>{c}</div>" for a, b, c in [("Today", 37, "8 more"), ("Late", 2, "over 24 h"), ("Revenue", "$84", "of the goal")] if late or a != "Late")
    body = "".join(f"<tr><td>#{n}</td><td>{who}</td><td>${n}.00</td></tr>" for n in range(rows))
    return (f"<!doctype html><style>{STYLE}</style><body style='--rp:{pad}px'><header><h1>Orders</h1>{buttons}</header><div class='k'>{band}</div>"
            f"<table><thead><tr><th>Order</th><th>Customer</th><th>Total</th></tr></thead><tbody>{body}</tbody></table>")


@pytest.fixture(scope="module")
def browser() -> Iterator[Browser]:
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


@pytest.fixture
def page(browser: Browser) -> Iterator[Page]:
    p = browser.new_page(viewport={"width": 1200, "height": 800})
    yield p
    p.close()


def _find(page: Page, approved: str, built: str) -> list[dict]:
    """The differences between two screens, by their pieces."""
    got = []
    for html in (approved, built):
        page.set_content(html)
        got.append(page.evaluate("() => { " + READ + " return readPieces().pieces; }"))
    page.add_script_tag(path=str(ASSETS / "compare.js"))
    return page.evaluate("([a, b]) => Compare.byPieces(a, b)", got)


def test_swapped_buttons_a_missing_block_and_taller_rows_are_exactly_three_differences(page):
    swapped = '<u class="p" style="background:#2f6fd6">New order</u><u>Export</u>'
    found = {d["t"]: d for d in _find(page, _screen(), _screen(buttons=swapped, late=False, pad=14))}
    assert set(found) == {"swap", "gone", "rows"}
    assert found["swap"]["n"] == ["Export", "New order"] and found["swap"]["color"] is True
    assert found["gone"]["n"] == ["Late"]
    assert found["rows"]["to"] - found["rows"]["from"] == 6


def test_other_records_are_not_a_difference(page):
    assert _find(page, _screen(), _screen(who="Bruno Sales", rows=5)) == []


def test_a_button_that_says_something_else_is_named_on_both_sides(page):
    found = _find(page, _screen(), _screen(buttons='<u>Export</u><u class="p">Add order</u>'))
    assert [(d["t"], d["from"], d["to"]) for d in found] == [("name", "New order", "Add order")]


def test_a_missing_button_has_a_place_on_the_page_that_does_not_have_it(page):
    found = _find(page, _screen(), _screen(buttons='<u class="p">New order</u>'))
    assert [(d["t"], d["n"], d["off"]) for d in found] == [("gone", ["Export"], "b")]


def test_the_same_new_look_on_several_pieces_is_one_difference(page):
    red = '<u style="background:#a00;color:#fff">{}</u>'
    found = _find(page, _screen(buttons="<u>Export</u><u>New order</u>"), _screen(buttons=red.format("Export") + red.format("New order")))
    assert [(d["t"], d["count"]) for d in found] == [("color", 2)]


@pytest.mark.parametrize("extra, total", [("", 0), ('<i style="position:absolute;left:600px;top:500px;width:200px;height:120px;background:#c33"></i>', 1)])
def test_without_pieces_the_pictures_alone_find_a_nameless_difference(page, extra, total):
    shots = []
    for html in (_screen(), _screen() + extra):
        page.set_content(html)
        shots.append("data:image/png;base64," + base64.b64encode(page.screenshot()).decode())
    page.add_script_tag(path=str(ASSETS / "compare.js"))
    got = page.evaluate("([a, b]) => Compare.find({ img: a }, { img: b })", shots)
    assert got["total"] == total and all(d["t"] == "look" and d["n"] == [] for d in got["list"])
