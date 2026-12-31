from pathlib import Path

import pytest
from playwright.sync_api import sync_playwright

LIB = Path(__file__).resolve().parents[1] / "assets" / "anycanvas.js"
NODES = "[{id: 'a', width: 1440, height: 900, srcdoc: '<p>a'}, {id: 'b', width: 1440, height: 900, srcdoc: '<p>b'}, {id: 'c', width: 1440, height: 900, srcdoc: '<p>c'}]"


@pytest.fixture(scope="module")
def browser():
    with sync_playwright() as p:
        b = p.chromium.launch()
        yield b
        b.close()


@pytest.fixture
def page(browser):
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.set_content('<body style="margin:0"><div id="s" style="position:fixed;inset:0;overflow:hidden"></div></body>')
    page.add_script_tag(path=str(LIB))
    page.evaluate(f"window.c = AnyCanvas.mount(document.getElementById('s'), {{nodes: {NODES}}}); c.fit();")
    yield page
    page.close()


def test_fit_shows_all_nodes(page):
    boxes = page.evaluate("[...document.querySelectorAll('.ac-node')].map(n => { const r = n.getBoundingClientRect(); return [r.left, r.top, r.right, r.bottom]; })")
    assert len(boxes) == 3
    for l, t, r, b in boxes:
        assert l >= 0 and t >= 0 and r <= 1600 and b <= 900


def test_nodes_sit_in_a_row_with_the_gap(page):
    assert page.evaluate("[c.box('a').x, c.box('b').x, c.box('c').x]") == [0, 1520, 3040]


def test_ctrl_wheel_zooms_at_cursor(page):
    before = page.evaluate("[c.cam.s, c.toWorld(800, 450)]")
    page.evaluate("c.wheel(0, -100, true, 800, 450)")
    page.wait_for_timeout(600)
    after = page.evaluate("[c.cam.s, c.toWorld(800, 450)]")
    assert after[0] > before[0]
    assert abs(after[1]["x"] - before[1]["x"]) * after[0] < 1
    assert abs(after[1]["y"] - before[1]["y"]) * after[0] < 1


def test_zoom_stays_between_2_and_800_percent(page):
    assert page.evaluate("for (let i = 0; i < 60; i++) c.zoomAt(2, 0, 0); c.cam.s") == 8
    assert page.evaluate("for (let i = 0; i < 60; i++) c.zoomAt(0.5, 0, 0); c.cam.s") == 0.02


def test_wheel_pans(page):
    y0 = page.evaluate("c.cam.y")
    assert page.evaluate("c.userCam") is False
    page.evaluate("c.wheel(0, 120, false, 10, 10)")
    page.wait_for_timeout(600)
    assert abs(page.evaluate("c.cam.y") - (y0 - 120)) < 0.5
    assert page.evaluate("c.userCam") is True


def test_shortcuts(page):
    assert page.evaluate("AnyCanvas.shortcut({code: 'Digit1', ctrl: false, shift: true})") == "fit"
    assert page.evaluate("AnyCanvas.shortcut({code: 'Equal', ctrl: true, shift: false})") == "in"
    assert page.evaluate("AnyCanvas.shortcut({code: 'Digit0', ctrl: false, shift: true})") == "100"
    assert page.evaluate("AnyCanvas.shortcut({code: 'KeyA', ctrl: false, shift: false})") is None
    assert page.evaluate("c.key('100'); c.cam.s") == 1
    fit = page.evaluate("c.key('fit'); [c.cam.s, c.userCam]")
    assert fit[0] < 1 and fit[1] is False


def test_to_screen_round_trip(page):
    p = page.evaluate("const s = c.toScreen('b', 10, 20); c.toWorld(s.x, s.y)")
    assert abs(p["x"] - 1530) < 1e-6 and abs(p["y"] - 20) < 1e-6


