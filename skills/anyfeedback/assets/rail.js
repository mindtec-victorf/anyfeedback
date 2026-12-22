/**
 * Mount the agent rail: a thin column on the left edge of the page with one round badge per agent (one per chat that owns
 * a file), read from /api/agents every 5 seconds and drawn at once from the list the previous page kept in sessionStorage
 * `anyfeedback.agents`, so moving between pages never shows an empty rail. A badge shows the initials of the agent's label in its cursor color while
 * the agent listens (an agent of that chat runs `watch`, shown by a green dot) or works, and in grey, faded, while it is
 * offline and idle; an agent with questions waiting for a person gets a pulsing ring and the number of questions; an agent with comments still
 * waiting for it gets the number of those comments in blue and is never faded. Clicking a badge opens the canvas of its oldest
 * question at that question (`?comment=<id>`), else of its oldest pending comment, else its most recently changed file. Hovering
 * shows a card with the label, the oldest question with a reply field (Enter answers it as the person named in localStorage
 * `anyfeedback.name`), the pending comments, each opening its canvas at the comment and with a check button that resolves it,
 * and, when nothing waits, the live status and the files the agent works on. Right-clicking opens quick actions: open the latest file, reply, copy the chat id, or hide the agent until it
 * changes or asks something (kept in localStorage `anyfeedback.railHidden`). The rail sets the CSS variable `--rail` on the
 * root element to its width so the page can make room for it. Every poll also dispatches an `af-agents` event on the window
 * with the agent list as `detail`, also where the rail itself is not shown: on touch screens and on a page whose root element
 * carries `data-rail="off"`, which gets no rail and no `--rail`. Nothing happens when a rail
 * already exists.
 * @returns {void}
 */
