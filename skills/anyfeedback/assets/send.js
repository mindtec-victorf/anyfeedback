/**
 * What the person does, sent behind the screen: the change shows at once, travels to the server on its own and is taken back when
 * the server refuses it. A screen names each kind of change and says how it shows on a state of the server; everything about
 * sending, waiting, trying again and keeping what was written lives here. Nothing here touches the page, so it runs without one.
 */
const Send = (() => {
  const SLOW = 400, TIMEOUT = 30000, TEXT_WAITS = [1000, 2000, 4000, 8000, 15000], WAITS = [1000, 2000];

  /**
   * Make a set of changes on its way to the server.
   *
   * A change is `{key, kind, scope, on, id, path, body, data, keep, state, slow, answer}`: `key` names this sending, `scope` is the
   * canvas it belongs to, `on` is what it acts on, `id` the provisional id of what it makes, and `data` whatever its kind needs to
   * show it. `{on}` in its path stands for `on` when it leaves. Its `state` is "waiting", "failed" or "done".
   * Changes on the same thing leave one at a time, in order, and one on something still being made waits for its real id. A request
   * without an answer, or answered with a server error, is tried again after a while. A change with `keep` holds something the
   * person wrote: it is kept on disk until the server confirms it
   * and, when it fails for good, stays as "failed". Any other is taken back then. One that makes something carries its key in the body,
   * so a repeated one makes nothing new.
   * @param {Object} env what it runs on: `post(path, body)` resolves to `{status, data}`, status 0 without an answer; `disk` has
   *   `all()`, `put(change)` and `del(key)`, each returning a promise; `wait(ms)` returns a promise; `now()` is in ms and `key()`
   *   makes a new name
   * @returns {{kind: function, add: function, over: function, begin: function, listen: function, load: function, retry: function, drop: function, wake: function, idle: function, idOf: function, list: function}} the set
   */
  const make = (env) => {
    const kinds = {}, listeners = [], real = new Map();
    let ops = [], clock = 0, lastId = 0;

    const tell = (type, op, more) => { for (const f of listeners) f({ type, op, ...more }); };
    const plain = ({ key, kind, scope, on, id, path, body, data, keep, made }) => ({ key, kind, scope, on, id, path, body, data, keep, made });
    const save = (op) => (op.keep ? env.disk.put(plain(op)).catch(() => {}) : Promise.resolve());
    const forget = (op) => (op.keep ? env.disk.del(op.key).catch(() => {}) : Promise.resolve());
    const blocks = (o, op) => o.state !== "done" && op.on != null && (o.id === op.on || (o.on === op.on && o.state !== "failed"));
    const free = (op) => !ops.slice(0, ops.indexOf(op)).some((o) => blocks(o, op));

    /**
     * Take the change `op` as made on the server, which answered `answer`, and give its real id to what waits for it.
     * @param {Object} op change
     * @param {Object} answer what the server holds for it
     * @returns {void}
     */
    const confirm = (op, answer) => {
      if (op.state === "done" || !ops.includes(op)) return;
      op.state = "done";
      op.answer = answer;
      op.end = ++clock;
      const from = op.id, to = answer && answer.id;
      const later = from != null && to != null ? ops.filter((o) => o.on === from) : [];
      if (from != null && to != null) { real.set(from, to); op.id = to; }
      for (const o of later) o.on = to;
      Promise.all(later.map(save)).then(() => forget(op));
      if (from != null && to != null && from !== to) tell("named", op, { from, to });
      op.finish(true);
      tell("done", op);
      go();
    };

    /**
     * Give up on the change `op` for now, answered with `status`: one with something written stays as failed, any other is taken back,
     * without a word when an earlier try may have reached the server.
     * @param {Object} op change
     * @param {number} status status of the last answer, 0 without one
     * @returns {void}
     */
    const giveUp = (op, status) => {
      if (op.state !== "waiting" || !ops.includes(op)) return;
      op.status = status;
      if (op.keep) { op.state = "failed"; tell("failed", op); }
      else { ops = ops.filter((o) => o !== op); tell("undone", op, { quiet: op.unsure && status >= 400 && status < 500 }); }
      op.finish(false);
      go();
    };

    /**
     * Send `op` until the server takes it, refuses it or the tries are over.
     * @param {Object} op change
     * @returns {Promise<void>}
     */
    const run = async (op) => {
      const turn = op.turn = {}, mine = () => op.turn === turn && op.state === "waiting" && ops.includes(op), waits = op.once ? [] : op.keep ? TEXT_WAITS : WAITS;
      if (op.ready) {
        const found = await op.ready.catch(() => null);
        op.ready = null;
        if (found) { Object.assign(op.body, found); await save(op); }
      }
      for (let i = 0; mine(); i++) {
        const r = await env.post(op.path.replace("{on}", encodeURIComponent(op.on)), op.keep || op.id != null ? { ...op.body, key: op.key } : op.body);
        if (!mine()) return;
        if (r.status >= 200 && r.status < 300) return confirm(op, r.data);
        const again = !r.status || r.status >= 500 || r.status === 408 || r.status === 429;
        if (!again || i >= waits.length) return giveUp(op, r.status);
        op.unsure = true;
        if (!op.slow) { op.slow = true; tell("slow", op); }
        await env.wait(waits[i]);
      }
    };

    const go = () => { for (const op of ops) if (op.state === "waiting" && !op.turn && free(op)) run(op); };

    const enter = (op) => {
      op.state = "waiting";
      op.turn = null;
      op.slow = op.unsure = false;
      op.over = new Promise((done) => { op.finish = done; });
      env.wait(SLOW).then(() => { if (op.state === "waiting" && !op.slow) { op.slow = true; tell("slow", op); } });
    };

    /**
     * Say how the changes of kind `name` show on a state: `show(state, op)` puts one there, in place, and may run any number of
     * times on fresh states; `find(state, op)`, for what makes something, returns what the server already holds for it, or nothing.
     * @param {string} name kind
     * @param {{show: function(Object, Object): void, find: (function(Object, Object): (Object|undefined)|undefined)}} how the kind
     * @returns {void}
     */
    const kind = (name, how) => { kinds[name] = how; };

    /**
     * Start a change: it is kept, when it has to be, and sent as soon as nothing before it is in the way.
     * @param {{kind: string, scope: string, path: string, body: (Object|undefined), data: *, on: (string|number|undefined), makes: (boolean|undefined), keep: (boolean|undefined), once: (boolean|undefined), ready: (Promise<?Object>|undefined)}} o
     *   the change; `makes` gives it a provisional id, a number above every real one and above the ones before; `once` sends it
     *   a single time, for what must not be repeated; `ready` is a promise of
     *   fields that go into the body before it leaves
     * @returns {Object} the change, whose `over` is a promise of whether the server took it
     */
    const add = ({ makes, ready, body = {}, on, ...o }) => {
      const op = { ...o, body, ready, on: real.has(on) ? real.get(on) : on, key: env.key(), made: env.now() };
      if (makes) op.id = lastId = Math.max(lastId + 1, Math.round(env.now() * 1000));
      enter(op);
      ops.push(op);
      save(op);
      go();
      return op;
    };

    /**
     * Mark that a state is about to be asked of the server.
     * @returns {number} the moment, for `over`
     */
    const begin = () => ++clock;

    /**
     * Put on `state`, a state of canvas `scope`, every change it may not have yet. The ones it already holds under an id of the server
     * count as confirmed, what an earlier call put there under a provisional id does not, and the ones confirmed before it was asked for are dropped.
     * @param {Object} state state, changed in place
     * @param {string} scope canvas id
     * @param {number} [at] what `begin` returned when it was asked for; without it nothing is dropped
     * @returns {Object} the state
     */
    const over = (state, scope, at = 0) => {
      ops = ops.filter((o) => !(o.state === "done" && o.end < at));
      for (const op of ops.slice()) {
        const k = kinds[op.kind];
        if (op.scope !== scope || !k) continue;
        const held = op.state !== "done" && k.find && k.find(state, op);
        if (held && held.id !== op.id) confirm(op, held);
        k.show(state, op);
      }
      return state;
    };

    /**
     * Bring back what was kept on disk by a page that closed before the server confirmed it, and send it.
     * @returns {Promise<number>} how many came back
     */
    const load = async () => {
      const kept = (await env.disk.all().catch(() => [])).filter((k) => !ops.some((o) => o.key === k.key)).sort((a, b) => a.made - b.made);
      for (const op of kept) { enter(op); if (op.id > lastId) lastId = op.id; }
      ops = [...kept, ...ops];
      if (kept.length) tell("loaded", null);
      go();
      return kept.length;
    };

    /**
     * Send the failed change named `key` again.
     * @param {string} key change
     * @returns {void}
     */
    const retry = (key) => {
      const op = ops.find((o) => o.key === key && o.state === "failed");
      if (!op) return;
      enter(op);
      tell("retry", op);
      go();
    };

    /**
     * Forget the change named `key` and everything that waits for what it makes.
     * @param {string} key change
     * @returns {void}
     */
    const drop = (key) => {
      const op = ops.find((o) => o.key === key);
      if (!op) return;
      const gone = ops.filter((o) => o === op || (op.id != null && o.on === op.id));
      ops = ops.filter((o) => !gone.includes(o));
      for (const o of gone) { forget(o); o.finish(false); }
      go();
    };

    /**
     * Send again every change that failed because the server did not answer or broke.
     * @returns {void}
     */
    const wake = () => { for (const o of ops.slice()) if (o.state === "failed" && !(o.status >= 400 && o.status < 500)) retry(o.key); };

    return {
      kind, add, begin, over, load, retry, drop, wake,
      listen: (f) => { listeners.push(f); },
      idle: () => Promise.all(ops.filter((o) => o.state === "waiting").map((o) => o.over)),
      idOf: (id) => (real.has(id) ? real.get(id) : id),
      list: () => ops.slice(),
    };
  };

  /**
   * Keep changes in the browser, in the IndexedDB database `anyfeedback.send`.
   * @returns {{all: function(): Promise<Object[]>, put: function(Object): Promise<void>, del: function(string): Promise<void>}} disk
   */
  const browserDisk = () => {
    let opened = null;
    const db = () => opened || (opened = new Promise((ok, no) => {
      const r = indexedDB.open("anyfeedback.send", 1);
      r.onupgradeneeded = () => r.result.createObjectStore("changes", { keyPath: "key" });
      r.onsuccess = () => ok(r.result);
      r.onerror = () => no(r.error);
    }));
    const ask = (mode, act) => db().then((d) => new Promise((ok, no) => {
      const t = d.transaction("changes", mode), r = act(t.objectStore("changes"));
      t.oncomplete = () => ok(r.result);
      t.onerror = t.onabort = () => no(t.error);
    }));
    return { all: () => ask("readonly", (s) => s.getAll()), put: (o) => ask("readwrite", (s) => s.put(o)), del: (key) => ask("readwrite", (s) => s.delete(key)) };
  };

  /**
   * Post `body` as JSON to `path`; a small one still arrives when the page closes meanwhile.
   * @param {string} path route
   * @param {Object} body JSON body
   * @returns {Promise<{status: number, data: ?Object}>} answer, status 0 when none came in 30 s
   */
  const browserPost = async (path, body) => {
    const text = JSON.stringify(body);
    try {
      const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: text, keepalive: text.length < 15000, signal: AbortSignal.timeout(TIMEOUT) });
      return { status: r.status, data: r.ok ? await r.json().catch(() => null) : null };
    } catch (e) { return { status: 0, data: null }; }
  };

  return {
    make,
    browser: () => make({
      post: browserPost, disk: browserDisk(), now: () => Date.now(), wait: (ms) => new Promise((done) => setTimeout(done, ms)),
      key: () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join(""),
    }),
  };
})();
