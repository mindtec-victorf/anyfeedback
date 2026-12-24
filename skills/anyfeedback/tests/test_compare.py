import base64
from collections.abc import Iterator
from pathlib import Path

import pytest
from playwright.sync_api import Browser, Page, expect, sync_playwright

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


CHECKS = """<!doctype html><button id="nav-checks"></button><link rel="stylesheet" href="/style.css"><script src="/motion.js"></script><script src="/ui.js"></script><script src="/waves.js"></script><script src="/compare.js"></script><script src="/checks.js"></script><script>
const list = ["Export", "Late"].map((n) => ({ t: "gone", k: "button", n: [n], a: [10, 10, 80, 30], b: [10, 10, 80, 30], off: "b" }));
const S = { id: "c1", title: "Orders", comments: [], artboards: [{ id: "a1", label: "List", state: "approved", rev: 1, width: 1200, height: 800 }],
  checks: { a1: { at: "2026-01-02T10:00:00Z", approved_version: 1, pictures: true, found: { total: 2, list } } } };
const nothing = () => {};
Checks.mount({ state: () => S, shot: () => "", say: nothing, toast: nothing, refresh: nothing, redraw: nothing, author: () => "V", center: nothing, go: nothing, release: nothing });
</script>"""


def test_the_approved_side_says_when_the_person_approved_that_version(page, base):
    page.set_content(_screen())
    shot = page.screenshot()
    page.route("**/checks-only", lambda r: r.fulfill(content_type="text/html", body=CHECKS))
    page.route("**/api/shot?*", lambda r: r.fulfill(content_type="image/png", body=shot))
    said = """([verdict, at]) => { const d = new Date(); d.setHours(12, 0, 0, 0); const noon = d / 1000;
        Object.assign(S.artboards[0], { updated_at: noon, versions: [] });
        S.comments = [{ id: 1, artboard_id: "a1", anchor: { kind: "verdict", verdict }, created_at: noon + at }]; Checks.open("a1"); }"""
    for verdict, at, shown in (("approved", 1200, "v1, today 12:20"), ("approved", -1200, "v1"), ("active", 1200, "v1")):
        page.goto(f"{base}/checks-only")
        page.evaluate(said, [verdict, at])
        expect(page.locator(".ck-pair .ck-cap span").first).to_have_text(shown)


def test_the_delivery_is_offered_only_after_every_difference_has_an_answer(page, base):
    page.set_content(_screen())
    shot = page.screenshot()
    page.route("**/checks-only", lambda r: r.fulfill(content_type="text/html", body=CHECKS))
    page.route("**/api/shot?*", lambda r: r.fulfill(content_type="image/png", body=shot))
    page.route("**/artboards/a1/check", lambda r: r.fulfill(json={}))
    page.goto(f"{base}/checks-only")
    page.evaluate("Checks.open('a1')")
    title = page.locator(".ck-q h1")
    expect(title).to_contain_text("Export")
    page.keyboard.press("ArrowRight")
    expect(title).to_contain_text("Late")
    page.keyboard.press("ArrowRight")
    expect(title).to_contain_text("Export")
    expect(page.locator("[data-end]")).to_have_count(0)
    page.keyboard.press("2")
    page.keyboard.press("2")
    expect(page.locator('[data-end="accept"]')).to_have_count(1)


def test_two_phones_are_compared_at_the_size_of_a_phone(browser, base):
    page = browser.new_page(viewport={"width": 390, "height": 844})
    page.set_content(_screen())
    shot = page.screenshot()
    page.set_viewport_size({"width": 1600, "height": 900})
    page.route("**/checks-only", lambda r: r.fulfill(content_type="text/html", body=CHECKS.replace("width: 1200, height: 800", "width: 390, height: 844")))
    page.route("**/api/shot?*", lambda r: r.fulfill(content_type="image/png", body=shot))
    page.goto(f"{base}/checks-only")
    page.evaluate("Checks.open('a1')")
    sides = page.locator(".ck-pair section")
    expect(sides).to_have_count(2)
    page.wait_for_function("[...document.querySelectorAll('.ck-pair section')].every((s) => s.offsetWidth <= 391 && s.offsetWidth > 300)")
    a, b = (sides.nth(n).bounding_box() for n in (0, 1))
    assert b["x"] - a["x"] - a["width"] < 60
    page.close()