const mountRail = () => {
  if (window.__afRail) return;
  window.__afRail = true;
  const shown = !matchMedia("(pointer: coarse)").matches && document.documentElement.dataset.rail !== "off";
  const PT = (document.documentElement.lang || navigator.language || "").toLowerCase().startsWith("pt");
  const L = PT
    ? { pending: "Esperando o agente", doing: "em andamento", resolve: "Marcar como resolvido", asked: "O agente perguntou", reply: "Responder ao agente…", working: "Trabalhando em", listening: "Ouvindo · arquivos", offline: "Offline · recebe na próxima mensagem", open: "Abrir o último arquivo", answer: "Responder", copy: "Copiar o id do chat", hide: "Ocultar até mudar", you: "Você", agents: "Agentes" }
    : { pending: "Waiting for the agent", doing: "in progress", resolve: "Mark as resolved", asked: "The agent asked", reply: "Reply to the agent…", working: "Working on", listening: "Listening · files", offline: "Offline · gets comments on its next message", open: "Open the latest file", answer: "Reply", copy: "Copy the chat id", hide: "Hide until it changes", you: "You", agents: "Agents" };
  const css = document.createElement("style");
  css.textContent = `
:root { --rail: 44px; }
.af-rail { view-transition-name: af-rail; position: fixed; left: 0; top: 0; bottom: 0; width: 44px; z-index: 60; display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 10px 0; box-sizing: border-box; background: var(--panel); border-right: 1px solid var(--line); overflow-y: auto; scrollbar-width: none; }
.af-rail .af-dot { position: relative; flex: none; width: 28px; height: 28px; border-radius: 50%; border: 0; padding: 0; cursor: pointer; font: 600 11px var(--f); color: var(--paper); background: var(--c); transition: opacity .3s, transform .15s; }
.af-rail .af-dot:hover { transform: scale(1.08); }
.af-rail .af-dot.idle { background: var(--line2); opacity: .45; }
.af-rail .af-dot.idle:hover { opacity: .8; }
.af-rail .af-dot.asking { box-shadow: 0 0 0 2px var(--panel), 0 0 0 4px var(--c); }
.af-rail .af-dot.asking::after { content: ""; position: absolute; inset: 0; border-radius: 50%; box-shadow: 0 0 0 4px color-mix(in srgb, var(--c) 35%, transparent); pointer-events: none; animation: af-ring 1.6s ease-in-out infinite; }
.af-rail .af-dot.pic { background: var(--paper); box-shadow: inset 0 0 0 1.5px var(--c); }
.af-rail .af-dot img { width: 100%; height: 100%; border-radius: 50%; object-fit: cover; display: block; }
.af-rail .af-dot b { position: absolute; right: -4px; top: -4px; min-width: 14px; height: 14px; padding: 0 3px; box-sizing: border-box; border-radius: 7px; background: var(--ask); color: var(--on-ask); font: 700 9px/11px var(--f); border: 1.5px solid var(--panel); }
.af-rail .af-dot b.af-n { background: var(--sel); color: var(--on-sel); }
.af-rail .af-dot i { position: absolute; right: -1px; bottom: -1px; width: 8px; height: 8px; border-radius: 50%; background: var(--ok); border: 1.5px solid var(--panel); }
@keyframes af-ring { 0%, 100% { transform: scale(1); opacity: 0; } 50% { transform: scale(1.11); opacity: 1; } }
.af-card, .af-menu { position: fixed; z-index: 120; background: var(--panel); color: var(--text); border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--shadow); font: 12px var(--f); }
.af-card { width: 280px; padding: 12px 14px; box-sizing: border-box; }
.af-card h4 { margin: 0 0 6px; font: 600 13px var(--f); }
.af-card .af-sub { color: var(--muted); margin-bottom: 4px; }
.af-card .af-q { font-weight: 600; line-height: 1.4; margin-bottom: 10px; }
.af-card input { width: 100%; box-sizing: border-box; border: 1px solid var(--line); background: var(--bgc); color: inherit; border-radius: 8px; padding: 8px 10px; font: inherit; outline: none; }
.af-card a { display: block; color: inherit; text-decoration: none; padding: 5px 6px; margin: 0 -6px; border-radius: 6px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.af-card a:hover, .af-menu button:hover { background: var(--hover); }
.af-card .af-p { display: flex; align-items: flex-start; gap: 6px; margin: 0 -6px; }
.af-card .af-p a { flex: 1; white-space: normal; display: -webkit-box; -webkit-line-clamp: 2; -webkit-box-orient: vertical; line-height: 1.35; }
.af-card .af-p a small { color: var(--muted); }
.af-card .af-p button { flex: none; width: 24px; height: 24px; margin-top: 2px; border: 1px solid var(--line); border-radius: 50%; background: none; color: var(--muted); cursor: pointer; font: 600 12px var(--f); }
.af-card .af-p button:hover { background: var(--ok); border-color: var(--ok); color: var(--on-ok); }
.af-card .af-list { max-height: 260px; overflow-y: auto; margin: 0 -6px; padding: 0 6px; }
.af-card .af-sub + .af-sub, .af-card .af-list + .af-sub, .af-card input + .af-sub { margin-top: 10px; }
.af-menu { padding: 4px; min-width: 200px; }
.af-menu button { display: block; width: 100%; text-align: left; border: 0; background: none; color: inherit; font: inherit; padding: 7px 10px; border-radius: 7px; cursor: pointer; }
`;
  const rail = document.createElement("aside");
  rail.className = "af-rail";
  rail.setAttribute("aria-label", L.agents);
  if (shown) { document.head.append(css); document.body.append(rail); }
  let agents = [], card = null, menu = null, hideCard = 0, typing = false;
  const hidden = () => { try { return JSON.parse(localStorage.getItem("anyfeedback.railHidden") || "{}"); } catch (e) { return {}; } };
  const setHidden = (h) => { try { localStorage.setItem("anyfeedback.railHidden", JSON.stringify(h)); } catch (e) { return; } };
  const initials = (s) => (s || "?").trim().split(/[\s·\-_.]+/).filter(Boolean).slice(0, 2).map((w) => [...w][0]).join("").toUpperCase() || "?";
  const pend = (a) => a.pending || [];
  const at = (c) => `/c/${c.canvas_id}?comment=${c.id}`;
  const target = (a) => a.questions.length ? at(a.questions[0]) : pend(a).length ? at(pend(a)[0]) : (a.files[0] && a.files[0].first_canvas ? `/c/${a.files[0].first_canvas}` : null);
  const go = (url) => { if (url) location.href = url; };
  const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
  const closeCard = () => { typing = false; if (card) { card.remove(); card = null; } };
  const closeMenu = () => { if (menu) { menu.remove(); menu = null; } };
  const place = (box, dot) => { const r = dot.getBoundingClientRect(); box.style.left = r.right + 10 + "px"; box.style.top = Math.max(8, Math.min(innerHeight - box.offsetHeight - 8, r.top - 8)) + "px"; };

  const keep = (list) => { try { sessionStorage.setItem("anyfeedback.agents", JSON.stringify(list)); } catch (e) { return; } };

  const load = async () => {
    try {
      const r = await fetch("/api/agents");
      if (!r.ok) return;
      agents = await r.json();
      keep(agents);
      dispatchEvent(new CustomEvent("af-agents", { detail: agents }));
      if (shown && !typing) draw();
    } catch (e) { return; }
  };

  const answer = async (q, text) => {
    let author = L.you;
    try { author = localStorage.getItem("anyfeedback.name") || L.you; } catch (e) { author = L.you; }
    await fetch(`/api/comments/${q.id}/answer`, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ text, author }) });
    closeCard();
    load();
  };

  const showCard = (a, dot, focus) => {
    clearTimeout(hideCard);
    closeCard();
    card = el("div", "af-card");
    card.dataset.chat = a.chat_id;
    card.append(el("h4", "", a.label));
    if (a.questions.length) {
      const q = a.questions[0];
      card.append(el("div", "af-sub", L.asked), el("div", "af-q", q.text));
      const input = el("input");
      input.placeholder = L.reply;
      input.addEventListener("focus", () => { typing = true; });
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && input.value.trim()) answer(q, input.value.trim());
        if (e.key === "Escape") closeCard();
      });
      card.append(input);
      if (focus) setTimeout(() => input.focus(), 0);
    }
    if (pend(a).length) {
      card.append(el("div", "af-sub", L.pending));
      const list = el("div", "af-list");
      for (const c of pend(a)) {
        const row = el("div", "af-p");
        const link = el("a", "", c.text);
        link.href = at(c);
        if (c.state === "claimed") link.append(el("small", "", " · " + L.doing));
        const done = el("button", "", "✓");
        done.type = "button";
        done.title = L.resolve;
        done.setAttribute("aria-label", L.resolve);
        done.addEventListener("click", async () => {
          row.remove();
          a.pending = pend(a).filter((x) => x.id !== c.id);
          await fetch(`/api/comments/${c.id}/resolve`, { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" }).catch(() => null);
          load();
        });
        row.append(link, done);
        list.append(row);
      }
      card.append(list);
    }
    if (!a.questions.length && !pend(a).length) {
      card.append(el("div", "af-sub", a.status || (a.listening ? L.listening : a.active ? L.working : L.offline)));
      for (const f of a.files) {
        const link = el("a", "", f.title);
        link.href = f.first_canvas ? `/c/${f.first_canvas}` : "/";
        card.append(link);
      }
    }
    card.addEventListener("mouseenter", () => clearTimeout(hideCard));
    card.addEventListener("mouseleave", () => { if (!typing) hideCard = setTimeout(closeCard, 250); });
    document.body.append(card);
    place(card, dot);
  };

  const showMenu = (a, dot, e) => {
    e.preventDefault();
    closeCard();
    closeMenu();
    menu = el("div", "af-menu");
    const item = (label, fn) => { const b = el("button", "", label); b.type = "button"; b.addEventListener("click", () => { closeMenu(); fn(); }); menu.append(b); };
    if (a.files[0] && a.files[0].first_canvas) item(L.open, () => go(`/c/${a.files[0].first_canvas}`));
    if (a.questions.length) item(L.answer, () => showCard(a, dot, true));
    item(L.copy, () => navigator.clipboard && navigator.clipboard.writeText(a.chat_id));
    item(L.hide, () => { const h = hidden(); h[a.chat_id] = a.updated_at; setHidden(h); draw(); });
    document.body.append(menu);
    menu.style.left = e.clientX + 2 + "px";
    menu.style.top = Math.min(innerHeight - menu.offsetHeight - 8, e.clientY) + "px";
  };

  const draw = () => {
    const h = hidden();
    let changed = false;
    for (const a of agents) if (h[a.chat_id] != null && (a.questions.length || a.updated_at > h[a.chat_id])) { delete h[a.chat_id]; changed = true; }
    if (changed) setHidden(h);
    rail.replaceChildren();
    for (const a of agents.filter((x) => h[x.chat_id] == null)) {
      const pic = /^data:image\//.test(a.avatar || "");
      const dot = el("button", "af-dot" + (pic ? " pic" : "") + (a.questions.length ? " asking" : a.active || a.listening || pend(a).length ? "" : " idle"),
        pic ? null : a.avatar || initials(a.label));
      if (pic) { const img = el("img"); img.src = a.avatar; img.alt = ""; dot.append(img); }
      dot.type = "button";
      dot.dataset.chat = a.chat_id;
      dot.style.setProperty("--c", a.color);
      dot.setAttribute("aria-label", a.label);
      if (a.questions.length) dot.append(el("b", "", String(a.questions.length)));
      else if (pend(a).length) dot.append(el("b", "af-n", String(pend(a).length)));
      if (!a.questions.length && a.listening) dot.append(el("i"));
      dot.addEventListener("click", () => go(target(a)));
      dot.addEventListener("mouseenter", () => { if (!typing) showCard(a, dot, false); });
      dot.addEventListener("mouseleave", () => { if (!typing) hideCard = setTimeout(closeCard, 250); });
      dot.addEventListener("contextmenu", (e) => showMenu(a, dot, e));
      rail.append(dot);
    }
  };

  addEventListener("pointerdown", (e) => {
    if (menu && !menu.contains(e.target)) closeMenu();
    if (card && !card.contains(e.target) && !rail.contains(e.target)) closeCard();
  }, true);
  addEventListener("keydown", (e) => { if (e.key === "Escape") closeMenu(); });
  try { agents = JSON.parse(sessionStorage.getItem("anyfeedback.agents") || "[]"); } catch (e) { agents = []; }
  if (shown) draw();
  load();
  setInterval(load, 5000);
};

mountRail();
