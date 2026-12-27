import json

import pytest
from playwright.sync_api import expect

from conftest import api, click_still, open_canvas, until
from test_flow import write_flow
import flow

BACKEND = {
    "nodes": [
        {"id": "req", "kind": "request", "title": "POST /orders", "rows": [["body", "{items}"]]},
        {"id": "api", "kind": "server", "title": "orders-api", "code": "validate(body)", "join": "all"},
        {"id": "db", "kind": "db", "title": "orders"},
    ],
    "wires": [{"id": "w1", "from": "req", "to": "api", "step": 1, "label": "JSON", "color": "#e5484d"}, {"id": "w2", "color": "red", "from": "api", "to": "db", "step": 2}],
    "steps": [{"title": "Request", "text": "The app sends the order."}, {"title": "Save", "text": "The API writes it."}],
}


def backend_flow(root):
    data = write_flow(root)
    data["backend"] = json.loads(json.dumps(BACKEND))
    (root / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    return data


def test_load_reads_the_backend_section(tmp_path):
    backend_flow(tmp_path)
    b = flow.load(tmp_path)["backend"]
    assert [n["id"] for n in b["nodes"]] == ["req", "api", "db"]
    assert b["nodes"][0]["rows"] == [["body", "{items}"]] and b["nodes"][1]["code"] == "validate(body)" and b["nodes"][2]["x"] is None
    assert b["wires"][0] == {"id": "w1", "from": "req", "to": "api", "step": 1, "label": "JSON", "color": "#e5484d"} and b["wires"][1]["color"] is None
    assert b["steps"][1]["title"] == "Save"
    assert [n["join"] for n in b["nodes"]] == [None, "all", None]


def test_flow_without_backend_has_none(tmp_path):
    write_flow(tmp_path)
    assert flow.load(tmp_path)["backend"] is None


@pytest.mark.parametrize("change, message", [
    (lambda b: b["nodes"][0].update(kind="lambda"), "kind must be one of"),
    (lambda b: b["wires"][0].update(to="nowhere"), "does not exist"),
    (lambda b: b["wires"][0].update(step=0), "positive integer"),
    (lambda b: b["nodes"][1].update(id="req"), "duplicate"),
    (lambda b: b["nodes"][0].update(rows=[["only-key"]]), "pairs"),
    (lambda b: b["nodes"][1].update(join="both"), "join must be all or any"),
])
def test_load_rejects_invalid_backends(tmp_path, change, message):
    data = backend_flow(tmp_path)
    change(data["backend"])
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(ValueError, match=message):
        flow.load(tmp_path)


def test_moving_a_node_writes_flow_json_and_arrange_forgets_it(base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "b:api", "x": 500, "y": 80})
    data = json.loads((tmp_path / "flow.json").read_text(encoding="utf-8"))
    assert (data["backend"]["nodes"][1]["x"], data["backend"]["nodes"][1]["y"]) == (500, 80)
    assert data["backend"]["steps"][0]["text"] == "The app sends the order."
    node = api(base, "GET", f"/api/canvas/{c}")["backend"]["nodes"][1]
    assert (node["x"], node["y"], node["join"]) == (500, 80, "all")
    api(base, "POST", f"/api/canvas/{c}/arrange", {})
    assert "x" not in json.loads((tmp_path / "flow.json").read_text(encoding="utf-8"))["backend"]["nodes"][1]


def test_moving_an_unknown_node_is_404(base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    with pytest.raises(Exception, match="404"):
        api(base, "POST", f"/api/canvas/{c}/positions", {"artboard_id": "b:nope", "x": 1, "y": 1})


def test_questions_on_nodes_wires_and_the_canvas_carry_options(base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    n = api(base, "POST", f"/api/canvas/{c}/ask", {"node": "db", "text": "Postgres or SQLite?", "options": ["Postgres", " ", "SQLite"], "suggest": 2})
    assert n["state"] == "asking" and n["anchor"] == {"kind": "node", "node": "db"}
    assert n["meta"] == {"via": "agent", "options": ["Postgres", "SQLite"], "suggest": 2}
    w = api(base, "POST", f"/api/canvas/{c}/ask", {"wire": "w2", "t": 0.4, "text": "Sync or queue?"})
    assert w["anchor"] == {"kind": "wire", "wire": "w2", "t": 0.4, "from": "api", "to": "db"} and "options" not in w["meta"]
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"text": "Which region?", "options": ["us", "eu"]})
    assert q["anchor"] == {"kind": "question"} and q["artboard_id"] is None
    api(base, "POST", f"/api/comments/{n['id']}/answer", {"text": "SQLite", "author": "Igor"})
    inbox = api(base, "GET", "/api/inbox?chat=c1")
    item = next(i for i in inbox if i["id"] == n["id"])
    assert item["thread"][-1]["text"] == "SQLite" and item["meta"]["options"] == ["Postgres", "SQLite"]


@pytest.mark.parametrize("body", [{"node": "nope"}, {"wire": "nope"}])
def test_question_on_an_unknown_node_or_wire_is_404(base, tmp_path, body):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    with pytest.raises(Exception, match="404"):
        api(base, "POST", f"/api/canvas/{c}/ask", dict(body, text="?"))


