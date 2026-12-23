import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

const Send = vm.runInThisContext(readFileSync(new URL("../assets/send.js", import.meta.url), "utf8") + "\nSend");

/**
 * Make a set of changes over a server that answers with what `reply(path, body, n)` returns, `n` counting the requests, and a clock
 * moved by hand with `tick(ms)`.
 * @param {function(string, Object, number): (Object|Promise<Object>)} reply the server
 * @param {Map<string, Object>} [kept] what the disk holds
 * @returns {Object} the set, its requests, its events, its disk and its clock
 */
const world = (reply, kept = new Map()) => {
  let time = 1000, n = 0, timers = [];
  const calls = [], events = [];
  const send = Send.make({
    post: async (path, body) => { calls.push([path, structuredClone(body)]); return reply(path, body, calls.length); },
    disk: { all: async () => [...kept.values()].map((o) => structuredClone(o)), put: async (o) => { kept.set(o.key, structuredClone(o)); }, del: async (k) => { kept.delete(k); } },
    now: () => time, key: () => "k" + ++n, wait: (ms) => new Promise((done) => { timers.push([time + ms, done]); }),
  });
  send.kind("comment", {
    find: (s, op) => s.comments.find((c) => c.sent === op.key),
    show: (s, op) => { if (!s.comments.some((c) => c.id === op.id)) s.comments.push(op.answer || { id: op.id, text: op.body.text, sent: op.key, sending: op.state }); },
  });
  send.kind("state", { show: (s, op) => { const c = s.comments.find((x) => x.id === op.on); if (c) c.state = op.data; } });
  send.listen((e) => events.push(e.type));
  const rest = async () => { for (let i = 0; i < 40; i++) await null; };
  const tick = async (ms) => {
    const end = time + ms;
    for (;;) {
      await rest();
      const next = timers.filter(([at]) => at <= end).sort((a, b) => a[0] - b[0])[0];
      if (!next) break;
      timers = timers.filter((t) => t !== next);
      time = next[0];
      next[1]();
    }
    time = end;
    await rest();
  };
  const comment = (text, more) => send.add({ kind: "comment", scope: "c", path: "/new", body: { text }, makes: true, keep: true, ...more });
  const resolve = (on) => send.add({ kind: "state", scope: "c", path: "/comments/{on}/resolve", on, data: "resolved" });
  return { send, calls, events, kept, tick, comment, resolve, texts: (s) => send.over(s, "c").comments.map((c) => c.text) };
};
const ok = (data) => ({ status: 200, data }), late = (ms, w, data) => new Promise((done) => { w.push(() => done(ok(data))); });

test("a change shows before the server answers and stays once until a later state holds it", async () => {
  const w = world((p, b) => ok({ id: 7, text: b.text, sent: b.key }));
  const early = w.send.begin(), op = w.comment("one");
  assert.deepEqual(w.texts({ comments: [] }), ["one"]);
  await w.tick(0);
  assert.equal(await op.over, true);
  assert.deepEqual(w.send.over({ comments: [] }, "c", early).comments.map((c) => c.id), [7]);
  assert.deepEqual(w.send.over({ comments: [{ id: 7, text: "one", sent: "k1" }] }, "c", w.send.begin()).comments.length, 1);
  assert.equal(w.send.list().length, 0);
  assert.equal(w.kept.size, 0);
});

test("the state may hold the change before its answer comes", async () => {
  const held = [], w = world(() => late(0, held, { id: 7 })), op = w.comment("one"), from = op.id;
  await w.tick(0);
  const s = w.send.over({ comments: [{ id: 7, text: "one", sent: "k1" }] }, "c");
  assert.equal(s.comments.length, 1);
  assert.equal(w.send.idOf(from), 7);
  held[0]();
  await w.tick(0);
  assert.deepEqual(w.events.filter((e) => e === "named" || e === "done"), ["named", "done"]);
});

test("what acts on something still being made waits for its real id, and other things do not wait", async () => {
  const held = [], w = world((p) => (p === "/new" ? late(0, held, { id: 7 }) : ok({}))), op = w.comment("one");
  w.resolve(op.id);
  w.resolve(3);
  await w.tick(0);
  assert.deepEqual(w.calls.map((c) => c[0]), ["/new", "/comments/3/resolve"]);
  held[0]();
  await w.tick(0);
  assert.equal(w.calls[2][0], "/comments/7/resolve");
});

