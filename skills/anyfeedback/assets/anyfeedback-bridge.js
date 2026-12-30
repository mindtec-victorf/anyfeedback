(() => {
  const me = document.currentScript;
  const artboard = me ? me.dataset.artboard : "";
  const GREEN = "#0d99ff";
  const DRAG_MIN = 6;
  let picking = false, texting = false, edit = null;
  const marks = new Map();
  let links = [];
  const twins = new Set();

  const CURSOR_SVG = `<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30" viewBox="0 0 30 30"><path d="M3 27V13A10 10 0 0 1 13 3h4a10 10 0 0 1 10 10v1a10 10 0 0 1-10 10H6z" fill="#1e1e1e" stroke="#fff" stroke-width="2" stroke-linejoin="round"/><path d="M15 9v8M11 13h8" stroke="#fff" stroke-width="2.4" stroke-linecap="round"/></svg>`;
  const cursorCss = document.createElement("style");
  cursorCss.textContent = `html.rf-pick, html.rf-pick * { cursor: url("data:image/svg+xml,${encodeURIComponent(CURSOR_SVG)}") 3 27, crosshair !important; user-select: none !important; }
    html.rf-text, html.rf-text * { cursor: text !important; }
    [data-rf-editing] { outline: 1.5px solid #0d99ff !important; outline-offset: 2px; }
    [data-rf-sug] { text-decoration: underline dotted #0d99ff !important; text-decoration-thickness: 1.5px !important; text-underline-offset: 3px !important; }`;

  const host = document.createElement("anyfeedback-overlay");
  host.setAttribute("style", "all:initial;position:fixed;inset:0;pointer-events:none;z-index:2147483647;display:block");
  const root = host.attachShadow({ mode: "open" });
  root.innerHTML = `<style>
    :host { all: initial; }
    .box { position: fixed; border: 1.5px solid ${GREEN}; border-radius: 0; display: none; box-sizing: border-box; transition: all .06s ease-out; }
    .box.on { display: block; }
    .tip { position: fixed; display: none; gap: 6px; align-items: center; background: ${GREEN}; color: #fff; font: 500 11px/1 Inter, system-ui, sans-serif;
      padding: 3px 6px; border-radius: 3px; white-space: nowrap; }
    .tip.on { display: flex; }
    .tip b { color: #fff; font-weight: 600; }
    .tip i { color: rgba(255,255,255,.8); font-style: normal; }
    .drag { position: fixed; display: none; border: 1px solid ${GREEN}; background: rgba(13,153,255,.08); border-radius: 0; box-sizing: border-box; }
    .drag.on { display: block; }
    .drag span { position: absolute; left: 50%; transform: translateX(-50%); bottom: -22px; background: ${GREEN}; color: #fff; font: 500 11px/1 Inter, system-ui, sans-serif; padding: 3px 6px; border-radius: 3px; }
    .rf-chip { position: fixed; display: flex; align-items: center; gap: 4px; background: ${GREEN}; color: #fff; font: 500 11px/1 Inter, system-ui, sans-serif;
      padding: 3px 6px; border-radius: 3px; white-space: nowrap; }
    .twin { position: fixed; border: 1.5px solid ${GREEN}; border-radius: 0; box-sizing: border-box; }
  </style><div class="box" id="hover"></div><div class="tip" id="tip"></div><div class="drag" id="drag"><span></span></div>`;
  const hoverBox = root.getElementById("hover");
  const tip = root.getElementById("tip");
  const drag = root.getElementById("drag");
  const attach = () => { document.documentElement.appendChild(host); (document.head || document.documentElement).appendChild(cursorCss); };
  if (document.documentElement) attach(); else addEventListener("DOMContentLoaded", attach);

  /**
   * Send one protocol message to the parent canvas.
   * @param {string} type message type
   * @param {Object} data message fields
   * @returns {void}
   */
  const send = (type, data) => window.parent.postMessage(Object.assign({ anyfeedback: 1, type }, data || {}), "*");

  /**
   * Collapse whitespace of an element's text and cut it to `n` characters.
   * @param {Element} el element
   * @param {number} n maximum length
   * @returns {string} normalized text
   */
  const textOf = (el, n) => (el.textContent || "").replace(/\s+/g, " ").trim().slice(0, n);

  /**
   * Return a devtools-like short label: tag plus #id or the first class.
   * @param {Element} el element
   * @returns {string} label such as "td.alvo"
   */
  const labelOf = (el) => el.tagName.toLowerCase() + (el.id ? "#" + el.id : el.classList.length ? "." + el.classList[0] : "");

  /**
   * Return the stable selector of an element that carries #id, [data-testid] or [data-rf], or null when it has none.
   * @param {Element} el element
   * @returns {(string|null)} selector
   */
  const ownSelector = (el) => {
    if (el.id) return "#" + CSS.escape(el.id);
    for (const a of ["data-testid", "data-rf"]) {
      if (el.hasAttribute(a)) return `[${a}="${el.getAttribute(a).replace(/"/g, '\\"')}"]`;
    }
    return null;
  };

  /**
   * Build a CSS selector for `el`: its own stable selector, or a tag:nth-of-type path rooted at the nearest ancestor with a stable selector (or at body).
   * @param {Element} el element
   * @returns {string} selector
   */
  const selectorOf = (el) => {
    const parts = [];
    let cur = el;
    while (cur && cur !== document.body && cur.nodeType === 1) {
      const own = ownSelector(cur);
      if (own) return [own, ...parts].join(" > ");
      let i = 1;
      for (let s = cur.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === cur.tagName) i++;
      parts.unshift(`${cur.tagName.toLowerCase()}:nth-of-type(${i})`);
      cur = cur.parentElement;
    }
    return ["body", ...parts].join(" > ");
  };

  /**
   * Return the human name of an element: its nearest data-rf, else its text, else its label.
   * @param {Element} el element
   * @returns {string} name
   */
  const nameOf = (el) => {
    const named = el.closest("[data-rf]");
    return (named && named.getAttribute("data-rf")) || textOf(el, 34) || labelOf(el);
  };

  /**
   * Describe `el` and a point inside it as a resilient anchor, with `trail`, the selector and label of its four nearest
   * ancestors below the body (nearest first). The body stands for the whole artboard: its anchor has `board` set, an empty
   * selector and text, no trail and its point at the artboard's top-left corner.
   * @param {Element} el element
   * @param {number} cx point x in viewport px
   * @param {number} cy point y in viewport px
   * @returns {{selector: string, text: string, tag: string, attrs: Object, rel: {x: number, y: number}, rect: {x: number, y: number, w: number, h: number}, trail: Array<{selector: string, label: string}>, board: (boolean|undefined)}} anchor
   */
  const anchorOf = (el, cx, cy) => {
    if (el === document.body) return { board: true, selector: "", text: "", tag: "body", attrs: {}, rel: { x: 0, y: 0 }, rect: { x: 0, y: 0, w: 0, h: 0 }, trail: [] };
    const r = el.getBoundingClientRect();
    const attrs = {};
    for (const a of ["id", "data-testid", "data-rf"]) if (el.getAttribute(a)) attrs[a] = el.getAttribute(a);
    const trail = [];
    for (let p = el.parentElement; p && p !== document.body && p.nodeType === 1 && trail.length < 4; p = p.parentElement) trail.push({ selector: selectorOf(p), label: labelOf(p) });
    return {
      selector: selectorOf(el), text: textOf(el, 80), tag: el.tagName.toLowerCase(), attrs,
      rel: { x: r.width ? (cx - r.left) / r.width : 0.5, y: r.height ? (cy - r.top) / r.height : 0.5 },
      rect: { x: r.left + scrollX, y: r.top + scrollY, w: r.width, h: r.height }, trail,
    };
  };

  /**
   * Find the element an arrow leaves from: the first visible one `sel` picks in the page or in an open shadow root, else the first one
   * hidden; `text=<words>` picks by what it says, a button or link first, whole text before part of it, whatever the case.
   * @param {string} sel CSS selector or text=<words>
   * @returns {(Element|null)} the element, or null when there is none
   */
  const seek = (sel) => {
    const roots = [document], all = [];
    for (let i = 0; i < roots.length; i++) for (const n of roots[i].querySelectorAll("*")) { all.push(n); if (n.shadowRoot) roots.push(n.shadowRoot); }
    const seen = (l) => l.find((n) => n.checkVisibility({ visibilityProperty: true }) && n.getClientRects().length) || l[0] || null;
    if (!sel.startsWith("text=")) { try { return seen(roots.flatMap((r) => [...r.querySelectorAll(sel)])); } catch (e) { return null; } }
    const want = sel.slice(5).replace(/\s+/g, " ").trim().toLowerCase(), says = (n) => (n.value && n.matches("input") ? n.value : n.textContent || "").replace(/\s+/g, " ").trim().toLowerCase();
    if (!want) return null;
    const keys = all.filter((n) => n.matches("a, button, summary, label, input[type=submit], input[type=button], [role=button], [role=link], [role=tab], [role=menuitem], [onclick]"));
    const texts = all.filter((n) => !n.matches("html, head, head *, body, script, style, template") && ![...n.children].some((c) => says(c) === want));
    return seen(keys.filter((n) => says(n) === want)) || seen(texts.filter((n) => says(n) === want)) || seen(keys.filter((n) => says(n).includes(want)));
  };

  /**
   * Find the element an anchor points to: the body with found "board" for an anchor on the whole artboard, else by selector
   * with the same text, then by same tag and text, then by selector alone (found "changed"); null with found "none" when
   * nothing matches.
   * @param {Object} a anchor
   * @returns {{el: (Element|null), found: string}} match and how it was found
   */
  const resolve = (a) => {
    if (a.board) return { el: document.body, found: "board" };
    let el = null;
    try { el = a.selector ? document.querySelector(a.selector) : null; } catch (e) { el = null; }
    if (el && (!a.text || textOf(el, 80) === a.text)) return { el, found: "selector" };
    if (a.text && a.tag) {
      for (const c of document.querySelectorAll(a.tag)) if (textOf(c, 80) === a.text) return { el: c, found: "text" };
    }
    return el ? { el, found: "changed" } : { el: null, found: "none" };
  };

  /**
   * Pick the element that covers most of a viewport rectangle (ties go to the smaller element); it becomes the base of an area anchor.
   * @param {{l: number, t: number, r: number, b: number}} box rectangle in viewport px
   * @returns {(Element|null)} dominant element
   */
  const dominantIn = (box) => {
    let best = null, bestHit = 0, bestArea = Infinity;
    for (const el of document.body.querySelectorAll("*")) {
      if (el === host) continue;
      const r = el.getBoundingClientRect();
      const w = Math.min(r.right, box.r) - Math.max(r.left, box.l);
      const h = Math.min(r.bottom, box.b) - Math.max(r.top, box.t);
      if (w <= 0 || h <= 0) continue;
      const hit = w * h, area = r.width * r.height;
      if (hit > bestHit + 1 || (Math.abs(hit - bestHit) <= 1 && area < bestArea)) { best = el; bestHit = hit; bestArea = area; }
    }
    return best;
  };

  /**
   * Return the outermost elements lying fully inside a viewport rectangle (at most 24), the content a dragged area is about.
   * @param {{l: number, t: number, r: number, b: number}} box rectangle in viewport px
   * @returns {Element[]} contained elements, none of them inside another
   */
  const membersIn = (box) => {
    const inside = (r) => r.width > 0 && r.height > 0 && r.left >= box.l - 2 && r.top >= box.t - 2 && r.right <= box.r + 2 && r.bottom <= box.b + 2;
    const all = [...document.body.querySelectorAll("*")].filter((el) => el !== host && inside(el.getBoundingClientRect()));
    const set = new Set(all);
    return all.filter((el) => !set.has(el.parentElement)).slice(0, 24);
  };

  /**
   * Build an area anchor: the elements fully inside the rectangle plus its margin around them, so the area keeps wrapping the same content when the layout reflows; the corners as proportions of the dominant element serve as fallback.
   * @param {{l: number, t: number, r: number, b: number}} box rectangle in viewport px
   * @returns {(Object|null)} {el, anchor: {kind: "area", base, box, members, pad}} or null when nothing is under it
   */
  const areaAnchor = (box) => {
    const el = dominantIn(box);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    const px = (v) => (r.width ? (v - r.left) / r.width : 0), py = (v) => (r.height ? (v - r.top) / r.height : 0);
    const mem = membersIn(box);
    const anchor = { kind: "area", base: anchorOf(el, r.left + r.width / 2, r.top + r.height / 2), box: { x0: px(box.l), y0: py(box.t), x1: px(box.r), y1: py(box.b) }, members: [], pad: null };
    if (mem.length) {
      const u = union(mem);
      anchor.members = mem.map((m) => { const mr = m.getBoundingClientRect(); return anchorOf(m, mr.left + mr.width / 2, mr.top + mr.height / 2); });
      anchor.pad = { l: u.l - box.l, t: u.t - box.t, r: box.r - u.r, b: box.b - u.b };
    }
    return { el, anchor };
  };

  /**
   * Return the viewport rectangle that wraps every given element.
   * @param {Element[]} els elements
   * @returns {{l: number, t: number, r: number, b: number}} union rectangle
   */
  const union = (els) => {
    const rs = els.map((e) => e.getBoundingClientRect());
    return { l: Math.min(...rs.map((x) => x.left)), t: Math.min(...rs.map((x) => x.top)), r: Math.max(...rs.map((x) => x.right)), b: Math.max(...rs.map((x) => x.bottom)) };
  };

  /**
   * Return the page element under the pointer, ignoring the overlay, html and body.
   * @param {Event} e pointer event
   * @returns {(Element|null)} target
   */
  const targetOf = (e) => {
    const el = e.target;
    return el && el !== host && el !== document.documentElement && el !== document.body ? el : null;
  };

  /**
   * Tell whether `el` is content a pin can stick to: a media or form element, an element with text of its own, or one with no
   * visible child element. Elements inside an svg count as the svg.
   * @param {Element} el element
   * @returns {boolean} whether it is content
   */
  const isContent = (el) => {
    if (/^(IMG|SVG|svg|INPUT|BUTTON|SELECT|TEXTAREA|VIDEO|CANVAS|IFRAME)$/.test(el.tagName)) return true;
    for (const n of el.childNodes) if (n.nodeType === 3 && n.nodeValue.trim()) return true;
    for (const c of el.children) { const r = c.getBoundingClientRect(); if (r.width && r.height) return false; }
    return true;
  };

  /**
   * Return the element a pin at the pointer sticks to: the deepest element under the pointer, a container included (an
   * element inside an svg counts as its svg), or the body, which stands for the whole artboard, over the page background;
   * null over the overlay.
   * @param {MouseEvent} e pointer event
   * @returns {(Element|null)} element the pin sticks to
   */
  const pinTarget = (e) => {
    const el = e.target;
    if (!el || el === host || el.nodeType !== 1) return null;
    if (el === document.documentElement || el === document.body) return document.body;
    return el.ownerSVGElement || el;
  };

  /**
   * Return the content element nearest the pointer: the element under the pointer when it is content (see `isContent`),
   * else the content element inside it (or inside the body, for a point on the page background) closest to the pointer,
   * the smaller one on a tie; null over the overlay or a page with no visible element.
   * @param {MouseEvent} e pointer event
   * @returns {(Element|null)} content element
   */
  const contentTarget = (e) => {
    const el = e.target;
    if (!el || el === host || el.nodeType !== 1) return null;
    const root = el === document.documentElement || el === document.body ? document.body : el;
    if (root !== document.body && isContent(root)) return root;
    let best = root === document.body ? null : root, bestD = Infinity, bestA = Infinity;
    for (const c of root.querySelectorAll("*")) {
      if (c === host || (c.ownerSVGElement && c.tagName !== "svg") || !isContent(c)) continue;
      const r = c.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const dx = Math.max(r.left - e.clientX, 0, e.clientX - r.right), dy = Math.max(r.top - e.clientY, 0, e.clientY - r.bottom);
      const d = dx * dx + dy * dy, a = r.width * r.height;
      if (d < bestD || (d === bestD && a < bestA)) { best = c; bestD = d; bestA = a; }
    }
    return best;
  };

  /**
   * Return the element whose text a click at the pointer edits: the content element nearest the pointer (see
   * `contentTarget`) when it has text and is not a media or form element; null otherwise.
   * @param {MouseEvent} e pointer event
   * @returns {(Element|null)} element to edit
   */
  const textTarget = (e) => {
    const el = contentTarget(e);
    return el && !/^(IMG|SVG|svg|INPUT|SELECT|TEXTAREA|VIDEO|CANVAS|IFRAME)$/.test(el.tagName) && textOf(el, 1) ? el : null;
  };

  /**
   * Start editing the text of `el` in place: it becomes editable as plain text, takes the focus with the caret at the pointer
   * `e`, and keeps its children and anchor so `finishEdit` can put them back or report the change.
   * @param {Element} el element to edit
   * @param {MouseEvent} e pointer event that started the edit
   * @returns {void}
   */
  const startEdit = (el, e) => {
    edit = { el, nodes: [...el.childNodes].map((n) => n.cloneNode(true)), before: textOf(el, 2000), anchor: anchorOf(el, e.clientX, e.clientY),
      x: e.clientX, y: e.clientY };
    el.setAttribute("contenteditable", "plaintext-only");
    el.setAttribute("data-rf-editing", "");
    el.addEventListener("blur", () => finishEdit(true), { once: true });
    el.focus();
    const r = document.caretRangeFromPoint && document.caretRangeFromPoint(e.clientX, e.clientY);
    if (r && el.contains(r.startContainer)) { const s = getSelection(); s.removeAllRanges(); s.addRange(r); }
    frame(hoverBox, null, true);
  };

  /**
   * End the text edit in progress: when `keep` is set and the text changed, report it to the canvas as "edited" with the
   * anchor, the text before and after (whitespace collapsed) and the point where it started; otherwise put the element's
   * children back as they were.
   * @param {boolean} keep whether to keep the new text
   * @returns {void}
   */
  const finishEdit = (keep) => {
    if (!edit) return;
    const { el, nodes, before, anchor, x, y } = edit;
    edit = null;
    el.removeAttribute("contenteditable");
    el.removeAttribute("data-rf-editing");
    const after = textOf(el, 2000);
    if (!keep || !after || after === before) { el.replaceChildren(...nodes); return; }
    send("edited", { anchor, before, after, x, y, name: nameOf(el), label: labelOf(el) });
  };

  /**
   * Show the text suggestions `items` ({id, anchor, before, after}) on this page, finding each element by its selector first and
   * by its anchor otherwise (see `resolve`): each element found still showing the text
   * before gets the text after, each already showing it is kept, and both are underlined with the text before as their tip.
   * A suggestion no longer listed gets its element's children and tip back.
   * @param {Array<{id: number, anchor: Object, before: string, after: string}>} items text suggestions of this screen
   * @returns {void}
   */
  const showEdits = (items) => {
    const ids = new Set(items.map((it) => it.id));
    for (const [id, m] of marks) {
      if (ids.has(id)) continue;
      m.el.replaceChildren(...m.nodes);
      m.el.removeAttribute("data-rf-sug");
      if (m.title == null) m.el.removeAttribute("title"); else m.el.setAttribute("title", m.title);
      marks.delete(id);
    }
    for (const it of items) {
      if (marks.has(it.id)) continue;
      let el = null;
      try { el = it.anchor && it.anchor.selector ? document.querySelector(it.anchor.selector) : null; } catch (e) { el = null; }
      if (!el || (textOf(el, 2000) !== it.before && textOf(el, 2000) !== it.after)) el = resolve(it.anchor || {}).el;
      if (!el) continue;
      const now = textOf(el, 2000);
      if (now !== it.before && now !== it.after) continue;
      marks.set(it.id, { el, nodes: [...el.childNodes].map((n) => n.cloneNode(true)), title: el.getAttribute("title") });
      if (now === it.before) el.textContent = it.after;
      el.setAttribute("data-rf-sug", "");
      el.setAttribute("title", it.before);
    }
  };

  /**
   * Show or hide a box around an element and, when given, the technical tip next to it.
   * @param {HTMLElement} box overlay box
   * @param {(Element|null)} el element to frame
   * @param {boolean} [withTip] also show the tag, name and size tip
   * @returns {void}
   */
  const frame = (box, el, withTip) => {
    if (!el) { box.classList.remove("on"); if (withTip) tip.classList.remove("on"); return; }
    const r = el.getBoundingClientRect();
    Object.assign(box.style, { left: r.left - 3 + "px", top: r.top - 3 + "px", width: r.width + 6 + "px", height: r.height + 6 + "px" });
    box.classList.add("on");
    if (withTip) {
      tip.replaceChildren();
      const b = document.createElement("b"); b.textContent = labelOf(el);
      const n = document.createElement("span"); n.textContent = nameOf(el).slice(0, 28);
      const i = document.createElement("i"); i.textContent = `${Math.round(r.width)}×${Math.round(r.height)}`;
      tip.append(b, n, i);
      Object.assign(tip.style, { left: Math.max(4, r.left - 3) + "px", top: (r.top > 30 ? r.top - 28 : r.bottom + 8) + "px" });
      tip.classList.add("on");
    }
  };

  /**
   * Redraw the shared-component chips and twin outlines for the current hover and twin state.
   * @param {(Element|null)} hovered element under the pointer
   * @returns {(string|null)} key of the link under the pointer
   */
  const drawLinks = (hovered) => {
    root.querySelectorAll(".rf-chip, .twin").forEach((n) => n.remove());
    let hitKey = null;
    for (const l of links) {
      let els = [];
      try { els = [...document.querySelectorAll(l.selector)]; } catch (e) { els = []; }
      const hit = hovered ? els.find((x) => x.contains(hovered)) : null;
      if (hit) hitKey = l.key;
      for (const el of els) {
        if (!(el === hit || twins.has(l.key))) continue;
        const r = el.getBoundingClientRect();
        const chip = document.createElement("div");
        chip.className = "rf-chip";
        chip.textContent = "🔗 " + l.key;
        Object.assign(chip.style, { left: Math.max(4, r.right - 70) + "px", top: Math.max(4, r.top - 12) + "px" });
        root.appendChild(chip);
        if (twins.has(l.key)) {
          const b = document.createElement("div");
          b.className = "twin";
          Object.assign(b.style, { left: r.left - 3 + "px", top: r.top - 3 + "px", width: r.width + 6 + "px", height: r.height + 6 + "px" });
          root.appendChild(b);
        }
      }
    }
    return hitKey;
  };

  let down = null, dragging = false, lastKey = null;
  addEventListener("mousemove", (e) => {
    const t = targetOf(e);
    if (picking && down) {
      if (!dragging && Math.hypot(e.clientX - down.x, e.clientY - down.y) > DRAG_MIN) dragging = true;
      if (dragging) {
        const l = Math.min(down.x, e.clientX), tp = Math.min(down.y, e.clientY);
        const w = Math.abs(e.clientX - down.x), h = Math.abs(e.clientY - down.y);
        Object.assign(drag.style, { left: l + "px", top: tp + "px", width: w + "px", height: h + "px" });
        drag.firstElementChild.textContent = `${Math.round(w)}×${Math.round(h)}`;
        drag.classList.add("on");
        frame(hoverBox, null, true);
        return;
      }
    }
    frame(hoverBox, picking ? pinTarget(e) : texting && !edit ? textTarget(e) : null, true);
    const key = drawLinks(t);
    if (key !== lastKey) {
      if (lastKey) send("hover-link", { key: lastKey, on: false });
      if (key) send("hover-link", { key, on: true });
      lastKey = key;
    }
  }, true);

  addEventListener("mousedown", (e) => {
    if (texting && e.button === 0) {
      if (edit && edit.el.contains(e.target)) return;
      e.preventDefault();
      e.stopPropagation();
      finishEdit(true);
      window.focus();
      send("press");
      const t = textTarget(e);
      if (t) startEdit(t, e);
      return;
    }
    if (!picking || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    window.focus();
    send("press");
    down = { x: e.clientX, y: e.clientY, t: pinTarget(e) };
    dragging = false;
  }, true);

  /**
   * Report a pick to the canvas: an area when `area` is set (the box between the start and end points), else a pin on the
   * element `t` at the end point. Points are in viewport px of this page.
   * @param {{x: number, y: number}} start where the pick began
   * @param {{x: number, y: number}} end where it ended
   * @param {(Element|null)} t element under the start point that a pin sticks to
   * @param {boolean} area whether the pick is an area
   * @param {boolean} shift whether it joins a group of targets
   * @returns {void}
   */
  const pick = (start, end, t, area, shift) => {
    if (area) {
      const box = { l: Math.min(start.x, end.x), t: Math.min(start.y, end.y), r: Math.max(start.x, end.x), b: Math.max(start.y, end.y) };
      const a = areaAnchor(box);
      if (!a) return;
      send("picked", { kind: "area", shift, anchor: a.anchor, x: box.l, y: box.t, w: box.r - box.l, h: box.b - box.t, name: nameOf(a.el), label: labelOf(a.el) });
      return;
    }
    if (!t) return;
    if (t === document.body) { send("picked", { kind: "point", shift, anchor: anchorOf(t, 0, 0), x: 14, y: 14, name: "", label: "artboard", board: true }); return; }
    send("picked", { kind: "point", shift, anchor: anchorOf(t, end.x, end.y), x: end.x, y: end.y, name: nameOf(t), label: labelOf(t) });
  };

  addEventListener("mouseup", (e) => {
    if (!picking || !down || e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const start = down;
    down = null;
    drag.classList.remove("on");
    const area = dragging;
    dragging = false;
    pick(start, { x: e.clientX, y: e.clientY }, start.t, area, e.shiftKey);
  }, true);

  let ended = "";

  /**
   * Give the keyboard back to the canvas, whose shortcuts then get the real keys, once the page has handled the current event. The page keeps
   * it during a text edit and, outside the comment and text modes, while an element of it has the focus or some of its text is selected.
   * @returns {void}
   */
  const giveBack = () => setTimeout(() => {
    const at = document.activeElement;
    if (edit || (!picking && !texting && ((at && at !== document.body && at !== document.documentElement) || !getSelection().isCollapsed))) return;
    send("done");
  }, 0);

  addEventListener("click", (e) => {
    if (picking || texting) { e.preventDefault(); e.stopPropagation(); }
    if (e.isTrusted) giveBack();
  }, true);

  /**
   * Return the name the right-click list shows for `el`: its data-rf, else its aria-label, else its title or the caption,
   * legend or figcaption directly inside it, else its visible text when 34 characters or fewer; empty when it has none, so the
   * list shows the tag alone.
   * @param {Element} el element
   * @returns {string} name
   */
  const titleOf = (el) => {
    const cap = el.querySelector(":scope > caption, :scope > legend, :scope > figcaption")
      || (el.tagName === "TABLE" && (el.closest("section") || el.parentElement).querySelector("h1, h2, h3, h4, h5, h6"))
      || (el.tagName === "TR" && el.cells[0]);
    const named = el.getAttribute("data-rf") || el.getAttribute("aria-label") || el.getAttribute("title") || (cap && cap.textContent.trim());
    if (named) return named.replace(/\s+/g, " ").trim().slice(0, 34);
    const text = String(el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    return text.length <= 34 ? text : "";
  };

  /**
   * Describe `el` as one entry of the right-click list, `depth` levels above the element under the pointer (negative below
   * it): label, name, size, anchor and the point a pin on it takes (the pointer for the element under it, the centre for the
   * others, the top-left corner for the body, which stands for the whole artboard and has `board` set).
   * @param {Element} el element
   * @param {number} depth levels above the element under the pointer
   * @param {MouseEvent} e the right-click
   * @param {Element} t the element under the pointer
   * @returns {Object} layer
   */
  const layerOf = (el, depth, e, t) => {
    const r = el.getBoundingClientRect();
    if (el === document.body) return { depth, board: true, label: "artboard", name: "", size: `${Math.round(r.width)}×${Math.round(r.height)}`, anchor: anchorOf(el, 0, 0), x: 14, y: 14 };
    const cx = el === t ? e.clientX : r.left + r.width / 2, cy = el === t ? e.clientY : r.top + r.height / 2;
    return { depth, label: labelOf(el), name: titleOf(el), size: `${Math.round(r.width)}×${Math.round(r.height)}`,
      anchor: anchorOf(el, cx, cy), x: Math.round(cx), y: Math.round(cy) };
  };

  addEventListener("contextmenu", (e) => {
    const t = pinTarget(e);
    if (!t) return;
    e.preventDefault();
    e.stopPropagation();
    let layers = [];
    let depth = 0;
    for (let el = t; el && el !== document.body && depth < 8; el = el.parentElement) layers.push(layerOf(el, depth++, e, t));
    layers.push(layerOf(document.body, depth, e, t));
    let cur = t;
    for (let d = -1; d >= -4 && cur !== document.body; d--) {
      cur = [...cur.children].find((c) => { const r = c.getBoundingClientRect(); return r.width && r.height && e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom; });
      if (!cur) break;
      layers.push(layerOf(cur, d, e, t));
    }
    layers = layers.filter((l, i) => !i || l.name || l.board || !layers[i + 1] || l.size !== layers[i + 1].size);
    send("context", { x: e.clientX, y: e.clientY, layers, picking });
  }, true);

  const ANIM_FPS = 60;
  const held = new Set(), paused = new Set();
  let frozen = false, lastStep = 0;

  let raf = 0;

  /**
   * Advance the page's animations and transitions at most ANIM_FPS times a second while the page is shown inside the canvas,
   * so the canvas redraws it no more often than that: every running animation is paused and its time moved forward here by
   * the time passed, at its playback rate, and finished once it passes its end. While `frozen` only animations that end move
   * on; those that repeat forever stand still. The loop runs while it has an animation to advance (a finite one, or any while
   * not frozen) and the page is shown, and stops once only forever-repeating animations remain under `frozen`, none remain, or
   * the page is hidden; a CSS animation or transition, a return to visible or an unfreeze restart it (see `kickAnimations`),
   * while an animation driven only through the Web Animations API does not.
   * @param {number} t time of this frame in ms
   * @returns {void}
   */
  const stepAnimations = (t) => {
    if (document.hidden) { raf = 0; return; }
    if (lastStep && t - lastStep < 1000 / ANIM_FPS - 2) { raf = requestAnimationFrame(stepAnimations); return; }
    const dt = lastStep ? t - lastStep : 0;
    lastStep = t;
    for (const a of document.getAnimations()) if (a.playState === "running") { a.pause(); held.add(a); }
    let live = false;
    for (const a of held) {
      if (a.playState !== "paused" || !a.effect) { held.delete(a); continue; }
      const end = a.effect.getComputedTiming().endTime;
      if (frozen && end === Infinity) continue;
      const next = (a.currentTime || 0) + dt * a.playbackRate;
      if (next < 0 || next >= end) { held.delete(a); a.finish(); } else { a.currentTime = next; live = true; }
    }
    raf = live ? requestAnimationFrame(stepAnimations) : 0;
  };

  /**
   * Start the animation-pacing loop when it is idle and the page is shown inside the canvas, resetting its clock so the first
   * step after a gap advances no animation; a no-op while it already runs. It starts even while `frozen`, so an animation that
   * ends is still carried to its end and a forever-repeating one is caught and stood still.
   * @returns {void}
   */
  const kickAnimations = () => {
    if (!raf && !document.hidden && window.parent !== window) { lastStep = 0; raf = requestAnimationFrame(stepAnimations); }
  };
  if (window.parent !== window) {
    raf = requestAnimationFrame(stepAnimations);
    for (const ev of ["animationstart", "transitionstart"]) addEventListener(ev, kickAnimations, true);
    addEventListener("visibilitychange", kickAnimations);
  }

  /**
   * Stand still every animation that repeats forever (see `stepAnimations`) and pause every playing video or audio of the
   * page when `on` is true, remembering the media; resume them when `on` is false. Animations that end run on to their end.
   * @param {boolean} on whether to pause
   * @returns {void}
   */
  const pauseAll = (on) => {
    frozen = on;
    if (!on) { for (const v of paused) v.play(); paused.clear(); kickAnimations(); return; }
    for (const v of document.querySelectorAll("video, audio")) if (!v.paused) { v.pause(); paused.add(v); }
  };
  let activeAt = 0;
  addEventListener("pointermove", () => { const t = Date.now(); if (t - activeAt > 1000) { activeAt = t; send("active"); } }, true);

  addEventListener("message", (e) => {
    const m = e.data;
    if (!m || m.anyfeedback !== 1 || e.source !== window.parent) return;
    if (m.type === "pause") pauseAll(!!m.on);
    else if (m.type === "leave") leave(!!m.again);
    else if (m.type === "pick") {
      picking = !!m.on;
      document.documentElement.classList.toggle("rf-pick", picking);
      if (!picking) { frame(hoverBox, null, true); drag.classList.remove("on"); down = null; }
    } else if (m.type === "inner") {
      inner = !!m.on;
    } else if (m.type === "text") {
      texting = !!m.on;
      document.documentElement.classList.toggle("rf-text", texting);
      if (!texting) { finishEdit(true); frame(hoverBox, null, true); }
    } else if (m.type === "edits") {
      showEdits(m.items || []);
    } else if (m.type === "tap" && picking) {
      const start = { x: m.x, y: m.y }, end = { x: m.x2 ?? m.x, y: m.y2 ?? m.y };
      pick(start, end, pinTarget({ target: document.elementFromPoint(m.x, m.y) }), !!m.area, !!m.shift);
    } else if (m.type === "anchors") {
      anchors = m.items || [];
      placeAnchors(anchors);
    } else if (m.type === "links") {
      links = m.items || [];
      drawLinks(null);
    } else if (m.type === "twin") {
      if (m.on) twins.add(m.key); else twins.delete(m.key);
      drawLinks(null);
    } else if (m.type === "reveal" && m.anchor) {
      const { el } = resolve(m.anchor.kind === "area" ? m.anchor.base || {} : m.anchor);
      if (el) el.scrollIntoView({ block: "center", inline: "nearest" });
    } else if (m.type === "hilite") {
      const { el } = m.anchor ? resolve(m.anchor) : { el: null };
      frame(hoverBox, el, true);
    } else if (m.type === "flash" && m.anchor) {
      const { el } = resolve(m.anchor.kind === "area" ? m.anchor.base : m.anchor);
      if (el) { frame(hoverBox, el, true); setTimeout(() => frame(hoverBox, null, true), 1200); }
    }
  });

  /**
   * Return `rect`, kept in page coordinates when the comment was made, in the viewport coordinates of the current scroll.
   * @param {{x: number, y: number, w: number, h: number}} rect
   * @returns {{x: number, y: number, w: number, h: number}}
   */
  const stored = (rect) => ({ x: rect.x - scrollX, y: rect.y - scrollY, w: rect.w, h: rect.h });
  let anchors = [];

  /**
   * Return true when the point (`x`, `y`), in viewport px, falls outside the box of an ancestor of `el` that clips its content
   * (overflow other than visible), as when the element scrolled out of a side menu that scrolls on its own.
   * @param {Element} el
   * @param {number} x
   * @param {number} y
   * @returns {boolean}
   */
  const clipped = (el, x, y) => {
    for (let n = el.parentElement; n && n !== document.body && n !== document.documentElement; n = n.parentElement) {
      const cs = getComputedStyle(n);
      if (cs.overflowX === "visible" && cs.overflowY === "visible") continue;
      const b = n.getBoundingClientRect();
      if (x < b.left || x > b.right || y < b.top || y > b.bottom) return true;
    }
    return false;
  };

  /**
   * Send the canvas where each comment of `items` ({id, anchor}) sits now, in viewport px of this page, so its pin follows
   * every scroll; `off` is true for a point outside the visible part of the page.
   * @param {{id: (number|string), anchor: Object}[]} items
   * @returns {void}
   */
  const placeAnchors = (items) => {
    send("positions", {
      items: items.map((it) => {
          const a = it.anchor || {};
          if (a.kind === "area" && a.members && a.members.length && a.pad) {
            const got = a.members.map(resolve).filter((x) => x.el && x.found !== "none").map((x) => x.el);
            if (got.length >= Math.ceil(a.members.length / 2)) {
              const u = union(got), p = a.pad;
              return { id: it.id, kind: "area", found: "members", x: Math.round(u.l - p.l), y: Math.round(u.t - p.t),
                w: Math.round(u.r - u.l + p.l + p.r), h: Math.round(u.b - u.t + p.t + p.b) };
            }
          }
          if (a.kind === "area") {
            const { el, found } = resolve(a.base || {});
            const r = el ? el.getBoundingClientRect() : null;
            const rc = r ? { x: r.left, y: r.top, w: r.width, h: r.height } : stored((a.base && a.base.rect) || { x: 0, y: 0, w: 0, h: 0 });
            const b = a.box || { x0: 0, y0: 0, x1: 1, y1: 1 };
            return { id: it.id, kind: "area", found, x: Math.round(rc.x + rc.w * b.x0), y: Math.round(rc.y + rc.h * b.y0),
              w: Math.round(rc.w * (b.x1 - b.x0)), h: Math.round(rc.h * (b.y1 - b.y0)) };
          }
          if (a.board) return { id: it.id, x: 14, y: 14, found: "board" };
          const port = String(it.id).startsWith("e:") ? seek(a.selector || "") : null;
          const { el, found } = String(it.id).startsWith("e:") ? { el: port, found: port ? "selector" : "none" } : resolve(a);
          const rel = a.rel || { x: 0.5, y: 0.5 };
          if (el) {
            const r = el.getBoundingClientRect();
            return { id: it.id, x: Math.round(r.left + r.width * rel.x), y: Math.round(r.top + r.height * rel.y), found, hidden: clipped(el, r.left + r.width * rel.x, r.top + r.height * rel.y),
              bx: Math.round(r.left), by: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) };
          }
          const rc = stored(a.rect || { x: 0, y: 0, w: 0, h: 0 });
          return { id: it.id, x: Math.round(rc.x + rc.w * rel.x), y: Math.round(rc.y + rc.h * rel.y), found };
        }).map((o) => Object.assign(o, { off: !!o.hidden || o.x + (o.kind === "area" ? o.w : 0) < 0 || o.y + (o.kind === "area" ? o.h : 0) < 0 || o.x > innerWidth || o.y > innerHeight })),
      });
  };
  let placing = 0;
  addEventListener("scroll", () => { if (!placing && anchors.length) placing = requestAnimationFrame(() => { placing = 0; placeAnchors(anchors); }); }, true);

  let scrollSent = false;
  addEventListener("scroll", () => {
    drawLinks(null);
    touched();
    if (!scrollSent) { scrollSent = true; requestAnimationFrame(() => { scrollSent = false; }); send("scrolled"); }
  }, true);
  let touchTimer = 0, used = false;

  /**
   * Tell the canvas, at most every 250 ms, that the person is using this page (click, key, scroll, typing).
   * @returns {void}
   */
  const touched = () => { if (!touchTimer) touchTimer = setTimeout(() => { touchTimer = 0; send("touched"); }, 250); };
  for (const t of ["pointerup", "keyup", "input", "change"]) addEventListener(t, () => { used = true; touched(); }, true);
  let resizeTimer = null;

  /**
   * Return every element under `root`, those of open shadow trees included.
   * @param {Document|Element|ShadowRoot} root where to look
   * @returns {Element[]} elements in tree order
   */
  const everyIn = (root) => [...root.querySelectorAll("*")].flatMap((n) => (n.shadowRoot ? [n, ...everyIn(n.shadowRoot)] : [n]));

  /**
   * Return this page as it shows now, as the text of a page that shows the same without running its scripts: the document with
   * the typed values, the open shadow trees, the scroll of each part, the rules scripts added to style sheets, the styles running animations give and the drawings
   * in `pics`, put back by one script of ours, and without scripts, event attributes and what this bridge drew. A canvas of `pics` the page took
   * down since goes back to its place. Throws when that cannot be told: a page with a frame or a video, or a canvas whose place is gone, that may not be
   * read or whose drawing the browser already let go.
   * @param {Map<HTMLCanvasElement, {parent: Node, next: ?Node, pic: ?ImageBitmap}>} pics drawing of each canvas and the place it had
   * @returns {string} page text
   */
  const asShown = (pics) => {
    for (const a of document.getAnimations()) if (a.constructor === Animation) try { a.commitStyles(); } catch (e) {}
    const paper = document.implementation.createHTMLDocument(""), gone = [...pics].filter(([n]) => !n.isConnected);
    if (gone.some(([, { parent }]) => !parent.isConnected)) throw new Error("canvas without its place");
    const rulesOf = (sheets) => [...sheets].flatMap((s) => [...s.cssRules]).map((r) => r.cssText).join("\n");
    const add = (to, tag, text) => { const n = paper.createElement(tag); n.setAttribute("data-af", ""); n.textContent = text; to.append(n); };
    const drawn = (n) => {
      const { pic } = pics.get(n), c = Object.assign(document.createElement("canvas"), { width: n.width, height: n.height }), none = c.toDataURL();
      if (!pic) throw new Error("unread canvas");
      c.getContext("2d").drawImage(pic, 0, 0);
      const url = c.toDataURL();
      if (url === none && !n.getContext("2d")) throw new Error("undrawn canvas");
      return url;
    };
    const fill = (from, to) => {
      const twins = new Map();
      for (const n of from.childNodes) { const c = twin(n); if (c) { to.append(c); twins.set(n, c); } }
      for (const [n, { parent, next }] of gone) if (parent === from) to.insertBefore(twin(n), twins.get(next) || null);
      if (from.adoptedStyleSheets && from.adoptedStyleSheets.length) add(to, "style", rulesOf(from.adoptedStyleSheets));
    };
    const twin = (n) => {
      const tag = n.localName;
      if (n === host || n === cursorCss || tag === "script" || tag === "noscript" || (tag === "meta" && n.httpEquiv)) return null;
      if (["iframe", "frame", "video", "object", "embed"].includes(tag)) throw new Error("page with " + tag);
      if (n.nodeType !== 1 || tag === "template") return paper.importNode(n, true);
      const c = paper.importNode(n, false);
      for (const { name } of [...n.attributes]) if (name.startsWith("on")) c.removeAttribute(name);
      if (n.scrollTop || n.scrollLeft) c.setAttribute("data-af-scroll", n.scrollLeft + "," + n.scrollTop);
      if (n.hasAttribute("popover") && n.matches(":popover-open")) c.setAttribute("data-af-popover", "");
      if (tag === "canvas") { if (pics.has(n)) c.setAttribute("data-af-pic", drawn(n)); }
      else if (tag === "input") { if (n.type !== "file") c.setAttribute("value", n.value); c.toggleAttribute("checked", n.checked); }
      else if (tag === "option") c.toggleAttribute("selected", n.selected);
      else if (tag === "dialog" && n.open && n.matches(":modal")) { c.removeAttribute("open"); c.setAttribute("data-af-modal", ""); }
      if (n.shadowRoot) {
        const tree = paper.createElement("template");
        tree.setAttribute("shadowrootmode", "open");
        fill(n.shadowRoot, tree.content);
        c.append(tree);
      }
      if (tag === "textarea") c.textContent = n.value;
      else if (tag === "style" && n.sheet && !n.textContent.trim()) c.textContent = rulesOf([n.sheet]);
      else fill(n, c);
      return c;
    };
    const copy = twin(document.documentElement);
    copy.classList.remove("rf-pick", "rf-text");
    if (document.adoptedStyleSheets.length) add(copy, "style", rulesOf(document.adoptedStyleSheets));
    add(copy, "script", `const all=(r)=>[...r.querySelectorAll("*")].flatMap((n)=>n.shadowRoot?[n,...all(n.shadowRoot)]:[n]),of=(a)=>all(document).filter((n)=>n.hasAttribute(a));`
      + `for(const n of of("data-af-modal"))n.showModal();for(const n of of("data-af-popover"))n.showPopover();`
      + `for(const n of of("data-af-pic")){const i=new Image;i.onload=()=>n.getContext("2d").drawImage(i,0,0);i.src=n.dataset.afPic}`
      + `const back=()=>{for(const n of of("data-af-scroll")){const[x,y]=n.dataset.afScroll.split(",");n.scrollLeft=x;n.scrollTop=y}};back();addEventListener("load",back)`);
    return (document.compatMode === "CSS1Compat" ? "<!doctype html>" : "") + copy.outerHTML;
  };

  const SEEN_MIN = 5000;
  let pics = null, since = 0;

  /**
   * Take the drawing of each canvas of this page and the place it has. Nothing is taken of a page never in view, nor of one nobody used that runs no
   * script of its own or was in view for less than SEEN_MIN, whose entrance may not have ended.
   * @returns {?Map<HTMLCanvasElement, {parent: Node, next: ?Node, pic: ?ImageBitmap, taken: Promise<void>}>} drawings (`pic` is there once `taken` is done, null when it may not be read), or null
   */
  const draw = () => {
    if (!since || (!used && (performance.now() - since < SEEN_MIN || ![...document.scripts].some((s) => s !== me && !s.hasAttribute("data-af"))))) return null;
    return new Map(everyIn(document).filter((n) => n.localName === "canvas" && n.width && n.height).map((n) => {
      const at = { parent: n.parentNode, next: n.nextSibling, pic: null };
      at.taken = createImageBitmap(n).then((b) => { at.pic = b; }, () => {});
      return [n, at];
    }));
  };

  new IntersectionObserver((seen) => {
    const shown = seen[seen.length - 1].isIntersecting;
    if (shown) since = since || performance.now();
    pics = shown ? null : draw();
  }).observe(document.documentElement);

  /**
   * Answer the canvas, which is about to take this page away, with `left`: `html`, what it shows, or showed when it went out of view, before its own
   * scripts took down what is not in view (see `draw` and `asShown`; null when nothing was taken or it cannot be told, or, with `again`, when nobody
   * used it), and `used`, whether the person used it.
   * @param {boolean} again whether the canvas already has the picture of this page left unused
   * @returns {void}
   */
  const leave = (again) => {
    const answer = (html) => send("left", { html, used });
    if (again && !used) { answer(null); return; }
    const tell = async () => {
      const mine = pics || draw();
      let html = null;
      if (mine) try { await Promise.all([...mine.values()].map((at) => at.taken)); html = asShown(mine); } catch (e) {}
      answer(html);
    };
    if (pics) { tell(); return; }
    let told = false;
    const once = () => { if (!told) { told = true; tell(); } };
    requestAnimationFrame(once);
    setTimeout(once, 100);
  };
  addEventListener("resize", () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => send("resized", { height: Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0) }), 60);
  });

  addEventListener("keydown", (e) => {
    const t = e.target;
    if (edit && ((e.key === "Enter" && !e.shiftKey) || e.key === "Escape")) { e.preventDefault(); finishEdit(e.key === "Enter"); ended = e.key; return; }
    const typing = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
    if (e.key === "Shift") send("key", { key: "shift-down" });
    const ctrl = e.ctrlKey || e.metaKey;
    const cam = (ctrl && /^(Equal|Minus|Digit0|NumpadAdd|NumpadSubtract|Numpad0)$/.test(e.code)) || (!typing && e.shiftKey && !ctrl && /^Digit[01]$/.test(e.code));
    if (cam) { e.preventDefault(); send("key", { key: "cam", code: e.code, ctrl, shift: e.shiftKey }); return; }
    if (!typing && e.code === "Space" && !e.repeat) { e.preventDefault(); send("key", { key: "space", on: true }); }
    if (e.key === "Escape") send("key", { key: "Escape" });
    else if (!typing && !e.repeat && /^(Key[A-Z]|Digit\d)$/.test(e.code)) { if (ctrl && e.code === "KeyD") e.preventDefault(); send("key", { key: "combo", code: e.code, ctrl, alt: e.altKey, shift: e.shiftKey }); }
  }, true);

  addEventListener("keyup", (e) => {
    if (ended === e.key) { ended = ""; giveBack(); }
    if (e.key === "Shift") send("key", { key: "shift-up" });
    if (e.code === "Space") send("key", { key: "space", on: false });
  }, true);

  let inner = false;
  addEventListener("pointerdown", () => { if (!inner) { inner = true; send("inner"); } }, true);
  /**
   * Return the element the page would scroll for a wheel move of (`dx`, `dy`) starting at `el`: the nearest ancestor with
   * overflow auto or scroll, or the document, that still has room in that direction; null when none has.
   * @param {Element} el element under the pointer
   * @param {number} dx horizontal delta
   * @param {number} dy vertical delta
   * @returns {(Element|null)} the element that scrolls
   */
  const scrollerFor = (el, dx, dy) => {
    const room = (n, free) => (Math.abs(dy) >= Math.abs(dx)
      ? (free.y && (dy > 0 ? n.scrollTop + n.clientHeight < n.scrollHeight - 1 : n.scrollTop > 0))
      : (free.x && (dx > 0 ? n.scrollLeft + n.clientWidth < n.scrollWidth - 1 : n.scrollLeft > 0)));
    for (let n = el; n && n.nodeType === 1 && n !== document.body && n !== document.documentElement; n = n.parentElement) {
      const cs = getComputedStyle(n);
      if (room(n, { y: /auto|scroll/.test(cs.overflowY), x: /auto|scroll/.test(cs.overflowX) })) return n;
    }
    const d = document.scrollingElement;
    return d && room(d, { y: true, x: true }) ? d : null;
  };

  addEventListener("wheel", (e) => {
    if (inner && !(e.ctrlKey || e.metaKey) && scrollerFor(e.target, e.deltaX, e.deltaY)) return;
    e.preventDefault();
    const k = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? innerHeight : 1;
    send("wheel", { dx: e.deltaX * k, dy: e.deltaY * k, zoom: e.ctrlKey || e.metaKey, x: e.clientX, y: e.clientY });
  }, { passive: false, capture: true });
  document.documentElement.style.setProperty("overscroll-behavior", "auto", "important");

  /**
   * Announce this artboard to the parent with its content height, how many images it has and how many of them did not load.
   * @returns {void}
   */
  const ready = () => send("ready", { artboard, images: document.images.length, broken: [...document.images].filter((i) => i.complete && i.currentSrc && !i.naturalWidth).length, height: Math.max(document.documentElement.scrollHeight, document.body ? document.body.scrollHeight : 0) });
  if (document.readyState === "complete") ready(); else addEventListener("load", ready);
})();
