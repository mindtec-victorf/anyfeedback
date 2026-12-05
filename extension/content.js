(() => {
  if (globalThis.__anynote) { globalThis.__anynote.close(); return; }
  const N = globalThis.AnyNote, KEY = N.key(location.href);
  const host = document.createElement("anyfeedback-layer");
  const root = host.attachShadow({ mode: "closed" });
  root.innerHTML = `<style>
    :host { all: initial; }
    * { box-sizing: border-box; font: 13px/1.4 system-ui, sans-serif; }
    .hl { position: fixed; pointer-events: none; outline: 2px solid #7c5cff; background: #7c5cff14; border-radius: 3px; z-index: 2147483645; }
    .pin { position: fixed; width: 24px; height: 24px; margin: -12px 0 0 -12px; border-radius: 12px 12px 12px 2px; background: #7c5cff; color: #fff; font-weight: 600; display: grid; place-items: center; z-index: 2147483646; cursor: pointer; border: 0; box-shadow: 0 1px 4px #0004; }
    .box { position: fixed; z-index: 2147483647; width: 280px; background: #fff; color: #111; border-radius: 8px; box-shadow: 0 6px 24px #0003; padding: 8px; }
    .box textarea { width: 100%; min-height: 64px; resize: vertical; border: 1px solid #ccc; border-radius: 6px; padding: 6px; color: #111; background: #fff; }
    .box small { color: #666; display: block; margin-top: 4px; }
    .bar { position: fixed; right: 16px; bottom: 16px; z-index: 2147483647; display: flex; gap: 6px; align-items: center; background: #111; color: #fff; padding: 6px 8px; border-radius: 10px; box-shadow: 0 6px 24px #0004; }
    .bar b { padding: 0 6px; font-weight: 600; }
    .bar button { border: 0; border-radius: 6px; padding: 6px 10px; background: #2a2a2a; color: #fff; cursor: pointer; }
    .bar button.on { background: #7c5cff; }
    .bar button:focus-visible, .pin:focus-visible { outline: 2px solid #fff; outline-offset: 2px; }
  </style><div class="hl" hidden></div><div class="pins"></div>
  <div class="bar" role="toolbar" aria-label="AnyFeedback">
    <b>AnyFeedback</b>
    <button type="button" data-act="mode" class="on" aria-pressed="true">Comment</button>
    <button type="button" data-act="copy">Copy prompt</button>
    <button type="button" data-act="clear">Clear</button>
    <button type="button" data-act="close" aria-label="Close">✕</button>
  </div>`;
  const $ = (s) => root.querySelector(s), hl = $(".hl"), pins = $(".pins");
  let notes = [], picking = true, box = null;

  /**
   * Save the page's comments in extension storage under the page key.
   * @returns {Promise<void>}
   */
  const save = () => chrome.storage.local.set({ [KEY]: notes });

  /**
   * Draw one numbered pin per comment at its element's spot (a comment whose element is gone keeps no pin) and publish the
   * comments on the layer element for agents that read the page: `data-notes` holds them as JSON ({selector, quote, text})
   * and `data-prompt` the prompt "Copy prompt" would copy. Both exist only while the layer is open.
   * @returns {void}
   */
  const draw = () => {
    host.dataset.notes = JSON.stringify(notes.map(({ selector, quote, text }) => ({ selector, quote, text })));
    host.dataset.prompt = notes.length ? N.prompt({ title: document.title, url: location.href }, notes) : "";
    pins.replaceChildren(...notes.flatMap((n, i) => {
      const el = document.querySelector(n.selector);
      if (!el) return [];
      const r = el.getBoundingClientRect(), p = document.createElement("button");
      p.className = "pin";
      p.type = "button";
      p.textContent = String(i + 1);
      p.title = n.text;
      p.style.left = r.left + r.width * n.fx + "px";
      p.style.top = r.top + r.height * n.fy + "px";
      p.addEventListener("click", (e) => { e.stopPropagation(); edit(el, n, r.left + r.width * n.fx, r.top + r.height * n.fy); });
      return [p];
    }));
    $('[data-act="copy"]').textContent = notes.length ? `Copy prompt (${notes.length})` : "Copy prompt";
  };

  /**
   * Open the comment box at (x, y) for `el`: a new comment when `note` is null, else that comment to edit; Enter saves,
   * Shift+Enter adds a line, Escape cancels, and saving an empty text removes the comment.
   * @param {Element} el The commented element.
   * @param {object|null} note The comment to edit, or null for a new one.
   * @param {number} x Viewport x of the click.
   * @param {number} y Viewport y of the click.
   * @returns {void}
   */
  const edit = (el, note, x, y) => {
    if (box) box.remove();
    box = document.createElement("div");
    box.className = "box";
    box.style.left = Math.min(x + 8, innerWidth - 296) + "px";
    box.style.top = Math.min(y + 8, innerHeight - 130) + "px";
    const ta = document.createElement("textarea");
    ta.setAttribute("aria-label", "Comment");
    ta.value = note ? note.text : "";
    const hint = document.createElement("small");
    hint.textContent = "Enter saves · Shift+Enter new line · Esc cancels";
    box.append(ta, hint);
    root.append(box);
    ta.focus();
    const r = el.getBoundingClientRect();
    ta.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") { box.remove(); box = null; return; }
      if (e.key !== "Enter" || e.shiftKey) return;
      e.preventDefault();
      const text = ta.value.trim();
      if (note && !text) notes = notes.filter((n) => n !== note);
      else if (note) note.text = text;
      else if (text) notes.push({ selector: N.selector(el), quote: N.quote(el), text, fx: r.width ? (x - r.left) / r.width : 0, fy: r.height ? (y - r.top) / r.height : 0 });
      box.remove();
      box = null;
      save();
      draw();
    });
  };

  /**
   * Return the page element under a pointer event, or null when the pointer is on the extension's own layer.
   * @param {MouseEvent} e A pointer event on the page.
   * @returns {Element|null} The element to comment on.
   */
  const target = (e) => (e.composedPath()[0] === host || e.composedPath().includes(host) ? null : e.target);

  const move = (e) => {
    const el = picking && !box && target(e);
    hl.hidden = !el;
    if (!el) return;
    const r = el.getBoundingClientRect();
    Object.assign(hl.style, { left: r.left + "px", top: r.top + "px", width: r.width + "px", height: r.height + "px" });
  };
  const click = (e) => {
    const el = picking && target(e);
    if (!el) return;
    e.preventDefault();
    e.stopPropagation();
    if (box) { box.remove(); box = null; return; }
    hl.hidden = true;
    edit(el, null, e.clientX, e.clientY);
  };
  const key = (e) => { if (e.key === "Escape" && !box) close(); };

  /**
   * Remove the layer and every listener it added; the comments stay saved for the page.
   * @returns {void}
   */
  const close = () => {
    removeEventListener("mousemove", move, true);
    removeEventListener("click", click, true);
    removeEventListener("keydown", key, true);
    removeEventListener("scroll", draw, true);
    removeEventListener("resize", draw);
    host.remove();
    delete globalThis.__anynote;
  };

  root.querySelector(".bar").addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.act === "mode") { picking = !picking; b.classList.toggle("on", picking); b.setAttribute("aria-pressed", String(picking)); hl.hidden = true; }
    if (b.dataset.act === "copy" && notes.length) {
      await navigator.clipboard.writeText(N.prompt({ title: document.title, url: location.href }, notes));
      b.textContent = "Copied";
      setTimeout(draw, 1200);
    }
    if (b.dataset.act === "clear") { notes = []; save(); draw(); }
    if (b.dataset.act === "close") close();
  });
  addEventListener("mousemove", move, true);
  addEventListener("click", click, true);
  addEventListener("keydown", key, true);
  addEventListener("scroll", draw, true);
  addEventListener("resize", draw);
  document.documentElement.append(host);
  globalThis.__anynote = { close };
  chrome.storage.local.get(KEY).then((v) => { notes = v[KEY] || []; draw(); });
})();
