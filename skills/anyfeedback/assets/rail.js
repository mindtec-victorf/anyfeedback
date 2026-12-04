/**
 * Mount the agent rail: a thin column on the left edge of the page with one round badge per agent (one per chat that owns
 * a file), read from /api/agents every 5 seconds. A badge shows the initials of the agent's label in its cursor color while
 * the agent listens (an agent of that chat runs `watch`, shown by a green dot) or works, and in grey, faded, while it is
 * offline and idle; an agent with questions waiting for a person gets a pulsing ring and the number of questions. Clicking a badge opens the canvas of its oldest question at that question (`?comment=<id>`),
 * else its most recently changed file. Hovering shows a card with the label and either the oldest question with a reply
 * field (Enter answers it as the person named in localStorage `anyfeedback.name`) or the live status and the files the agent
 * works on. Right-clicking opens quick actions: open the latest file, reply, copy the chat id, or hide the agent until it
 * changes or asks something (kept in localStorage `anyfeedback.railHidden`). The rail sets the CSS variable `--rail` on the
 * root element to its width so the page can make room for it. Every poll also dispatches an `af-agents` event on the window
 * with the agent list as `detail`, also on touch screens, where the rail itself is not shown. Nothing happens when a rail
 * already exists.
 * @returns {void}
 */
const mountRail = () => {
  if (window.__afRail) return;
  window.__afRail = true;
  const shown = !matchMedia("(pointer: coarse)").matches;
  const PT = (document.documentElement.lang || navigator.language || "").toLowerCase().startsWith("pt");
  const L = PT
    ? { asked: "O agente perguntou", reply: "Responder ao agente…", working: "Trabalhando em", listening: "Ouvindo · arquivos", offline: "Offline · recebe na próxima mensagem", open: "Abrir o último arquivo", answer: "Responder", copy: "Copiar o id do chat", hide: "Ocultar até mudar", you: "Você", agents: "Agentes" }
    : { asked: "The agent asked", reply: "Reply to the agent…", working: "Working on", listening: "Listening · files", offline: "Offline · gets comments on its next message", open: "Open the latest file", answer: "Reply", copy: "Copy the chat id", hide: "Hide until it changes", you: "You", agents: "Agents" };
  const css = document.createElement("style");
  css.textContent = `
:root { --rail: 44px; }
.af-rail { position: fixed; left: 0; top: 0; bottom: 0; width: 44px; z-index: 60; display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 10px 0; box-sizing: border-box; background: var(--panel, #fff); border-right: 1px solid var(--line, #e6e6e6); overflow-y: auto; scrollbar-width: none; }
.af-rail .af-dot { position: relative; flex: none; width: 28px; height: 28px; border-radius: 50%; border: 0; padding: 0; cursor: pointer; font: 600 11px system-ui, sans-serif; color: #fff; background: var(--c); transition: opacity .3s, transform .15s; }
.af-rail .af-dot:hover { transform: scale(1.08); }
.af-rail .af-dot.idle { background: #9ca3af; opacity: .45; }
.af-rail .af-dot.idle:hover { opacity: .8; }
.af-rail .af-dot.asking { box-shadow: 0 0 0 2px var(--panel, #fff), 0 0 0 4px var(--c); animation: af-ring 1.6s ease-in-out infinite; }
.af-rail .af-dot b { position: absolute; right: -4px; top: -4px; min-width: 14px; height: 14px; padding: 0 3px; box-sizing: border-box; border-radius: 7px; background: #e5484d; color: #fff; font: 700 9px/11px system-ui, sans-serif; border: 1.5px solid var(--panel, #fff); }
.af-rail .af-dot i { position: absolute; right: -1px; bottom: -1px; width: 8px; height: 8px; border-radius: 50%; background: #0bb37a; border: 1.5px solid var(--panel, #fff); }
@keyframes af-ring { 50% { box-shadow: 0 0 0 2px var(--panel, #fff), 0 0 0 6px color-mix(in srgb, var(--c) 35%, transparent); } }
.af-card, .af-menu { position: fixed; z-index: 120; background: var(--panel, #fff); color: var(--text, #1e1e1e); border: 1px solid var(--line, #e6e6e6); border-radius: 12px; box-shadow: 0 8px 28px rgba(0,0,0,.22); font: 12px system-ui, sans-serif; }
.af-card { width: 280px; padding: 12px 14px; box-sizing: border-box; }
.af-card h4 { margin: 0 0 6px; font: 600 13px system-ui, sans-serif; }
.af-card .af-sub { color: var(--muted, #8c8c8c); margin-bottom: 4px; }
.af-card .af-q { font-weight: 600; line-height: 1.4; margin-bottom: 10px; }
.af-card input { width: 100%; box-sizing: border-box; border: 1px solid var(--line, #e6e6e6); background: var(--bgc, #f5f5f5); color: inherit; border-radius: 8px; padding: 8px 10px; font: inherit; outline: none; }
.af-card a { display: block; color: inherit; text-decoration: none; padding: 5px 6px; margin: 0 -6px; border-radius: 6px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.af-card a:hover, .af-menu button:hover { background: var(--hover, #f0f0f0); }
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
  const target = (a) => a.questions.length ? `/c/${a.questions[0].canvas_id}?comment=${a.questions[0].id}` : (a.files[0] && a.files[0].first_canvas ? `/c/${a.files[0].first_canvas}` : null);
  const go = (url) => { if (url) location.href = url; };
  const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
  const closeCard = () => { typing = false; if (card) { card.remove(); card = null; } };
  const closeMenu = () => { if (menu) { menu.remove(); menu = null; } };
  const place = (box, dot) => { const r = dot.getBoundingClientRect(); box.style.left = r.right + 10 + "px"; box.style.top = Math.max(8, Math.min(innerHeight - box.offsetHeight - 8, r.top - 8)) + "px"; };

  const load = async () => {
    try {
      const r = await fetch("/api/agents");
      if (!r.ok) return;
      agents = await r.json();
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
    } else {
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
      const dot = el("button", "af-dot" + (a.questions.length ? " asking" : a.active || a.listening ? "" : " idle"), initials(a.label));
      dot.type = "button";
      dot.dataset.chat = a.chat_id;
      dot.style.setProperty("--c", a.color);
      dot.setAttribute("aria-label", a.label);
      if (a.questions.length) dot.append(el("b", "", String(a.questions.length)));
      else if (a.listening) dot.append(el("i"));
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
  load();
  setInterval(load, 5000);
};

mountRail();
