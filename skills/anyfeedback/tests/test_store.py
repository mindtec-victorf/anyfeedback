import pytest

from store import Store


@pytest.fixture
def store(tmp_path, clock):
    return Store(tmp_path / "t.db", now=clock)


def _canvas(store, chat="chat-x"):
    return store.create_canvas("Customers", chat, "proto-customers")["id"]


def _comment(store, canvas_id, text="hi"):
    return store.add_comment(canvas_id, None, {"selector": "button"}, text, "Alice")


def test_create_and_get_canvas(store):
    c = _canvas(store)
    got = store.get_canvas(c)
    assert got["chat_label"] == "proto-customers"
    assert got["artboards"] == []
    assert len(c) == 8 and c.isalnum() and c == c.lower()


def test_publish_generating_then_html(store):
    c = _canvas(store)
    a = store.publish(c, "Version B", None)
    assert a["state"] == "generating"
    b = store.publish(c, "Version B", "<p>x</p>", artboard_id=a["id"])
    assert b["rev"] == 2
    assert b["state"] == "active"


def test_comment_numbers_per_canvas(store):
    c1, c2 = _canvas(store), _canvas(store)
    n1 = [_comment(store, c1)["number"] for _ in range(2)]
    n2 = [_comment(store, c2)["number"] for _ in range(2)]
    assert n1 == [1, 2] and n2 == [1, 2]


def test_inbox_isolated_by_chat(store):
    cx, cy = _canvas(store, "chat-x"), _canvas(store, "chat-y")
    mx = _comment(store, cx, "from x")
    _comment(store, cy, "from y")
    assert [m["id"] for m in store.inbox("chat-x")] == [mx["id"]]


def test_claim_expires_after_900s(store, clock):
    c = _canvas(store)
    m = _comment(store, c)
    store.claim(m["id"], "chat-x")
    clock.advance(899)
    assert store.inbox("chat-x") == []
    clock.advance(2)
    back = store.inbox("chat-x")
    assert [x["id"] for x in back] == [m["id"]]
    assert back[0]["state"] == "open"


def test_reply_resolve_and_since(store):
    c = _canvas(store)
    m = _comment(store, c)
    store.reply(m["id"], "done", ["a.html"])
    store.resolve(m["id"])
    assert store.inbox("chat-x") == []
    got = store.get_canvas(c)["comments"][0]
    assert got["replies"][0]["files"] == ["a.html"]
    m2 = _comment(store, c)
    assert store.inbox("chat-x", since=m2["seq"]) == []


def test_link_replaces_pairs(store):
    c = _canvas(store)
    a1 = store.publish(c, "A", "<p/>")["id"]
    a2 = store.publish(c, "B", "<p/>")["id"]
    store.link(c, "A", [(a1, ".filters"), (a2, ".filters")])
    assert len(store.get_canvas(c)["links"]["A"]) == 2
    store.link(c, "A", [(a1, ".filters")])
    assert store.get_canvas(c)["links"]["A"] == [{"artboard": a1, "selector": ".filters"}]


def test_adopt_moves_pending(store):
    c = _canvas(store)
    _comment(store, c)
    store.adopt(c, "chat-z", "z")
    assert len(store.inbox("chat-z")) == 1
    assert store.inbox("chat-x") == []


def test_text_roundtrip_unicode(store):
    c = _canvas(store)
    text = "Café 🔗 <script>x</script>"
    _comment(store, c, text)
    assert store.get_canvas(c)["comments"][0]["text"] == text


def test_since_sees_expired_and_adopted(store, clock):
    c = _canvas(store)
    m = _comment(store, c)
    last = store.inbox("chat-x")[-1]["seq"]
    store.claim(m["id"], "chat-x")
    clock.advance(901)
    assert [x["id"] for x in store.inbox("chat-x", since=last)] == [m["id"]]
    cy = _canvas(store, "chat-y")
    later = _comment(store, cy)
    since_y = store.inbox("chat-y")[-1]["seq"]
    store.adopt(c, "chat-y", "y")
    assert m["id"] in [x["id"] for x in store.inbox("chat-y", since=since_y)]
    assert later["id"] not in [x["id"] for x in store.inbox("chat-y", since=since_y)]


