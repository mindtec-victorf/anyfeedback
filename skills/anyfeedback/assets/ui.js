window.UI = (() => {
  const PATHS = {
    move: "M4 3l12 5-5 2-2 6z", com: "M3 17v-7a7 7 0 1 1 7 7z", text: "M4 6V4h12v2M10 4v12M8 16h4",
    sec: "M3 7V3h4M13 3h4v4M17 13v4h-4M7 17H3v-4", mon: "M3 4h14v9H3zM7 17h6M10 13v4", lap: "M4 4h12v9H4zM2 16h16",
    tab: "M5 2h10v16H5zM9 15.5h2", pho: "M6.5 2h7v16h-7zM9.3 15.5h1.4", eye: "M2 10s3-5 8-5 8 5 8 5-3 5-8 5-8-5-8-5zM10 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4",
    grid: "M3 3h6v6H3zM11 3h6v6h-6zM3 11h6v6H3zM11 11h6v6h-6z", left: "M3 4h14v12H3zM8 4v12", right: "M3 4h14v12H3zM12 4v12",
    doc: "M5 2h7l3 3v13H5zM8 9h4M8 12h4", rocket: "M8 12c0-5 4-9 9-9 0 5-4 9-9 9zM8 12l-4-1 3-3M9 13l1 4 3-3M5 14c-1 1-1 3-1 3s2 0 3-1", send: "M17 3L3 9l5 2 2 5zM8 11l4-4",
    save: "M5 3h10v14l-5-4-5 4z", frame: "M6 2v16M14 2v16M2 6h16M2 14h16", ok: "M4 10l4 4 8-8",
    no: "M5 5l10 10M15 5L5 15", del: "M4 6h12M8 6V4h4v2M6 6l1 11h6l1-11", clip: "M13 6l-5 5a2 2 0 0 0 3 3l5-5a3.5 3.5 0 0 0-5-5l-5 5a5 5 0 0 0 7 7l4-4",
    search: "M9 3a6 6 0 1 0 0 12A6 6 0 0 0 9 3zM13.5 13.5L17 17", cmp: "M3 4h6v12H3zM11 4h6v12h-6z", curtain: "M3 4h14v12H3zM10 2v16M7 8l-2 2 2 2M13 8l2 2-2 2",
    diff: "M3 3h9v9H3zM8 8h9v9H8z", back: "M12 4l-6 6 6 6", down: "M5 8l5 5 5-5",
    next: "M8 4l6 6-6 6", folder: "M3 5h5l2 2h7v9H3z", clock: "M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM10 6v4l3 2",
    inbox: "M3 11l2-7h10l2 7v5H3zM3 11h4l1 2h4l1-2h4", people: "M7 4a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM2 17c0-3 2-5 5-5s5 2 5 5M13 4.5a3 3 0 0 1 0 5.5M14.5 12.5c2 .5 3.5 2 3.5 4.5", plus: "M10 4v12M4 10h12",
    up: "M10 13V3M6 7l4-4 4 4M3 13v4h14v-4", cloud: "M6 15a4 4 0 0 1 0-8 5 5 0 0 1 9.5 1.5A3.3 3.3 0 0 1 15 15z", more: "M5 10h.01M10 10h.01M15 10h.01",
    drag: "M8 5h.01M12 5h.01M8 10h.01M12 10h.01M8 15h.01M12 15h.01", link: "M8 12l4-4M9 6l2-2a3.5 3.5 0 0 1 5 5l-2 2M11 14l-2 2a3.5 3.5 0 0 1-5-5l2-2", ask: "M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM8 8a2 2 0 1 1 2.5 2c-.4.2-.5.5-.5 1M10 14h.01",
    stack: "M10 2.5l7.5 4-7.5 4-7.5-4zM2.5 10.5l7.5 4 7.5-4M2.5 14l7.5 4 7.5-4", full: "M4 8V4h4M12 4h4v4M16 12v4h-4M8 16H4v-4",
    redo: "M15 6a6 6 0 1 0 1 6M15 2v4h-4", stop: "M5 5h10v10H5z", gear: "M10 7a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM10 2v3M10 15v3M2 10h3M15 10h3M4.3 4.3l2.2 2.2M13.5 13.5l2.2 2.2M4.3 15.7l2.2-2.2M13.5 6.5l2.2-2.2",
    page: "M4 3h12v14H4zM4 7h12", warn: "M10 3l8 14H2zM10 8v4M10 14.5h.01", eyeOff: "M2 10s3-5 8-5 8 5 8 5-3 5-8 5-8-5-8-5zM4 16L16 4",
    box: "M3 3h14v5H3zM4.5 8v9h11V8M8 11.5h4", arrow: "M3 5h4a3 3 0 0 1 3 3v4a3 3 0 0 0 3 3h4M14 12l3 3-3 3", time: "M3 14h14M6 14v-3M10 14V8M14 14V5",
    center: "M3 7V3h4M13 3h4v4M17 13v4h-4M7 17H3v-4M10 8a2 2 0 1 0 0 4 2 2 0 0 0 0-4", many: "M6 4a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM14 4a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM10 11.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z", pen: "M4 16h3l9-9-3-3-9 9z",
    play: "M6 4l10 6-10 6z", both: "M3 3h9v9H3zM8 8h9v9H8z", dl: "M10 3v10M6 9l4 4 4-4M3 13v4h14v-4",
  };

  Object.assign(PATHS, {
    shield: "M10 2.500l6 2.500v5c0 4-3 6-6 7.500-3-1.500-6-3.500-6-7.500V5z", card: "M3 5h14v10H3zM3 8.500h14",
  });
  PATHS.copy = "M7 7h10v10H7zM13 7V3H3v10h4";

  /**
   * Return the drawing of the line icon `name`, or "" when there is none.
   * @param {string} name icon name
   * @returns {string} SVG path data
   */
  const path = (name) => PATHS[name] || "";

  /**
   * Return the markup of the line icon `name`, drawn on a 20 × 20 grid in the text color and sized by the `.i` rule.
   * @param {string} name icon name, a key of PATHS
   * @returns {string} SVG markup
   */
  const icon = (name) => `<svg class="i" viewBox="0 0 20 20" aria-hidden="true"><path d="${PATHS[name]}"/></svg>`;

  /**
   * Return the width class of a button that holds `text` and an icon: the narrowest of the five button widths it fits in.
   * @param {string} text button label
   * @returns {string} w1 to w5
   */
  const width = (text) => "w" + ([8, 12, 17, 23].filter((n) => text.length > n).length + 1);

  /**
   * Make button `b` run `run` only when it is held for 1 second, with the mouse, a finger, Enter or Space, for what cannot be
   * undone: the button fills meanwhile (class `holding`), and letting go, leaving it or Escape before the end cancels and empties
   * it. A plain click does nothing but show `hint` in place of the label for a moment.
   * @param {HTMLButtonElement} b button
   * @param {string} hint text that says to hold it
   * @param {Function} run action
   * @returns {void}
   */
  const hold = (b, hint, run) => {
    const label = b.lastChild, text = label.data;
    let timer = 0, back = 0;
    const stop = () => { clearTimeout(timer); timer = 0; b.classList.remove("holding"); };
    const start = () => {
      if (timer || b.disabled) return;
      b.classList.add("holding");
      timer = setTimeout(() => { const on = b.isConnected && b.offsetParent; stop(); if (on) run(); }, Motion.TIMES.hold);
    };
    b.classList.add("hold");
    b.setAttribute("aria-description", hint);
    b.addEventListener("pointerdown", (e) => { if (e.button === 0) start(); });
    for (const t of ["pointerup", "pointerleave", "pointercancel", "blur"]) b.addEventListener(t, stop);
    b.addEventListener("contextmenu", (e) => { e.preventDefault(); e.stopPropagation(); });
    b.addEventListener("keydown", (e) => {
      if (e.key === "Escape") stop();
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      if (!e.repeat) start();
    });
    b.addEventListener("keyup", (e) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      if (timer) b.click();
      stop();
    });
    b.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      label.data = hint;
      clearTimeout(back);
      back = setTimeout(() => { label.data = text; }, 1600);
    });
  };

  /**
   * Make the light of `node` follow the mouse with a delay: the CSS variables `--mx` and `--my` hold the position of the light in
   * px inside the node and `--n` how close the mouse is, from 0 at `reach` px away to 1 over it. The light fades out when the
   * mouse leaves the page or enters a frame, holds still while a mouse button is down, and stays off for touch and with reduced
   * motion. Nothing runs between movements.
   * @param {HTMLElement} node lit element
   * @param {{reach: number, lag: number, fade: number, pull?: boolean}} o distance in px, delays in ms of the position and of the
   *   strength, and whether the node also leans up to a few px toward the mouse (`--tx`, `--ty`)
   * @returns {void}
   */
  const follow = (node, { reach, lag, fade, pull }) => {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const at = { x: 0, y: 0, n: 0 }, to = { x: 0, y: 0, n: 0 };
    let frame = 0, last = 0;
    const step = (now) => {
      const dt = Math.min(50, now - last), k = 1 - Math.exp(-dt / lag), m = 1 - Math.exp(-dt / fade);
      last = now;
      at.x += (to.x - at.x) * k;
      at.y += (to.y - at.y) * k;
      at.n += (to.n - at.n) * m;
      const more = Math.abs(to.n - at.n) > 0.004 || (to.n > 0 && Math.abs(to.x - at.x) + Math.abs(to.y - at.y) > 0.5);
      if (!more) at.n = to.n;
      const put = (key, v) => node.style.setProperty(key, v);
      put("--mx", at.x.toFixed(1) + "px");
      put("--my", at.y.toFixed(1) + "px");
      put("--n", at.n.toFixed(3));
      if (pull) {
        put("--tx", ((at.x / node.offsetWidth - 0.5) * 7 * at.n).toFixed(2) + "px");
        put("--ty", ((at.y / node.offsetHeight - 0.5) * 4 * at.n).toFixed(2) + "px");
      }
      frame = more ? requestAnimationFrame(step) : 0;
    };
    const run = () => { if (!frame) { last = performance.now(); frame = requestAnimationFrame(step); } };
    const off = () => { if (to.n) { to.n = 0; run(); } };
    addEventListener("pointermove", (e) => {
      if (e.pointerType === "touch" || e.buttons) return;
      const b = node.getBoundingClientRect(), x = e.clientX - b.left, y = e.clientY - b.top;
      const n = b.width && !node.disabled ? Math.max(0, 1 - Math.hypot(Math.max(-x, 0, x - b.width), Math.max(-y, 0, y - b.height)) / reach) : 0;
      if (!n) { off(); return; }
      if (at.n < 0.01) Object.assign(at, { x, y });
      Object.assign(to, { x, y, n });
      run();
    }, { passive: true });
    addEventListener("pointerover", (e) => { if (e.target.tagName === "IFRAME") off(); }, { passive: true });
    document.documentElement.addEventListener("pointerleave", off);
  };

  /**
   * Add the drag edge of a side panel to the page. Dragging it, or the left and right arrow keys while it has focus, changes
   * the width, and a double click restores `def`. The width is held in the CSS variable `--<name>-w` on the root element and
   * kept in localStorage `anyfeedback.<name>W`. The edge element carries the id `rz-<name>` and the classes `rz` and `side`.
   * @param {{side: "l"|"r", name: string, def: number, min: number, max: number}} o side of the window the panel is on, name
   *   of the width and its default, smallest and largest value in px
   * @returns {HTMLElement} the edge element
   */
  const resizer = ({ side, name, def, min, max }) => {
    const key = `anyfeedback.${name}W`, dir = side === "l" ? 1 : -1, edge = document.createElement("div");
    let width = def;
    const set = (v, keep) => {
      width = Math.round(Math.max(min, Math.min(max, v)));
      document.documentElement.style.setProperty(`--${name}-w`, width + "px");
      edge.setAttribute("aria-valuenow", width);
      if (keep) try { localStorage.setItem(key, width); } catch (e) { return; }
    };
    edge.id = "rz-" + name;
    edge.className = "rz " + side;
    edge.tabIndex = 0;
    for (const [k, v] of [["role", "separator"], ["aria-orientation", "vertical"], ["aria-valuemin", min], ["aria-valuemax", max]]) edge.setAttribute(k, v);
    let kept = 0;
    try { kept = Number(localStorage.getItem(key)); } catch (e) { kept = 0; }
    set(kept || def);
    edge.addEventListener("pointerdown", (e) => {
      if (e.button) return;
      e.preventDefault();
      edge.setPointerCapture(e.pointerId);
      edge.classList.add("on");
      const x = e.clientX, from = width, move = (m) => set(from + dir * (m.clientX - x));
      edge.addEventListener("pointermove", move);
      edge.addEventListener("lostpointercapture", () => { edge.removeEventListener("pointermove", move); edge.classList.remove("on"); set(width, true); }, { once: true });
    });
    edge.addEventListener("dblclick", () => set(def, true));
    edge.addEventListener("keydown", (e) => {
      const d = { ArrowLeft: -16, ArrowRight: 16 }[e.key];
      if (!d) return;
      e.preventDefault();
      e.stopPropagation();
      set(width + dir * d, true);
    });
    document.body.append(edge);
    return edge;
  };

  /**
   * Return the effects the person chose, "full" (when none), "light" or "off", kept in localStorage `anyfeedback.effects`;
   * with `choice`, keep it first. The choice is also set as `data-effects` on the root element, which the style sheet reads.
   * @param {string} [choice] full, light or off
   * @returns {string} the chosen effects
   */
  const effects = (choice) => {
    let v = choice;
    try {
      if (choice) localStorage.setItem("anyfeedback.effects", choice);
      else v = localStorage.getItem("anyfeedback.effects");
    } catch (e) { v = choice; }
    v = v === "light" || v === "off" ? v : "full";
    document.documentElement.dataset.effects = v;
    return v;
  };

  /**
   * Build an empty or error state: an icon, what happened, what to do and its buttons side by side.
   * @param {string} name icon name
   * @param {string} title what happened
   * @param {string} text what to do
   * @param {{label: string, icon: string, act: Function, go: (boolean|undefined)}[]} buttons one or two; `go` marks the main one
   * @returns {HTMLDivElement} the `.em` block
   */
  const state = (name, title, text, buttons) => {
    const box = document.createElement("div");
    box.className = "em";
    box.innerHTML = `<i class="em-ic">${icon(name)}</i><h1></h1><p></p><div class="act"></div>`;
    box.querySelector("h1").textContent = title;
    box.querySelector("p").textContent = text;
    for (const b of buttons) {
      const n = document.createElement("button");
      n.type = "button";
      n.className = "b w3" + (b.go ? " go" : "");
      n.innerHTML = icon(b.icon);
      n.append(b.label);
      n.addEventListener("click", b.act);
      box.querySelector(".act").append(n);
    }
    return box;
  };

  /**
   * Watch the server of this page by reading `/api/config` every 5 seconds, every second after a failure. After two reads in a
   * row without an answer the stopped state covers the page; when the server answers again the state leaves and `back` runs. In the
   * window of the app its main button starts the server again; in a browser, which cannot, it reads once more. The other button
   * shows when the server last answered, its address and why the last read failed.
   * @param {{title: string, text: string, retry: string, start: string, why: string, last: string, late: string}} words the texts of the
   *   stopped state; `last` has the time at {t}
   * @param {Function} [back] called when the server answers again
   * @returns {void}
   */
  const alive = (words, back) => {
    let missed = 0, veil = null, timer = 0, heard = new Date(), cause = "";
    let host = null;
    try { host = parent !== window && parent.chrome && parent.chrome.webview ? parent : null; } catch (e) { host = null; }
    const start = () => { if (host) host.postMessage({ anyfeedback: "computer", op: "restart" }, location.origin); look(); };
    const explain = () => {
      const old = veil.querySelector("code"), code = document.createElement("code");
      if (old) { old.remove(); return; }
      code.textContent = [words.last.replace("{t}", heard.toLocaleTimeString()), location.origin, cause].filter(Boolean).join("\n");
      veil.querySelector(".act").before(code);
    };
    const look = async () => {
      clearTimeout(timer);
      let ok = true;
      try { await fetch("/api/config", { cache: "no-store", signal: AbortSignal.timeout(8000) }); heard = new Date(); } catch (e) { ok = false; cause = e.name === "TimeoutError" ? words.late : String(e.message || e); }
      missed = ok ? 0 : missed + 1;
      if (ok && veil) {
        const gone = veil;
        veil = null;
        Motion.leave(gone, "fade");
        if (back) back();
      }
      if (missed > 1 && !veil) {
        veil = document.createElement("div");
        veil.className = "stopped-page";
        veil.setAttribute("role", "alert");
        veil.append(state("warn", words.title, words.text, [{ label: host ? words.start : words.retry, icon: "redo", act: start, go: true }, { label: words.why, icon: "doc", act: explain }]));
        veil.insertAdjacentHTML("afterbegin", '<i class="mk"></i>');
        document.body.append(veil);
        veil.querySelector("button").focus();
      }
      clearTimeout(timer);
      timer = setTimeout(look, missed ? 1000 : 5000);
    };
    timer = setTimeout(look, 5000);
  };

  effects();
  addEventListener("storage", (e) => { if (e.key === "anyfeedback.effects") effects(); });
  for (const n of document.querySelectorAll("[data-icon]")) n.insertAdjacentHTML("afterbegin", icon(n.dataset.icon));
  /**
   * Return what the person cleared from For you, kept in this browser: for each key, the moment of the notice when it was cleared.
   * @returns {Object<string, (string|number)>} cleared notices, empty when none was kept or it is unreadable
   */
  const clearedMap = () => { try { return JSON.parse(localStorage.getItem("anyfeedback.cleared") || "{}") || {}; } catch (e) { return {}; } };

  /**
   * Tell whether the person cleared notice `key` as it stands; something new in it, a later `at`, brings it back.
   * @param {(string|number)} key comment id, or "v" and the artboard id for a check
   * @param {(string|number)} at id of the last message of the comment, or time of the check
   * @returns {boolean} whether it stays out of For you
   */
  const cleared = (key, at) => clearedMap()[key] === at;

  /**
   * Take notices out of For you, here and on the other pages open.
   * @param {Array<Array<(string|number)>>} list pairs of key and moment, as `cleared` takes them
   * @returns {void}
   */
  const clear = (list) => {
    const m = clearedMap();
    for (const [key, at] of list) m[key] = at;
    try { localStorage.setItem("anyfeedback.cleared", JSON.stringify(m)); } catch (e) { return; }
  };

  /**
   * Let the person change the name `name` shows where it is: a text box takes its exact place and font inside `host`, with only a
   * blue underline, and nothing around it moves. Enter or leaving the box ends with the new name, Escape gives it up. `host` keeps
   * the class `naming` meanwhile.
   * @param {HTMLElement} name element that shows the name
   * @param {HTMLElement} host row or tile around it that receives the box
   * @param {{value: string, label: string}} o name now and what the box is called
   * @param {function(string): void} end receives the new name once, or "" when it is empty, the same or given up
   * @returns {void}
   */
  const rename = (name, host, { value, label }, end) => {
    const input = document.createElement("input"), look = getComputedStyle(name), after = name.nextElementSibling;
    host.classList.add("naming");
    const at = name.getBoundingClientRect(), box = host.getBoundingClientRect(), next = after && after.getBoundingClientRect();
    const right = next && next.width && next.left >= at.right - 1 ? next.left - 8 : box.right - 16;
    input.className = "ren";
    input.value = value;
    input.setAttribute("aria-label", label);
    Object.assign(input.style, { left: at.left - box.left - host.clientLeft + "px", top: at.top - box.top - host.clientTop + "px", width: right - at.left + "px", height: at.height + "px", font: look.font, color: look.color });
    name.style.visibility = "hidden";
    host.append(input);
    input.focus();
    input.select();
    let done = false;
    const finish = (keep) => {
      if (done) return;
      done = true;
      const text = input.value.trim();
      input.remove();
      name.style.visibility = "";
      host.classList.remove("naming");
      end(keep && text !== value ? text : "");
    };
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") finish(true); else if (e.key === "Escape") finish(false); e.stopPropagation(); });
    input.addEventListener("click", (e) => { e.preventDefault(); e.stopPropagation(); });
    input.addEventListener("blur", () => finish(true));
  };

  /**
   * Return whether an approval of artboard `a` by the person is on record, or one of its version `rev` when given. The state of an
   * artboard does not tell: it can go into development with nobody having approved it.
   * @param {Object} a artboard from the API
   * @param {(string|number)} [rev] version
   * @returns {boolean} whether it is on record
   */
  const approved = (a, rev) => Boolean(a.approval) && (rev == null || String(a.approval.rev) === String(rev));

  return { icon, path, rename, width, hold, follow, resizer, effects, state, alive, cleared, clear, approved };
})();

if (parent !== window) parent.postMessage({ anyfeedback: "here" }, location.origin);
