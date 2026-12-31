window.Approval = (() => {
  const TEXT = {
    en: {
      by: "Approved by {who}", plain: "Approved", you: "you", close: "Close", today: "Today", pin: "See it on the pin, comment {n}", pinOn: "See it on the pin, comment {n} on {name}", button: "With the button, no words.", release: "By releasing it for development.",
      covers: "This approval covers", pick: "Pick what this approval covers", out: "not in this approval", change: "Change what it covers", save: "Save", undo: "Undo approval", undone: "Approval undone", saved: "Approval changed", gone: "Approval undone: {label}", more: ["1 more on this page is not covered", "{n} more on this page are not covered"], changedToo: "changed after it",
      changed: "Changed after the approval", fromTo: "{a} to {b}", was: "{v}, approved by {who}", wasPlain: "{v}, approved", old: "The approved version", now: "{v}, waiting for a new approval", nowOk: "{v}, approved by you", current: "The version of now", note: "The approval still counts for {a} only. {b} stays out of the release until someone approves it.",
      noteFlow: "The approval counts for the earlier version only. This one stays out of the release until someone approves it.", version: "version {v}", noteOk: "{b} goes into the next release.", approve: "Approve {v}", approveIt: "Approve this version", see: "See {v}", comment: "Comment",
    },
    "pt-BR": {
      by: "Aprovada por {who}", plain: "Aprovada", you: "você", close: "Fechar", today: "Hoje", pin: "Ver no pino, comentário {n}", pinOn: "Ver no pino, comentário {n} em {name}", button: "Pelo botão, sem palavras.", release: "Ao liberar para desenvolvimento.",
      covers: "Esta aprovação cobre", pick: "Escolha o que esta aprovação cobre", out: "fora desta aprovação", change: "Mudar o que ela cobre", save: "Salvar", undo: "Desfazer aprovação", undone: "Aprovação desfeita", saved: "Aprovação alterada", gone: "Aprovação desfeita: {label}", more: ["Mais 1 nesta página não está coberta", "Mais {n} nesta página não estão cobertas"], changedToo: "mudou depois dela",
      changed: "Mudou depois da aprovação", fromTo: "{a} para {b}", was: "{v}, aprovada por {who}", wasPlain: "{v}, aprovada", old: "A versão aprovada", now: "{v}, à espera de nova aprovação", nowOk: "{v}, aprovada por você", current: "A versão de agora", note: "A aprovação vale só para a {a}. A {b} fica fora da liberação até alguém aprová-la.",
      noteFlow: "A aprovação vale só para a versão anterior. Esta fica fora da liberação até alguém aprová-la.", version: "versão {v}", noteOk: "A {b} entra na próxima liberação.", approve: "Aprovar a {v}", approveIt: "Aprovar esta versão", see: "Ver a {v}", comment: "Comentar",
    },
  };
  const FEW = 3, GAP = 8;
  let host = null, T = TEXT.en, open = null;

  const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
  const fill = (text, v) => text.replace(/\{(\w+)\}/g, (m, k) => (v[k] == null ? m : v[k]));
  const button = (cls, icon, text, act, title) => {
    const b = el("button", cls);
    b.type = "button";
    b.innerHTML = UI.icon(icon);
    if (text) b.append(text);
    if (title) { b.title = title; b.setAttribute("aria-label", title); }
    b.addEventListener("click", act);
    return b;
  };
  const lang = () => document.documentElement.lang || "en";
  const hour = (at) => new Date(at * 1000).toLocaleTimeString(lang(), { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
  const isToday = (at) => new Date(at * 1000).toDateString() === new Date().toDateString();
  const day = (at) => new Date(at * 1000).toLocaleDateString(lang(), { month: "short", day: "numeric" });
  const who = (by) => (by === host.author() || /^(you|você)$/i.test(by) ? T.you : by);
  const boardOf = (id) => host.state().artboards.find((a) => a.id === id);

  /**
   * Return the comment that holds approval `p`, and the one its pin shows: itself, or the one it answers.
   * @param {Object} p approval of an artboard, see `with_approvals`
   * @returns {{said: ?Object, top: ?Object}} both, null when the comment is gone
   */
  const sourceOf = (p) => {
    for (const c of p.comment == null ? [] : host.state().comments) {
      if (c.id === p.comment) return { said: c, top: c };
      const r = (c.replies || []).find((x) => x.id === p.comment);
      if (r) return { said: r, top: c };
    }
    return { said: null, top: null };
  };

  /**
   * Return the ids of the artboards approval `p` of artboard `id` covers: every one of the page approved by the same comment, or only that one.
   * @param {string} id artboard id
   * @param {Object} p its approval
   * @returns {string[]} artboard ids
   */
  const coverOf = (id, p) => (p.comment == null ? [id] : host.state().artboards.filter((a) => a.approval && a.approval.comment === p.comment).map((a) => a.id));

  const versionOf = (a, rev) => (host.state().flow || !rev ? "" : "v" + rev);

  /**
   * Return what the strip under artboard `a` says of its approval: the dot, the text, who and when or the versions, and whether
   * it changed after the approval; null for an artboard with no approval to tell or already in development.
   * @param {Object} a artboard
   * @param {string} text what the strip says of an artboard that did not change
   * @returns {?{cls: string, text: string, side: string, changed: boolean}} the strip
   */
  const strip = (a, text) => {
    const p = a.approval;
    if (!p || !["approved", "chosen", "active"].includes(a.state)) return null;
    const from = versionOf(a, p.rev), by = [p.by && who(p.by), p.at && (isToday(p.at) ? hour(p.at) : day(p.at))].filter(Boolean).join(", ");
    return p.changed ? { cls: "ask", text: T.changed, side: from ? fill(T.fromTo, { a: from, b: versionOf(a, a.rev) }) : "", changed: true } : { cls: "sel", text, side: by, changed: false };
  };

  /**
   * Return the last thing the agent said it did on artboard `a` after `at`, cut to 160 characters, or "".
   * @param {Object} a artboard
   * @param {number} at seconds since the epoch
   * @returns {string} its words
   */
  const lastWords = (a, at) => {
    const all = host.state().comments.filter((c) => c.artboard_id === a.id).flatMap((c) => c.replies || []).filter((r) => r.author === "agent" && r.created_at >= at);
    const text = all.length ? all.sort((x, y) => x.created_at - y.created_at).pop().text.replace(/\s+/g, " ").trim() : "";
    return text.length > 160 ? text.slice(0, 159).trimEnd() + "…" : text;
  };

  const stamp = (at, mid) => (at ? `${isToday(at) ? (mid ? T.today.toLowerCase() : T.today) : day(at)}, ${hour(at)}` : "");

  /**
   * Return the head of the popover: the dot, the title and the close button.
   * @param {string} dot dot class
   * @param {string} text title
   * @returns {HTMLElement} head
   */
  const head = (dot, text) => {
    const h = el("div", "apv-h");
    h.append(el("i", "dot " + dot), el("h2", "", text), button("q s", "no", "", close, `${T.close}, Esc`));
    return h;
  };

  /**
   * Fill the popover with the approval of artboard `a`: who, when, in which words, the artboards it covers and the ways to change or undo it.
   * @param {Object} a artboard with an approval that stands
   * @returns {Node[]} content
   */
  const record = (a) => {
    const p = a.approval, { said, top } = sourceOf(p), kind = top && said === top ? (top.anchor || {}).kind : "", out = [head("sel", p.by ? fill(T.by, { who: who(p.by) }) : T.plain)];
    if (p.at) out.push(el("p", "apv-w", stamp(p.at)));
    const quote = el("div", "apv-q", p.words ? `“${p.words}”` : kind === "release" ? T.release : kind === "verdict" ? T.button : "");
    if (p.words && top) {
      const on = boardOf(top.artboard_id);
      const go = el("button", "lk", fill(on ? T.pinOn : T.pin, { n: top.number, name: on && on.label }));
      go.type = "button";
      go.addEventListener("click", () => { close(); host.goTo(top); });
      quote.append(go);
    }
    if (quote.textContent) out.push(quote);
    const cover = open.edit || new Set(coverOf(a.id, p)), all = host.state().artboards.filter((x) => cover.has(x.id) || (!["archived", "rejected", "generating"].includes(x.state) && !(x.label || "").endsWith(" · Delivered")));
    const outside = all.filter((x) => !cover.has(x.id)), fixed = p.comment == null || kind === "release", few = !fixed && outside.length <= FEW;
    const list = el("div", "apv-l" + (open.edit ? " ed" : ""));
    for (const x of open.edit ? all : all.filter((y) => cover.has(y.id) || few)) {
      const on = cover.has(x.id), row = el(open.edit ? "button" : "div", "apv-r" + (on ? " in" : "")), tick = el("span", "tk");
      tick.innerHTML = UI.icon("ok");
      row.append(tick, el("b", "", x.label), el("span", "", !on ? T.out : x.approval && x.approval.comment === p.comment && x.approval.changed && x.state !== "developing" ? T.changedToo : [host.letter(x.id) && fill(T.version, { v: host.letter(x.id) }), versionOf(x, x.approval && x.approval.comment === p.comment ? x.approval.rev : x.rev)].filter(Boolean).join(", ")));
      if (open.edit) {
        row.type = "button";
        row.setAttribute("role", "checkbox");
        row.setAttribute("aria-checked", String(on));
        row.dataset.k = x.id;
        row.addEventListener("click", () => { if (on) cover.delete(x.id); else cover.add(x.id); draw(); });
      }
      list.append(row);
    }
    if (!open.edit && !few && !fixed) list.append(el("p", "apv-m", fill(T.more[outside.length === 1 ? 0 : 1], { n: outside.length })));
    out.push(el("h3", "", open.edit ? T.pick : T.covers), list);
    const acts = el("div", "apv-a");
    if (open.edit) acts.append(button("b s main", "ok", T.save, () => save(a.id, p, open.edit)));
    else {
      if (!fixed) acts.append(button("b s", "pen", T.change, () => { open.edit = new Set(cover); draw(); }));
      acts.append(button("b s no", "redo", T.undo, () => { close(); if (fixed) host.rule(a.id, "active"); else host.cover(p, new Set(), T.undone, T.gone); }));
    }
    out.push(acts);
    return out;
  };

  /**
   * Save the artboards `picked` as what approval `p` covers, or do nothing when they are the same; closes the popover when artboard `id` is no longer in it.
   * @param {string} id artboard the popover is on
   * @param {Object} p approval
   * @param {Set<string>} picked artboard ids
   * @returns {void}
   */
  const save = (id, p, picked) => {
    const before = coverOf(id, p);
    open.edit = null;
    if (!picked.has(id)) close(); else draw();
    if (before.length !== picked.size || before.some((x) => !picked.has(x))) host.cover(p, picked, picked.size ? T.saved : T.undone, T.gone);
  };

  /**
   * Fill the popover with what happened to artboard `a` since its approval `p`: the approved version, the one of now with what the agent said it did, and the ways out.
   * @param {Object} a artboard
   * @param {Object} p the approval of the earlier version
   * @returns {Node[]} content
   */
  const story = (a, p) => {
    const ok = !a.approval.changed, from = versionOf(a, p.rev), to = versionOf(a, a.rev), line = el("div", "apv-t"), names = { a: from, b: to, v: from, who: p.by && who(p.by) };
    const step = (dot, title, text) => { const d = el("div"); d.append(el("i", "dot " + dot), el("b", "", title), el("br"), text); line.append(d); };
    step("sel", from ? fill(p.by ? T.was : T.wasPlain, names) : T.old, [from ? "" : p.by && fill(T.by, names), stamp(p.at, !from && p.by)].filter(Boolean).join(", ") + (p.words ? `. “${p.words}”` : ""));
    const done = lastWords(a, p.at || 0);
    step(ok ? "sel" : "ask", to ? fill(ok ? T.nowOk : T.now, { v: to }) : T.current, [(a.updated_at || done) && [host.agent(), stamp(a.updated_at, host.agent())].filter(Boolean).join(", "), done].filter(Boolean).join(". "));
    const acts = el("div", "apv-a");
    if (!ok) acts.append(button("b s main", "ok", to ? fill(T.approve, { v: to }) : T.approveIt, () => { see(false); open.old = p; host.rule(a.id, "approved"); }));
    if (from && (a.versions || []).some((v) => v.rev === p.rev)) acts.append(button("b s", "eye", fill(T.see, { v: open.seen ? to : from }), () => { see(!open.seen); draw(); }));
    acts.append(button("b s no", "com", T.comment, () => { close(); host.comment(a.id); }));
    return [head(ok ? "sel" : "ask", ok ? fill(T.by, { who: T.you }) : T.changed), line, el("p", "apv-n", ok ? fill(T.noteOk, { b: to || T.current }) : from ? fill(T.note, names) : T.noteFlow), acts];
  };

  /**
   * Show on the artboard of the popover the version that was approved, or the one of now.
   * @param {boolean} on whether to show the approved one
   * @returns {void}
   */
  const see = (on) => {
    if (!open || Boolean(open.seen) === on) return;
    const a = boardOf(open.id);
    open.seen = on;
    if (a) host.era(a.id, on ? (open.old || a.approval).rev : 0);
  };

  /**
   * Draw the popover for the state of now and light the artboards it covers; it closes when its artboard has no approval any more.
   * @returns {void}
   */
  const draw = () => {
    if (!open) return;
    const a = boardOf(open.id);
    if (!a || !a.approval || !strip(a, "")) { close(); return; }
    const changed = a.approval.changed || open.old, key = JSON.stringify([a, open.edit && [...open.edit], open.seen, host.state().artboards.map((x) => [x.id, x.label, x.rev, x.state, x.approval])]);
    host.light(changed ? [] : open.edit ? [...open.edit] : coverOf(a.id, a.approval), a.id);
    if (key === open.key) return;
    open.key = key;
    const at = document.activeElement && open.box.contains(document.activeElement) ? document.activeElement.dataset.k || "" : null, y = open.box.querySelector(".apv-l");
    const top = y ? y.scrollTop : 0;
    open.box.replaceChildren(...(changed ? story(a, open.old || a.approval) : record(a)));
    const list = open.box.querySelector(".apv-l");
    if (list) list.scrollTop = top;
    if (at != null) ([...open.box.querySelectorAll("[data-k]")].find((n) => n.dataset.k === at) || open.box).focus({ preventScroll: true });
    open.box.setAttribute("aria-label", open.box.querySelector("h2").textContent);
  };

  /**
   * Keep the popover by its artboard while it is open: under the strip, or beside the artboard when it changed and there is room, always inside the window and clear of the toolbar.
   * @returns {void}
   */
  const follow = () => {
    if (!open) return;
    const r = host.spot(open.id);
    if (r) {
      const w = open.box.offsetWidth, h = open.box.offsetHeight, side = (open.old || (boardOf(open.id).approval || {}).changed) && r.right + GAP + w < innerWidth;
      const x = Math.max(GAP, Math.min(side ? r.right + GAP : r.left, innerWidth - w - GAP)), y = side ? r.top : r.foot + GAP, dock = document.getElementById("dock").getBoundingClientRect(), low = x < dock.right && x + w > dock.left ? dock.top : innerHeight;
      const at = `${Math.round(x)}px ${Math.round(Math.max(GAP + 48, Math.min(y, low - h - GAP)))}px`;
      if (open.at !== at) { open.at = at; open.box.style.translate = at; }
    }
    requestAnimationFrame(follow);
  };

  const key = (e) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };
  const outside = (e) => { if (open && !open.box.contains(e.target) && !e.target.closest(".ab-ft, .undo")) close(); };

  /**
   * Close the popover, bring back the version of now and the focus.
   * @returns {void}
   */
  const close = () => {
    if (!open) return;
    see(false);
    const { box, from } = open, held = box.contains(document.activeElement);
    open = null;
    removeEventListener("keydown", key, true);
    removeEventListener("pointerdown", outside, true);
    host.light([], null);
    box.remove();
    if (held && from && from.isConnected) from.focus({ preventScroll: true });
  };

  /**
   * Open the popover of the approval of artboard `id`, or close it when it is the one open.
   * @param {string} id artboard id
   * @returns {void}
   */
  const toggle = (id) => {
    const same = open && open.id === id;
    close();
    if (same) return;
    const box = el("section", "apv");
    box.setAttribute("role", "dialog");
    box.tabIndex = -1;
    open = { id, box, from: document.activeElement, edit: null, seen: false, old: null, key: "", at: "" };
    document.body.append(box);
    draw();
    if (!open) return;
    addEventListener("keydown", key, true);
    addEventListener("pointerdown", outside, true);
    follow();
    box.focus({ preventScroll: true });
  };

  return { mount: (h) => { host = h; }, speak: (code) => { T = TEXT[code] || TEXT.en; }, strip, toggle, draw, close, seeing: (id) => Boolean(open && open.id === id && open.seen) };
})();