def test_claim_only_open_and_own_chat(store):
    from store import Conflict
    c = _canvas(store)
    m = _comment(store, c)
    with pytest.raises(Conflict):
        store.claim(m["id"], "chat-other")
    store.resolve(m["id"])
    with pytest.raises(Conflict):
        store.claim(m["id"], "chat-x")


def test_expire_claims_reports_canvases(store, clock):
    c = _canvas(store)
    m = _comment(store, c)
    store.claim(m["id"], "chat-x")
    clock.advance(901)
    assert store.expire_claims() == [c]
    assert store.expire_claims() == []


def test_reply_to_reply_rejected(store):
    c = _canvas(store)
    m = _comment(store, c)
    r = store.reply(m["id"], "done", [])
    with pytest.raises(ValueError):
        store.reply(r["id"], "again", [])


def test_held_comment_waits_until_release(store):
    c = _canvas(store)
    m = store.add_comment(c, None, {"selector": "b"}, "lote 1", "V", held=True)
    assert m["state"] == "held"
    assert store.inbox("chat-x") == []
    assert store.release(c) == 1
    assert [x["id"] for x in store.inbox("chat-x")] == [m["id"]]


def test_meta_kept_for_intent(store):
    c = _canvas(store)
    m = store.add_comment(c, None, {"kind": "area"}, "x", "V", meta={"via": "context-menu"})
    assert store.inbox("chat-x")[0]["meta"] == {"via": "context-menu"}


def test_user_answer_reopens_with_thread(store):
    c = _canvas(store)
    m = _comment(store, c)
    store.claim(m["id"], "chat-x")
    store.reply(m["id"], "done", ["a.html"])
    store.resolve(m["id"])
    since = m["seq"]
    store.answer(m["id"], "almost, make it bigger", "Alice")
    got = store.inbox("chat-x", since=since)
    assert [x["id"] for x in got] == [m["id"]]
    assert [(t["author"], t["text"]) for t in got[0]["thread"]] == [("agent", "done"), ("Alice", "almost, make it bigger")]


def test_claim_returns_thread(store):
    c = _canvas(store)
    m = _comment(store, c)
    store.claim(m["id"], "chat-x")
    store.reply(m["id"], "done", [])
    store.resolve(m["id"])
    store.answer(m["id"], "more", "Alice")
    got = store.claim(m["id"], "chat-x")
    assert [t["text"] for t in got["thread"]] == ["done", "more"]


def test_release_only_one_artboard(store):
    c = _canvas(store)
    a1 = store.publish(c, "A", "<p/>")["id"]
    a2 = store.publish(c, "B", "<p/>")["id"]
    store.add_comment(c, a1, {}, "on A", "V", held=True)
    store.add_comment(c, a2, {}, "on B", "V", held=True)
    assert store.release(c, artboard_id=a1) == 1
    assert [x["text"] for x in store.inbox("chat-x")] == ["on A"]
    assert store.release(c) == 1


def test_deliver_marks_and_answer_clears(store, clock):
    c = _canvas(store)
    m = _comment(store, c)
    assert store.comment(m["id"])["delivered_at"] is None
    assert store.deliver([m["id"]]) == [c]
    assert store.comment(m["id"])["delivered_at"] == clock()
    store.answer(m["id"], "more", "V")
    assert store.comment(m["id"])["delivered_at"] is None


def test_agent_goes_idle_two_minutes_after_its_last_change(store, clock):
    c = _canvas(store)
    assert store.agents()[0]["active"] is True
    clock.advance(121)
    assert store.agents()[0]["active"] is False
    store.set_status(c, "Thinking", [], 60)
    assert store.agents()[0]["active"] is True and store.agents()[0]["status"] == "Thinking"
