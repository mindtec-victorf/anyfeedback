window.Review = (() => {
  const TEXT = {
    en: {
      files: "Files", review: "Review", view: "View", next: "Next to see", all: "Pages in review order", to_see: "To see", commented: "Commented", approved: "Approved", one: { to_see: "To see", commented: "Commented", approved: "Approved" }, open: "Open", drag: "Drag to change the review order, or use the up and down arrows",
      changed: "{label} changed after the approval.", changedBy: "{label} changed after {who}'s approval.", changedYou: "{label} changed after your approval.", fromTo: "{label} changed after {who}'s approval: {a} to {b}.", fromToYou: "{label} changed after your approval: {a} to {b}.", fresh: "New since your last visit.", waits: "Waiting for your review.", button: "Approved with the button.", empty: "No artboards yet.",
      more: "and {n} more", ofBoards: ["{a} of 1 artboard approved", "{a} of {n} artboards approved"], boards: ["{a} of 1 artboard", "{a} of {n} artboards"], withAgent: ["1 comment with {who}", "{n} comments with {who}"], agent: "the agent", you: "you",
      none: "No pages to review", noneText: "Move a file to this folder and its pages show up here.", noneHere: "No page here now.", failed: "Could not read the pages of this folder.", again: "Try again",
    },
    "pt-BR": {
      files: "Arquivos", review: "Revisão", view: "Visão", next: "Próxima por ver", all: "Páginas em ordem de revisão", to_see: "Por ver", commented: "Comentadas", approved: "Aprovadas", one: { to_see: "Por ver", commented: "Comentada", approved: "Aprovada" }, open: "Abrir", drag: "Arraste para mudar a ordem de revisão ou use as setas para cima e para baixo",
      changed: "{label} mudou depois da aprovação.", changedBy: "{label} mudou depois da aprovação de {who}.", changedYou: "{label} mudou depois da sua aprovação.", fromTo: "{label} mudou depois da aprovação de {who}: {a} para {b}.", fromToYou: "{label} mudou depois da sua aprovação: {a} para {b}.", fresh: "Novidade desde a sua última visita.", waits: "À espera da sua revisão.", button: "Aprovada pelo botão.", empty: "Nenhuma prancheta ainda.",
      more: "e mais {n}", ofBoards: ["{a} de 1 prancheta aprovada", "{a} de {n} pranchetas aprovadas"], boards: ["{a} de 1 prancheta", "{a} de {n} pranchetas"], withAgent: ["1 comentário com {who}", "{n} comentários com {who}"], agent: "o agente", you: "você",
      none: "Nenhuma página para revisar", noneText: "Mova um arquivo para esta pasta e as páginas dele aparecem aqui.", noneHere: "Nenhuma página aqui agora.", failed: "Não foi possível ler as páginas desta pasta.", again: "Tentar de novo",
    },
  };
  const COLOR = { "": "var(--t1)", to_see: "var(--ask)", commented: "var(--t2)", approved: "var(--sel)" };
  let host = null, T = TEXT.en, folder = null, pages = null, failed = false, filter = "", hot = null, asked = 0, dragged = null;

  const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
  const fill = (text, v) => text.replace(/\{(\w+)\}/g, (m, k) => (v[k] == null ? m : v[k]));
  const many = (pair, n, v) => fill(pair[n === 1 ? 0 : 1], { n, ...v });
  const iconed = (tag, cls, icon, text) => { const b = el(tag, cls); if (tag === "button") b.type = "button"; b.innerHTML = UI.icon(icon); if (text) b.append(text); return b; };
  const tab = (id) => (host.pref("anyfeedback.tab." + id) === "review" ? "review" : "files");
  const who = (by) => (!by || by === host.author() || /^(you|você)$/i.test(by) ? T.you : by);
  const quoted = (text) => `“${text}”`;

  /**
   * Return the sentence that says why page `p` stands where it stands, and the short facts under its situation.
   * @param {Object} p page from /api/folders/{id}/review
   * @returns {string[]} sentence and facts
   */
  const words = (p) => {
    if (p.state === "approved") return [p.last && p.last.words ? quoted(p.last.words) : T.button, [many(T.boards, p.of, { a: p.approved }), p.last && who(p.last.by), p.last && host.when(p.last.at)].filter(Boolean).join(", ")];
    if (p.state === "commented") return [[quoted(p.request), p.requests > 1 && fill(T.more, { n: p.requests - 1 })].filter(Boolean).join(" "), `${many(T.withAgent, p.requests, { who: p.agent || T.agent })}, ${host.ago(p.asked_at)}`];
    const c = p.changed, mine = c && (!c.by || c.by === host.author());
    const say = !p.of ? T.empty : c ? (c.from != null && c.to != null ? fill(mine ? T.fromToYou : T.fromTo, { label: c.label, who: c.by, a: "v" + c.from, b: "v" + c.to }) : fill(!c.by ? T.changed : mine ? T.changedYou : T.changedBy, { label: c.label, who: c.by })) : p.fresh ? T.fresh : T.waits;
    return [say, p.of ? many(T.ofBoards, p.of, { a: p.approved }) : ""];
  };

  /**
   * Put page `id` at place `to` of the review order, on screen at once and then in the server.
   * @param {string} id canvas id
   * @param {number} to place, from 0
   * @returns {void}
   */
  const move = (id, to) => {
    const at = pages.findIndex((p) => p.id === id);
    if (at < 0 || to < 0 || to >= pages.length || at === to) return;
    pages.splice(to, 0, ...pages.splice(at, 1));
    host.draw();
  };
  const keep = () => { asked++; host.post(`/api/folders/${folder}/review`, { pages: pages.map((p) => p.id) }).then((r) => { if (!r) load(); }); };

  /**
   * Build the row of page `p`: its place, a picture of its first artboard, its name and file, the sentence and its situation. A click anywhere on it opens the page.
   * @param {Object} p page
   * @param {number} i its place in the review order, from 0
   * @returns {HTMLElement} row
   */
  const row = (p, i) => {
    const r = el("div", "rw" + (hot === p.id ? " hot" : "")), grip = iconed("button", "dg", "drag"), th = el("span", "th"), name = el("h3", "", p.title), info = el("div", "rw-n"), stand = el("div", "rw-s"), at = el("span", "sit"), [say, facts] = words(p);
    r.dataset.key = "r:" + p.id;
    r.dataset.id = p.id;
    r.style.setProperty("--c", COLOR[p.state]);
    r.draggable = !filter;
    grip.title = T.drag;
    grip.setAttribute("aria-label", `${p.title}. ${T.drag}`);
    grip.hidden = Boolean(filter);
    grip.addEventListener("keydown", (e) => {
      const by = { ArrowUp: -1, ArrowDown: 1 }[e.key];
      if (!by) return;
      e.preventDefault();
      move(p.id, i + by);
      keep();
      const n = [...document.querySelectorAll(".rw")].find((x) => x.dataset.id === p.id);
      if (n) n.querySelector(".dg").focus();
    });
    const src = p.cover && host.shot(p.cover);
    if (src) { const img = el("img"); img.alt = ""; img.loading = "lazy"; img.decoding = "async"; img.src = src; img.addEventListener("error", () => img.remove(), { once: true }); th.append(img); }
    name.append(el("span", "", p.file_title));
    const line = el("p", "el", say);
    info.append(name, line);
    at.append(el("i", "dot"), T.one[p.state]);
    stand.append(at, el("small", "el", facts));
    const go = iconed("a", "go", "next");
    go.href = `/c/${p.id}`;
    go.draggable = false;
    go.title = say;
    go.setAttribute("aria-label", `${T.open} ${p.title}`);
    r.append(grip, el("span", "nu", String(i + 1)), th, info, stand, go);
    r.addEventListener("dragstart", (e) => { dragged = p.id; e.dataTransfer.effectAllowed = "move"; e.dataTransfer.setData("text/plain", p.title); });
    r.addEventListener("dragover", (e) => {
      const from = dragged && [...r.parentNode.children].find((x) => x.dataset.id === dragged);
      if (!from) return;
      e.preventDefault();
      if (from !== r) r[from.compareDocumentPosition(r) & Node.DOCUMENT_POSITION_FOLLOWING ? "after" : "before"](from);
    });
    r.addEventListener("dragend", () => {
      dragged = null;
      if (!r.isConnected) return host.draw();
      const at = [...r.parentNode.querySelectorAll(":scope > .rw")].map((x) => x.dataset.id);
      pages.sort((a, b) => at.indexOf(a.id) - at.indexOf(b.id));
      host.draw();
      keep();
    });
    return r;
  };

  /**
   * Mark the page to see that comes after the one marked, back to the first one after the last, showing every page, and bring its row into view.
   * @returns {void}
   */
  const next = () => {
    const list = (pages || []).filter((p) => p.state === "to_see");
    if (!list.length) return;
    hot = list[(list.findIndex((p) => p.id === hot) + 1) % list.length].id;
    filter = "";
    host.draw();
    const r = [...document.querySelectorAll(".rw")].find((x) => x.dataset.id === hot);
    if (r) { r.scrollIntoView({ block: "nearest" }); r.querySelector("a").focus({ preventScroll: true }); }
  };

  /**
   * Return what the bar of folder `id` gets: the choice between its files and its review, and the button that goes to the next page to see.
   * @param {string} id folder id
   * @returns {{seg: HTMLElement, next: ?HTMLElement}} controls
   */
  const controls = (id) => {
    const seg = el("span", "seg"), now = tab(id);
    seg.setAttribute("role", "group");
    seg.setAttribute("aria-label", T.view);
    for (const [k, icon] of [["files", "grid"], ["review", "ok"]]) {
      const b = iconed("button", "", icon, T[k]);
      b.setAttribute("aria-pressed", String(now === k));
      b.addEventListener("click", () => { if (tab(id) === k) return; host.pref("anyfeedback.tab." + id, k); filter = ""; hot = null; if (k === "review") folder = null; host.draw(); });
      seg.append(b);
    }
    if (now !== "review") return { seg, next: null };
    const go = iconed("button", "b no", "next", T.next);
    go.disabled = !(pages && folder === id && pages.some((p) => p.state === "to_see"));
    go.addEventListener("click", next);
    return { seg, next: go };
  };

  /**
   * Build the review of folder `id`: how many pages there are and stand in each situation, each number filtering the list, and one row per page. The pages are
   * read the first time, with grey lines meanwhile.
   * @param {string} id folder id
   * @returns {HTMLElement[]} content
   */
  const view = (id) => {
    if (folder !== id) { folder = id; pages = null; failed = false; load(); }
    const sts = el("div", "sts");
    sts.dataset.key = "rsts";
    for (const k of ["", "to_see", "commented", "approved"]) {
      const b = el("button"), n = pages && (k ? pages.filter((p) => p.state === k) : pages).length;
      b.type = "button";
      b.style.setProperty("--c", COLOR[k]);
      b.setAttribute("aria-pressed", String(filter === k));
      b.append(pages ? el("b", "", String(n)) : el("b", "sk"), el("span", "el", T[k || "all"]));
      b.addEventListener("click", () => { filter = k; host.draw(); });
      sts.append(b);
    }
    if (failed) { const again = iconed("button", "b s", "redo", T.again), box = el("div", "empty", T.failed); again.addEventListener("click", () => { folder = null; host.draw(); }); box.append(" ", again); return [box]; }
    if (pages && !pages.length) return [host.empty("ok", T.none, T.noneText)];
    const rows = (pages || []).map(row).filter((r, i) => !filter || pages[i].state === filter);
    if (!pages) for (let i = 0; i < 3; i++) { const r = el("div", "rw"); r.append(el("span"), el("span"), el("span", "th sk"), el("span", "sk")); r.lastChild.style.cssText = "height:12px;width:40%"; rows.push(r); }
    return [sts, ...(rows.length ? rows : [el("div", "empty", T.noneHere)])];
  };

  /**
   * Read the pages of the folder on show again and draw them when something changed; an answer older than another reading or than a move is dropped.
   * @returns {Promise<void>}
   */
  const load = async () => {
    if (!folder || dragged) return;
    const mine = ++asked, of = folder, got = await host.json(`/api/folders/${of}/review`).catch(() => null);
    if (mine !== asked || of !== folder) return;
    if (!got && pages) return;
    if (got && JSON.stringify(got) === JSON.stringify(pages)) return;
    pages = got;
    failed = !got;
    host.draw();
  };

  return { mount: (h) => { host = h; }, speak: (code) => { T = TEXT[code] || TEXT.en; }, on: (id) => tab(id) === "review", controls, view, refresh: () => { if (folder && host.folder() === folder && tab(folder) === "review") load(); } };
})();