def test_set_keeps_camera_after_user_pan(page):
    cam = page.evaluate("c.panBy(50, 30); ({...c.cam})")
    page.evaluate(f"c.set({{nodes: {NODES}.concat([{{id: 'd', width: 800, height: 600, srcdoc: '<p>d'}}])}})")
    page.wait_for_timeout(400)
    assert page.evaluate("({...c.cam})") == cam
    assert page.evaluate("document.querySelectorAll('.ac-node').length") == 4


def test_set_refits_when_layout_changes_and_camera_is_untouched(page):
    s0 = page.evaluate("c.cam.s")
    page.evaluate(f"c.set({{nodes: {NODES}.concat([{{id: 'd', width: 1440, height: 900, srcdoc: '<p>d'}}])}})")
    page.wait_for_timeout(400)
    assert page.evaluate("c.cam.s") < s0


def test_set_removes_missing_nodes(page):
    page.evaluate("c.set({nodes: [{id: 'a', width: 1440, height: 900, srcdoc: '<p>a'}]})")
    assert page.evaluate("[...document.querySelectorAll('.ac-node')].map(n => n.dataset.id)") == ["a"]


def test_default_node_has_label_and_sandboxed_iframe(page):
    page.evaluate("c.set({nodes: [{id: 'a', label: 'Home <b>', width: 400, height: 300, srcdoc: '<p>a'}]})")
    assert page.evaluate("document.querySelector('.ac-node .ac-label').textContent") == "Home <b>"
    assert page.evaluate("document.querySelector('.ac-node iframe').getAttribute('sandbox')") == "allow-scripts"


def test_render_node_hook(page):
    calls = page.evaluate("""() => {
        const calls = [];
        const s = document.createElement('div'); s.style.cssText = 'position:fixed;inset:0'; document.body.append(s);
        const k = AnyCanvas.mount(s, {nodes: [{id: 'x', width: 100, height: 100}], renderNode: (n, el, isNew) => calls.push([n.id, isNew, el.dataset.id])});
        k.set({nodes: [{id: 'x', width: 100, height: 100}]});
        calls.push(s.querySelectorAll('iframe').length);
        return calls;
    }""")
    assert calls == [["x", True, "x"], ["x", False, "x"], 0]


def test_camera_event(page):
    assert page.evaluate("let got = null; c.on('camera', (cam) => { got = cam; }); c.panBy(5, 0); got.x === c.cam.x && got.s === c.cam.s")


def _flow(page, nodes, edges):
    page.evaluate(f"c.set({{nodes: {nodes}, edges: {edges}}})")


def _n(*ids, w=400, h=300):
    return "[" + ", ".join(f"{{id: '{i}', width: {w}, height: {h}, srcdoc: '<p>{i}'}}" for i in ids) + "]"


def test_edges_lay_nodes_out_in_columns_by_order(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}]")
    xs = page.evaluate("['a', 'b', 'c'].map(i => c.box(i).x)")
    assert xs[0] < xs[1] < xs[2]


def test_branches_share_a_column(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'ac', from: 'a', to: 'c'}]")
    b, c = page.evaluate("[c.box('b'), c.box('c')]")
    assert b["x"] == c["x"] and c["y"] >= b["y"] + 300


def test_cycle_still_places_every_node(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'ba', from: 'b', to: 'a'}, {id: 'ca', from: 'c', to: 'a'}]")
    boxes = page.evaluate("['a', 'b', 'c'].map(i => c.box(i))")
    assert all(b is not None for b in boxes)
    assert len({(b["x"], b["y"]) for b in boxes}) == 3


def test_explicit_position_wins(page):
    _flow(page, "[{id: 'a', width: 400, height: 300, x: 5000, y: 700}, {id: 'b', width: 400, height: 300}]", "[{id: 'ab', from: 'a', to: 'b'}]")
    assert page.evaluate("c.box('a')") == {"x": 5000, "y": 700, "w": 400, "h": 300}


