/**
 * The one place of the motion of the app, used by the canvas, the home page and the shell of the desktop app. It owns every time, curve and
 * keyframe and puts them in the page as style variables: `--t-*` for times, `--ease*` for curves and `--m-*` for whole named
 * animations. A screen only says which movement it uses. Nothing moves while the effects are off or the page is hidden, and with
 * reduced motion things only fade.
 */
const Motion = (() => {
  const TIMES = { in: 180, out: 120, move: 220, tint: 140, fly: 280, soft: 300, page: 380, far: 420, dim: 600, camera: 700, agent: 750, hold: 1000, travel: 1300, inward: 190, outward: 230, carry: 130, trace: 240, unfold: 260 };
  const CURVES = { "": "cubic-bezier(.2,.8,.2,1)", camera: "cubic-bezier(.65,0,.25,1)", agent: "cubic-bezier(.65,0,.35,1)", flight: "cubic-bezier(.5,0,.3,1)", spring: "cubic-bezier(.2,1.6,.4,1)", dive: "cubic-bezier(.4,0,.15,1)", carry: "cubic-bezier(.4,0,.2,1)", unfold: "cubic-bezier(.3,.1,.2,1)" };
  const STEP = 25, FIRST = 8;

  const NAMED = {
    fade: "enter var(--t-in) var(--ease)", pop: "rise var(--t-in) var(--ease) backwards", "pop-out": "sink var(--t-out) var(--ease) forwards",
    lift: "lift var(--t-in) var(--ease) backwards", side: "side var(--t-in) var(--ease) backwards", "side-out": "side-out var(--t-out) var(--ease) forwards", sheet: "sheet var(--t-soft) var(--ease) backwards", burst: "burst var(--t-move) var(--ease) backwards", climb: "climb 1.8s cubic-bezier(.35,.05,.25,1) infinite",
    orb: "orb 3s linear infinite", halo: "orb 4s linear infinite", breathe: "breathe-light 2.6s ease-in-out infinite alternate", flow: "flow 9s ease-in-out infinite alternate", go: "goa 2.4s linear infinite",
    dot: "dotp 1s ease-in-out infinite", "dot-fast": "dotp .7s ease-in-out infinite", bone: "skl 1.6s linear infinite", pulse: "pulse 1.1s ease-in-out infinite alternate", wait: "tgtWait .7s ease-in-out infinite alternate",
    shine: "tl-shine 1.8s ease-in-out infinite", step: "tl-shine 1.6s ease-in-out infinite", wobble: "wob 2.4s ease-in-out infinite", caret: "blink 1s steps(1) infinite",
    ping: "wave 1.3s ease-out 3", "ping-fast": "wave .9s ease-out 3", "ping-ok": "wave .8s ease-out 2", ring: "ring .7s ease-out both", ripple: "ring .6s ease-out both", snap: "snap .55s var(--ease-spring) both",
    hit: "hit .55s var(--ease-spring)", "pin-hit": "pinhit .6s ease 3", changed: "chg 1.8s ease-out",
    wire: "wire-run 1.3s linear infinite", beat: "beat .7s ease-out 2",
  };

  const KEYFRAMES = `
@keyframes enter { from { opacity: 0; } }
@keyframes rise { from { opacity: 0; scale: .96; } }
@keyframes sink { to { opacity: 0; scale: .96; } }
@keyframes lift { from { opacity: 0; translate: 0 8px; } }
@keyframes side { from { opacity: 0; translate: -8px 0; } }
@keyframes side-out { to { opacity: 0; translate: -8px 0; } }
@keyframes sheet { from { transform: translateY(100%); } }
@keyframes burst { from { transform: translate(var(--dx), var(--dy)) scale(.3); opacity: 0; } }
@keyframes climb { from { transform: translateY(51%); } to { transform: translateY(-49%); } }
@keyframes orb { to { rotate: 1turn; } }
@keyframes breathe-light { from { opacity: .45; } }
@keyframes flow { 0% { transform: translate(-13%, 4%) rotate(-5deg); } 50% { transform: translate(6%, -7%) rotate(4deg); } 100% { transform: translate(15%, 3%) rotate(-3deg); } }
@keyframes goa { from { --a: 200deg; } to { --a: 560deg; } }
@keyframes dotp { 50% { transform: scale(1.6); opacity: .5; } }
@keyframes skl { to { transform: translateX(100%); } }
@keyframes pulse { to { opacity: .45; } }
@keyframes tgtWait { to { opacity: .4; } }
@keyframes tl-shine { from { transform: translateX(-100%); } to { transform: translateX(100%); } }
@keyframes wob { 25% { transform: translate(1.5px, -1px); } 50% { transform: translate(-1px, 1.5px); } 75% { transform: translate(1px, 1px); } }
@keyframes blink { 50% { opacity: 0; } }
@keyframes wave { from { transform: scale(.9); opacity: .9; } to { transform: scale(1.7); opacity: 0; } }
@keyframes ring { from { transform: scale(1); opacity: 1; } to { transform: scale(2.4); opacity: 0; } }
@keyframes snap { 0% { transform: translate(0, -44px) scale(.4); opacity: 0; } 60% { transform: translate(0, -22px) scale(1.06); opacity: 1; } 100% { transform: translate(0, -24px) scale(1); } }
@keyframes hit { 30% { transform: scale(1.12); box-shadow: 0 0 0 8px var(--sel-soft); } }
@keyframes wire-run { to { stroke-dashoffset: -100; } }
@keyframes beat { from { transform: scale(.6); opacity: 1; } to { transform: scale(3.2); opacity: 0; } }
@keyframes pinhit { 50% { box-shadow: 0 0 0 10px color-mix(in srgb, var(--accent) 35%, transparent); } }
@keyframes chg { 0% { box-shadow: 0 0 0 0 var(--sel); } 100% { box-shadow: 0 0 0 22px transparent; } }`;

  const sheet = document.createElement("style"), vars = (name, all, unit = "") => Object.entries(all).map(([k, v]) => `--${name}${k && name !== "ease" ? k : k && "-" + k}: ${v}${unit};`).join(" ");
  sheet.textContent = `:root { ${vars("ease", CURVES)} ${vars("t-", TIMES, "ms")} ${vars("m-", NAMED)} }${KEYFRAMES}`;
  document.head.append(sheet);

  const reduced = matchMedia("(prefers-reduced-motion: reduce)");

  /**
   * Return how much may move now: "full", "fade" with reduced motion, or "off" with the effects off or the page hidden.
   * @returns {string} level
   */
  const level = () => (document.documentElement.dataset.effects === "off" || document.hidden ? "off" : reduced.matches ? "fade" : "full");

  /**
   * Animate `node` through `frames` in one of the named times, with the common curve.
   * @param {Element} node node
   * @param {Object[]} frames keyframes
   * @param {string} [time] name of a time of `TIMES`
   * @param {Object} [extra] further options of Element.animate, such as `delay`, `fill` or an `easing` of `CURVES`
   * @returns {?Animation} the running animation, null when nothing may move
   */
  const play = (node, frames, time = "move", extra) => (level() === "off" ? null : node.animate(frames, { duration: TIMES[time], easing: CURVES[""], ...extra }));

  /**
   * Resolve when the animation `a` ends or is cut short, at once for null.
   * @param {?Animation} a animation, from `play`
   * @returns {Promise<void>}
   */
  const done = (a) => (a ? a.finished.then(() => {}, () => {}) : Promise.resolve());

  const FROM = { pop: { opacity: 0, scale: .96 }, rise: { opacity: 0, translate: "0 8px" }, side: { opacity: 0, translate: "-8px 0" }, fade: { opacity: 0 }, dim: { opacity: .5 } };
  const TO = { opacity: 1, scale: 1, translate: "0 0" };
  const pair = (kind) => { const from = FROM[level() === "fade" && kind !== "dim" ? "fade" : kind]; return [from, Object.fromEntries(Object.keys(from).map((k) => [k, TO[k]]))]; };

  /**
   * Show `node`, already on the page, arriving.
   * @param {Element} node node
   * @param {string} [kind] "pop" grows from 96%, "rise" comes from 8 px below, "side" from 8 px to the left, "fade" only fades and "dim" fades from half
   * @param {Object} [extra] see `play`
   * @returns {?Animation} see `play`
   */
  const enter = (node, kind = "pop", extra) => play(node, pair(kind), "in", extra);

  /**
   * Fade `node` out where it is, from the opacity it has now, and take it off the page. It takes no click meanwhile.
   * @param {HTMLElement} node node
   * @param {string} [kind] see `enter`; it goes the way it came
   * @returns {Promise<void>} resolves once it is gone
   */
  const leave = (node, kind = "pop") => {
    node.inert = true;
    const a = play(node, [{ opacity: getComputedStyle(node).opacity }, FROM[level() === "fade" ? "fade" : kind]], "out", { fill: "forwards" });
    if (!a) { node.remove(); return Promise.resolve(); }
    return done(a).then(() => node.remove());
  };

  /**
   * Show the first eight of `nodes` one after the other, 25 ms apart.
   * @param {Iterable<Element>} nodes nodes, already on the page
   * @param {string} [kind] see `enter`
   * @returns {void}
   */
  const cascade = (nodes, kind = "rise") => { [...nodes].slice(0, FIRST).forEach((n, i) => enter(n, kind, { delay: i * STEP, fill: "backwards" })); };

  const running = new Map();

  /**
   * Play a movement on a node that is built again at each redraw: with `fresh` it starts, and otherwise the one under way for `key`
   * goes on, on the new node, from where it was.
   * @param {string} key name of the movement
   * @param {Element} node node of now
   * @param {boolean} fresh start it
   * @param {function(): Object[]} [frames] keyframes, a fade unless given
   * @returns {void}
   */
  const swap = (key, node, fresh, frames = () => pair("fade")) => {
    if (fresh) running.set(key, { at: performance.now(), frames: frames() });
    const r = running.get(key), past = r ? performance.now() - r.at : 0;
    if (!r) return;
    if (past >= TIMES.in) { running.delete(key); return; }
    const a = play(node, r.frames, "in");
    if (a) a.currentTime = past;
  };

  const roots = new WeakMap(), GONE = ["id", "data-key", "data-id", "data-board", "data-fold", "aria-live", "role"];

  /**
   * Return the layer over `root` that holds the pictures of what left it, laid over the window of `view`.
   * @param {HTMLElement} root root
   * @param {HTMLElement} view scrolling part of the root, or the root
   * @param {Object} st state of the root
   * @returns {HTMLElement} the layer
   */
  const layerOf = (root, view, st) => {
    if (!st.layer) { st.layer = document.createElement("div"); st.layer.inert = true; st.layer.setAttribute("aria-hidden", "true"); }
    if (st.layer.parentNode !== root) root.append(st.layer);
    const page = root === document.body, r = view.getBoundingClientRect(), o = root.getBoundingClientRect();
    Object.assign(st.layer.style, { position: page ? "fixed" : "absolute", zIndex: "4", pointerEvents: "none", overflow: "hidden", margin: "0" },
      page ? { inset: "0" } : { left: r.left - o.left - root.clientLeft + "px", top: r.top - o.top - root.clientTop + "px", width: r.width + "px", height: r.height + "px" });
    return st.layer;
  };

  /**
   * Remember where the keyed nodes of `root` are and return the function that, called once they changed, carries them from there to
   * where they are then. The ones that stay slide. In a column (`kind` "fold"), a new one opens from its top edge and one that left
   * closes the same way, while those under it follow the edge, and one that grew opens the same; in a grid (`kind` "pop") they grow and
   * fade in place. A node may be another one with the same key. Called in the middle of a movement, a node whose place did not change
   * goes on as it was, and any other leaves from where it is seen. A node inside another keyed one moves with it, and the pictures of
   * what is still leaving stay when the change empties the root. A root that was not on the page only shows its content. With light
   * effects nothing opens from its edge, only slides and fades, and with reduced motion what is new fades in and nothing else moves.
   * @param {HTMLElement} root root of the nodes
   * @param {{items: string, key: function(Element): string, view: function(): HTMLElement, kind: string, quiet: boolean}} [o] selector
   *   of the nodes, key of a node, the part of the root that scrolls, how nodes come and go, and whether to change without moving
   * @returns {function(): void} settles the change
   */
  const hold = (root, { items = "[data-key]", key = (n) => n.dataset.key, view = () => root, kind = "fold", quiet = false } = {}) => {
    if (level() === "off") return () => {};
    const st = roots.get(root) || { recs: new Map(), ghosts: new Map(), layer: null };
    roots.set(root, st);
    const seen = !quiet && root.getClientRects().length > 0;

    /**
     * Return the keyed nodes in sight of the page by key, each with its place in the root, its height and the key of the one around it.
     * @returns {Map<string, Object>} places
     */
    const spots = () => {
      const all = new Map(), names = new Map(), o = root.getBoundingClientRect(), v = view(), sx = v ? v.scrollLeft : 0, sy = v ? v.scrollTop : 0;
      for (const n of root.querySelectorAll(items)) {
        const r = n.getBoundingClientRect(), k = key(n);
        if (!r.width || k === undefined || all.has(k) || (st.layer && st.layer.contains(n))) continue;
        const up = n.parentElement.closest(items);
        names.set(n, k);
        all.set(k, { n, x: r.left - o.left, y: r.top - o.top, w: r.width, h: r.height, sx, sy, up: up && names.get(up) });
      }
      return all;
    };

    /**
     * Return how much of the movement `r` is still to go, from 1 to 0.
     * @param {Object} r movement
     * @returns {number} share
     */
    const left = (r) => { const t = r.a.effect && r.a.effect.getComputedTiming(); return t && t.progress !== null ? 1 - t.progress : 0; };
    const before = seen ? spots() : new Map();
    for (const [k, b] of before) {
      const r = st.recs.get(k);
      b.cut = r ? r.cut * left(r) : 0;
      b.op = r && r.op < 1 ? 1 - (1 - r.op) * left(r) : 1;
    }

    return () => {
      const old = new Map([...st.recs].map(([k, r]) => [k, { ...r, past: r.a.currentTime }]));
      for (const r of st.recs.values()) r.a.cancel();
      st.recs.clear();
      if (!seen || !root.getClientRects().length) {
        for (const g of st.ghosts.values()) g.n.remove();
        st.ghosts.clear();
        return;
      }
      if (st.ghosts.size && !st.layer.isConnected) layerOf(root, view() || root, st);
      const now = spots(), fade = level() === "fade", edge = kind === "fold" && !fade && document.documentElement.dataset.effects !== "light", moved = new Map(), fresh = new Set(), o = root.getBoundingClientRect();

      const start = (k, n, r, past) => {
        const from = {}, to = {};
        if (r.dx || r.dy) { from.translate = `${r.dx}px ${r.dy}px`; to.translate = "0 0"; }
        if (r.cut) { from.clipPath = `inset(-20px -20px ${r.cut}px -20px)`; to.clipPath = "inset(-20px -20px 0px -20px)"; }
        if (r.op < 1) { from.opacity = r.op; to.opacity = 1; }
        if (r.small) { from.scale = .96; to.scale = 1; }
        const a = play(n, [from, to], "move");
        if (!a) return;
        if (past) a.currentTime = past;
        const rec = { ...r, a };
        st.recs.set(k, rec);
        a.onfinish = () => { if (st.recs.get(k) === rec) st.recs.delete(k); };
      };

      for (const [k, c] of now) {
        const at = { x: c.x + c.sx, y: c.y + c.sy, h: c.h }, was = old.get(k), g = st.ghosts.get(k), up = moved.get(c.up) || { dx: 0, dy: 0 };
        if (was && Math.abs(was.at.x - at.x) < 1 && Math.abs(was.at.y - at.y) < 1 && Math.abs(was.at.h - at.h) < 1) {
          moved.set(k, { dx: before.has(k) ? before.get(k).x - c.x : 0, dy: before.has(k) ? before.get(k).y - c.y : 0 });
          start(k, c.n, was, was.past);
          continue;
        }
        let b = before.get(k);
        if (g) {
          const r = g.n.getBoundingClientRect();
          b = { x: r.left - o.left, y: r.top - o.top, h: g.h, cut: g.h * (1 - left(g)), op: +getComputedStyle(g.n).opacity };
          g.n.remove();
          st.ghosts.delete(k);
        }
        if (!b) {
          fresh.add(k);
          if (fresh.has(c.up)) continue;
          start(k, c.n, { at, dx: 0, dy: 0, cut: edge ? c.h : 0, op: 0, small: !fade && kind === "pop" }, 0);
          continue;
        }
        const dx = b.x - c.x, dy = b.y - c.y;
        moved.set(k, { dx, dy });
        const r = { at, dx: fade ? 0 : dx - up.dx, dy: fade ? 0 : dy - up.dy, cut: edge ? Math.max(0, c.h - (b.h - b.cut)) : 0, op: b.op };
        if (Math.abs(r.dx) < .5) r.dx = 0;
        if (Math.abs(r.dy) < .5) r.dy = 0;
        if (r.cut < 1) r.cut = 0;
        if (r.dx || r.dy || r.cut || r.op < 1) start(k, c.n, r, 0);
      }

      if (fade) return;
      const v = view() || root, win = v.getBoundingClientRect();
      let layer = null, l = null;
      for (const [k, b] of before) {
        if (now.has(k) || (b.up && before.has(b.up) && !now.has(b.up)) || b.y + o.top > win.bottom || b.y + b.h + o.top < win.top) continue;
        if (!layer) { layer = layerOf(root, v, st); l = layer.getBoundingClientRect(); }
        const n = b.n.cloneNode(true);
        for (const x of [n, ...n.querySelectorAll("*")]) for (const a of GONE) x.removeAttribute(a);
        for (const x of n.querySelectorAll("iframe")) x.remove();
        Object.assign(n.style, { position: "absolute", left: b.x + o.left - l.left + "px", top: b.y + o.top - l.top + "px", width: b.w + "px", height: b.h + "px", margin: "0", boxSizing: "border-box", overflow: "hidden", animation: "none", transition: "none" });
        layer.append(n);
        const a = play(n, [{ opacity: b.op, clipPath: `inset(0 0 ${b.cut}px 0)` }, { opacity: 0, clipPath: `inset(0 0 ${edge ? b.h : b.cut}px 0)` }], edge ? "move" : "out", { fill: "forwards" });
        const g = { n, h: b.h, a };
        st.ghosts.set(k, g);
        done(a).then(() => { n.remove(); if (st.ghosts.get(k) === g) st.ghosts.delete(k); if (!st.ghosts.size && st.layer) st.layer.remove(); });
      }
    };
  };

  /**
   * Run `change`, which redraws or rearranges the keyed nodes of `root`, and animate what it moved (see `hold`).
   * @param {HTMLElement} root root of the nodes
   * @param {function(): void} change the change, applied at once
   * @param {Object} [o] options of `hold`
   * @returns {void}
   */
  const flow = (root, change, o) => { const settle = hold(root, o); change(); settle(); };

  /**
   * Fade out a picture of `node` where it is, before the page hides or removes the node itself. The picture takes no click and carries
   * no id, key or frame.
   * @param {Element} node node that goes
   * @returns {void}
   */
  const vanish = (node) => {
    if (level() === "off") return;
    const r = node.getBoundingClientRect(), n = node.cloneNode(true);
    for (const x of [n, ...n.querySelectorAll("*")]) for (const a of GONE) x.removeAttribute(a);
    for (const x of n.querySelectorAll("iframe")) x.remove();
    n.hidden = false;
    n.setAttribute("aria-hidden", "true");
    Object.assign(n.style, { position: "fixed", left: r.left + "px", top: r.top + "px", width: r.width + "px", height: r.height + "px", margin: "0", zIndex: "60", pointerEvents: "none", boxSizing: "border-box", overflow: "hidden", transform: "none", animation: "none" });
    document.body.append(n);
    leave(n);
  };

  const REST = { translate: "0px 0px", scale: "1", opacity: 1 };

  /**
   * Take `node` from one place to another through a change of what it shows: it goes to `gone`, `change` runs, and it comes from what `from`
   * returns then.
   * @param {Element} node node
   * @param {Object} gone keyframe it leaves to
   * @param {function(): void} change the change, applied while nothing shows
   * @param {function(): Object} from returns the keyframe it arrives from, read after the change
   * @returns {Promise<void>} resolves once it has arrived
   */
  const pass = (node, gone, change, from) => {
    const away = play(node, [REST, gone], "inward", { easing: "ease-in", fill: "forwards" });
    return done(away).then(() => {
      change();
      const first = from();
      if (away) away.cancel();
      return done(play(node, [first, REST], "outward", { easing: CURVES.dive }));
    });
  };

  /**
   * Carry `node`, placed by its left and top, from one point to another, where it stays.
   * @param {HTMLElement} node node
   * @param {{x: number, y: number}} from start, in px
   * @param {{x: number, y: number}} to end, in px
   * @param {number} [ms] time, the one of `TIMES` unless given
   * @returns {Promise<void>} resolves on arrival
   */
  const carry = (node, from, to, ms = TIMES.carry) => {
    const spot = (p) => ({ left: p.x + "px", top: p.y + "px" });
    Object.assign(node.style, spot(to));
    return done(play(node, [spot(from), spot(to)], "carry", { duration: ms, easing: CURVES.carry }));
  };

  /**
   * Draw the line `path` from its start to its end.
   * @param {SVGGeometryElement} path line
   * @param {number} [ms] time, the one of `TIMES` unless given
   * @returns {Promise<void>} resolves once it is whole
   */
  const trace = (path, ms = TIMES.trace) => {
    const len = path.getTotalLength(), strokeDasharray = `${len} ${len}`;
    return done(play(path, [{ strokeDasharray, strokeDashoffset: len }, { strokeDasharray, strokeDashoffset: 0 }], "trace", { duration: ms, easing: "ease-out" }));
  };

  /**
   * Show `node` as it is written: a box grows from its corner to its size, and a text appears from left to right.
   * @param {HTMLElement} node node
   * @param {?{w: number, h: number}} box size of a box in px, null for a text
   * @param {number} ms time
   * @returns {Promise<void>} resolves once it is whole
   */
  const unfold = (node, box, ms) => done(play(node, box ? [{ width: "80px", height: "80px" }, { width: box.w + "px", height: box.h + "px" }]
    : [{ clipPath: "inset(-24px 100% -24px -24px)" }, { clipPath: "inset(-24px -24px -24px -24px)" }], "unfold", { duration: ms, easing: box ? CURVES.unfold : "linear" }));

  return { CURVES, TIMES, level, play, done, enter, leave, cascade, swap, hold, flow, vanish, pass, carry, trace, unfold };
})();