test("what the page itself put on the state is not taken for the server's word", async () => {
  const held = [], w = world((p) => (p === "/new" ? late(0, held, { id: 7 }) : ok({ id: 8 }))), s = { comments: [] }, one = w.comment("one");
  w.send.over(s, "c");
  const two = w.comment("two", { on: one.id, path: "/comments/{on}/answer" });
  w.send.over(s, "c");
  w.send.over(s, "c");
  await w.tick(0);
  assert.deepEqual([one.state, two.state, w.kept.size], ["waiting", "waiting", 2]);
  held[0]();
  await w.tick(0);
  assert.deepEqual(w.calls.map((c) => c[0]), ["/new", "/comments/7/answer"]);
});

test("a lost answer is asked again under the same key", async () => {
  const w = world((p, b, n) => (n === 1 ? { status: 0 } : ok({ id: 7 })));
  w.comment("one");
  await w.tick(5000);
  assert.deepEqual(w.calls.map((c) => c[1].key), ["k1", "k1"]);
  assert.equal(w.send.list()[0].state, "done");
});

test("something written that fails for good stays with its text and leaves again when asked or when the server is back", async () => {
  let up = false;
  const w = world(() => (up ? ok({ id: 7 }) : { status: 503 }));
  w.comment("one");
  await w.tick(60000);
  assert.equal(w.send.list()[0].state, "failed");
  assert.deepEqual(w.texts({ comments: [] }), ["one"]);
  assert.equal(w.kept.get("k1").body.text, "one");
  w.send.retry("k1");
  await w.tick(60000);
  assert.equal(w.send.list()[0].state, "failed");
  up = true;
  w.send.wake();
  await w.tick(0);
  assert.equal(w.send.list()[0].state, "done");
  assert.equal(w.kept.size, 0);
});

test("a change with nothing written is taken back", async () => {
  const w = world(() => ({ status: 500 })), s = () => w.send.over({ comments: [{ id: 3, state: "open" }] }, "c").comments[0].state;
  w.resolve(3);
  assert.equal(s(), "resolved");
  await w.tick(10000);
  assert.equal(s(), "open");
  assert.ok(w.events.includes("undone"));
});

test("a closed page sends what it kept when it opens again, in order", async () => {
  const kept = new Map(), a = world(() => new Promise(() => {}), kept), op = a.comment("one");
  a.send.add({ kind: "reply", scope: "c", path: "/comments/{on}/answer", on: op.id, body: { text: "two" }, keep: true });
  await a.tick(0);
  const b = world((p) => ok({ id: p === "/new" ? 7 : 8 }), kept);
  assert.equal(await b.send.load(), 2);
  await b.tick(0);
  assert.deepEqual(b.calls.map((c) => [c[0], c[1].text, c[1].key]), [["/new", "one", "k1"], ["/comments/7/answer", "two", "k2"]]);
  assert.equal(kept.size, 0);
});

test("a change waits for the target still being found", async () => {
  let found;
  const w = world(() => ok({ id: 7 }));
  w.comment("one", { ready: new Promise((done) => { found = done; }) });
  await w.tick(0);
  assert.equal(w.calls.length, 0);
  found({ anchor: "#a" });
  await w.tick(0);
  assert.equal(w.calls[0][1].anchor, "#a");
});

test("only a slow change says it is being sent", async () => {
  const w = world(() => ok({ id: 7 }));
  w.comment("one");
  await w.tick(1000);
  assert.ok(!w.events.includes("slow"));
  const slow = world(() => new Promise(() => {}));
  slow.comment("one");
  await slow.tick(399);
  assert.ok(!slow.events.includes("slow"));
  await slow.tick(1);
  assert.ok(slow.events.includes("slow"));
});

test("forgetting something not made yet forgets what waits for it", async () => {
  const w = world(() => ({ status: 400 })), op = w.comment("one");
  w.resolve(op.id);
  await w.tick(0);
  w.send.drop("k1");
  await w.tick(0);
  assert.equal(w.send.list().length, 0);
  assert.equal(w.calls.length, 1);
});