def test_variants_sit_right_of_their_screen(page):
    _flow(page, "[{id: 'a', width: 400, height: 300}, {id: 'b', width: 400, height: 300}, {id: 'b2', group: 'b', width: 400, height: 300}, {id: 'c', width: 400, height: 300}]",
          "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}]")
    a, b, b2, c = page.evaluate("['a', 'b', 'b2', 'c'].map(i => c.box(i))")
    assert b2["y"] == b["y"] and b2["x"] == b["x"] + 400 + 80
    assert c["x"] == b2["x"] + 400 + 240


def test_edge_has_label_and_runs_between_the_boxes(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b', label: 'Clicked <New>'}]")
    assert page.evaluate("document.querySelector('.ac-edge-label[data-id=\"ab\"]').textContent") == "Clicked <New>"
    a, b, p0, p1 = page.evaluate("[c.box('a'), c.box('b'), c.edgePoint('ab', 0), c.edgePoint('ab', 1)]")
    assert abs(p0["x"] - (a["x"] + a["w"])) < 1 and abs(p1["x"] - b["x"]) < 1
    assert a["y"] + 40 <= p0["y"] <= a["y"] + 40 + a["h"]


def test_edge_leaves_from_the_chosen_variant_group_edge(page):
    _flow(page, "[{id: 'a', width: 400, height: 300}, {id: 'a2', group: 'a', state: 'chosen', width: 400, height: 300}, {id: 'b', width: 400, height: 300}]",
          "[{id: 'ab', from: 'a', to: 'b'}]")
    a2, p0 = page.evaluate("[c.box('a2'), c.edgePoint('ab', 0)]")
    assert abs(p0["x"] - (a2["x"] + a2["w"])) < 1


def test_set_port_moves_the_start_and_null_goes_back_to_the_border(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b'}]")
    a = page.evaluate("c.box('a')")
    p = page.evaluate("c.setPort('ab', {x: 100, y: 50}); c.edgePoint('ab', 0)")
    assert (p["x"], p["y"]) == (a["x"] + 100, a["y"] + 40 + 50)
    p = page.evaluate("c.setPort('ab', null); c.edgePoint('ab', 0)")
    assert abs(p["x"] - (a["x"] + a["w"])) < 1


def test_set_ports_moves_many_starts_and_takes_one_back_to_the_border(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}]")
    a, b = page.evaluate("[c.box('a'), c.box('b')]")
    ab, bc = page.evaluate("c.setPorts([['ab', {x: 100, y: 50}], ['bc', {x: 120, y: 70}]]); [c.edgePoint('ab', 0), c.edgePoint('bc', 0)]")
    assert (ab["x"], ab["y"], bc["x"], bc["y"]) == (a["x"] + 100, a["y"] + 40 + 50, b["x"] + 120, b["y"] + 40 + 70)
    ab, bc = page.evaluate("c.setPorts([['ab', null], ['bc', {x: 90, y: 60}]]); [c.edgePoint('ab', 0), c.edgePoint('bc', 0)]")
    assert abs(ab["x"] - (a["x"] + a["w"])) < 1
    assert (bc["x"], bc["y"]) == (b["x"] + 90, b["y"] + 40 + 60)


def test_click_on_edge_reports_id_and_position(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b', label: 'go'}]")
    page.evaluate("c.panBy(0, 0); window.hit = null; c.on('edge-click', (e) => { window.hit = [e.id, e.t]; })")
    s = page.evaluate("const p = c.edgePoint('ab', 0.5); c.toScreen(null, p.x, p.y)")
    page.mouse.click(s["x"], s["y"])
    hit = page.evaluate("window.hit")
    assert hit[0] == "ab" and 0.4 < hit[1] < 0.6


def test_edges_follow_set_and_disappear(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b'}]")
    assert page.evaluate("document.querySelectorAll('.ac-edge').length") == 1
    _flow(page, _n("a", "b"), "[]")
    assert page.evaluate("document.querySelectorAll('.ac-edge, .ac-edge-label').length") == 0


def test_back_edge_runs_below_from_bottom_to_bottom(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'ba', from: 'b', to: 'a'}]")
    a, b, p0, mid, p1 = page.evaluate("[c.box('a'), c.box('b'), c.edgePoint('ba', 0), c.edgePoint('ba', 0.5), c.edgePoint('ba', 1)]")
    assert (p0["x"], p0["y"]) == (b["x"] + 200, b["y"] + 40 + 300)
    assert (p1["x"], p1["y"]) == (a["x"] + 200, a["y"] + 40 + 300)
    assert mid["y"] > p0["y"]


def test_edge_shows_logic_on_hover_and_a_start_dot(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b', label: 'go', logic: 'managers only'}]")
    assert page.evaluate("document.querySelector('.ac-edge-label[data-id=\"ab\"]').dataset.logic") == "managers only"
    p0 = page.evaluate("c.edgePoint('ab', 0)")
    assert page.evaluate("[+document.querySelector('.ac-edge-dot').getAttribute('cx'), +document.querySelector('.ac-edge-dot').getAttribute('cy')]") == [p0["x"], p0["y"]]


def test_edge_from_a_port_arrives_level_with_it(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b'}]")
    p0, p1 = page.evaluate("c.setPort('ab', {x: 100, y: 60}); [c.edgePoint('ab', 0), c.edgePoint('ab', 1)]")
    assert p1["y"] == p0["y"]


def test_an_edge_that_starts_almost_level_with_a_diamond_runs_straight_into_it(page):
    nodes = _n("a")[:-1] + ", {id: 'd', width: 160, height: 96, diamond: true, srcdoc: ''}]"
    _flow(page, nodes, "[{id: 'ad', from: 'a', to: 'd'}]")
    ends = page.evaluate("[159, 100].map((y) => { c.setPort('ad', {x: 100, y}); return [c.edgePoint('ad', 0).y, c.edgePoint('ad', 1).y]; })")
    assert ends[0][0] == ends[0][1] and ends[1][1] - ends[1][0] == 50


def _label_opacity(page):
    return page.evaluate("getComputedStyle(document.querySelector('.ac-edge-label[data-id=\"ab\"]')).opacity")


def test_edge_label_shows_only_on_hover(page):
    _flow(page, _n("a", "b", w=1440, h=900), "[{id: 'ab', from: 'a', to: 'b', label: 'go'}]")
    page.evaluate("c.fit()")
    page.wait_for_timeout(200)
    assert _label_opacity(page) == "0"
    s = page.evaluate("const p = c.edgePoint('ab', 0.25); c.toScreen(null, p.x, p.y)")
    page.mouse.move(s["x"], s["y"])
    page.wait_for_timeout(200)
    assert _label_opacity(page) == "1"
    page.mouse.move(5, 5)
    page.wait_for_timeout(400)
    assert _label_opacity(page) == "0"
    page.evaluate("c.key('100')")
    page.wait_for_timeout(900)
    s = page.evaluate("const a = c.box('a'), p = c.edgePoint('ab', 0.5); c.toScreen(null, a.x + a.w + 40, p.y + 200)")
    page.mouse.move(s["x"], s["y"])
    page.wait_for_timeout(300)
    assert _label_opacity(page) == "0"


def test_edges_use_right_angles(page):
    _flow(page, "[{id: 'a', width: 400, height: 300}, {id: 'b', width: 400, height: 300}, {id: 'c', width: 400, height: 300}]",
          "[{id: 'ab', from: 'a', to: 'b'}, {id: 'ac', from: 'a', to: 'c'}]")
    corners = page.evaluate("document.querySelector('.ac-edge[data-id=\"ac\"]').getAttribute('d')")
    assert "C" not in corners and corners.count("Q") == 2


def _crosses(q, box):
    l, t, r, b = box["x"], box["y"], box["x"] + box["w"], box["y"] + 40 + box["h"]
    for p, s in zip(q, q[1:]):
        if min(p["x"], s["x"]) < r and max(p["x"], s["x"]) > l and min(p["y"], s["y"]) < b and max(p["y"], s["y"]) > t:
            return True
    return False


def _path(page, edge):
    return page.evaluate("[...Array(201).keys()].map(i => c.edgePoint('%s', i / 200))" % edge)


def test_edge_goes_around_a_screen_in_its_way(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}, {id: 'ac', from: 'a', to: 'c'}]")
    a, b, c = page.evaluate("['a', 'b', 'c'].map(i => c.box(i))")
    q = _path(page, "ac")
    assert not _crosses(q, b)
    assert abs(q[0]["x"] - (a["x"] + a["w"])) < 1 and abs(q[-1]["x"] - c["x"]) < 1
    corners = page.evaluate("document.querySelector('.ac-edge[data-id=\"ac\"]').getAttribute('d')")
    assert "C" not in corners


def test_back_edge_goes_around_the_screens_between(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}, {id: 'ca', from: 'c', to: 'a'}]")
    b = page.evaluate("c.box('b')")
    assert not _crosses(_path(page, "ca"), b)


def test_two_edges_going_back_run_on_lanes_of_their_own(page):
    _flow(page, _n("a", "b", "c"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'bc', from: 'b', to: 'c'}, {id: 'cb', from: 'c', to: 'b'}, {id: 'ca', from: 'c', to: 'a'}]")
    lows = [max(p["y"] for p in _path(page, e)) for e in ("cb", "ca")]
    assert abs(lows[0] - lows[1]) == 40


def test_drag_by_handle_moves_the_node_and_reports_it(page):
    page.evaluate(f"c.set({{nodes: {_n('a', 'b', w=1440, h=900)}, edges: [{{id: 'ab', from: 'a', to: 'b'}}]}}); c.fit()")
    page.wait_for_timeout(100)
    page.evaluate("window.moved = null; c.on('node-move', (m) => { window.moved = m; })")
    lab = page.evaluate("(() => { const r = c.nodeEl('b').querySelector('.ac-label').getBoundingClientRect(); return {x: r.left + 20, y: r.top + 10}; })()")
    before, end0 = page.evaluate("[c.box('b'), c.edgePoint('ab', 1)]")
    page.mouse.move(lab["x"], lab["y"])
    page.mouse.down()
    page.mouse.move(lab["x"] - 100, lab["y"] + 150, steps=5)
    page.mouse.up()
    s = page.evaluate("c.cam.s")
    after, end1 = page.evaluate("[c.box('b'), c.edgePoint('ab', 1)]")
    assert abs(after["x"] - (before["x"] - 100 / s)) < 2 and abs(after["y"] - (before["y"] + 150 / s)) < 2
    assert page.evaluate("window.moved") == {"id": "b", "x": after["x"], "y": after["y"]}
    assert abs(end1["x"] - after["x"]) < 1 and end1 != end0
    page.evaluate(f"c.set({{nodes: {_n('a', 'b', w=1440, h=900)}.map(n => n.id === 'b' ? Object.assign(n, window.moved) : n), edges: [{{id: 'ab', from: 'a', to: 'b'}}]}})")
    assert page.evaluate("c.box('b')") == after


def test_a_dragged_node_stays_under_the_pointer_and_the_others_make_room_and_come_back(page):
    page.evaluate("""() => { window.six = [0, 1, 2, 3, 4, 5].map(i => ({id: 'n' + i, width: 400, height: 300, x: i % 3 * 480, y: i > 2 ? 420 : 0}));
      window.moves = []; c.on('node-move', (m) => moves.push(m)); c.set({nodes: six, edges: []}); c.look({x: 200, y: 200, s: 0.5}); window.was = JSON.stringify(six.map(n => c.box(n.id))); window.cam = JSON.stringify(c.cam); }""")
    lab = page.evaluate("(() => { const r = c.nodeEl('n5').querySelector('.ac-label').getBoundingClientRect(); return {x: r.left + 20, y: r.top + 10}; })()")
    page.mouse.move(lab["x"], lab["y"])
    page.mouse.down()
    page.mouse.move(lab["x"] - 220, lab["y"] - 190, steps=6)
    assert page.evaluate("c.box('n5')") == {"x": 520, "y": 40, "w": 400, "h": 300}
    page.evaluate("c.set({nodes: six.map(n => ({...n})), edges: []})")
    assert page.evaluate("c.box('n5')") == {"x": 520, "y": 40, "w": 400, "h": 300}
    page.mouse.move(lab["x"] + 400, lab["y"], steps=6)
    assert page.evaluate("was === JSON.stringify(six.map(n => n.id === 'n5' ? JSON.parse(was)[5] : c.box(n.id)))")
    page.mouse.move(lab["x"] - 220, lab["y"] - 190, steps=6)
    page.mouse.up()
    boxes = page.evaluate("six.map(n => c.box(n.id))")
    assert boxes[5] == {"x": 520, "y": 40, "w": 400, "h": 300} and page.evaluate("JSON.stringify(c.cam) === cam")
    for i, p in enumerate(boxes):
        for q in boxes[i + 1:]:
            assert not (p["x"] < q["x"] + q["w"] and p["x"] + p["w"] > q["x"] and p["y"] < q["y"] + q["h"] + 40 and p["y"] + p["h"] + 40 > q["y"]), boxes
    assert page.evaluate("moves[0].id") == "n5" and page.evaluate("moves.length") > 1
    page.evaluate("c.set({nodes: six.map(n => ({...n, ...moves.find(m => m.id === n.id)})), edges: []})")
    assert page.evaluate("six.map(n => c.box(n.id))") == boxes


def test_a_click_on_the_handle_does_not_move(page):
    page.evaluate("window.moved = null; c.on('node-move', (m) => { window.moved = m; })")
    lab = page.evaluate("(() => { const r = c.nodeEl('a').querySelector('.ac-label').getBoundingClientRect(); return {x: r.left + 5, y: r.top + 5}; })()")
    page.mouse.click(lab["x"], lab["y"])
    assert page.evaluate("window.moved") is None


def test_nodes_never_overlap_and_a_grown_node_pushes_its_neighbour(page):
    page.evaluate("c.set({nodes: [{id: 'a', width: 400, height: 300, x: 0, y: 0}, {id: 'b', width: 400, height: 300, x: 100, y: 50}], edges: []})")
    a, b = page.evaluate("[c.box('a'), c.box('b')]")
    assert b == {"x": 100, "y": 420, "w": 400, "h": 300}
    page.evaluate("c.set({nodes: [{id: 'a', width: 400, height: 300}, {id: 'b', width: 400, height: 300}, {id: 'c', width: 400, height: 300, x: 480, y: 0}], edges: []})")
    page.evaluate("c.set({nodes: [{id: 'a', width: 900, height: 300}, {id: 'b', width: 400, height: 300}, {id: 'c', width: 400, height: 300, x: 480, y: 0}], edges: []})")
    boxes = page.evaluate("['a', 'b', 'c'].map(i => c.box(i))")
    for i, p in enumerate(boxes):
        for q in boxes[i + 1:]:
            assert not (p["x"] < q["x"] + q["w"] and p["x"] + p["w"] > q["x"] and p["y"] < q["y"] + q["h"] + 38 and p["y"] + p["h"] + 38 > q["y"]), boxes


def test_touchpad_pinch_zooms_by_the_pinch_scale(page):
    s0 = page.evaluate("c.cam.s")
    s1 = page.evaluate("for (let i = 0; i < 10; i++) c.wheel(0, -100 * Math.log(1.5) / 10, true, 800, 450); c.cam.s")
    assert abs(s1 / s0 - 1.5) < 0.01


def test_horizontal_edges_hop_over_vertical_ones(page):
    flat, tall = page.evaluate("AnyCanvas.paths([[{x: 0, y: 100}, {x: 200, y: 100}], [{x: 100, y: 0}, {x: 100, y: 200}]])")
    assert (flat["line"], flat["hop"], flat["over"]) == ("M0 100L76 100M124 100L200 100", "M76 100A24 24 0 0 1 124 100", "")
    assert (tall["line"], tall["hop"]) == ("M100 0L100 200", "")
    near_end = page.evaluate("AnyCanvas.paths([[{x: 0, y: 100}, {x: 200, y: 100}], [{x: 190, y: 0}, {x: 190, y: 200}]])")
    assert near_end[0]["hop"] == ""
    pair = page.evaluate("AnyCanvas.paths([[{x: 200, y: 100}, {x: 0, y: 100}], [{x: 90, y: 0}, {x: 90, y: 200}], [{x: 110, y: 0}, {x: 110, y: 200}]])")
    assert pair[0]["hop"] == "M134 100A34 24 0 0 0 66 100"


def test_an_edge_is_fainter_over_a_screen_and_its_label_stays_outside(page):
    _flow(page, _n("a", "b"), "[{id: 'ab', from: 'a', to: 'b', label: 'go'}]")
    page.evaluate("c.setPort('ab', {x: 40, y: 50})")
    a, b = page.evaluate("[c.box('a'), c.box('b')]")
    y = a["y"] + 40 + 50
    assert page.evaluate("document.querySelector('.ac-over').getAttribute('d')") == f"M{a['x'] + 40} {y}L{a['x'] + a['w']} {y}"
    assert page.evaluate("getComputedStyle(document.querySelector('.ac-over')).opacity") == "0.4"
    assert a["x"] + a["w"] < page.evaluate("parseFloat(document.querySelector('.ac-edge-label').style.left)") < b["x"]


def test_an_edge_between_screens_of_one_tight_row_goes_around_instead_of_through(page):
    nodes = ", ".join(f"{{id: 's{i}', width: 1440, height: 900, x: {i * 1520}, y: 0}}" for i in range(5))
    _flow(page, f"[{nodes}]", "[{id: 'e', from: 's1', to: 's3'}]")
    boxes = page.evaluate("['s0', 's2', 's4'].map(i => c.box(i))")
    q = _path(page, "e")
    assert not any(_crosses(q, b) for b in boxes), q


def test_edges_leaving_one_screen_start_apart_and_never_share_a_line(page):
    _flow(page, _n("a", "b", "c", "d"), "[{id: 'ab', from: 'a', to: 'b'}, {id: 'ac', from: 'a', to: 'c'}, {id: 'ad', from: 'a', to: 'd'}]")
    q = {e: page.evaluate("(() => { const d = document.querySelector('.ac-edge[data-id=\"%s\"]').getAttribute('d'); return d.match(/-?[0-9.]+ -?[0-9.]+/g).map(s => s.split(' ').map(Number)); })()" % e) for e in ("ab", "ac", "ad")}
    assert len({p[0][1] for p in q.values()}) == 3
    segs = {e: list(zip(p, p[1:])) for e, p in q.items()}
    for e, mine in segs.items():
        for f, theirs in segs.items():
            if e >= f:
                continue
            for (a, b) in mine:
                for (c, d) in theirs:
                    if a[0] == b[0] == c[0] == d[0]:
                        assert max(min(a[1], b[1]), min(c[1], d[1])) >= min(max(a[1], b[1]), max(c[1], d[1])), (e, f)
                    if a[1] == b[1] == c[1] == d[1]:
                        assert max(min(a[0], b[0]), min(c[0], d[0])) >= min(max(a[0], b[0]), max(c[0], d[0])), (e, f)
