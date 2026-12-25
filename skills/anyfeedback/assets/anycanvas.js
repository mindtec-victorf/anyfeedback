(() => {
  const CSS = ".ac-world{position:absolute;left:0;top:0;transform-origin:0 0}"
    + ".ac-node{position:absolute;top:0}"
    + ".ac-label{font:600 14px system-ui,sans-serif;color:var(--ac-muted,#6b7280);height:26px;margin:0 0 12px 4px;white-space:nowrap}"
    + ".ac-handle{cursor:grab;user-select:none}"
    + ".ac-node iframe{display:block;border:0;border-radius:14px;background:#fff;width:100%;height:100%}"
    + ".ac-group{position:absolute;z-index:0;border-radius:14px;background:var(--ac-group,rgba(127,127,127,.09));border:1px dashed var(--ac-group-line,rgba(127,127,127,.35));pointer-events:none}"
    + ".ac-edges{position:absolute;left:0;top:0;width:1px;height:1px;overflow:visible;pointer-events:none;z-index:2;--ac-w:min(max(4px,calc(1.5px * var(--inv,1))),calc(2px * var(--inv,1)))}"
    + ".ac-ln{fill:none;stroke:var(--ac-line,#0d99ff);stroke-width:var(--ac-w);pointer-events:none}"
    + ".ac-over{opacity:.4}"
    + "#ac-arrow path{fill:var(--ac-line,#0d99ff);fill:context-stroke}"
    + ".ac-edge-dot{r:calc(5px * var(--inv,1));fill:var(--ac-edge,#0d99ff);stroke:#fff;stroke-width:calc(2px * var(--inv,1));pointer-events:none}"
    + ".ac-edge-hit{fill:none;stroke:transparent;stroke-width:max(24px,calc(18px * var(--inv,1)));pointer-events:stroke;cursor:pointer}"
    + ".ac-edge-label{position:absolute;z-index:3;transform:translate(-50%,-50%) scale(var(--inv,1));font:600 12px system-ui,sans-serif;color:var(--ac-muted,#6b7280);"
    + "width:max-content;max-width:max(96px,calc(var(--room,240) * 1px / var(--inv,1)));text-align:center;"
    + "background:var(--ac-bg,#fff);border-radius:4px;padding:2px 6px;cursor:pointer;"
    + "opacity:0;pointer-events:none;transition:opacity .12s}"
    + ".ac-edge-label.ac-show{opacity:1;pointer-events:auto}"
    + ".ac-jump{stroke-dasharray:calc(var(--ac-w) * 3.4)}"
    + ".ac-ln,.ac-edge-dot,.ac-edge-label{transition:opacity .15s}"
    + ".ac-focus:not(.ac-lit) :is(.ac-ln,.ac-edge-dot):not([data-lit]){opacity:.12}.ac-focus:not(.ac-lit) .ac-over:not([data-lit]){opacity:.05}"
    + ".ac-ln:is(.ac-hover,.ac-focus [data-lit]){stroke:var(--ac-edge,#0d99ff);stroke-width:calc(var(--ac-w) * 1.35)}.ac-focus .ac-edge-label[data-lit]{opacity:1}"
    + ".ac-story [data-main]{display:none!important}"
    + ".ac-wire.ac-ln{stroke:var(--ac-wire,#747a88);--ac-w:calc(1.5px * var(--inv,1))}.ac-wire.ac-ln.ac-hover{stroke:var(--ac-hot,#5aa7ff)}.ac-wire.ac-ln[data-on]{stroke:#e4e8f2}"
    + ".ac-edge-dot.ac-wire:not(.ac-port){display:none}.ac-ln.ac-page[data-on]{stroke:var(--ac-hot,#5aa7ff);stroke-width:calc(var(--ac-w) * 1.35)}.ac-flow{fill:none;stroke:url(#ac-live);stroke-width:calc(3px * var(--inv,1));stroke-linecap:round;stroke-dasharray:22 100;stroke-dashoffset:22;opacity:0;pointer-events:none}"
    + ".ac-flow[data-on]{opacity:1;animation:ac-flow 1.3s linear infinite}@keyframes ac-flow{to{stroke-dashoffset:-100}}"
    + ".ac-edge-label.ac-wire{opacity:1;transform:translate(-50%,-50%);font:400 calc(11px * var(--ac-u,1)) ui-monospace,monospace;padding:calc(2px * var(--ac-u,1)) calc(5px * var(--ac-u,1));border-radius:calc(4px * var(--ac-u,1));max-width:none;white-space:nowrap;pointer-events:none}"
    + ".ac-node.ac-card{z-index:3}.ac-gate text{font:700 calc(10px * var(--ac-u,1)) system-ui,sans-serif;fill:#0c0d10;text-anchor:middle;dominant-baseline:central}.ac-gate{pointer-events:auto}"
    + ".ac-lit :is(.ac-wire,.ac-ln,.ac-edge-dot,.ac-gate,.ac-node):not([data-on],.ac-flow,.ac-edge-hit){opacity:.26}.ac-gate,.ac-node{transition:opacity .2s}"
    + "@media (prefers-reduced-motion:reduce){.ac-flow[data-on]{opacity:0}}"
    + ".ac-edge-label[data-logic]:hover::after{content:attr(data-logic);position:absolute;left:50%;top:calc(100% + 6px);transform:translateX(-50%);"
    + "font:500 12px system-ui,sans-serif;color:#fff;background:#111827;border-radius:6px;padding:6px 9px;white-space:nowrap}";
  const SVG = "http://www.w3.org/2000/svg";

  /**
   * Add the AnyCanvas stylesheet to the document once.
   * @returns {void}
   */
  const style = () => {
    if (document.getElementById("ac-style")) return;
    const s = document.createElement("style");
    s.id = "ac-style";
    s.textContent = CSS;
    document.head.append(s);
  };

  /**
   * Map a key and its modifiers to a camera action: Ctrl or Cmd with = + - 0 zoom in, out and to 100%,
   * Shift+1 fits everything and Shift+0 goes to 100%.
   * @param {{code: string, ctrl: boolean, shift: boolean}} k KeyboardEvent.code and whether Ctrl/Cmd and Shift are held
   * @returns {("in"|"out"|"100"|"fit"|null)} action name, or null for any other key
   */
  const shortcut = (k) => {
    if (k.ctrl && (k.code === "Equal" || k.code === "NumpadAdd")) return "in";
    if (k.ctrl && (k.code === "Minus" || k.code === "NumpadSubtract")) return "out";
    if (k.ctrl && (k.code === "Digit0" || k.code === "Numpad0")) return "100";
    if (k.shift && !k.ctrl && k.code === "Digit1") return "fit";
    if (k.shift && !k.ctrl && k.code === "Digit0") return "100";
    return null;
  };

  const HOP = 24;

  /**
   * Split the horizontal or vertical line from `a` to `z` where it enters or leaves one of `rects`.
   * @param {{x: number, y: number}} a line start
   * @param {{x: number, y: number}} z line end
   * @param {Array<{l: number, t: number, r: number, b: number}>} rects areas
   * @returns {Array<{a: {x: number, y: number}, z: {x: number, y: number}, over: boolean}>} stretches from `a` to `z`, with
   *   whether each runs over an area; empty when the two points are the same
   */
  const stretches = (a, z, rects) => {
    const len = Math.hypot(z.x - a.x, z.y - a.y), out = [];
    if (!len) return out;
    const v = { x: (z.x - a.x) / len, y: (z.y - a.y) / len };
    const cuts = rects.flatMap((o) => (v.x ? (a.y > o.t && a.y < o.b ? [(o.l - a.x) * v.x, (o.r - a.x) * v.x] : [])
      : a.x > o.l && a.x < o.r ? [(o.t - a.y) * v.y, (o.b - a.y) * v.y] : [])).filter((d) => d > 0 && d < len).sort((m, n) => m - n);
    let from = 0, p = a;
    for (const d of [...cuts, len]) {
      const e = d === len ? z : { x: a.x + v.x * d, y: a.y + v.y * d }, m = { x: a.x + v.x * (from + d) / 2, y: a.y + v.y * (from + d) / 2 };
      if (d > from) out.push({ a: p, z: e, over: rects.some((o) => m.x > o.l && m.x < o.r && m.y > o.t && m.y < o.b) });
      from = d;
      p = e;
    }
    return out;
  };

  /**
   * Return the SVG paths of a line through the corner points `q`, whose corners are rounded with a radius of up to 12 px, never
   * more than half of either segment around a corner. The parts over `rects`, the hops and the rest are three paths, so each
   * can look its own way. A hop is an arc that bulges up over the crossings of a horizontal segment; hops that would touch
   * become one wider arc.
   * @param {Array<{x: number, y: number}>} q corner points
   * @param {Array<{i: number, x: number, r: number}>} [marks] crossings on segment `i` (from q[i] to q[i + 1]): where, and the
   *   radius of the hop
   * @param {Array<{l: number, t: number, r: number, b: number}>} [rects] areas the line runs over
   * @returns {{line: string, over: string, hop: string, last: ("line"|"over")}} SVG path data of each part, empty when there is
   *   none, and the part that holds the end
   */
  const rounded = (q, marks = [], rects = []) => {
    const out = { line: "", over: "", hop: "", last: "line" };
    let at = q[0], pen = "";
    const put = (name, cmd, z) => {
      if (pen !== name) out[name] += `M${at.x} ${at.y}`;
      out[name] += cmd;
      pen = name;
      at = z;
    };
    const straight = (z) => { for (const s of stretches(at, z, rects)) put(s.over ? "over" : "line", `L${s.z.x} ${s.z.y}`, s.z); };
    const hops = (i) => {
      const dir = Math.sign(q[i + 1].x - q[i].x), arcs = [];
      for (const m of marks.filter((n) => n.i === i).sort((a, b) => a.x - b.x)) {
        const prev = arcs[arcs.length - 1];
        if (prev && m.x - m.r <= prev.r) prev.r = Math.max(prev.r, m.x + m.r); else arcs.push({ l: m.x - m.r, r: m.x + m.r });
      }
      for (const { l, r } of dir > 0 ? arcs : arcs.reverse()) {
        const y = q[i].y, w = (r - l) / 2, end = dir > 0 ? r : l;
        straight({ x: dir > 0 ? l : r, y });
        put("hop", `A${w} ${Math.min(w, HOP)} 0 0 ${dir > 0 ? 1 : 0} ${end} ${y}`, { x: end, y });
      }
    };
    for (let i = 1; i < q.length - 1; i++) {
      const a = q[i - 1], b = q[i], c = q[i + 1], la = Math.hypot(b.x - a.x, b.y - a.y), lc = Math.hypot(c.x - b.x, c.y - b.y);
      const r = Math.min(12, la / 2, lc / 2);
      hops(i - 1);
      if (!r) continue;
      straight({ x: b.x + ((a.x - b.x) / la) * r, y: b.y + ((a.y - b.y) / la) * r });
      const z = { x: b.x + ((c.x - b.x) / lc) * r, y: b.y + ((c.y - b.y) / lc) * r };
      put(rects.some((o) => b.x > o.l && b.x < o.r && b.y > o.t && b.y < o.b) ? "over" : "line", `Q${b.x} ${b.y} ${z.x} ${z.y}`, z);
    }
    hops(q.length - 2);
    straight(q[q.length - 1]);
    out.last = pen === "over" ? "over" : "line";
    return out;
  };

  /**
   * Return the SVG paths of every route in `routes`, in the same order (see `rounded`). Where a horizontal segment of one
   * crosses a vertical segment of another, at least 20 px from the ends of both, the horizontal one hops over it, with a
   * radius of HOP px or less near its ends.
   * @param {Array<Array<{x: number, y: number}>>} routes corner points of each route
   * @param {Array<{l: number, t: number, r: number, b: number}>} [rects] areas the lines run over
   * @returns {Array<{line: string, over: string, hop: string, last: ("line"|"over")}>} SVG path data of each route
   */
  const paths = (routes, rects = []) => {
    const segs = routes.map((q) => q.slice(1).map((b, i) => ({ i, a: q[i], b })));
    const room = (v, a, b) => Math.min(v - Math.min(a, b), Math.max(a, b) - v);
    return routes.map((q, k) => {
      const marks = [];
      for (const s of segs[k].filter((n) => n.a.y === n.b.y)) for (const t of segs.filter((_, j) => j !== k).flat()) {
        const free = room(t.a.x, s.a.x, s.b.x);
        if (t.a.x === t.b.x && free > 20 && room(s.a.y, t.a.y, t.b.y) > 20) marks.push({ i: s.i, x: t.a.x, r: Math.min(HOP, free - 12) });
      }
      return rounded(q, marks, rects);
    });
  };

  /**
   * Mount AnyCanvas, a stateless infinite canvas, inside `stage`, on a world element that a camera pans and
   * zooms (scale 0.02 to 8). Without edges, nodes sit left to right, `gap` px apart. With edges, each screen goes
   * to the column of its longest path from a start screen (edges that close a cycle do not count), columns sit
   * 3 × `gap` apart, and screens of one column stack top to bottom in node order. A node whose `group` is another
   * node's id is a variant of that screen and sits right of it, in its row. A node with both `x` and `y` stays there.
   * Each edge is a line with right-angle, slightly rounded corners, drawn above the nodes, fainter where it runs over one, with a dot at its
   * start and an arrowhead at its end; line, dot and arrowhead grow with the zoom and never get thinner than 1.5 px on screen; `setLook` sets the colors and the symbol drawn where two or more edges meet a node
   * marked `join`. It leaves the right border of its source group, from the group's chosen
   * variant (state "chosen") or the screen itself, and reaches the left border of its target screen at the start's
   * height; when the target lies left of the source group, it runs below both, from the bottom of the source to the
   * bottom of the target. `setPort` moves an edge's start to a point inside the source. An edge's label chip keeps
   * its screen size, shows only while the edge or the label is hovered, and shows the edge's `logic`
   * when hovered. Dragging a node by an `.ac-handle` inside it (the default label is one) moves it while the others make room (see `grab`), emits `node-drag`
   * with {id, x, y} at each step and, on release, `node-move` with {id, x, y} for it and for each node that made room; the page keeps those positions by passing them back as the nodes' `x` and `y`. Clicking an edge emits `edge-click` and right-clicking it emits `edge-contextmenu`, both with
   * {id, t, event}, `t` being the position along the edge from 0 to 1. The canvas keeps no data and talks to no
   * server; the page owns the nodes and the input events and calls the handle's methods.
   * The world element is the stage's `.ac-world` child when the page already has one, otherwise a new one.
   * Without `renderNode`, each node is a section with a label and a sandboxed iframe of `src` or `srcdoc`;
   * with it, the canvas creates an empty section and calls `renderNode(node, section, isNew)` on every set.
   * The handle exposes `cam` {x, y, s}, `userCam` (true once the person moved the camera), `world`, and
   * set, fit, look, setLook, focus, story, path, panBy, shift, zoomAt, wheel, key, toScreen, toWorld, box, nodeEl, edgePoint, setPort, grab and on.
   * The screens of the main path come first in their columns, so the path reads as one row; an edge that skips a column or
   * goes back is dashed. Hovering a screen puts it in focus (see `focus`).
   * @param {HTMLElement} stage element that clips the canvas; its size is the viewport of the camera
   * @param {{nodes: Array<{id: string, label?: string, src?: string, srcdoc?: string, width: number, height: number, x?: number, y?: number, group?: string, state?: string, join?: ("all"|"any")}>, edges?: Array<{id: string, from: string, to: string, label?: string, logic?: string, color?: string}>, gap?: number, labelHeight?: number, renderNode?: function(Object, HTMLElement, boolean): void, invUsers?: string, extra?: function(): Array<{x: number, y: number, w: number, h: number}>, busy?: function(): boolean}} opts
   *   nodes and edges to show; gap between nodes (80); height of the label above each node (40); node renderer; CSS selector of
   *   the elements under the stage that size themselves by `--inv`, besides the edges (see `setInv`); whether the person is in something a move of the camera would close, which
   *   makes the refit after a layout change wait
   * @returns {Object} canvas handle
   */
  const mount = (stage, opts) => {
    style();
    const gap = opts.gap == null ? 80 : opts.gap;
    const labelHeight = opts.labelHeight == null ? 40 : opts.labelHeight;
    const unit = opts.unit || 1;
    stage.style.setProperty("--ac-u", String(unit));
    const world = stage.querySelector(":scope > .ac-world") || stage.appendChild(document.createElement("div"));
    world.classList.add("ac-world");
    const els = new Map();
    const boxes = new Map();
    const handlers = {};
    const svg = document.createElementNS(SVG, "svg");
    svg.setAttribute("class", "ac-edges");
    svg.innerHTML = '<defs><marker id="ac-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="5" markerHeight="5" orient="auto-start-reverse">'
      + '<path d="M0 0L10 5L0 10z"/></marker><marker id="ac-point" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto-start-reverse">'
      + '<path d="M1 1l6 3-6 3" fill="none" stroke="context-stroke" stroke-width="1.5"/></marker><linearGradient id="ac-live" gradientUnits="userSpaceOnUse" y1="0" y2="0">'
      + '<stop stop-color="#5aa7ff"/><stop offset=".45" stop-color="#b06bff"/><stop offset=".75" stop-color="#ff5c8a"/><stop offset="1" stop-color="#ffb347"/></linearGradient></defs>';
    world.prepend(svg);
    const edgeEls = new Map();
    const curves = new Map();
    const ports = new Map();
    const heading = new Map();
    const arrival = new Map();
    const merging = new Map();
    const markers = new Set();
    const joinLayer = document.createElementNS(SVG, "g");
    joinLayer.setAttribute("class", "ac-joins");
    svg.append(joinLayer);
    let skin = { join: "uml", colors: "one", palette: null, words: { all: "AND", any: "OR" } };
    let nodes = [], edges = [], origin = { x: 0, y: 0 }, lit = null, layoutKey = "", fitTimer = 0, main = [], steps = new Map(), rankOf = new Map(), focused = null, held = null;
    const c = { cam: { x: 0, y: 0, s: 1 }, userCam: false, world };

    /**
     * Call every handler registered for `event` with `data`.
     * @param {string} event event name
     * @param {Object} data event payload
     * @returns {void}
     */
    const emit = (event, data) => { for (const fn of handlers[event] || []) fn(data); };

    let inv = 1, stageInv = 1, invTimer = 0, invAt = 0, glide = null;

    const INV_USERS = ".ac-edges, .ac-edge-label" + (opts.invUsers ? ", " + opts.invUsers : "");

    /**
     * Write `--inv` (1 / scale) on the elements that size themselves by it (the edge layer, the edge labels and the elements
     * matching `opts.invUsers`), and, when `all` is true, on the stage too, which every element under it inherits; note when.
     * A write on the stage restyles the whole world, so while the camera moves only the users get it.
     * @param {boolean} all whether the stage gets it too
     * @returns {void}
     */
    const setInv = (all) => {
      invTimer = 0;
      inv = 1 / c.cam.s;
      invAt = performance.now();
      if (all) { stageInv = inv; stage.style.setProperty("--inv", String(inv)); }
      for (const n of stage.querySelectorAll(INV_USERS)) n.style.setProperty("--inv", String(inv));
    };

    /**
     * Write the camera to the world transform and emit `camera`. `--inv` is written everywhere at once for an animated move and
     * 150 ms after the last move; between, while the camera moves, it is written on its users alone (see `setInv`) when it is
     * 10% or more off and was last written 150 ms or more ago.
     * @param {boolean} anim whether the move animates; the world carries the class `ac-anim` while it does
     * @returns {void}
     */
    const apply = (anim) => {
      world.classList.toggle("ac-anim", !!anim);
      world.style.transform = `translate(${c.cam.x}px, ${c.cam.y}px) scale(${c.cam.s})`;
      const want = 1 / c.cam.s;
      clearTimeout(invTimer);
      if (anim) setInv(true);
      else {
        if (Math.abs(want / inv - 1) >= 0.1 && performance.now() - invAt >= 150) setInv(false);
        if (want !== stageInv) invTimer = setTimeout(() => setInv(true), 150);
      }
      emit("camera", { x: c.cam.x, y: c.cam.y, s: c.cam.s });
    };

    /**
     * Create the section of node `n` on first sight, place it at `at`, record its world box, then fill it:
     * through `renderNode` when the canvas has one, otherwise with its label and a sandboxed iframe sized
     * to the node that loads `srcdoc` or `src` only when they changed.
     * @param {{id: string, label?: string, src?: string, srcdoc?: string, width: number, height: number}} n node
     * @param {{x: number, y: number}} at world position
     * @returns {void}
     */
    const draw = (n, at) => {
      let el = els.get(n.id);
      const isNew = !el;
      if (isNew) {
        el = document.createElement("section");
        el.className = "ac-node";
        el.dataset.id = n.id;
        world.append(el);
        els.set(n.id, el);
      }
      el.style.left = at.x + "px";
      el.style.top = at.y + "px";
      boxes.set(n.id, { x: at.x, y: at.y, w: n.width, h: n.height });
      if (opts.renderNode) return opts.renderNode(n, el, isNew);
      if (isNew) {
        const label = document.createElement("div");
        label.className = "ac-label ac-handle";
        const frame = document.createElement("iframe");
        frame.setAttribute("sandbox", "allow-scripts");
        el.append(label, frame);
      }
      el.querySelector(".ac-label").textContent = n.label || "";
      const frame = el.querySelector("iframe");
      frame.style.width = n.width + "px";
      frame.style.height = n.height + "px";
      if (n.srcdoc != null && frame.srcdoc !== n.srcdoc) frame.srcdoc = n.srcdoc;
      else if (n.src && frame.getAttribute("src") !== n.src) frame.src = n.src;
    };

    /**
     * Return the position of every node while some are held (see `grab`): the held ones exactly where the person has them, and
     * the others where they were when the drag started, or at their entry in `pos` when they came later. Taking those from the nearest to
     * the held ones to the farthest, one that overlaps a node already placed (label included) moves along one axis, by the
     * shortest way that leaves it `gap` px or more from every node already placed.
     * @param {Map<string, {x: number, y: number}>} pos position by node id without the drag
     * @returns {Map<string, {x: number, y: number}>} position by node id
     */
    const makeRoom = (pos) => {
      const at = new Map(), placed = [];
      const free = (x, y, w, h, m) => !placed.some((q) => x < q.x + q.w + m && x + w + m > q.x && y < q.y + q.h + m && y + h + m > q.y);
      const put = (n, p) => { at.set(n.id, p); placed.push({ x: p.x, y: p.y, w: n.width, h: n.height + labelHeight }); };
      for (const n of nodes) if (held.at.has(n.id)) put(n, held.at.get(n.id));
      const away = (n, p) => Math.min(...placed.map((q) => Math.hypot(Math.max(0, q.x - p.x - n.width, p.x - q.x - q.w), Math.max(0, q.y - p.y - n.height - labelHeight, p.y - q.y - q.h))));
      const rest = nodes.filter((n) => !held.at.has(n.id)).map((n) => ({ n, p: held.base.get(n.id) || pos.get(n.id) }));
      for (const r of rest) r.far = away(r.n, r.p);
      for (const { n, p } of rest.sort((a, b) => a.far - b.far)) {
        const w = n.width, h = n.height + labelHeight;
        if (free(p.x, p.y, w, h, 0)) { put(n, p); continue; }
        const ways = placed.flatMap((q) => [{ x: q.x - w - gap, y: p.y }, { x: q.x + q.w + gap, y: p.y }, { x: p.x, y: q.y - h - gap }, { x: p.x, y: q.y + q.h + gap }]);
        const cost = (o) => Math.abs(o.x - p.x) + Math.abs(o.y - p.y);
        put(n, ways.sort((a, b) => cost(a) - cost(b)).find((o) => free(o.x, o.y, w, h, gap)));
      }
      return at;
    };

    /**
     * Compute the world position of every node. Without edges, nodes form one row, `gap` px apart. With edges,
     * each screen takes the column of its longest path from the screens nobody points to (edges that close a
     * cycle do not count); columns sit 3 × `gap` apart, screens of a column stack in node order with their
     * label height and `gap` between them, and variants follow their screen to the right, `gap` px apart.
     * A node marked `diamond` sits level with the middle of the node its first incoming edge leaves from. A node with both `x`
     * and `y` starts there. Then no two nodes overlap: taking first the nodes with both `x` and `y`, then the others, each from top to bottom and left to
     * right, a node that overlaps one already placed (label included) moves right or down, whichever is the shorter move,
     * to sit `gap` px past it, until it overlaps none. While nodes are held (see `grab`), `makeRoom` places them all instead.
     * @returns {Map<string, {x: number, y: number}>} position by node id
     */
    const columns = (nodes, edges) => {
      const pos = new Map();
      if (!edges.length) {
        let x = 0;
        for (const n of nodes) { pos.set(n.id, { x, y: 0 }); x += n.width + gap; }
      } else {
        const byId = new Map(nodes.map((n) => [n.id, n]));
        const heads = nodes.filter((n) => !n.group || !byId.has(n.group));
        const out = new Map(heads.map((n) => [n.id, []]));
        const into = new Set();
        for (const e of edges) if (out.has(e.from) && out.has(e.to) && e.from !== e.to) { out.get(e.from).push(e.to); into.add(e.to); }
        const seen = new Map(), forward = [];
        const visit = (id) => {
          seen.set(id, 1);
          for (const t of out.get(id)) {
            if (seen.get(t) === 1) continue;
            forward.push([id, t]);
            if (!seen.has(t)) visit(t);
          }
          seen.set(id, 2);
        };
        for (const n of heads) if (!into.has(n.id) && !seen.has(n.id)) visit(n.id);
        for (const n of heads) if (!seen.has(n.id)) visit(n.id);
        const rank = new Map(heads.map((n) => [n.id, 0]));
        for (let i = 0; i < heads.length; i++) for (const [f, t] of forward) rank.set(t, Math.max(rank.get(t), rank.get(f) + 1));
        rankOf = rank;
        const first = heads.find((n) => !into.has(n.id)) || heads[0];
        main = first ? [first.id] : [];
        const depth = new Map();
        for (const n of heads.slice().sort((p, q) => rank.get(q.id) - rank.get(p.id))) {
          depth.set(n.id, Math.max(0, ...forward.filter(([f]) => f === n.id).map(([, t]) => 1 + (depth.get(t) || 0))));
        }
        for (let cur = main[0]; cur;) {
          const next = forward.filter(([f, t]) => f === cur && rank.get(t) === rank.get(cur) + 1 && !main.includes(t)).map(([, t]) => t);
          cur = next.reduce((best, t) => (best === undefined || depth.get(t) > depth.get(best) ? t : best), undefined);
          if (cur) main.push(cur);
        }
        steps = new Map();
        const base = new Map(), letters = new Map();
        for (const id of main) {
          const n = byId.get(id);
          if (n.diamond || n.card) base.set(id, String(steps.size || ""));
          else { steps.set(id, String(steps.size + 1)); base.set(id, String(steps.size)); }
        }
        for (const n of heads.slice().sort((a, b) => rank.get(a.id) - rank.get(b.id))) {
          if (base.has(n.id)) continue;
          const from = forward.find(([f, t]) => t === n.id && base.has(f));
          const b = from ? base.get(from[0]) : "";
          base.set(n.id, b);
          if (!b || n.diamond || n.card) continue;
          const k = (letters.get(b) || 0) + 1;
          letters.set(b, k);
          steps.set(n.id, b + String.fromCharCode(96 + Math.min(k, 26)));
        }
        const cells = heads.map((h) => {
          const members = nodes.filter((n) => n.group === h.id);
          return { h, members, w: members.reduce((t, m) => t + gap + m.width, h.width), hgt: Math.max(h.height, ...members.map((m) => m.height)) };
        });
        const cols = [];
        for (const cell of cells) (cols[rank.get(cell.h.id)] = cols[rank.get(cell.h.id)] || []).push(cell);
        for (const col of cols) if (col) col.sort((a, b) => main.includes(b.h.id) - main.includes(a.h.id));
        let x = 0;
        for (const col of cols) {
          if (!col) continue;
          let y = 0;
          for (const cell of col) {
            pos.set(cell.h.id, { x, y });
            let vx = x + cell.h.width + gap;
            for (const m of cell.members) { pos.set(m.id, { x: vx, y }); vx += m.width + gap; }
            y += cell.hgt + labelHeight + gap;
          }
          x += Math.max(...col.map((cell) => cell.w)) + 3 * gap;
        }
      }
      for (const n of nodes) {
        const e = n.diamond && edges.find((x) => x.to === n.id && pos.has(x.from));
        const src = e && nodes.find((x) => x.id === e.from);
        if (src && pos.has(n.id)) pos.get(n.id).y = pos.get(src.id).y + src.height / 2 - n.height / 2;
      }
      for (const n of nodes) if (n.x != null && n.y != null) pos.set(n.id, { x: n.x, y: n.y });
      return pos;
    };

    /**
     * Move the nodes of `pos` that overlap another one, labels included, right or down until they are `gap` px away from it, those
     * with a position of their own staying put before the others.
     * @param {Array<Object>} nodes nodes to settle
     * @param {Map<string, {x: number, y: number}>} pos position by node id, changed in place
     * @returns {Map<string, {x: number, y: number}>} `pos`
     */
    const settle = (nodes, pos) => {
      const placed = [], fixed = (n) => n.x != null && n.y != null;
      const order = nodes.slice().sort((a, b) => fixed(b) - fixed(a) || pos.get(a.id).y - pos.get(b.id).y || pos.get(a.id).x - pos.get(b.id).x);
      for (const n of order) {
        const p = Object.assign({}, pos.get(n.id)), w = n.width, h = n.height + labelHeight;
        for (let hit = true; hit;) {
          hit = false;
          for (const q of placed) {
            if (p.x < q.x + q.w && p.x + w > q.x && p.y < q.y + q.h && p.y + h > q.y) {
              const dx = q.x + q.w + gap - p.x, dy = q.y + q.h + gap - p.y;
              if (dx <= dy) p.x += dx; else p.y += dy;
              hit = true;
            }
          }
        }
        pos.set(n.id, p);
        placed.push({ x: p.x, y: p.y, w, h });
      }
      return pos;
    };

    /**
     * Return the position of every node. The nodes marked `loose` are laid out on their own, by the edges marked `loose`, and go
     * under the others, whose layout ignores them; their `x` and `y` count from `origin`, the corner where they start.
     * @returns {Map<string, {x: number, y: number}>} position by node id
     */
    const layout = () => {
      const apart = nodes.filter((n) => n.loose), rest = nodes.filter((n) => !n.loose);
      const under = apart.length ? settle(apart, columns(apart, edges.filter((e) => e.loose))) : new Map();
      const pos = columns(rest, edges.filter((e) => !e.loose));
      if (!held) settle(rest, pos);
      origin = apart.length && rest.length ? { x: Math.min(...rest.map((n) => pos.get(n.id).x)), y: Math.max(...rest.map((n) => pos.get(n.id).y + n.height + labelHeight)) + 4 * gap } : { x: 0, y: 0 };
      for (const [id, p] of under) pos.set(id, { x: p.x + origin.x, y: p.y + origin.y });
      return held ? makeRoom(pos) : pos;
    };

    /**
     * Return the box of the version an edge leaves from or arrives at for screen `id`: its chosen variant
     * when it has one, otherwise the screen itself.
     * @param {string} id screen id
     * @returns {({x: number, y: number, w: number, h: number}|undefined)} world box
     */
    const lead = (id) => {
      const chosen = nodes.find((n) => n.group === id && n.state === "chosen");
      return boxes.get(chosen ? chosen.id : id);
    };

    /**
     * Return the right border of the group of screen `id`: the screen and its variants.
     * @param {string} id screen id
     * @returns {number} world x
     */
    const rightOf = (id) => Math.max(...nodes.filter((n) => n.id === id || n.group === id).map((n) => { const x = boxes.get(n.id); return x.x + x.w; }));

    /**
     * Return the plain corner points of edge `e`, drawn with right angles: from the right border of its source group
     * (or its port), right to about halfway between the source group and the target, then up or down, then right to the left
     * border of the target screen at the start's height (kept 24 px inside the target's top and bottom). When the target lies
     * left of the source group, the edge leaves the source's bottom (or its port), runs 80 px below the lower of the two
     * screens and rises into the middle of the target's bottom.
     * The edges that leave one source the same way without a port are its siblings, ordered by where they head (their entry in
     * `heading`, set by `drawEdges`; the height of their target before that), and by the x of their target for edges going back: sibling k of n leaves at (k + 1) / (n + 1) of the border instead of its middle, and
     * gets its own turn, so no two siblings share a line: going forward, the ones that climb turn further right the lower
     * they start and the ones that descend turn further left, 16 px apart (less when the gap is narrow); going back, each next
     * one runs 16 px lower. Edges leaving a node marked `diamond` all start at the middle of its border, its corner.
     * An edge entering a `diamond` arrives at the middle of its left border, its corner, and starts level with it when its start is
     * at most 12 px higher or lower, so it runs straight. An edge entering a node in `merging`
     * ends JOIN px left of its left border at the height `merging` holds for it, where the join symbol sits. Edges arriving from the left at the same
     * height of one screen (their entry in `arrival`, set by `drawEdges`) are spread
     * the same way, kept 24 px inside its top and bottom: the one starting highest arrives at 1 / (n + 1) of the target's border, the next at 2 / (n + 1), and so on.
     * @param {{id: string, from: string, to: string}} e edge
     * @returns {(Array<{x: number, y: number}>|null)} corner points from start to end, or null when an end is missing
     */
    const direct = (e) => {
      const a = lead(e.from), b = lead(e.to);
      if (!a || !b) return null;
      const right = rightOf(e.from);
      const port = ports.get(e.id);
      const tb = boxes.get(e.to);
      const at = (x, y) => (port ? { x: a.x + port.x, y: a.y + labelHeight + port.y } : { x, y });
      const back = tb.x < right;
      const sib = port ? [e] : edges.filter((x) => x.from === e.from && !ports.get(x.id) && lead(x.to) && (boxes.get(x.to).x < right) === back)
        .sort((m, n) => (back ? lead(m.to).x - lead(n.to).x : (heading.get(m.id) ?? lead(m.to).y) - (heading.get(n.id) ?? lead(n.to).y)) || (m.id < n.id ? -1 : 1));
      const k = Math.max(0, sib.indexOf(e)), n = sib.length || 1;
      const frac = (nodes.find((x) => x.id === e.from) || {}).diamond ? 0.5 : (k + 1) / (n + 1);
      if (back) {
        const p0 = at(a.x + a.w * frac, a.y + labelHeight + a.h), p3 = { x: b.x + b.w / 2, y: b.y + labelHeight + b.h };
        const low = Math.max(a.y + labelHeight + a.h, p3.y) + 80 + 16 * k;
        return [p0, { x: p0.x, y: low }, { x: p3.x, y: low }, p3];
      }
      const p0 = at(right, a.y + labelHeight + a.h * frac);
      const inside = (y) => Math.max(b.y + labelHeight + 24, Math.min(b.y + labelHeight + b.h - 24, y));
      const toDiamond = (nodes.find((x) => x.id === e.to) || {}).diamond;
      const merge = merging.has(e.to);
      const p3 = { x: merge ? tb.x - JOIN : tb.x, y: merge ? merging.get(e.to) : toDiamond ? b.y + labelHeight + b.h / 2 : inside(p0.y) };
      const mine = arrival.get(e.id);
      if (mine && !toDiamond && !merge) {
        const inc = edges.filter((x) => x.to === e.to && arrival.has(x.id)).sort((m, n) => arrival.get(m.id).from - arrival.get(n.id).from || (m.id < n.id ? -1 : 1));
        if (inc.some((x) => x !== e && Math.abs(arrival.get(x.id).y - mine.y) < 2)) p3.y = inside(b.y + labelHeight + b.h * (inc.indexOf(e) + 1) / (inc.length + 1));
      }
      if (toDiamond && Math.abs(p3.y - p0.y) <= 12) p0.y = p3.y;
      const step = Math.min(16, Math.max(0, p3.x - right - 48) / n);
      const mx = (right + p3.x) / 2 + step * ((p3.y < p0.y ? k : n - 1 - k) - (n - 1) / 2);
      return [p0, { x: mx, y: p0.y }, { x: mx, y: p3.y }, p3];
    };

    const GAP = 48, LANE = 40, BEND = 240, JOIN = 56;
    let lane = 0;

    /**
     * Return the world boxes of every screen, each grown by `pad` on every side, by `below` under it, and taller by the label: the
     * areas edges keep out of.
     * @param {number} pad world px added around each screen
     * @param {number} [below] world px added under each screen, `pad` by default
     * @returns {Array<{l: number, t: number, r: number, b: number}>} obstacles
     */
    const obstacles = (pad, below = pad) => [...boxes.values()].map((x) => ({ l: x.x - pad, t: x.y - pad, r: x.x + x.w + pad, b: x.y + labelHeight + x.h + below }));

    /**
     * Tell whether the horizontal or vertical segment from `p` to `q` passes through the inside of an obstacle (touching its
     * border does not count).
     * @param {{x: number, y: number}} p segment start
     * @param {{x: number, y: number}} q segment end
     * @param {Array<{l: number, t: number, r: number, b: number}>} obs obstacles
     * @returns {boolean} whether it crosses one
     */
    const crosses = (p, q, obs) => {
      const l = Math.min(p.x, q.x), r = Math.max(p.x, q.x), t = Math.min(p.y, q.y), b = Math.max(p.y, q.y);
      return obs.some((o) => l < o.r && r > o.l && t < o.b && b > o.t);
    };

    /**
     * Return the shortest path with right angles from `s` to `z` that stays out of the obstacles, each bend costing BEND world
     * px, as corner points; it moves along the grid made of the obstacle borders and the two points' own lines. Returns null
     * when no such path exists.
     * @param {{x: number, y: number}} s start, outside every obstacle
     * @param {{x: number, y: number}} z end, outside every obstacle
     * @param {Array<{l: number, t: number, r: number, b: number}>} obs obstacles
     * @returns {(Array<{x: number, y: number}>|null)} corner points from `s` to `z`
     */
    const avoid = (s, z, obs) => {
      const xs = [...new Set([s.x, z.x, ...obs.flatMap((o) => [o.l, o.r])])].sort((m, n) => m - n);
      const ys = [...new Set([s.y, z.y, ...obs.flatMap((o) => [o.t, o.b])])].sort((m, n) => m - n);
      const W = xs.length, H = ys.length, key = (i, j, d) => (j * W + i) * 4 + d;
      const inside = (x, y) => obs.some((o) => x > o.l && x < o.r && y > o.t && y < o.b);
      const si = xs.indexOf(s.x), sj = ys.indexOf(s.y), zi = xs.indexOf(z.x), zj = ys.indexOf(z.y);
      const cost = new Map(), from = new Map(), heap = [];
      const push = (c, k) => {
        heap.push([c, k]);
        for (let i = heap.length - 1; i > 0;) { const u = (i - 1) >> 1; if (heap[u][0] <= heap[i][0]) break; [heap[u], heap[i]] = [heap[i], heap[u]]; i = u; }
      };
      const pop = () => {
        const top = heap[0], last = heap.pop();
        if (heap.length) {
          heap[0] = last;
          for (let i = 0; ;) {
            const a = 2 * i + 1, b = a + 1;
            let m = i;
            if (a < heap.length && heap[a][0] < heap[m][0]) m = a;
            if (b < heap.length && heap[b][0] < heap[m][0]) m = b;
            if (m === i) break;
            [heap[m], heap[i]] = [heap[i], heap[m]]; i = m;
          }
        }
        return top;
      };
      const STEP = [[1, 0], [-1, 0], [0, 1], [0, -1]];
      for (let d = 0; d < 4; d++) { cost.set(key(si, sj, d), 0); push(0, key(si, sj, d)); }
      while (heap.length) {
        const [c, k] = pop();
        if (c > cost.get(k)) continue;
        const d = k % 4, cell = (k - d) / 4, i = cell % W, j = (cell - i) / W;
        if (i === zi && j === zj) {
          const pts = [];
          for (let at = k; at !== undefined; at = from.get(at)) { const cc = (at - (at % 4)) / 4; pts.unshift({ x: xs[cc % W], y: ys[(cc - (cc % W)) / W] }); }
          return pts.filter((p, n) => n === 0 || n === pts.length - 1 || !((pts[n - 1].x === p.x && pts[n + 1].x === p.x) || (pts[n - 1].y === p.y && pts[n + 1].y === p.y)));
        }
        for (let nd = 0; nd < 4; nd++) {
          const ni = i + STEP[nd][0], nj = j + STEP[nd][1];
          if (ni < 0 || nj < 0 || ni >= W || nj >= H) continue;
          const mx = (xs[i] + xs[ni]) / 2, my = (ys[j] + ys[nj]) / 2;
          if (inside(mx, my) || inside(xs[ni], ys[nj])) continue;
          const nk = key(ni, nj, nd), nc = c + Math.abs(xs[ni] - xs[i]) + Math.abs(ys[nj] - ys[j]) + (nd === d ? 0 : BEND);
          if (nc < (cost.get(nk) ?? Infinity)) { cost.set(nk, nc); from.set(nk, k); push(nc, nk); }
        }
      }
      return null;
    };

    /**
     * Return the corner points of edge `e`: its plain route (see `direct`) when it runs forward and crosses no screen other than
     * its two ends, else a route that leaves its own screen the same way, goes around every screen (see `avoid`) and enters the
     * target the same way; the plain route when no way around exists. Each edge routed around takes the next lane of the
     * current drawing: the first keeps GAP away from the screens and each next one LANE further, or 30 card units and as much again for an edge with `how`, whose label always shows. Beside and above the screens a lane
     * is never more than half the `gap` between them less 8 px and never less than 4 px, so it always fits between two neighbours;
     * under them it keeps its own distance, so no two lanes run over each other, unless there is no way through there.
     * @param {{id: string, from: string, to: string}} e edge
     * @returns {(Array<{x: number, y: number}>|null)} corner points from start to end, or null when an end is missing
     */
    const route = (e) => {
      const q = direct(e);
      if (!q) return q;
      const ends = new Set(nodes.filter((n) => [e.from, e.to].includes(n.id) || [e.from, e.to].includes(n.group)).map((n) => n.id));
      const others = [...boxes.entries()].filter(([id]) => !ends.has(id)).map(([, x]) => ({ l: x.x - GAP, t: x.y - GAP, r: x.x + x.w + GAP, b: x.y + labelHeight + x.h + GAP }));
      const back = q[1].x === q[0].x && q[1].y > q[0].y;
      if (!back && !q.slice(1).some((p, i) => crosses(q[i], p, others))) return q;
      const far = e.how ? 30 * unit * ++lane : GAP + LANE * lane++, near = Math.max(4, Math.min(far, gap / 2 - 8));
      const around = (all) => {
        const out = (p, toward) => {
          const dx = Math.sign(toward.x - p.x), dy = Math.sign(toward.y - p.y);
          const o = all.find((b) => p.x >= b.l && p.x <= b.r && p.y >= b.t && p.y <= b.b);
          if (!o) return p;
          if (dx) return { x: dx > 0 ? o.r : o.l, y: p.y };
          return { x: p.x, y: dy > 0 ? o.b : o.t };
        };
        return avoid(out(q[0], q[1]), out(q[q.length - 1], q[q.length - 2]), all);
      };
      const mid = around(obstacles(near, far)) || around(obstacles(near));
      if (!mid) return q;
      const pts = [q[0], ...mid, q[q.length - 1]];
      return pts.filter((p, n) => n === 0 || p.x !== pts[n - 1].x || p.y !== pts[n - 1].y);
    };

    /**
     * Return the border of node `id` as edges between cards see it: the whole of a card, or a screen without its name.
     * @param {string} id node id
     * @returns {({l: number, t: number, r: number, b: number, cx: number, cy: number, card: boolean, pile: number}|null)} world borders and center, and how
     *   far the pile of a `deep` card shows above it
     */
    const border = (id) => {
      const b = lead(id), node = nodes.find((n) => n.id === id) || {}, card = !!node.card;
      if (!b) return null;
      const t = b.y + (card ? 0 : labelHeight), z = b.y + labelHeight + b.h;
      return { l: b.x, t, r: b.x + b.w, b: z, cx: b.x + b.w / 2, cy: (t + z) / 2, card, pile: node.deep ? 10 * unit : 0 };
    };

    /**
     * Route the edges marked `wire`, those that touch a card. One whose target is right of its source leaves the middle of its right
     * border and turns once; one whose target is above or under it goes straight up or down, or around the cards between them; any
     * other, and one that would cross a node, takes `route`. The edges of a source with the same `fork` leave together and
     * part at a gate, and the ones that enter a node with a `join` meet at one.
     * @returns {{routes: Map<string, {q: Array<{x: number, y: number}>, from: {x: number, y: number}}>, gates: Array<{x: number, y: number, kind: ("all"|"any"), ids: string[]}>}}
     *   corner points by edge id, with the point its label counts from, and the gates
     */
    const wiring = () => {
      const routes = new Map(), gates = [], T = 45 * unit, all = edges.filter((e) => e.wire && border(e.from) && border(e.to));
      const ends = new Map(all.map((e) => [e.id, { a: border(e.from), b: border(e.to), port: ports.get(e.id) }]));
      const sideOf = (e) => {
        const { a, b, port } = ends.get(e.id);
        if (!port && Math.abs(a.cx - b.cx) < (a.r - a.l) / 2 && (b.t >= a.b || b.b <= a.t)) return b.t >= a.b ? "down" : "up";
        return b.l >= a.r ? "right" : "back";
      };
      const side = new Map(all.map((e) => [e.id, sideOf(e)]));
      const clear = (q, e) => {
        const others = [...boxes].filter(([id]) => ![e.from, e.to].includes(id) && lead(e.from) !== boxes.get(id) && lead(e.to) !== boxes.get(id))
          .map(([id, x]) => ({ l: x.x, t: x.y, r: x.x + x.w, b: x.y + labelHeight + x.h }));
        return !q.slice(1).some((p, i) => crosses(q[i], p, others));
      };
      const packs = new Map();
      for (const e of all) {
        const key = e.fork ? `${e.from} ${e.fork}` : e.id;
        packs.set(key, (packs.get(key) || []).concat(e));
      }
      for (const pack of packs.values()) {
        const up = pack.map((e) => side.get(e.id)).find((s) => s === "down" || s === "up"), far = pack.filter((e) => side.get(e.id) === "right"), ids = [];
        const near = Math.min(...pack.filter((e) => side.get(e.id) === up).map((e) => { const { a, b } = ends.get(e.id); return up === "down" ? b.t - a.b : a.t - b.b; }));
        const room = Math.min(...edges.filter((e) => e.from === pack[0].from && side.get(e.id) === "right").map((e) => ends.get(e.id).b.l - ends.get(e.id).a.r));
        let gate = null;
        for (const e of pack) {
          const { a, b, port } = ends.get(e.id), s = side.get(e.id), met = (nodes.find((n) => n.id === e.to) || {}).join;
          let q = null, from = null;
          if (up && s !== "back") {
            const edge = up === "down" ? a.b : a.t, y = edge + (up === "down" ? 1 : -1) * Math.min(1.2 * T, near / 2);
            const plain = [{ x: a.cx, y: edge }, { x: a.cx, y: up === "down" ? b.t - b.pile : b.b }];
            from = { x: a.cx, y };
            q = s === up && clear(plain, e) ? plain : [plain[0], from, { x: b.l - T, y }, { x: b.l - T, y: b.cy }, { x: b.l, y: b.cy }];
          } else if (s === "right") {
            const box = lead(e.from), level = (v, k) => v > k.t + 24 && v < k.b - 24;
            const y0 = port ? box.y + labelHeight + port.y : !a.card && level(b.cy, a) ? b.cy : a.cy, y1 = !b.card && level(y0, b) ? y0 : b.cy;
            const gap = b.l - a.r, mx = met && !e.fork ? b.l - Math.min(T, gap / 2) : a.r + Math.min(T, room / 2);
            from = { x: mx, y: y0 };
            q = [{ x: port ? box.x + port.x : a.r, y: y0 }, from, { x: mx, y: y1 }, { x: b.l, y: y1 }];
          }
          if (!q || !clear(q, e)) { routes.set(e.id, { q: route(e), from: null }); continue; }
          const kept = q.filter((p, i) => { const m = q[i - 1], n = q[i + 1]; return !m || !n || !((m.x === p.x && n.x === p.x) || (m.y === p.y && n.y === p.y)); });
          routes.set(e.id, { q: kept, from: e.fork && pack.length > 1 ? from : null });
          gate = from;
          ids.push(e.id);
        }
        if (pack[0].fork && ids.length > 1) gates.push({ ...gate, kind: pack[0].fork, ids });
      }
      for (const n of nodes.filter((x) => x.join)) {
        const into = all.filter((e) => e.to === n.id && !e.fork && side.get(e.id) === "right" && routes.get(e.id).q.length > 2);
        const b = border(n.id);
        if (into.length > 1) gates.push({ x: Math.max(...into.map((e) => { const q = routes.get(e.id).q; return q[q.length - 2].x; })), y: b.cy, kind: n.join, ids: into.map((e) => e.id) });
      }
      return { routes, gates };
    };

    /**
     * Return the middle of the longest stretch of `q` that comes after the point `from` of it, or of all of it without one.
     * @param {Array<{x: number, y: number}>} q corner points
     * @param {({x: number, y: number}|null)} from point of the path
     * @returns {{x: number, y: number}} world point
     */
    const longest = (q, from) => {
      const i = from ? q.slice(1).findIndex((z, k) => crosses(q[k], z, [{ l: from.x - 1, t: from.y - 1, r: from.x + 1, b: from.y + 1 }])) : -1;
      const rest = i < 0 ? q : [from, ...q.slice(i + 1)];
      const size = (k) => Math.abs(rest[k + 1].x - rest[k].x) + Math.abs(rest[k + 1].y - rest[k].y);
      let best = 0;
      for (let k = 1; k < rest.length - 1; k++) if (size(k) > size(best)) best = k;
      return { x: (rest[best].x + rest[best + 1].x) / 2, y: (rest[best].y + rest[best + 1].y) / 2 };
    };

    /**
     * Return the point at `t` (0 to 1) of the length of a path through the corner points `q`.
     * @param {Array<{x: number, y: number}>} q corner points
     * @param {number} t position along the path
     * @returns {{x: number, y: number}} point
     */
    const along = (q, t) => {
      const lens = q.slice(1).map((pt, i) => Math.hypot(pt.x - q[i].x, pt.y - q[i].y));
      let left = t * lens.reduce((sum, l) => sum + l, 0);
      for (let i = 0; i < lens.length; i++) {
        if (left <= lens[i] || i === lens.length - 1) {
          const k = lens[i] ? Math.min(1, left / lens[i]) : 0;
          return { x: q[i].x + (q[i + 1].x - q[i].x) * k, y: q[i].y + (q[i + 1].y - q[i].y) * k };
        }
        left -= lens[i];
      }
      return q[0];
    };

    /**
     * Return the position along edge `id` (0 to 1, in steps of 0.01) closest to the world point `w`.
     * @param {string} id edge id
     * @param {{x: number, y: number}} w world point
     * @returns {number} position along the edge
     */
    const nearestT = (id, w) => {
      const q = curves.get(id);
      let best = 0, dist = Infinity;
      for (let i = 0; i <= 100; i++) {
        const pt = along(q, i / 100), d = (pt.x - w.x) ** 2 + (pt.y - w.y) ** 2;
        if (d < dist) { dist = d; best = i / 100; }
      }
      return best;
    };

    /**
     * Return where the label of an edge through the corner points `q` covers the least of the screens: among its corners and the
     * middles of its stretches outside them, the point with the most room to both sides, the closest to halfway on a tie; the
     * middle of the edge when no part of it is outside.
     * @param {Array<{x: number, y: number}>} q corner points
     * @param {Array<{l: number, t: number, r: number, b: number}>} rects screens with their names
     * @returns {{x: number, y: number, room: number}} world point and the free width around it, up to 1200 px
     */
    const labelSpot = (q, rects) => {
      const mid = along(q, 0.5), TALL = 44;
      const spots = [...q.slice(1, -1), ...q.slice(1).flatMap((z, i) => stretches(q[i], z, rects).filter((s) => !s.over).map((s) => ({ x: (s.a.x + s.z.x) / 2, y: (s.a.y + s.z.y) / 2 })))];
      let best = { ...mid, room: 240 }, most = 0, near = Infinity;
      for (const p of spots) {
        const side = rects.reduce((m, o) => (p.y + TALL > o.t && p.y - TALL < o.b ? Math.min(m, Math.max(o.l - p.x, p.x - o.r)) : m), 600);
        const far = Math.hypot(p.x - mid.x, p.y - mid.y);
        if (side > most || (side === most && far < near)) { best = { x: p.x, y: p.y, room: side * 2 }; most = side; near = far; }
      }
      return best;
    };

    /**
     * Create, update or remove the line, start dot, arrowhead, hit area and label of every edge, routing them twice: the first
     * pass records in `heading` the height each edge runs at after its first turn, so siblings leave their screen in the order
     * of where they go and do not cross each other on the way out, and in `arrival` where each edge entering a target from the
     * left arrives, so edges that would arrive at the same point are spread along the border. The line is three
     * paths: `.ac-edge`, `.ac-over` for the parts over a screen, fainter, and `.ac-hop` for the hops over other edges, never dashed. The label sits
     * where it covers the least of the screens (see `labelSpot`) and shows only while the pointer is on the edge or its label; hovering the label also shows the edge's `logic`. Clicking or right-clicking the edge or its
     * label emits `edge-click` or `edge-contextmenu` with {id, t, event}.
     * @returns {void}
     */
    const drawEdges = () => {
      heading.clear();
      arrival.clear();
      merging.clear();
      const joined = joins(), wires = wiring();
      if (["uml", "junction", "bpmn"].includes(skin.join)) {
        for (const id of joined.keys()) {
          const b = boxes.get(id), from = edges.filter((e) => e.to === id).map((e) => lead(e.from)).filter(Boolean);
          const mean = from.reduce((t, a) => t + a.y + labelHeight + a.h / 2, 0) / from.length;
          merging.set(id, Math.max(b.y + labelHeight + 24, Math.min(b.y + labelHeight + b.h - 24, mean)));
        }
      }
      lane = 0;
      for (const e of edges) {
        const q = !e.wire && route(e);
        if (!q) continue;
        heading.set(e.id, q[Math.min(2, q.length - 1)].y);
        if (q[q.length - 1].x === (boxes.get(e.to) || {}).x) arrival.set(e.id, { y: q[q.length - 1].y, from: q[0].y });
      }
      lane = 0;
      const named = obstacles(0), keep = new Set(edges.map((e) => e.id));
      for (const [id, g] of edgeEls) if (!keep.has(id)) { for (const n of Object.values(g)) n.remove(); edgeEls.delete(id); curves.delete(id); }
      for (const e of edges) {
        let g = edgeEls.get(e.id);
        if (!g) {
          const [path, over, hop, hit, flow] = [0, 1, 2, 3, 4].map(() => document.createElementNS(SVG, "path"));
          path.setAttribute("class", "ac-edge ac-ln");
          over.setAttribute("class", "ac-over ac-ln");
          hop.setAttribute("class", "ac-hop ac-ln");
          hit.setAttribute("class", "ac-edge-hit");
          flow.setAttribute("class", "ac-flow");
          flow.setAttribute("pathLength", "100");
          const dot = document.createElementNS(SVG, "circle");
          dot.setAttribute("class", "ac-edge-dot");
          const label = document.createElement("div");
          label.className = "ac-edge-label";
          for (const n of [path, over, hop, hit, dot, label, flow]) n.dataset.id = e.id;
          let hide = 0;
          for (const n of [hit, label]) {
            for (const [type, name] of [["click", "edge-click"], ["contextmenu", "edge-contextmenu"]]) {
              n.addEventListener(type, (ev) => {
                ev.stopPropagation();
                emit(name, { id: e.id, t: nearestT(e.id, toWorld(ev.clientX, ev.clientY)), event: ev });
              });
            }
            n.addEventListener("mouseenter", () => { emit("edge-over", { id: e.id, over: true }); clearTimeout(hide); label.classList.add("ac-show"); for (const l of [path, over, hop]) l.classList.add("ac-hover"); });
            n.addEventListener("mouseleave", () => { emit("edge-over", { id: e.id, over: false }); hide = setTimeout(() => { label.classList.remove("ac-show"); for (const l of [path, over, hop]) l.classList.remove("ac-hover"); }, 150); });
          }
          svg.append(path, over, hop, dot, flow, hit);
          world.append(label);
          g = { path, over, hop, hit, dot, label, flow };
          edgeEls.set(e.id, g);
        }
        const wire = e.wire && wires.routes.get(e.id), q = e.wire ? wire && wire.q : route(e);
        for (const n of Object.values(g)) { n.style.display = q ? "" : "none"; n.classList.toggle("ac-wire", !!e.wire); n.classList.toggle("ac-page", !!e.page); if (e.change) n.dataset.change = e.change; else delete n.dataset.change; }
        if (!q) { curves.delete(e.id); continue; }
        curves.set(e.id, q);
        g.hit.setAttribute("d", "M" + q.map((p) => `${p.x} ${p.y}`).join("L"));
        const spot = wire ? { ...longest(q, wire.from), room: 600 } : labelSpot(q, named);
        g.dot.setAttribute("cx", q[0].x);
        g.dot.setAttribute("cy", q[0].y);
        g.dot.classList.toggle("ac-port", ports.has(e.id));
        if (e.how) g.label.classList.add("ac-wire");
        g.label.textContent = e.label || "";
        if (e.logic) g.label.dataset.logic = e.logic; else delete g.label.dataset.logic;
        g.label.hidden = !e.label;
        g.label.style.left = spot.x + "px";
        g.label.style.top = spot.y + "px";
        g.label.style.setProperty("--room", spot.room);
        const color = e.wire ? e.color : colorOf(e, edges.indexOf(e));
        const kind = joined.get(e.to);
        for (const n of [g.path, g.over, g.hop, g.dot]) for (const v of ["--ac-edge", "--ac-line", "--ac-wire"]) n.style.setProperty(v, color || "");
        g.label.style.color = color || "";
        const i = main.indexOf(e.from), onMain = i >= 0 && main[i + 1] === e.to;
        const jump = rankOf.has(e.from) && rankOf.has(e.to) && rankOf.get(e.to) !== rankOf.get(e.from) + 1;
        const near = focused != null && (e.from === focused || e.to === focused);
        for (const n of Object.values(g)) { n.toggleAttribute("data-main", onMain); n.toggleAttribute("data-lit", near); }
        for (const n of [g.path, g.over]) n.classList.toggle("ac-jump", (e.back || (jump && !onMain && !e.wire)) || (kind === "any" && skin.join === "line"));
      }
      const drawn = edges.filter((e) => curves.has(e.id));
      paths(drawn.map((e) => curves.get(e.id)), named.map((o) => ({ ...o, t: o.t + labelHeight }))).forEach((d, k) => {
        const e = drawn[k], g = edgeEls.get(e.id), bare = merging.has(e.to) && skin.join !== "uml";
        for (const [n, name] of [[g.path, "line"], [g.over, "over"], [g.hop, "hop"]]) {
          n.setAttribute("d", d[name]);
          if (d.last === name && !bare) n.setAttribute("marker-end", e.wire ? "url(#ac-point)" : arrowFor(colorOf(e, edges.indexOf(e)))); else n.removeAttribute("marker-end");
        }
      });
      for (const e of drawn) { const d = rounded(curves.get(e.id)); edgeEls.get(e.id).flow.setAttribute("d", d.line); }
      drawJoins(joined);
      drawGates(wires.gates);
      light(lit);
    };

    /**
     * Draw the gates where wires part or meet: a white plate for "all", a lilac diamond for "any", with the words of `skin.words`,
     * and spread the colors of a lit wire over the nodes.
     * @param {Array<{x: number, y: number, kind: ("all"|"any"), ids: string[]}>} gates gates
     * @returns {void}
     */
    const drawGates = (gates) => {
      const xs = [...boxes.values()].flatMap((b) => [b.x, b.x + b.w]), live = svg.querySelector("#ac-live"), k = unit;
      if (xs.length) { live.setAttribute("x1", Math.min(...xs)); live.setAttribute("x2", Math.max(...xs)); }
      for (const m of gates) {
        const g = document.createElementNS(SVG, "g"), any = m.kind === "any";
        g.setAttribute("class", "ac-gate");
        g.setAttribute("transform", `translate(${m.x} ${m.y})`);
        g.dataset.kind = m.kind;
        g.wires = m.ids;
        g.innerHTML = (any ? `<rect x="${-15 * k}" y="${-15 * k}" width="${30 * k}" height="${30 * k}" rx="${5 * k}" fill="#c9b6ff" transform="rotate(45)"/>`
          : `<rect x="${-17 * k}" y="${-11 * k}" width="${34 * k}" height="${22 * k}" rx="${6 * k}" fill="#e4e8f2"/>`) + "<text></text><title></title>";
        g.querySelector("text").textContent = skin.words[m.kind];
        g.querySelector("title").textContent = (skin.tips || {})[m.kind] || "";
        joinLayer.append(g);
      }
    };

    /**
     * Light the wires `ids`, the cards they join and the nodes `also`, dimming the other cards, wires and gates; null turns it off.
     * @param {({ids: string[], also: string[]}|null)} next what to light
     * @returns {void}
     */
    const light = (next) => {
      lit = next && (next.ids.length || next.also.length) ? next : null;
      world.classList.toggle("ac-lit", !!lit);
      const on = new Set(lit ? lit.ids : []), near = new Set(lit ? lit.also : []);
      for (const e of edges) if (on.has(e.id)) { near.add(e.from); near.add(e.to); }
      for (const [id, g] of edgeEls) for (const n of Object.values(g)) n.toggleAttribute("data-on", on.has(id));
      for (const [id, n] of els) n.toggleAttribute("data-on", near.has(id));
      for (const g of joinLayer.querySelectorAll(".ac-gate")) g.toggleAttribute("data-on", g.wires.some((id) => on.has(id)));
    };

    /**
     * Return the nodes whose `join` is "all" or "any" and that at least two drawable edges enter from their left, mapped to
     * that join.
     * @returns {Map<string, ("all"|"any")>} join by node id
     */
    const joins = () => {
      const out = new Map();
      for (const n of nodes) {
        if (n.join !== "all" && n.join !== "any") continue;
        if (n.card) continue;
        const b = boxes.get(n.id);
        const inc = edges.filter((e) => e.to === n.id && lead(e.from) && b && rightOf(e.from) <= b.x);
        if (inc.length >= 2) out.set(n.id, n.join);
      }
      return out;
    };

    /**
     * Return the color of edge `e`, the `i`-th edge: its own `color`, else with a palette the palette's first color
     * (colors "one") or its i-th color, wrapping around (colors "each"); null leaves the theme's edge color.
     * @param {{color?: string}} e edge
     * @param {number} i index of the edge
     * @returns {(string|null)} CSS color
     */
    const colorOf = (e, i) => {
      if (e.color) return e.color;
      const p = skin.palette;
      if (!p || !p.length) return null;
      return skin.colors === "each" ? p[i % p.length] : p[0];
    };

    /**
     * Return the marker reference of an arrowhead in `color`, creating the marker on first use; null gives the theme's arrow.
     * @param {(string|null)} color CSS color
     * @returns {string} url(#...) reference
     */
    const arrowFor = (color) => {
      if (!color) return "url(#ac-point)";
      const id = "ac-arrow-" + color.replace(/[^a-z0-9]/gi, "");
      if (!markers.has(id)) {
        markers.add(id);
        const m = svg.querySelector("#ac-arrow").cloneNode(true);
        m.id = id;
        m.querySelector("path").setAttribute("fill", color);
        svg.querySelector("defs").append(m);
      }
      return `url(#${id})`;
    };

    /**
     * Redraw the join symbols for the nodes in `joined`, in the current `skin.join`: "uml" a bar 6 px wide where the edges
     * end for "all" and an empty diamond for "any"; "junction" a diamond holding the word, filled for "all"; "bpmn" an empty
     * diamond with a plus for "all" and a ring for "any"; those three end the edges JOIN px before the node and add a short
     * arrow into it. "label" puts a pill with the word at the end of each entering edge, filled for "all"; "line" draws no
     * symbol (edges into an "any" node are dashed). Words come from `skin.words`.
     * @param {Map<string, ("all"|"any")>} joined join by node id
     * @returns {void}
     */
    const drawJoins = (joined) => {
      joinLayer.replaceChildren();
      svg.append(joinLayer);
      const shape = (tag, attrs) => {
        const n = document.createElementNS(SVG, tag);
        for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
        joinLayer.append(n);
        return n;
      };
      const ink = "var(--ac-line,#0d99ff)", paper = "var(--ac-bg,#fff)";
      const word = (x, y, text, fill) => { const t = shape("text", { x, y: y + 3.5, "text-anchor": "middle", "font-size": 10, "font-weight": 700, "font-family": "system-ui,sans-serif", fill }); t.textContent = text; };
      for (const [id, kind] of joined) {
        const b = boxes.get(id);
        if (!b) continue;
        const y = merging.get(id) ?? b.y + labelHeight + b.h / 2, x0 = b.x - JOIN;
        const text = skin.words[kind];
        if (skin.join === "label") {
          for (const e of edges.filter((x) => x.to === id && curves.has(x.id))) {
            const q = curves.get(e.id), end = q[q.length - 1];
            const w = Math.max(24, 7 * text.length + 12), cx = end.x - 14 - w / 2;
            shape("rect", { x: cx - w / 2, y: end.y - 9, width: w, height: 18, rx: 9, fill: kind === "all" ? ink : paper, stroke: ink, "stroke-width": 1.5 });
            word(cx, end.y, text, kind === "all" ? paper : ink);
          }
          continue;
        }
        if (!merging.has(id)) continue;
        let exit;
        if (skin.join === "uml" && kind === "all") {
          shape("rect", { x: x0, y: y - 22, width: 6, height: 44, rx: 1, fill: ink });
          exit = x0 + 6;
        } else {
          const r = skin.join === "uml" ? 14 : 16, cx = x0 + r;
          shape("polygon", { points: `${x0},${y} ${cx},${y - r} ${cx + r},${y} ${cx},${y + r}`, fill: skin.join === "junction" && kind === "all" ? ink : paper, stroke: ink, "stroke-width": 1.5 });
          if (skin.join === "junction") word(cx, y, text, kind === "all" ? paper : ink);
          if (skin.join === "bpmn" && kind === "all") shape("path", { d: `M${cx - 7},${y}H${cx + 7}M${cx},${y - 7}V${y + 7}`, stroke: ink, "stroke-width": 2.5 });
          if (skin.join === "bpmn" && kind === "any") shape("circle", { cx, cy: y, r: 6, fill: "none", stroke: ink, "stroke-width": 2 });
          exit = cx + r;
        }
        const t = shape("path", { d: `M${exit},${y}H${b.x}`, class: "ac-edge ac-ln", "marker-end": "url(#ac-arrow)" });
        t.dataset.join = id;
        joinLayer.lastChild.dataset.kind = kind;
      }
    };

    /**
     * Draw one `.ac-group` box behind every screen that has variants on the canvas (nodes whose `group` is its id), covering
     * the screen, its variants and their labels with 20 px to spare, and remove the boxes of groups that are gone.
     * @returns {void}
     */
    const drawGroups = () => {
      const heads = new Set(nodes.filter((n) => n.group && boxes.has(n.group)).map((n) => n.group));
      for (const el of world.querySelectorAll(":scope > .ac-group")) if (!heads.has(el.dataset.id)) el.remove();
      for (const h of heads) {
        const bs = nodes.filter((n) => n.id === h || n.group === h).map((n) => boxes.get(n.id)).filter(Boolean);
        let el = [...world.querySelectorAll(":scope > .ac-group")].find((g) => g.dataset.id === h);
        if (!el) { el = document.createElement("div"); el.className = "ac-group"; el.dataset.id = h; world.prepend(el); }
        const x = Math.min(...bs.map((b) => b.x)) - 20, y = Math.min(...bs.map((b) => b.y)) - 20;
        el.style.left = x + "px";
        el.style.top = y + "px";
        el.style.width = Math.max(...bs.map((b) => b.x + b.w)) + 20 - x + "px";
        el.style.height = Math.max(...bs.map((b) => b.y + labelHeight + b.h)) + 20 - y + "px";
      }
    };

    /**
     * Fit the camera so every node and its label is visible with 60 px side margins and 55 px top and bottom
     * margins, never above 100%, animating the move and dropping what a mouse wheel glide still owed. What `opts.panel` returns, the px
     * from the left and from the top of the stage where a panel in its bottom left corner ends, stays clear of nodes and edges: the
     * camera takes the free side that shows them larger, and `opts.fold` is asked to shrink the panel when both show them under 70% of
     * the size they would have without it.
     * @param {boolean} [still] place the camera at once, without the move
     * @returns {void}
     */
    const fit = (still) => {
      if (glide) { cancelAnimationFrame(glide.raf); glide = null; }
      const all = nodes.map((n) => boxes.get(n.id)).concat(opts.extra ? opts.extra() : []);
      if (!all.length) return;
      const x0 = Math.min(...all.map((b) => b.x)), y0 = Math.min(...all.map((b) => b.y));
      const w = Math.max(...all.map((b) => b.x + b.w)) - x0, h = Math.max(...all.map((b) => b.y + b.h + labelHeight)) - y0;
      const W = stage.clientWidth, H = stage.clientHeight;
      const under = Math.max(0, ...[...curves.values()].flat().map((p) => p.y - y0 - h));
      const within = (l, b, low = 0) => {
        const s = Math.min((W - l - 60) / w, (H - 110 - b) / (h + low), 1);
        return { x: (W + l - 60 - w * s) / 2 - x0 * s, y: (H - b - (h + low) * s) / 2 - y0 * s, s };
      };
      const clearOf = (m, p) => {
        const l = (-m.x) / m.s, r = (p.r + 16 - m.x) / m.s, t = (p.t - 16 - m.y) / m.s, b = (H - m.y) / m.s;
        return !all.some((n) => n.x < r && n.x + n.w > l && n.y + n.h + labelHeight > t && n.y < b)
          && ![...curves.values()].some((q) => q.slice(1).some((v, i) => crosses(q[i], v, [{ l, r, t, b }])));
      };
      const choose = (p) => {
        const whole = within(60, 0);
        if (!p || clearOf(whole, p)) return whole;
        const beside = within(p.r + 24, 0), above = within(60, Math.max(0, H - p.t - 24), under);
        return beside.s >= above.s ? beside : above;
      };
      const panel = () => (opts.panel ? opts.panel() : null);
      let cam = choose(panel());
      if (cam.s < within(60, 0).s * 0.7 && opts.fold && opts.fold()) cam = choose(panel());
      c.cam = cam;
      apply(still !== true);
    };

    /**
     * Fit the camera, or try again 260 ms later while `opts.busy` holds it; nothing once the person has moved the camera.
     * @returns {void}
     */
    const refit = () => {
      if (c.userCam) return;
      if (opts.busy && opts.busy()) fitTimer = setTimeout(refit, 260);
      else fit();
    };

    /**
     * Replace the nodes and edges: lay them out, draw new and changed ones, remove those that are gone, and
     * refit 260 ms later when the layout changed, or once `opts.busy` lets go, unless the person has moved the camera by then.
     * @param {{nodes: Array<Object>, edges?: Array<Object>}} next new node and edge lists
     * @returns {void}
     */
    const set = (next) => {
      nodes = next.nodes || [];
      edges = next.edges || [];
      const keep = new Set(nodes.map((n) => n.id));
      for (const [id, el] of els) if (!keep.has(id)) { el.remove(); els.delete(id); boxes.delete(id); }
      if (held && !nodes.some((n) => held.at.has(n.id))) held = null;
      const pos = layout();
      for (const n of nodes) draw(n, pos.get(n.id));
      drawGroups();
      drawEdges();
      const key = nodes.map((n) => { const b = boxes.get(n.id); return `${n.id}:${b.x},${b.y},${b.w}x${b.h}`; }).join("|");
      if (key !== layoutKey) {
        layoutKey = key;
        if (!c.userCam) { clearTimeout(fitTimer); fitTimer = setTimeout(refit, 260); }
      }
    };

    /**
     * Put the camera at `cam`, animating the move only with `anim`, dropping what a mouse wheel glide still owed, and mark it as moved by the person, so layout changes stop refitting.
     * @param {{x: number, y: number, s: number}} cam screen offset of the world origin and scale, the scale kept between 0.02 and 8
     * @param {boolean} [anim] whether the move animates, as in `fit`
     * @returns {void}
     */
    const look = (cam, anim = false) => { if (glide) { cancelAnimationFrame(glide.raf); glide = null; } c.userCam = true; c.cam = { x: cam.x, y: cam.y, s: Math.max(0.02, Math.min(8, cam.s)) }; apply(anim); };

    let trip = 0;

    /**
     * Move the camera to `cam` in `ms`, starting and ending slowly, with the zoom changing evenly to the eye. A later trip takes its place.
     * `travelling` is true while it emits `camera`, which it does inside an animation frame.
     * @param {{x: number, y: number, s: number}} cam where to stop
     * @param {number} ms how long it takes; 0 goes at once
     * @returns {Promise<boolean>} true on arrival, false when another trip began
     */
    const travel = (cam, ms) => new Promise((done) => {
      const mine = ++trip, a = { ...c.cam }, t0 = performance.now();
      const step = (now) => {
        if (mine !== trip) return done(false);
        const p = ms ? Math.max(0, Math.min(1, (now - t0) / ms)) : 1, e = p < 0.5 ? 4 * p * p * p : 1 - Math.pow(-2 * p + 2, 3) / 2;
        const s = a.s * Math.pow(cam.s / a.s, e), w = Math.abs(cam.s / a.s - 1) < 0.001 ? e : (1 / s - 1 / a.s) / (1 / cam.s - 1 / a.s);
        const at = (k) => (a[k] / a.s + (cam[k] / cam.s - a[k] / a.s) * w) * s;
        c.travelling = true;
        look(p < 1 ? { x: at("x"), y: at("y"), s } : cam);
        c.travelling = false;
        if (p < 1) requestAnimationFrame(step); else done(true);
      };
      step(t0);
    });

    /**
     * Send two rings out of the point edge `id` leaves from.
     * @param {string} id edge id
     * @returns {void}
     */
    const pulse = (id) => {
      const g = edgeEls.get(id), dot = g && g.dot;
      if (!dot || getComputedStyle(dot).display === "none") return;
      const ring = dot.cloneNode();
      ring.style.cssText = "fill:none;stroke:var(--ac-hot,#5aa7ff);transform-box:fill-box;transform-origin:center";
      svg.append(ring);
      ring.animate([{ transform: "scale(.6)", opacity: 1 }, { transform: "scale(3.2)", opacity: 0 }], { duration: 700, iterations: 2, easing: "ease-out" }).finished.finally(() => ring.remove());
    };

    /**
     * Move the camera by a screen delta and mark it as moved by the person, so layout changes stop refitting.
     * @param {number} dx horizontal pixels
     * @param {number} dy vertical pixels
     * @returns {void}
     */
    const panBy = (dx, dy) => { c.userCam = true; c.cam.x += dx; c.cam.y += dy; apply(false); };

    /**
     * Move the camera by a screen delta to make up for a stage that moved in the window; unlike `panBy`, it does not count as a move of the person.
     * @param {number} dx horizontal pixels
     * @param {number} dy vertical pixels
     * @returns {void}
     */
    const shift = (dx, dy) => { c.cam.x += dx; c.cam.y += dy; apply(false); };

    /**
     * Zoom by `factor` keeping the viewport point (cx, cy) fixed, with the scale held between 0.02 and 8.
     * @param {number} factor scale multiplier
     * @param {number} cx viewport x
     * @param {number} cy viewport y
     * @returns {void}
     */
    const zoomAt = (factor, cx, cy) => {
      const r = stage.getBoundingClientRect();
      const mx = cx - r.left, my = cy - r.top;
      const s = Math.max(0.02, Math.min(8, c.cam.s * factor));
      c.cam.x = mx - (mx - c.cam.x) * (s / c.cam.s);
      c.cam.y = my - (my - c.cam.y) * (s / c.cam.s);
      c.cam.s = s;
      c.userCam = true;
      apply(false);
    };

    /**
     * Advance the glide of mouse wheel notches by one frame: move the camera by the share 1 - e^(-dt / 45 ms) of the zoom and pan
     * still owed, so a notch settles in about 150 ms at any frame rate, and finish the rest once it is under 0.2% of zoom and
     * half a pixel of pan.
     * @param {number} now frame time in milliseconds
     * @returns {void}
     */
    const glideStep = (now) => {
      const g = glide;
      if (!g) return;
      const k = 1 - Math.exp(-Math.max(1, now - g.t) / 45);
      g.t = now;
      const done = Math.abs(Math.log(g.f)) < 0.002 && Math.abs(g.dx) < 0.5 && Math.abs(g.dy) < 0.5;
      const f = done ? g.f : Math.exp(Math.log(g.f) * k), dx = done ? g.dx : g.dx * k, dy = done ? g.dy : g.dy * k;
      g.f /= f; g.dx -= dx; g.dy -= dy;
      if (dx || dy) panBy(dx, dy);
      if (f !== 1) zoomAt(f, g.cx, g.cy);
      if (done) glide = null;
      else g.raf = requestAnimationFrame(glideStep);
    };

    /**
     * Turn a wheel or trackpad gesture into camera movement: zoom at the pointer when `zoom` is set, pan otherwise. A step
     * under 50 px comes from a touchpad, which the browser reports at every frame of the fingers, so the camera follows it
     * at once: a pinch step is 100 times the log of its scale. A larger step is a mouse wheel notch, which zooms by 0.25%
     * per px or pans by its pixels, gliding there (see `glideStep`); notches that come before the glide ends add to it. Opening
     * a glide marks the camera as moved by the person and drops a pending refit, so a layout change does not cancel the glide.
     * @param {number} dx deltaX in pixels
     * @param {number} dy deltaY in pixels
     * @param {boolean} zoom whether Ctrl or Cmd was held (trackpad pinch sets it too)
     * @param {number} cx viewport x of the pointer
     * @param {number} cy viewport y of the pointer
     * @returns {void}
     */
    const wheel = (dx, dy, zoom, cx, cy) => {
      if (Math.abs(dx) < 50 && Math.abs(dy) < 50) {
        if (zoom) zoomAt(Math.exp(-dy * 0.01), cx, cy);
        else panBy(-dx, -dy);
        return;
      }
      if (!glide) { c.userCam = true; clearTimeout(fitTimer); glide = { f: 1, dx: 0, dy: 0, t: performance.now(), raf: requestAnimationFrame(glideStep) }; }
      Object.assign(glide, { cx, cy });
      if (zoom) glide.f *= Math.exp(-dy * 0.0025);
      else { glide.dx -= dx; glide.dy -= dy; }
    };

    /**
     * Run a camera action at the stage center: "in" (x1.25), "out" (x0.8), "100" (scale 1), or "fit",
     * which also hands the camera back to automatic fitting.
     * @param {("in"|"out"|"100"|"fit")} what action name, as returned by AnyCanvas.shortcut
     * @returns {void}
     */
    const key = (what) => {
      const r = stage.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2;
      if (what === "in") zoomAt(1.25, cx, cy);
      else if (what === "out") zoomAt(0.8, cx, cy);
      else if (what === "100") zoomAt(1 / c.cam.s, cx, cy);
      else { c.userCam = false; fit(); }
    };

    /**
     * Convert a point to viewport px: relative to the top-left of node `id`, or to the world origin when `id` is null.
     * @param {(string|null)} id node id or null
     * @param {number} x x in world px
     * @param {number} y y in world px
     * @returns {{x: number, y: number}} viewport point
     */
    const toScreen = (id, x, y) => {
      const b = id == null ? { x: 0, y: 0 } : boxes.get(id);
      const r = stage.getBoundingClientRect();
      return { x: r.left + c.cam.x + (b.x + x) * c.cam.s, y: r.top + c.cam.y + (b.y + y) * c.cam.s };
    };

    /**
     * Convert a viewport point to world px.
     * @param {number} sx viewport x
     * @param {number} sy viewport y
     * @returns {{x: number, y: number}} world point
     */
    const toWorld = (sx, sy) => {
      const r = stage.getBoundingClientRect();
      return { x: (sx - r.left - c.cam.x) / c.cam.s, y: (sy - r.top - c.cam.y) / c.cam.s };
    };

    /**
     * Return the world box of node `id`.
     * @param {string} id node id
     * @returns {({x: number, y: number, w: number, h: number}|undefined)} box, or undefined for an unknown id
     */
    const box = (id) => boxes.get(id);

    /**
     * Return the section element of node `id`.
     * @param {string} id node id
     * @returns {(HTMLElement|undefined)} element, or undefined for an unknown id
     */
    const nodeEl = (id) => els.get(id);

    /**
     * Return the world point at position `t` (0 to 1) along edge `id`.
     * @param {string} id edge id
     * @param {number} t position along the edge's length, 0 at the source and 1 at the target
     * @returns {({x: number, y: number}|undefined)} world point, or undefined for an unknown or hidden edge
     */
    const edgePoint = (id, t) => (curves.has(id) ? along(curves.get(id), t) : undefined);

    /**
     * Make edge `id` start at a point inside its leading source version, given in px from the top-left of that
     * version's content (below its label), or back at the right border of the source group with null.
     * @param {string} id edge id
     * @param {({x: number, y: number}|null)} p start point in content px, or null
     * @returns {void}
     */
    const setPort = (id, p) => {
      if (p) ports.set(id, p); else ports.delete(id);
      drawEdges();
    };

    /**
     * Register `fn` for `event`: "camera" fires after every camera change with {x, y, s}; "edge-click" and
     * "edge-contextmenu" fire with {id, t, event} when an edge or its label is clicked.
     * @param {string} event event name
     * @param {function(Object): void} fn handler
     * @returns {void}
     */
    const on = (event, fn) => { (handlers[event] = handlers[event] || []).push(fn); };

    /**
     * Take hold of the nodes `ids` for a drag. From the first `move(dx, dy)`, a distance in world px from where they were, they sit exactly
     * there, the camera stops refitting by itself and the other nodes make room (see `makeRoom`), going back as the held ones
     * leave them; nodes replaced by `set` meanwhile stay held. `drop()` lets go after such a move: the held nodes, and every other
     * one that would not stay where it is shown, keep their position as their `x` and `y`, and `node-move` fires with {id, x, y} for each, the held ones first.
     * @param {string[]} ids ids of the nodes to hold
     * @returns {{move: function(number, number): void, drop: function(): void}} the drag
     */
    const grab = (ids) => {
      let mine = null, from = null;
      const move = (dx, dy) => {
        if (!mine) {
          const base = new Map([...boxes].map(([id, b]) => [id, { x: b.x, y: b.y }]));
          from = new Map(ids.filter((id) => base.has(id)).map((id) => [id, base.get(id)]));
          held = mine = { base, at: new Map() };
        }
        if (held !== mine) return;
        c.userCam = true;
        for (const [id, p] of from) mine.at.set(id, { x: Math.round(p.x + dx), y: Math.round(p.y + dy) });
        for (const [id, p] of layout()) {
          const b = boxes.get(id), el = els.get(id);
          if (b.x === p.x && b.y === p.y) continue;
          Object.assign(b, p);
          el.style.left = p.x + "px";
          el.style.top = p.y + "px";
        }
        drawGroups();
        drawEdges();
      };
      const drop = () => {
        if (!mine || held !== mine) return;
        held = null;
        const kept = new Set();
        const keep = (n) => { const b = boxes.get(n.id), o = n.loose ? origin : { x: 0, y: 0 }; n.x = b.x - o.x; n.y = b.y - o.y; kept.add(n); };
        for (const n of nodes) if (mine.at.has(n.id)) keep(n);
        for (let more = true; more;) {
          const pos = layout(), loose = nodes.filter((n) => { const b = boxes.get(n.id), p = pos.get(n.id); return p.x !== b.x || p.y !== b.y; });
          loose.forEach(keep);
          more = loose.length > 0;
        }
        for (const n of kept) emit("node-move", { id: n.id, x: n.x, y: n.y });
      };
      return { move, drop };
    };

    /**
     * Start dragging a node when the pointer goes down on an `.ac-handle` inside it (not on a button, link or field). The node
     * follows the pointer once it moves more than 3 px (see `grab`), emitting `node-drag` with {id, x, y} at each step; on release, or when the browser
     * takes the pointer away, it is dropped there and the click that ends the drag is swallowed.
     * @param {PointerEvent} ev pointerdown event on the stage
     * @returns {void}
     */
    const startDrag = (ev) => {
      const handle = ev.button === 0 && ev.target.closest && ev.target.closest(".ac-handle");
      if (!handle || ev.target.closest("button, a, input, textarea, select")) return;
      const el = handle.closest(".ac-node");
      const n = el && nodes.find((x) => x.id === el.dataset.id);
      if (!n) return;
      ev.preventDefault();
      handle.setPointerCapture(ev.pointerId);
      const drag = grab([n.id]), x0 = ev.clientX, y0 = ev.clientY;
      let moving = false;
      const move = (e) => {
        if (!moving && Math.abs(e.clientX - x0) + Math.abs(e.clientY - y0) <= 3) return;
        moving = true;
        drag.move((e.clientX - x0) / c.cam.s, (e.clientY - y0) / c.cam.s);
        const b = boxes.get(n.id);
        if (b) emit("node-drag", { id: n.id, x: b.x, y: b.y });
      };
      const up = (e) => {
        handle.removeEventListener("pointermove", move);
        handle.removeEventListener("pointerup", up);
        handle.removeEventListener("pointercancel", up);
        if (!moving) return;
        if (e.type === "pointerup") addEventListener("click", (k) => k.stopPropagation(), { capture: true, once: true });
        drag.drop();
      };
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", up);
      handle.addEventListener("pointercancel", up);
    };
    stage.addEventListener("pointerdown", startDrag);

    /**
     * Change how edges look and redraw them: `join` is the symbol where edges meet a node whose `join` is "all" or "any"
     * ("uml" by default, "junction", "bpmn", "label" or "line", see `drawJoins`), `colors` "one" (every edge in the
     * palette's first color, the default) or "each" (edge i in color i of the palette), `palette` a list of CSS colors
     * (null keeps the theme's edge color) and `words` the {all, any} texts of the symbols. Keys left out keep their value.
     * @param {{join?: string, colors?: string, palette?: (Array<string>|null), words?: {all: string, any: string}}} next look
     * @returns {void}
     */
    const setLook = (next) => {
      skin = Object.assign({}, skin, next);
      drawEdges();
    };

    /**
     * Put the screen of node `id` (a variant counts as its screen) in focus, or none with null: while a screen with edges is in
     * focus the world carries `ac-focus`, the edges entering or leaving it carry `data-lit` and stay bright while the others
     * fade, and `focus` is emitted with {id, from, to} (the screens and decisions it is reached from and leads to, each
     * {id, label}, label being the edge's) or {id: null} when the focus leaves.
     * @param {(string|null)} id node id
     * @returns {void}
     */
    const focus = (id) => {
      const n = id && nodes.find((x) => x.id === id && !x.card);
      const h = n ? (n.group && nodes.some((x) => x.id === n.group) ? n.group : n.id) : null;
      const near = h ? edges.filter((e) => !e.wire && (e.from === h || e.to === h)) : [];
      const next = near.length ? h : null;
      if (next === focused) return;
      focused = next;
      world.classList.toggle("ac-focus", !!next);
      for (const e of edges) {
        const g = edgeEls.get(e.id);
        if (g) for (const x of [g.path, g.dot, g.hit, g.label]) x.toggleAttribute("data-lit", !!next && (e.from === next || e.to === next));
      }
      emit("focus", next ? { id: next, from: near.filter((e) => e.to === next).map((e) => ({ id: e.from, label: e.label || "" })),
        to: near.filter((e) => e.from === next).map((e) => ({ id: e.to, label: e.label || "" })) } : { id: null });
    };
    stage.addEventListener("mouseover", (ev) => {
      const el = ev.target.closest && ev.target.closest(".ac-node");
      if (el) focus(el.dataset.id);
      else if (!ev.target.closest || !ev.target.closest(".ac-edge-label, .ac-keep-focus")) focus(null);
    });
    stage.addEventListener("mouseleave", () => focus(null));

    /**
     * Show the flow as a storyboard (`on` true), hiding the edges of the main path so its screens read as a numbered strip, or
     * with every edge (false).
     * @param {boolean} on storyboard or not
     * @returns {void}
     */
    const story = (on) => { world.classList.toggle("ac-story", !!on); };

    /**
     * Return the step of every screen of the flow as laid out last: the screens of the main path (from the first screen nobody
     * points to, each time following the edge to the next column that starts the longest chain, the first such edge on a tie) are
     * "1", "2", ... in order, decisions taking none, and a
     * screen off that path is the step it branches from followed by a letter ("3a", "3b"), in column order; screens of a flow
     * without edges, and screens reached from no numbered one, have none. Also return the main path's ids in order.
     * @returns {{steps: Map<string, string>, main: string[]}} steps by node id and the main path
     */
    const path = () => ({ steps: new Map(edges.length ? steps : []), main: edges.length ? main.slice() : [] });

    /**
     * Return where nodes and edges that are not on the canvas would go.
     * @param {Array<Object>} list nodes
     * @param {Array<Object>} links edges
     * @returns {Map<string, {x: number, y: number}>} position by node id
     */
    const plan = (list, links) => { const kept = [rankOf, main, steps], pos = settle(list, columns(list, links)); [rankOf, main, steps] = kept; return pos; };

    /**
     * Return where every node would go arranged from scratch, each staying in the frame that holds the middle of it now. What is inside a
     * frame is laid out first, and the frame takes the size of it; then the frames and the nodes outside them go as one: those joined by
     * edges by columns, as `columns` does, and what no edge joins side by side, in rows, in the order it is seen now. A frame without
     * nodes keeps its size and goes as one piece.
     * @param {Array<{id: string, x: number, y: number, w: number, h: number, pad: number, head: number, foot: number, extra: ?{w: number, h: number}}>} frames
     *   frames in world px, the room around what each one holds, and the size of what else it holds, which goes under its nodes
     * @returns {{nodes: Map<string, {x: number, y: number}>, frames: Map<string, {x: number, y: number, w: number, h: number, extra: ?{x: number, y: number}}>}}
     *   position by node id, counted from `origin` for a loose one, and box by frame id
     */
    const tidy = (frames) => {
      const at = new Map(), out = new Map(), size = (f) => f.w * f.h;
      const holder = (b, own) => frames.filter((f) => f !== own && (!own || size(f) > size(own)) && b.x + b.w / 2 >= f.x && b.x + b.w / 2 <= f.x + f.w && b.y + b.h / 2 >= f.y && b.y + b.h / 2 <= f.y + f.h)
        .sort((a, b) => size(a) - size(b))[0] || null;
      const up = new Map(frames.map((f) => [f, holder(f, f)]));
      const home = new Map(nodes.map((n) => [n.id, holder(boxes.get(boxes.has(n.group) ? n.group : n.id))]));
      const full = new Set();
      for (let f of home.values()) for (; f; f = up.get(f)) full.add(f);
      const lay = (parent) => {
        const itemOf = (id) => {
          let f = home.get(id);
          if (f === undefined || f === parent) return f === undefined ? null : id;
          while (f && up.get(f) !== parent) f = up.get(f);
          return f ? "\n" + f.id : null;
        };
        const items = frames.filter((f) => up.get(f) === parent).map((f) => {
          const inner = full.has(f) ? lay(f) : null;
          return { id: "\n" + f.id, f, inner, now: f, width: inner ? inner.w + 2 * f.pad : f.w, height: (inner ? inner.h + f.head + f.foot : f.h) - labelHeight };
        }).concat(nodes.filter((n) => home.get(n.id) === parent).map((n) => ({ ...n, now: boxes.get(n.id), x: null, y: null })));
        items.sort((a, b) => a.now.y - b.now.y || a.now.x - b.now.x);
        const links = edges.map((e) => ({ ...e, from: itemOf(e.from), to: itemOf(e.to) })).filter((e) => e.from && e.to && e.from !== e.to);
        const root = new Map(items.map((i) => [i.id, i.id])), top = (id) => { while (root.get(id) !== id) id = root.get(id); return id; };
        for (const [a, b] of links.map((e) => [e.from, e.to]).concat(items.filter((i) => root.has(i.group)).map((i) => [i.group, i.id]))) root.set(top(b), top(a));
        const blocks = [...new Set(items.map((i) => top(i.id)))].map((id) => {
          const list = items.filter((i) => top(i.id) === id), ids = new Set(list.map((i) => i.id)), pos = plan(list, links.filter((e) => ids.has(e.from)));
          const x = Math.min(...list.map((i) => pos.get(i.id).x)), y = Math.min(...list.map((i) => pos.get(i.id).y));
          return { list, pos, x, y, w: Math.max(...list.map((i) => pos.get(i.id).x + i.width)) - x, h: Math.max(...list.map((i) => pos.get(i.id).y + i.height + labelHeight)) - y };
        });
        const wide = Math.max(...blocks.map((b) => b.w), 1.6 * Math.sqrt(blocks.reduce((t, b) => t + (b.w + 2 * gap) * (b.h + 2 * gap), 0)));
        let x = 0, y = 0, row = 0;
        for (const b of blocks) {
          if (x && x + b.w > wide) { x = 0; y += row + 2 * gap; row = 0; }
          b.dx = x - b.x;
          b.dy = y - b.y;
          x += b.w + 2 * gap;
          row = Math.max(row, b.h);
        }
        const w = Math.max(...blocks.map((b) => b.x + b.dx + b.w), parent && parent.extra ? parent.extra.w : 0), h = y + row;
        return { w, h: h + (parent && parent.extra ? 2 * gap + parent.extra.h : 0), put: (ox, oy) => {
          if (parent && parent.extra) out.get(parent.id).extra = { x: ox, y: oy + h + 2 * gap };
          for (const b of blocks) for (const i of b.list) {
            const p = b.pos.get(i.id), px = Math.round(ox + p.x + b.dx), py = Math.round(oy + p.y + b.dy);
            if (!i.f) { at.set(i.id, { x: px, y: py }); continue; }
            out.set(i.f.id, { x: px, y: py, w: Math.round(i.width), h: Math.round(i.height + labelHeight), extra: null });
            if (i.inner) i.inner.put(px + i.f.pad, py + i.f.head);
            else for (const f of frames) {
              let k = up.get(f);
              while (k && k !== i.f) k = up.get(k);
              if (k) out.set(f.id, { x: f.x + px - i.f.x, y: f.y + py - i.f.y, w: f.w, h: f.h, extra: null });
            }
          }
        } };
      };
      if (nodes.length) lay(null).put(0, 0);
      const rest = nodes.filter((n) => !n.loose), loose = nodes.filter((n) => n.loose);
      if (rest.length) {
        const ox = Math.min(...rest.map((n) => at.get(n.id).x)), oy = Math.max(...rest.map((n) => at.get(n.id).y + n.height + labelHeight)) + 4 * gap;
        for (const n of loose) at.set(n.id, { x: at.get(n.id).x - ox, y: at.get(n.id).y - oy });
      }
      return { nodes: at, frames: out };
    };

    Object.assign(c, { set, fit, look, travel, pulse, light, plan, tidy, setLook, focus, story, path, panBy, shift, zoomAt, wheel, key, toScreen, toWorld, box, origin: () => origin, nodeEl, edgePoint, setPort, grab, on });
    set({ nodes: opts.nodes || [], edges: opts.edges || [] });
    return c;
  };

  window.AnyCanvas = { mount, shortcut, paths };
})();
