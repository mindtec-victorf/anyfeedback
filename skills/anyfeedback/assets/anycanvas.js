(() => {
  const CSS = ".ac-world{position:absolute;left:0;top:0;transform-origin:0 0}"
    + ".ac-node{position:absolute;top:0}"
    + ".ac-label{font:600 14px system-ui,sans-serif;color:var(--ac-muted,#6b7280);height:26px;margin:0 0 12px 4px;white-space:nowrap}"
    + ".ac-node iframe{display:block;border:0;border-radius:14px;background:#fff;width:100%;height:100%}";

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

  /**
   * Mount AnyCanvas, a stateless infinite canvas, inside `stage`: nodes sit left to right, `gap` px apart,
   * at the top of a world element that a camera pans and zooms (scale 0.02 to 8). The canvas keeps no data
   * and talks to no server; the page owns the nodes and the input events and calls the handle's methods.
   * The world element is the stage's `.ac-world` child when the page already has one, otherwise a new one.
   * Without `renderNode`, each node is a section with a label and a sandboxed iframe of `src` or `srcdoc`;
   * with it, the canvas creates an empty section and calls `renderNode(node, section, isNew)` on every set.
   * The handle exposes `cam` {x, y, s}, `userCam` (true once the person moved the camera), `world`, and
   * set, fit, panBy, zoomAt, wheel, key, toScreen, toWorld, box, nodeEl and on.
   * @param {HTMLElement} stage element that clips the canvas; its size is the viewport of the camera
   * @param {{nodes: Array<{id: string, label?: string, src?: string, srcdoc?: string, width: number, height: number}>, gap?: number, labelHeight?: number, renderNode?: function(Object, HTMLElement, boolean): void}} opts
   *   nodes to show; gap between nodes (80); height reserved above nodes for labels when fitting (40); node renderer
   * @returns {Object} canvas handle
   */
  const mount = (stage, opts) => {
    style();
    const gap = opts.gap == null ? 80 : opts.gap;
    const labelHeight = opts.labelHeight == null ? 40 : opts.labelHeight;
    const world = stage.querySelector(":scope > .ac-world") || stage.appendChild(document.createElement("div"));
    world.classList.add("ac-world");
    const els = new Map();
    const boxes = new Map();
    const handlers = {};
    let nodes = [], layoutKey = "", fitTimer = 0;
    const c = { cam: { x: 0, y: 0, s: 1 }, userCam: false, world };

    /**
     * Call every handler registered for `event` with `data`.
     * @param {string} event event name
     * @param {Object} data event payload
     * @returns {void}
     */
    const emit = (event, data) => { for (const fn of handlers[event] || []) fn(data); };

    /**
     * Write the camera to the world transform and the `--inv` property (1 / scale), then emit `camera`.
     * @param {boolean} anim whether the move animates; the world carries the class `ac-anim` while it does
     * @returns {void}
     */
    const apply = (anim) => {
      world.classList.toggle("ac-anim", !!anim);
      world.style.transform = `translate(${c.cam.x}px, ${c.cam.y}px) scale(${c.cam.s})`;
      world.style.setProperty("--inv", String(1 / c.cam.s));
      emit("camera", { x: c.cam.x, y: c.cam.y, s: c.cam.s });
    };

    /**
     * Create the section of node `n` on first sight, place it at `x`, record its world box, then fill it:
     * through `renderNode` when the canvas has one, otherwise with its label and a sandboxed iframe sized
     * to the node that loads `srcdoc` or `src` only when they changed.
     * @param {{id: string, label?: string, src?: string, srcdoc?: string, width: number, height: number}} n node
     * @param {number} x left offset in world px
     * @returns {void}
     */
    const draw = (n, x) => {
      let el = els.get(n.id);
      const isNew = !el;
      if (isNew) {
        el = document.createElement("section");
        el.className = "ac-node";
        el.dataset.id = n.id;
        world.append(el);
        els.set(n.id, el);
      }
      el.style.left = x + "px";
      boxes.set(n.id, { x, y: 0, w: n.width, h: n.height });
      if (opts.renderNode) return opts.renderNode(n, el, isNew);
      if (isNew) {
        const label = document.createElement("div");
        label.className = "ac-label";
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
     * Fit the camera so every node is visible with 60 px side margins and 55 px top and bottom margins,
     * never above 100%, animating the move.
     * @returns {void}
     */
    const fit = () => {
      if (!nodes.length) return;
      const w = nodes.reduce((t, n) => t + n.width, 0) + gap * (nodes.length - 1);
      const h = Math.max(...nodes.map((n) => n.height)) + labelHeight;
      const W = stage.clientWidth, H = stage.clientHeight;
      const s = Math.min((W - 120) / w, (H - 110) / h, 1);
      c.cam = { x: (W - w * s) / 2, y: (H - h * s) / 2, s };
      apply(true);
    };

    /**
     * Replace the nodes: draw new and changed ones, remove those that are gone, and refit 260 ms later
     * when the layout changed, unless the person has moved the camera by then.
     * @param {{nodes: Array<Object>}} next new node list
     * @returns {void}
     */
    const set = (next) => {
      nodes = next.nodes || [];
      const keep = new Set(nodes.map((n) => n.id));
      for (const [id, el] of els) if (!keep.has(id)) { el.remove(); els.delete(id); boxes.delete(id); }
      let x = 0;
      for (const n of nodes) { draw(n, x); x += n.width + gap; }
      const key = nodes.map((n) => n.id + ":" + n.width + "x" + n.height).join("|");
      if (key !== layoutKey) {
        layoutKey = key;
        if (!c.userCam) { clearTimeout(fitTimer); fitTimer = setTimeout(() => { if (!c.userCam) fit(); }, 260); }
      }
    };

    /**
     * Move the camera by a screen delta and mark it as moved by the person, so layout changes stop refitting.
     * @param {number} dx horizontal pixels
     * @param {number} dy vertical pixels
     * @returns {void}
     */
    const panBy = (dx, dy) => { c.userCam = true; c.cam.x += dx; c.cam.y += dy; apply(false); };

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
     * Turn a wheel or trackpad gesture into camera movement: zoom at the pointer when `zoom` is set, pan otherwise.
     * @param {number} dx deltaX in pixels
     * @param {number} dy deltaY in pixels
     * @param {boolean} zoom whether Ctrl or Cmd was held (trackpad pinch sets it too)
     * @param {number} cx viewport x of the pointer
     * @param {number} cy viewport y of the pointer
     * @returns {void}
     */
    const wheel = (dx, dy, zoom, cx, cy) => {
      if (zoom) zoomAt(Math.exp(-dy * 0.0025), cx, cy);
      else panBy(-dx, -dy);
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
     * Register `fn` for `event`; "camera" fires after every camera change with {x, y, s}.
     * @param {string} event event name
     * @param {function(Object): void} fn handler
     * @returns {void}
     */
    const on = (event, fn) => { (handlers[event] = handlers[event] || []).push(fn); };

    Object.assign(c, { set, fit, panBy, zoomAt, wheel, key, toScreen, toWorld, box, nodeEl, on });
    set({ nodes: opts.nodes || [] });
    return c;
  };

  window.AnyCanvas = { mount, shortcut };
})();