def test_suggest_outside_the_options_is_400(base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    with pytest.raises(Exception, match="400"):
        api(base, "POST", f"/api/canvas/{c}/ask", {"text": "?", "options": ["a"], "suggest": 3})


@pytest.fixture(scope="module")
def browser():
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


def test_the_back_end_is_on_the_page_beside_the_artboards_and_plays_its_steps(browser, base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    page.locator('.ac-card[data-id="b:api"]').wait_for()
    assert page.locator(".ac-card").count() == 3 and page.locator('.ab[data-id="list"]').count() == 1 and page.locator("#t-mode").count() == 0
    assert page.locator('.ac-card[data-id="b:req"] small').text_content() == "body {items}"
    assert page.locator('.ac-edge-label[data-id="w:w1"]').text_content() == "JSON"
    steps = page.locator(".be-steps:not(.be-paths)")
    assert steps.locator(".p b").all_text_contents() == ["Request", "Save"]
    lit = "(id) => ['b:req', 'b:api', 'b:db'].filter((n) => document.querySelector(`.ac-card[data-id=\"${n}\"]`).hasAttribute('data-on')).join() === id"
    steps.locator(".be-play").click()
    page.wait_for_function(lit, arg="b:req,b:api", timeout=5000)
    assert page.locator('.ac-edge[data-on][data-id="w:w1"]').count() == 1
    page.wait_for_function(lit, arg="b:api,b:db", timeout=5000)
    page.wait_for_function(lit, arg="", timeout=5000)
    page.reload()
    page.locator('.ac-card[data-id="b:db"]').wait_for()
    expect(page.locator('.ab[data-id="list"]')).to_have_count(1)
    page.close()


def test_question_options_answer_with_one_click_and_comments_land_on_nodes(browser, base, tmp_path):
    backend_flow(tmp_path)
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    q = api(base, "POST", f"/api/canvas/{c}/ask", {"node": "db", "text": "Postgres or SQLite?", "options": ["Postgres", "SQLite"], "suggest": 2})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    page.locator(".canvas-pin.ask").wait_for()
    assert page.locator("#t-q b").text_content() == "1"
    page.locator('.bp-tabs button[data-tab="you"]').click()
    assert page.locator(".bp-q .opts button.sug").text_content().startswith("SQLite")
    open("boxes.txt", "a").write("BOX " + str(page.evaluate("[...document.querySelectorAll('#stage, .canvas-pin.ask, .ac-card .nd, .ac-card')].map((n) => { const r = n.getBoundingClientRect(); return [n.id || n.className, n.dataset.id || '', Math.round(r.left), Math.round(r.top), Math.round(r.right), Math.round(r.bottom)].join(' '); })")) + "\n")
    click_still(page.locator(".canvas-pin.ask"))
    page.locator(".thread .opts button", has_text="Postgres").click()
    page.wait_for_function("!document.querySelector('.canvas-pin.ask')", timeout=10000)
    after = until(lambda: next(x for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["id"] == q["id"]), lambda x: x["replies"])
    assert after["state"] == "open" and after["replies"][-1]["text"] == "Postgres"
    page.locator("#t-com").click()
    open("boxes.txt", "a").write("BOX " + str(page.evaluate("[...document.querySelectorAll('#stage, .canvas-pin.ask, .ac-card .nd, .ac-card')].map((n) => { const r = n.getBoundingClientRect(); return [n.id || n.className, n.dataset.id || '', Math.round(r.left), Math.round(r.top), Math.round(r.right), Math.round(r.bottom)].join(' '); })")) + "\n")
    page.locator('.ac-card[data-id="b:api"] .nd').click()
    page.locator(".composer textarea").fill("Rate limit here")
    page.locator(".composer .send").click()
    page.wait_for_function("document.querySelectorAll('.canvas-pin').length === 2", timeout=10000)
    mine = until(lambda: [x for x in api(base, "GET", f"/api/canvas/{c}")["comments"] if x["text"] == "Rate limit here"][0])
    assert mine["anchor"]["kind"] == "node" and mine["anchor"]["node"] == "api" and mine["meta"]["via"] == "node"
    page.close()


def test_a_gate_says_where_wires_meet_and_the_arrow_menu_is_kept_per_file(browser, base, tmp_path):
    data = write_flow(tmp_path)
    data["backend"] = {
        "nodes": [{"id": "pay", "kind": "service", "title": "Payment"}, {"id": "stock", "kind": "service", "title": "Stock"},
                  {"id": "bill", "kind": "worker", "title": "Invoice", "join": "all"}],
        "wires": [{"id": "p", "from": "pay", "to": "bill"}, {"id": "s", "from": "stock", "to": "bill"}],
        "steps": [],
    }
    data["edges"].append({"id": "new-list", "from": "new", "to": "list", "label": "Back"})
    (tmp_path / "flow.json").write_text(json.dumps(data), encoding="utf-8")
    c = api(base, "POST", "/api/flows", {"dir": str(tmp_path), "chat_id": "c1"})["id"]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    open_canvas(page, f"{base}/c/{c}")
    page.locator('.ac-card[data-id="b:bill"]').wait_for()
    gates = page.locator(".ac-joins .ac-gate")
    expect(gates).to_have_count(1)
    assert gates.get_attribute("data-kind") == "all" and gates.locator("text").text_content() == "AND"
    colors = "() => ['list-new', 'new-list'].map((id) => getComputedStyle(document.querySelector(`.ac-edge[data-id=\"${id}\"]`)).stroke)"
    one = page.evaluate(colors)
    assert one[0] == one[1]

    def pick(value):
        if not page.locator(".ctx:not(.closing)").count():
            page.locator("#t-arrows").click(button="right")
        page.locator(f'.ctx:not(.closing) button[data-value="{value}"]').click()
        expect(page.locator(f'.ctx:not(.closing) button[data-value="{value}"]')).to_have_attribute("aria-checked", "true")

    pick("each")
    each = page.evaluate(colors)
    assert each[0] != each[1]
    expect(gates).to_have_count(1)
    page.reload()
    page.locator('.ac-card[data-id="b:bill"]').wait_for()
    expect(gates).to_have_count(1)
    until(lambda: page.evaluate(colors) == each)
    page.close()
