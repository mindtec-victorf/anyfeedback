(() => {
  const BLUE = "#0d99ff";

  /**
   * Return the element's text with whitespace collapsed, cut to n characters.
   * @param {Element} el element
   * @param {number} n maximum length
   * @returns {string} normalized text
   */
  const textOf = (el, n) => (el.textContent || "").replace(/\s+/g, " ").trim().slice(0, n);

  /**
   * Return the stable selector of an element that carries #id or [data-testid], or null when it has none.
   * @param {Element} el element
   * @returns {(string|null)} selector
   */
  const ownSelector = (el) => {
    if (el.id) return "#" + CSS.escape(el.id);
    if (el.hasAttribute("data-testid")) return `[data-testid="${el.getAttribute("data-testid").replace(/"/g, '\\"')}"]`;
    return null;
  };

  /**
   * Build a CSS selector for `el`: its own stable selector, or a tag:nth-of-type path rooted at the nearest ancestor
   * with a stable selector (or at body).
   * @param {Element} el element
   * @returns {string} selector
   */
  const selectorOf = (el) => {
    const parts = [];
    for (let cur = el; cur && cur !== document.body && cur.nodeType === 1; cur = cur.parentElement) {
      const own = ownSelector(cur);
      if (own) return [own, ...parts].join(" > ");
      let i = 1;
      for (let s = cur.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === cur.tagName) i++;
      parts.unshift(`${cur.tagName.toLowerCase()}:nth-of-type(${i})`);
    }
    return ["body", ...parts].join(" > ");
  };

  /**
   * Describe `el` and a viewport point inside it as an anchor.
   * @param {Element} el element
   * @param {number} cx point x in viewport px
   * @param {number} cy point y in viewport px
   * @returns {{selector: string, text: string, tag: string, rel: {x: number, y: number}}} anchor
   */
  const anchorOf = (el, cx, cy) => {
    const r = el.getBoundingClientRect();
    return {
      selector: selectorOf(el), text: textOf(el, 80), tag: el.tagName.toLowerCase(),
      rel: { x: r.width ? (cx - r.left) / r.width : 0.5, y: r.height ? (cy - r.top) / r.height : 0.5 },
    };
  };

  /**
   * Find the element an anchor points to: by selector with the same text, then by same tag and text, then by
   * selector alone; null when nothing matches.
   * @param {Object} a anchor
   * @returns {(Element|null)} element
   */
  const resolve = (a) => {
    let el = null;
    try { el = document.querySelector(a.selector); } catch (e) { el = null; }
    if (el && (!a.text || textOf(el, 80) === a.text)) return el;
    if (a.text) for (const c of document.querySelectorAll(a.tag)) if (textOf(c, 80) === a.text) return c;
    return el;
  };

  /**
   * A store that keeps the threads of each key in localStorage under "noter:<key>".
   * @returns {{load: function(string): Promise<Array>, save: function(string, Array): Promise<void>}} store
   */
  const local = () => ({
    load: async (key) => { try { return JSON.parse(localStorage.getItem("noter:" + key) || "[]"); } catch (e) { return []; } },
    save: async (key, threads) => { localStorage.setItem("noter:" + key, JSON.stringify(threads)); },
  });

  /**
   * A store that GETs and PUTs the threads of each key as JSON at `base/<key>`; a 404 on GET means no threads yet.
   * @param {string} base URL prefix without a trailing slash
   * @returns {{load: function(string): Promise<Array>, save: function(string, Array): Promise<void>}} store
   */
  const http = (base) => ({
    load: async (key) => {
      const r = await fetch(`${base}/${encodeURIComponent(key)}`);
      if (r.status === 404) return [];
      if (!r.ok) throw new Error(`noter: GET ${r.status}`);
      return r.json();
    },
    save: async (key, threads) => {
      const r = await fetch(`${base}/${encodeURIComponent(key)}`, { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(threads) });
      if (!r.ok) throw new Error(`noter: PUT ${r.status}`);
    },
  });

  /**
   * Mount Noter on the page and return its handle; mounting twice returns the first handle. It adds a Comment button
   * (or the C key) that enters comment mode, where a click on an element opens a composer pinned to that point; pins
   * open their thread with replies and Resolve or Reopen, and follow their elements on scroll, resize and DOM changes.
   * `onChange` receives the threads once they are loaded and after every change; `unmount()` removes the overlay and
   * every listener, and lets the page mount Noter again.
   * @param {{key?: string, store?: Object, author?: string, onChange?: function(Array): void}} [opts] key of the page's
   *   threads (default the path), store with load(key) and save(key, threads) (default localStorage), the author of new
   *   messages (default "You") and the change callback
   * @returns {{threads: function(): Array, setMode: function(boolean): void, ready: Promise<void>, unmount: function(): void}} handle
   */
  const mount = (opts) => {
    if (window.Noter.current) return window.Noter.current;
    const o = opts || {};
    const key = o.key || location.pathname;
    const store = o.store || local();
    const author = o.author || "You";
    let threads = [], picking = false, open = null, draft = null;

    const host = document.createElement("noter-overlay");
    host.setAttribute("style", "all:initial;position:fixed;inset:0;pointer-events:none;z-index:2147483647;display:block");
    const root = host.attachShadow({ mode: "open" });
    root.innerHTML = `<style>
      :host { all: initial; font: 13px/1.4 Inter, system-ui, sans-serif; color: #1e1e1e; }
      button { font: inherit; cursor: pointer; }
      .bar { position: fixed; right: 16px; bottom: 16px; display: flex; gap: 6px; pointer-events: auto; }
      .bar button { border: 0; border-radius: 8px; padding: 8px 12px; background: #1e1e1e; color: #fff; box-shadow: 0 2px 8px rgba(0,0,0,.2); }
      .bar button[aria-pressed="true"] { background: ${BLUE}; }
      .hover { position: fixed; border: 1.5px solid ${BLUE}; display: none; box-sizing: border-box; }
      .pin { position: fixed; width: 26px; height: 26px; margin: -26px 0 0 0; border-radius: 13px 13px 13px 2px; border: 2px solid #fff;
        background: ${BLUE}; color: #fff; font-weight: 600; font-size: 12px; pointer-events: auto; box-shadow: 0 1px 4px rgba(0,0,0,.3); padding: 0; }
      .pin.resolved { background: #8a8a8a; }
      .pin.lost { display: none; }
      .card { position: fixed; width: 280px; background: #fff; border-radius: 10px; box-shadow: 0 4px 24px rgba(0,0,0,.2); pointer-events: auto;
        padding: 10px; display: flex; flex-direction: column; gap: 8px; }
      .msg b { display: block; font-weight: 600; }
      .msg p { margin: 2px 0 0; white-space: pre-wrap; word-break: break-word; }
      textarea { font: inherit; resize: vertical; min-height: 54px; border: 1px solid #ccc; border-radius: 6px; padding: 6px; }
      .row { display: flex; gap: 6px; justify-content: flex-end; }
      .row button { border: 1px solid #ccc; background: #fff; border-radius: 6px; padding: 5px 10px; }
      .row button.go { background: ${BLUE}; border-color: ${BLUE}; color: #fff; }
    </style>
    <div class="hover"></div><div class="pins"></div><div class="cards"></div>
    <div class="bar"><button class="mode" aria-pressed="false" title="Comment (C)">Comment</button><button class="done" aria-pressed="false">Show resolved</button></div>`;
    const hover = root.querySelector(".hover"), pins = root.querySelector(".pins"), cards = root.querySelector(".cards");
    const modeBtn = root.querySelector(".mode"), doneBtn = root.querySelector(".done");
    document.documentElement.appendChild(host);

    /**
     * Return the viewport point of an anchor, or null when its element is gone or has no size.
     * @param {Object} a anchor
     * @returns {({x: number, y: number}|null)} point
     */
    const pointOf = (a) => {
      const el = resolve(a);
      if (!el) return null;
      const r = el.getBoundingClientRect();
      if (!r.width && !r.height) return null;
      return { x: r.left + a.rel.x * r.width, y: r.top + a.rel.y * r.height };
    };

    /**
     * Write the threads to the store.
     * @returns {Promise<void>} done
     */
    const persist = () => { if (o.onChange) o.onChange(threads); return store.save(key, threads); };

    /**
     * Move a card next to a viewport point, kept inside the window.
     * @param {HTMLElement} c card
     * @param {{x: number, y: number}} p point
     */
    const moveCard = (c, p) => {
      c.style.left = Math.max(8, Math.min(p.x + 16, innerWidth - 296)) + "px";
      c.style.top = Math.max(8, Math.min(p.y - 20, innerHeight - 220)) + "px";
    };

    /**
     * Replace the open card with an empty one next to a viewport point.
     * @param {{x: number, y: number}} p point
     * @param {string} cls extra class
     * @returns {HTMLElement} card
     */
    const cardAt = (p, cls) => {
      cards.innerHTML = "";
      const c = document.createElement("div");
      c.className = "card " + cls;
      moveCard(c, p);
      cards.appendChild(c);
      return c;
    };

    /**
     * Draw every pin and move the open card to their anchors' current positions; resolved pins show only with
     * "Show resolved" on or while their thread is open.
     */
    const place = () => {
      const showDone = doneBtn.getAttribute("aria-pressed") === "true";
      pins.innerHTML = "";
      threads.forEach((t, i) => {
        if (t.status === "resolved" && !showDone && open !== t.id) return;
        const p = pointOf(t.anchor);
        const b = document.createElement("button");
        b.className = "pin" + (t.status === "resolved" ? " resolved" : "") + (p ? "" : " lost");
        b.textContent = String(i + 1);
        b.dataset.id = t.id;
        b.setAttribute("aria-label", `Comment ${i + 1}: ${t.messages[0].text}`);
        if (p) { b.style.left = p.x + "px"; b.style.top = p.y + "px"; }
        b.onclick = () => show(t.id);
        pins.appendChild(b);
      });
      const card = cards.firstElementChild;
      const t = open && threads.find((x) => x.id === open);
      const p = t ? pointOf(t.anchor) : draft && pointOf(draft);
      if (card && p) moveCard(card, p);
    };

    /** Close the open thread or the composer. */
    const close = () => { open = null; draft = null; cards.innerHTML = ""; place(); };

    /**
     * Add a textarea and a row of buttons to a card; the main button and Ctrl+Enter run `go` with the trimmed text
     * when it is not empty.
     * @param {HTMLElement} c card
     * @param {string} label label of the main button
     * @param {function(string): void} go action
     * @returns {HTMLElement} the row of buttons
     */
    const composer = (c, label, go) => {
      const ta = document.createElement("textarea");
      ta.setAttribute("aria-label", label);
      const row = document.createElement("div");
      row.className = "row";
      const send = document.createElement("button");
      send.className = "go";
      send.textContent = label;
      const submit = () => { const v = ta.value.trim(); if (v) go(v); };
      send.onclick = submit;
      ta.onkeydown = (e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) submit(); else if (e.key !== "Escape") e.stopPropagation(); };
      row.appendChild(send);
      c.append(ta, row);
      setTimeout(() => ta.focus(), 0);
      return row;
    };

    /**
     * Open the composer for a new thread at an anchor; sending saves the thread and opens it.
     * @param {Object} a anchor
     */
    const compose = (a) => {
      open = null;
      draft = a;
      const c = cardAt(pointOf(a) || { x: innerWidth / 2, y: innerHeight / 3 }, "new");
      composer(c, "Comment", (text) => {
        const t = { id: Date.now().toString(36) + Math.random().toString(36).slice(2, 6), anchor: a, status: "open", messages: [{ author, text, at: new Date().toISOString() }] };
        threads.push(t);
        draft = null;
        persist();
        show(t.id);
      });
    };

    /**
     * Open a thread: its messages, a reply box and Resolve or Reopen, which saves and closes it.
     * @param {string} id thread id
     */
    const show = (id) => {
      const t = threads.find((x) => x.id === id);
      if (!t) return;
      open = id;
      draft = null;
      place();
      const c = cardAt(pointOf(t.anchor) || { x: innerWidth / 2, y: innerHeight / 3 }, "thread");
      c.dataset.id = id;
      for (const m of t.messages) {
        const d = document.createElement("div");
        d.className = "msg";
        const b = document.createElement("b"), p = document.createElement("p");
        b.textContent = m.author;
        p.textContent = m.text;
        d.append(b, p);
        c.appendChild(d);
      }
      const row = composer(c, "Reply", (text) => { t.messages.push({ author, text, at: new Date().toISOString() }); persist(); show(id); });
      const st = document.createElement("button");
      st.textContent = t.status === "resolved" ? "Reopen" : "Resolve";
      st.onclick = () => { t.status = t.status === "resolved" ? "open" : "resolved"; persist(); close(); };
      row.prepend(st);
    };

    /**
     * Enter or leave comment mode.
     * @param {boolean} on true to enter
     */
    const setMode = (on) => {
      picking = on;
      modeBtn.setAttribute("aria-pressed", String(on));
      document.documentElement.style.cursor = on ? "crosshair" : "";
      if (!on) hover.style.display = "none";
    };

    /**
     * Return the page element under an event, or null when the event is on Noter's own UI.
     * @param {Event} e event
     * @returns {(Element|null)} element
     */
    const targetOf = (e) => (e.composedPath().includes(host) ? null : e.target.nodeType === 1 ? e.target : null);

    modeBtn.onclick = () => setMode(!picking);
    doneBtn.onclick = () => { doneBtn.setAttribute("aria-pressed", String(doneBtn.getAttribute("aria-pressed") !== "true")); place(); };
    const onMove = (e) => {
      if (!picking) return;
      const el = targetOf(e);
      if (!el) { hover.style.display = "none"; return; }
      const r = el.getBoundingClientRect();
      Object.assign(hover.style, { display: "block", left: r.left + "px", top: r.top + "px", width: r.width + "px", height: r.height + "px" });
    };
    const onClick = (e) => {
      if (!picking) return;
      const el = targetOf(e);
      if (!el) return;
      e.preventDefault();
      e.stopPropagation();
      setMode(false);
      compose(anchorOf(el, e.clientX, e.clientY));
    };
    const onKey = (e) => {
      const t = e.composedPath()[0];
      const typing = t && t.closest && t.closest("input, textarea, select, [contenteditable]");
      if (e.key === "Escape") { if (picking) setMode(false); else close(); }
      else if (!typing && !e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "c" || e.key === "C")) setMode(!picking);
    };
    document.addEventListener("mousemove", onMove, true);
    document.addEventListener("click", onClick, true);
    document.addEventListener("keydown", onKey);
    let frame = 0;

    /** Redraw the pins on the next animation frame, once per frame. */
    const later = () => { if (!frame) frame = requestAnimationFrame(() => { frame = 0; place(); }); };
    addEventListener("scroll", later, true);
    addEventListener("resize", later);
    const watch = new MutationObserver(later);
    watch.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["class", "style"] });

    const ready = store.load(key).then((ts) => { threads = Array.isArray(ts) ? ts : []; place(); if (o.onChange) o.onChange(threads); });

    /**
     * Remove the overlay and every listener Noter added and clear `Noter.current`, leaving the page as it was before the mount,
     * so it can be mounted again.
     * @returns {void}
     */
    const unmount = () => {
      document.removeEventListener("mousemove", onMove, true);
      document.removeEventListener("click", onClick, true);
      document.removeEventListener("keydown", onKey);
      removeEventListener("scroll", later, true);
      removeEventListener("resize", later);
      watch.disconnect();
      cancelAnimationFrame(frame);
      host.remove();
      window.Noter.current = null;
    };
    window.Noter.current = { threads: () => threads, setMode, ready, unmount };
    return window.Noter.current;
  };

  window.Noter = { mount, local, http, current: null };
  const me = document.currentScript;
  if (me && !me.hasAttribute("data-manual")) {
    const go = () => mount({ key: me.dataset.key, author: me.dataset.author, store: me.dataset.store ? http(me.dataset.store) : undefined });
    if (document.body) go(); else document.addEventListener("DOMContentLoaded", go);
  }
})();