def test_the_wait_shows_both_screens_and_a_number_that_follows_the_work(page, base):
    page.set_content(_screen())
    shot = page.screenshot()
    held = []
    page.route("**/checks-only", lambda r: r.fulfill(content_type="text/html", body=CHECKS))
    page.route("**/api/shot?*", lambda r: held.append(r))
    page.goto(f"{base}/checks-only")
    page.evaluate("""() => { S.artboards.push({ id: "a2", label: "Grid", rev: 1, width: 1200, height: 800 });
        Checks.mount({ state: () => S, shot: (a) => `/api/shot?src=${a.id}&w=1200&h=800&s=1` }); Checks.compare(["a1", "a2"]); }""")
    title = page.locator(".ck-q h1")
    number = lambda: int(title.text_content().removeprefix("Comparing ").rstrip("%"))
    expect(title).to_contain_text("Comparing ")
    expect(page.locator(".ck-work .glow")).to_have_count(2)
    first = number()
    page.wait_for_timeout(600)
    assert first < number() < 70, "the number moves on its own and stays under what is not done yet"
    for r in [r for r in held if "src=a1" in r.request.url]:
        r.fulfill(content_type="image/png", body=shot)
    expect(page.locator(".ck-q p")).to_have_text("Picture of Grid")
    page.wait_for_timeout(3000)
    assert 60 < number() < 70
    for r in [r for r in held if "src=a2" in r.request.url]:
        r.fulfill(content_type="image/png", body=shot)
    expect(page.locator(".ck-work")).to_have_count(0)
    expect(title).to_have_text("Nothing differs")
    expect(page.locator(".ck-pair .ck-lens")).to_have_count(2)
    expect(page.locator(".ck-stage")).to_have_count(0)


def test_a_word_changed_under_a_new_banner_is_marked_where_it_is_on_each_side(page):
    shots = []
    for banner, word in (("", "Customer 2"), ("<div style='height:72px;margin:8px;background:#e66a10'></div>", "Maria Lima")):
        rows = "".join(f"<p style='margin:0;height:48px;padding-left:20px;border-bottom:1px solid #789'>Order {1000 + i}<b style='position:absolute;left:300px'>{word if i == 2 else f'Customer {i}'}</b></p>" for i in range(9))
        page.set_content(f"<body style='margin:0;background:#264653;color:#fff;font:600 16px sans-serif'>{banner}{rows}</body>")
        shots.append("data:image/png;base64," + base64.b64encode(page.screenshot()).decode())
    page.add_script_tag(path=str(ASSETS / "compare.js"))
    got = page.evaluate("async ([a, b]) => Compare.find({ img: a }, { img: b }, undefined, 1)", shots)
    assert got["total"] == 2, got
    was, now = next((d["a"], d["b"]) for d in got["list"] if d["b"][2] < 400)
    assert 80 <= was[1] and was[1] + was[3] <= 160 and now[1] - was[1] == 88, got


def test_one_changed_word_counts_between_two_artboards(page):
    shots = []
    for word in ("Save", "Send"):
        page.set_content(f"<body style='margin:0;background:#264653'><b style='position:absolute;left:300px;top:36px;color:#fff;font:600 15px sans-serif'>{word}</b></body>")
        shots.append("data:image/png;base64," + base64.b64encode(page.screenshot()).decode())
    page.add_script_tag(path=str(ASSETS / "compare.js"))
    totals = page.evaluate("async ([a, b]) => [(await Compare.find({ img: a }, { img: b }, undefined, 1)).total, (await Compare.find({ img: a }, { img: a }, undefined, 1)).total]", shots)
    assert totals == [1, 0]
