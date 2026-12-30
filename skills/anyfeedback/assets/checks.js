window.Checks = (() => {
  const RUNNING = 15 * 60, PICTURES = 70, PARTED = 95, QUICK_MS = 200, EASE_MS = 900, CATCH_MS = 90;
  const TEXT = {
    en: {
      checks: "Checks", ofN: "{a} of {b}", sum: ["{a} of {b} approved artboards is delivered.", "{a} of {b} approved artboards are delivered."], sumWait: ["1 waits for you.", "{n} wait for you."], all: "Check all", askedAll: "Asked the agent to check {n}",
      hArt: "Artboard", hApproved: "Approved", hResult: "Result", hPage: "Live page", hWhen: "When", noPage: "no page yet", none: "No approved artboards yet", noneText: "Approve one, and its checks show up here.",
      diffs: ["{n} difference", "{n} differences"], forYou: "{t} for you", s_now: "Checking now", s_ok: "Delivered", s_none: "Not built yet", s_changed: "Approval changed, check again", s_error: "The page did not open",
      s_fixing: "The agent is fixing it", s_asked: "Fix requested", s_same: "Same as approved", s_ready: "Ready to accept", s_dev: "In development", s_seen: "Checked", a_diff: "Compare", a_ready: "Accept", a_now: "Follow", a_ok: "View proof", a_none: "Release", a_changed: "Check", a_error: "View error",
      a_fixing: "Follow", a_asked: "Follow", a_same: "Compare", a_seen: "Compare", cardText: ["The live page has 1 difference", "The live page has {n} differences"], cardReady: "The page is ready for you to accept",
      ready: ["The agent says it is ready. 1 thing differs from what you approved.", "The agent says it is ready. {n} things differ from what you approved."], more: "{n} smaller ones are not listed.",
      back: "Back to the canvas", close: "Close", whole: "See whole screens", one: "One at a time", you: "You approved this", built: "The agent built this", version: "v{v}", missing: "Not there",
      keep: "Keep this one", fixNote: "The agent changes the page back to this.", keepNote: "Nothing changes. This becomes the approved one.", prev: "Previous", of: "{a} of {b}",
      endFix: ["1 fix for the agent", "{n} fixes for the agent"], endFixText: "The agent gets each one, with its place on the screen.", endKeep: "You keep everything as built", endKeepText: "Accepting closes the delivery of {name}.",
      send: "Send to the agent", accept: "Accept delivery", wFix: "Fix it", wKeep: "Keep", sent: "Sent to the agent", accepted: "Delivery accepted", failed: "Could not send. Your answers are kept; try again.", again: "The page was checked again. Look at the new differences.",
      side: "Side by side", curtain: "Curtain", toggle: "Toggle", modes: "Mode", line: "Line between the two screens", show: "Show the other one", list: "Differences",
      nothing: "Nothing differs", alike: "The two artboards look the same.", onlySize: "Only the size differs", nothingText: "The page has everything you approved.", working: "Comparing the two screens", looking: "Comparing {n}%", picOf: "Picture of {a}", partOf: "Part {a} of {b} of the screen", noPicture: "There is no picture of the page", noPictureText: "The last check kept none. Ask the agent to check it again.",
      errorTitle: "The page did not open", check: "Check again", askedOne: "Asked the agent to check {name}", askText: "Check these artboards against the live page: {list}.",
      next: "Next", pair: "{a} and {b}", noShot: "Could not take the pictures", noShotText: "Close and try again.", variations: "{n} variations", view: "View", single: "One", two: "Two", inUse: "in use",
      beforeAfter: "Before and after", before: "Before", after: "After", beforeGone: "The picture from before is gone", fixText: "Fix on the live page: {what}. It must be as approved.",
      difference: "Difference {i}", part: "This part", t_swap: "{a} and {b} swapped places", t_gone: "{who} is gone", t_new: "{who} is new", t_taller: "The rows are taller", t_shorter: "The rows are shorter", t_columns: "The columns changed",
      t_name: "“{a}” is now “{b}”", t_moved: "{who} moved", t_bigger: "{who} is bigger", t_smaller: "{who} is smaller", t_color: "{who} changed colour", t_font: "{who} has another text style", t_look: "{who} looks different",
      many_color: "{n} pieces changed colour", many_font: "{n} pieces have another text style", px: "{a} px before, {b} px now.", colorToo: "The colour changed too.", marks: "Marks", left: "{n} left", wasA: "Approved", isB: "Live page", then: "{a}, then {b}", there: "On the screen", other: { color: "Another colour", font: "Another text style", moved: "In another place", columns: "Other columns", look: "Looks different" },
      loose: { sum: ["{a} of {b} artboards is delivered.", "{a} of {b} artboards are delivered."], s_changed: "The artboard changed, check again", s_same: "Same as the artboard", ready: ["The agent says it is ready. 1 thing differs from the artboard.", "The agent says it is ready. {n} things differ from the artboard."],
        you: "Current version", nothingText: "The page has everything on the artboard.", fixText: "Fix on the live page: {what}. It must be as on the artboard.", wasA: "Artboard", asApproved: "As on the artboard" },
      asApproved: "As you approved", decide: ["Answer 1 difference to decide the delivery.", "Answer {n} differences to decide the delivery."], k_button: "{n} button", k_link: "{n} link", k_input: "{n} field", k_picture: "{n} picture", k_text: "“{n}”", k_list: "{n} list",
    },
    "pt-BR": {
      checks: "Conferências", ofN: "{a} de {b}", sum: ["{a} de {b} pranchetas aprovadas está entregue.", "{a} de {b} pranchetas aprovadas estão entregues."], sumWait: ["1 espera você.", "{n} esperam você."], all: "Conferir todas", askedAll: "Pedido ao agente: conferir {n}",
      hArt: "Prancheta", hApproved: "Aprovada", hResult: "Resultado", hPage: "Página real", hWhen: "Quando", noPage: "sem página ainda", none: "Nenhuma prancheta aprovada ainda", noneText: "Aprove uma, e as conferências dela aparecem aqui.",
      diffs: ["{n} diferença", "{n} diferenças"], forYou: "{t} para você", s_now: "Conferindo agora", s_ok: "Entregue", s_none: "Ainda não construída", s_changed: "A aprovação mudou, confira de novo", s_error: "A página não abriu",
      s_fixing: "O agente está corrigindo", s_asked: "Correção pedida", s_same: "Igual à aprovada", s_ready: "Pronta para aceitar", s_dev: "Em desenvolvimento", s_seen: "Conferida", a_diff: "Comparar", a_ready: "Aceitar", a_now: "Acompanhar", a_ok: "Ver prova", a_none: "Liberar", a_changed: "Conferir", a_error: "Ver erro",
      a_fixing: "Acompanhar", a_asked: "Acompanhar", a_same: "Comparar", a_seen: "Comparar", cardText: ["A página real tem 1 diferença", "A página real tem {n} diferenças"], cardReady: "A página está pronta para você aceitar",
      ready: ["O agente diz que está pronto. 1 coisa difere do que você aprovou.", "O agente diz que está pronto. {n} coisas diferem do que você aprovou."], more: "{n} menores não estão na lista.",
      back: "Voltar ao canvas", close: "Fechar", whole: "Ver telas inteiras", one: "Uma por vez", you: "Você aprovou isto", built: "O agente construiu isto", version: "v{v}", missing: "Não está lá",
      keep: "Manter esta", fixNote: "O agente volta a página para isto.", keepNote: "Nada muda. Esta passa a ser a aprovada.", prev: "Anterior", of: "{a} de {b}",
      endFix: ["1 correção para o agente", "{n} correções para o agente"], endFixText: "O agente recebe cada uma, com o lugar dela na tela.", endKeep: "Você mantém tudo como foi construído", endKeepText: "Aceitar encerra a entrega de {name}.",
      send: "Enviar ao agente", accept: "Aceitar entrega", wFix: "Corrigir", wKeep: "Manter", sent: "Enviado ao agente", accepted: "Entrega aceita", failed: "Não foi possível enviar. Suas respostas foram mantidas; tente de novo.", again: "A página foi conferida de novo. Veja as novas diferenças.",
      side: "Lado a lado", curtain: "Cortina", toggle: "Alternar", modes: "Modo", line: "Linha entre as duas telas", show: "Mostrar a outra", list: "Diferenças",
      nothing: "Nada difere", alike: "As duas pranchetas têm a mesma aparência.", onlySize: "Só o tamanho difere", nothingText: "A página tem tudo o que você aprovou.", working: "Comparando as duas telas", looking: "Comparando {n}%", picOf: "Imagem de {a}", partOf: "Parte {a} de {b} da tela", noPicture: "Não há imagem da página", noPictureText: "A última conferência não guardou nenhuma. Peça ao agente para conferir de novo.",
      errorTitle: "A página não abriu", check: "Conferir de novo", askedOne: "Pedido ao agente: conferir {name}", askText: "Confira estas pranchetas com a página real: {list}.",
      next: "Próxima", pair: "{a} e {b}", noShot: "Não foi possível tirar as imagens", noShotText: "Feche e tente de novo.", variations: "{n} variações", view: "Ver", single: "Uma", two: "Duas", inUse: "em uso",
      beforeAfter: "Antes e depois", before: "Antes", after: "Depois", beforeGone: "A imagem de antes não existe mais", fixText: "Corrigir na página real: {what}. Tem que ficar como aprovado.",
      difference: "Diferença {i}", part: "Esta parte", t_swap: "{a} e {b} trocaram de lugar", t_gone: "{who} sumiu", t_new: "{who} é novidade", t_taller: "As linhas estão mais altas", t_shorter: "As linhas estão mais baixas", t_columns: "As colunas mudaram",
      t_name: "“{a}” agora é “{b}”", t_moved: "{who} mudou de lugar", t_bigger: "{who} ficou maior", t_smaller: "{who} ficou menor", t_color: "{who} mudou de cor", t_font: "{who} mudou o estilo do texto", t_look: "{who} está diferente",
      many_color: "{n} peças mudaram de cor", many_font: "{n} peças mudaram o estilo do texto", px: "Eram {a} px, agora são {b} px.", colorToo: "A cor também mudou.", marks: "Marcas", left: "{n} faltando", wasA: "Aprovada", isB: "Página real", then: "{a}, depois {b}", there: "Na tela", other: { color: "Outra cor", font: "Outro estilo de texto", moved: "Em outro lugar", columns: "Outras colunas", look: "Está diferente" },
      loose: { sum: ["{a} de {b} pranchetas está entregue.", "{a} de {b} pranchetas estão entregues."], s_changed: "A prancheta mudou, confira de novo", s_same: "Igual à prancheta", ready: ["O agente diz que está pronto. 1 coisa difere da prancheta.", "O agente diz que está pronto. {n} coisas diferem da prancheta."],
        you: "Versão atual", nothingText: "A página tem tudo o que está na prancheta.", fixText: "Corrigir na página real: {what}. Tem que ficar como na prancheta.", wasA: "Prancheta", asApproved: "Como na prancheta" },
      asApproved: "Como você aprovou", decide: ["Responda 1 diferença para decidir a entrega.", "Responda {n} diferenças para decidir a entrega."], k_button: "Botão {n}", k_link: "Link {n}", k_input: "Campo {n}", k_picture: "Imagem {n}", k_text: "“{n}”", k_list: "Lista {n}",
    },
  };
  const DOT = { diff: "ask", ready: "ask", changed: "ask", error: "bad", ok: "ok", none: "sel", same: "sel", seen: "sel", fixing: "orb", asked: "sel", now: "orb", dev: "orb" };
  const ICON = { diff: "cmp", ready: "ok", now: "eye", ok: "cmp", none: "rocket", changed: "redo", error: "warn", fixing: "eye", asked: "eye", same: "cmp", seen: "cmp" };

  let host = null, T = TEXT.en, dialog = null, page = null, others = new Map(), order = [], loadedAt = 0, pending = null;
  const said = new Map();
  let D = T;

  const el = (tag, cls, text) => { const n = document.createElement(tag); if (cls) n.className = cls; if (text != null) n.textContent = text; return n; };
  const fill = (text, v) => text.replace(/\{(\w+)\}/g, (m, k) => (v[k] == null ? m : v[k]));
  const many = (pair, n) => fill(pair[n === 1 ? 0 : 1], { n });
  const post = async (url, body) => {
    const r = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }).catch(() => null);
    return { ok: Boolean(r && r.ok), status: r ? r.status : 0, body: r && r.ok ? await r.json().catch(() => ({})) : null };
  };
  const button = (cls, icon, text, act) => {
    const b = el("button", cls);
    b.type = "button";
    b.innerHTML = UI.icon(icon);
    if (text) b.append(text);
    b.addEventListener("click", act);
    return b;
  };
  const bare = (icon, title, act) => { const b = button("q", icon, "", act); b.title = title; b.setAttribute("aria-label", title); return b; };
  const when = (at) => {
    const d = new Date(at);
    if (!at || isNaN(d)) return "";
    const now = new Date(), old = new Date(now.getTime() - 864e5), lang = document.documentElement.lang || "en";
    const day = [now, old].findIndex((x) => x.toDateString() === d.toDateString());
    if (day < 0) return d.toLocaleDateString(lang, { month: "short", day: "numeric" });
    return `${new Intl.RelativeTimeFormat(lang, { numeric: "auto" }).format(-day, "day")} ${d.toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" })}`;
  };

  /**
   * Return when the person approved version `rev` of artboard `a`, as `when` words it, or "" when its approval is of another version.
   * @param {Object} a artboard
   * @param {string|number} rev version
   * @returns {string} time, or ""
   */
  const approvedAt = (a, rev) => (UI.approved(a, rev) && a.approval.at ? when(a.approval.at * 1000) : "");

  /**
   * Return the texts, which name the approval only when `yes`; otherwise those of `loose` take their place and speak of the artboard alone.
   * @param {boolean} yes whether the approval they would speak of is on record, see `approved` in ui.js
   * @returns {Object} texts of the page language
   */
  const textsOf = (yes) => (yes ? T : { ...T, ...T.loose });

  /**
   * Return whether artboard `a` is one whose delivery is followed: approved or chosen, or already in development, approved or not.
   * @param {Object} a artboard
   * @returns {boolean}
   */
  const counted = (a) => ["approved", "chosen", "developing", "delivered"].includes(a.state) && !(a.label || "").endsWith(" · Delivered");

  /**
   * Return the differences of check `c` of artboard `id` with what the person said of each, kept here when the server could not.
   * @param {string} id artboard id
   * @param {Object} c check
   * @returns {Object[]} differences, see `find` in compare.js, with `answer`
   */
  const listOf = (id, c) => {
    const mine = said.get(id + c.at);
    const list = (c.found && c.found.list) || (mine && mine.list) || [];
    return list.map((d, i) => (mine && mine.answers.has(i) ? { ...d, answer: mine.answers.get(i) } : d));
  };

  /**
   * Return where the check of artboard `a` stands: now (being checked), error (its page did not open), changed (it was compared with another version
   * than the approved one, for an artboard in development, or than the one of now), ok (delivered), fixing (the agent works on what the person asked to fix, see `host.live`), asked (it waits for the agent), diff (`n` differences wait for an
   * answer), ready (all are to be kept, or none is left, and only accepting is missing), seen (checked, with no list of differences) or
   * dev (released and still being built) or none (never checked).
   * @param {Object} a artboard
   * @param {Object} S state of its canvas
   * @returns {{key: string, n: number, c: ?Object}} the state, with the check
   */
  const about = (a, S) => {
    const c = (S.checks || {})[a.id], is = (key, n = 0) => ({ key, n, c });
    if (c && c.running && (!c.at || c.running > c.at) && (Date.now() - new Date(c.running)) / 1000 < RUNNING) return is("now");
    if (a.state === "delivered") return is("ok");
    if (!c || !c.at) return is(a.state === "developing" || host.building(S.id, a.id) ? "dev" : "none");
    if (c.error) return is("error");
    if (c.approved_version != null && String(c.approved_version) !== String(a.state === "developing" && UI.approved(a) ? a.approval.rev : a.rev)) return is("changed");
    if (!c.found && !said.has(a.id + c.at)) return is("seen");
    const list = listOf(a.id, c), open = list.filter((d) => !d.answer).length;
    if (open) return is("diff", open);
    const asked = S.comments.filter((x) => x.meta && x.meta.check && x.meta.check.at === c.at && x.artboard_id === a.id);
    if (list.some((d) => d.answer === "fix")) return asked.length ? is(asked.some(host.live) ? "fixing" : "asked") : is("diff", list.length);
    return is(list.length ? "ready" : "same");
  };

  /**
   * Return what difference `d` says: its title, short, with the name of the piece when it has a reliable one and "Difference n"
   * otherwise, and a sentence that completes it.
   * @param {Object} d difference, see `byPieces` in compare.js
   * @param {number} i its place in the list, from 0
   * @returns {{title: string, sub: string}} the texts
   */
  const words = (d, i) => {
    const name = d.n && d.n[0], who = name ? fill(T["k_" + d.k] || "{n}", { n: name }) : T.part, tall = (v) => (Array.isArray(v) ? v[0] * v[1] : v);
    let title = "", sure = Boolean(name), sub = "";
    if (d.t === "swap" && d.n.length === 2) title = fill(T.t_swap, { a: d.n[0], b: d.n[1] });
    else if (d.t === "rows") { title = d.to > d.from ? T.t_taller : T.t_shorter; sub = fill(T.px, { a: d.from, b: d.to }); sure = true; }
    else if (d.t === "columns") { title = T.t_columns; sure = true; }
    else if (d.t === "name") { title = fill(T.t_name, { a: d.from, b: d.to }); sure = true; }
    else if (d.count) { title = fill(T["many_" + d.t], { n: d.count }); sure = true; }
    else title = fill(d.t === "size" ? (tall(d.to) > tall(d.from) ? T.t_bigger : T.t_smaller) : T["t_" + (d.t === "swap" ? "moved" : d.t)] || T.t_look, { who });
    if (d.color) sub = [sub, T.colorToo].filter(Boolean).join(" ");
    return sure ? { title, sub } : { title: fill(T.difference, { i: i + 1 }), sub: [title + ".", sub].join(" ").trim() };
  };

  /**
   * Return what difference `d` was in the approved artboard and what it is on the page, short, for the list.
   * @param {Object} d difference, see `byPieces` in compare.js
   * @returns {string[]} approved and page
   */
  const sides = (d) => {
    const more = (t) => (d.color ? `${t}. ${T.other.color}` : t), say = (v) => (Array.isArray(v) ? v.join(" × ") + " px" : typeof v === "number" ? v + " px" : v);
    if (d.t === "swap" && d.n.length === 2) return [fill(T.then, { a: d.n[0], b: d.n[1] }), more(fill(T.then, { a: d.n[1], b: d.n[0] }))];
    if (d.t === "gone") return [T.there, T.missing];
    if (d.t === "new") return [T.missing, T.there];
    if (d.from != null && d.to != null) return [say(d.from), more(say(d.to))];
    return [D.asApproved, more(T.other[d.t === "swap" ? "moved" : d.t] || T.other.look)];
  };

  /**
   * Return the addresses of the two pictures of check `c` of artboard `a`: the ones it kept or, for an older check, those of the
   * artboard and of its delivered copy; null when there is none of the page.
   * @param {Object} a artboard
   * @param {Object} c check
   * @returns {?string[]} approved and page
   */
  const picturesOf = (a, c) => {
    const S = host.state();
    if (c.pictures) return ["approved", "page"].map((r) => `/api/shot?src=${encodeURIComponent(`/a/check/${S.id}/${a.id}`)}&r=${r}&w=1&h=1&only=1&at=${encodeURIComponent(c.at)}`);
    const copy = S.artboards.find((x) => x.id === c.delivered_artboard && x.id !== a.id);
    return copy ? [host.shot(a), host.shot({ ...copy, width: a.width, height: a.height })] : null;
  };

  /**
   * Open a window over the whole screen with a bar: back, a path, a note, `tools` and close. Escape closes it, Tab stays in it,
   * and the focus goes back where it was. A window already open gives its place to the new one.
   * @param {string[]} path names of the bar, the last one the strongest
   * @param {string} note text beside them
   * @param {function(KeyboardEvent): boolean} [keys] handler of the other keys, true when it used one
   * @returns {{box: HTMLElement, body: HTMLElement, tools: HTMLElement, note: HTMLElement, close: function(): void}}
   */
  const show = (path, note, keys) => {
    if (dialog) dialog.close(true);
    const from = document.activeElement, box = el("section", "ck"), bar = el("header", "top"), crumb = el("div", "crumb"), says = el("span", "ck-note", note), tools = el("span", "ck-tools"), body = el("div", "ck-body");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    box.setAttribute("aria-label", path.join(" / "));
    box.tabIndex = -1;
    path.forEach((p, i) => { if (i) crumb.append(el("span", "", "/")); crumb.append(el(i === path.length - 1 ? "b" : "span", "", p)); });
    const close = (now) => {
      removeEventListener("keydown", key, true);
      dialog = null;
      if (from && from.isConnected) from.focus();
      if (now === true) box.remove(); else Motion.leave(box);
    };
    const key = (e) => {
      if (e.key === "Tab") {
        const all = [...box.querySelectorAll("button:not([disabled]), input")].filter((n) => n.offsetParent), end = e.shiftKey ? all[0] : all[all.length - 1];
        if (!box.contains(document.activeElement) || document.activeElement === end || document.activeElement === box) { e.preventDefault(); (e.shiftKey ? all[all.length - 1] : all[0]).focus(); }
      } else if (e.key === "Escape") { e.preventDefault(); close(); } else if (e.ctrlKey || e.metaKey || e.altKey || !keys || !keys(e)) { if (!e.ctrlKey && !e.metaKey) e.stopPropagation(); return; } else e.preventDefault();
      e.stopPropagation();
    };
    bar.append(bare("back", T.back, close), crumb, says, tools, bare("no", `${T.close}, Esc`, close));
    box.append(bar, body);
    document.body.append(box);
    addEventListener("keydown", key, true);
    box.focus();
    dialog = { box, body, tools, note: says, close };
    return dialog;
  };

  /**
   * Return the width in page px of the screen picture `img` shows: its own over the scale its address asks for, if any.
   * @param {HTMLImageElement} img loaded picture
   * @returns {number} width
   */
  const wideOf = (img) => img.naturalWidth / (Number(new URL(img.src).searchParams.get("s")) || 1);

  /**
   * Build a picture that can be zoomed to one spot, which gets an outline while the rest is dimmed.
   * @param {string} src address of the picture
   * @param {string} alt what it shows
   * @returns {{box: HTMLElement, look: function(number[], number, boolean): void, ready: Promise, size: function(): number[]}} `look`
   * centres it on a box of the page at a scale, dashed when the piece is missing there. Once the picture loads, the block that holds it is no
   * wider than its screen (`--w`), and one taller than wide may be as tall as its screen (`--h`)
   */
  const lens = (src, alt) => {
    const box = el("div", "ck-lens"), move = el("div", "ck-move"), img = el("img"), mark = el("i", "ck-mark");
    img.src = src;
    img.alt = alt;
    move.append(img, mark);
    box.append(move);
    const look = (b, s, missing) => {
      const w = box.clientWidth, h = box.clientHeight, fit = (at, len, all, view) => (all * s <= view ? 0 : Math.min(0, Math.max(view - all * s, view / 2 - (at + len / 2) * s)));
      move.style.transform = `translate(${fit(b[0], b[2], img.naturalWidth, w)}px, ${fit(b[1], b[3], img.naturalHeight, h)}px) scale(${s})`;
      Object.assign(mark.style, { left: b[0] - 6 + "px", top: b[1] - 6 + "px", width: b[2] + 12 + "px", height: b[3] + 12 + "px", borderWidth: 3 / s + "px" });
      mark.classList.toggle("miss", missing);
    };
    const whole = () => {
      mark.hidden = true;
      box.style.setProperty("--h", Math.ceil(box.clientWidth * img.naturalHeight / img.naturalWidth) + "px");
      box.style.background = "none";
      const s = Math.min(box.clientWidth / img.naturalWidth, box.clientHeight / img.naturalHeight);
      move.style.transform = `translate(${(box.clientWidth - img.naturalWidth * s) / 2}px, 0) scale(${s})`;
    };
    const ready = img.decode().then(() => {
      const w = wideOf(img), h = Math.round(img.naturalHeight * w / img.naturalWidth);
      (box.parentNode || box).style.setProperty("--w", w + "px");
      if (h > w) box.style.setProperty("--h", h + "px");
    });
    return { box, look, whole, ready, size: () => [img.naturalWidth, img.naturalHeight] };
  };

  /**
   * Return the part of a difference to zoom in on: its whole box or, for rows, the first four of them at the left.
   * @param {Object} d difference
   * @param {string} side "a" or "b"
   * @returns {number[]} box on the page
   */
  const spot = (d, side) => (d.t === "rows" ? [d[side][0], d[side][1], Math.min(d[side][2], 480), Math.min(d[side][3], (side === "a" ? d.from : d.to) * 4)] : d[side]);

  /**
   * Zoom the two pictures `eyes` in on difference `d`, at the same scale, but none so small that its screen leaves part of its block empty. A
   * screen whose whole width fits is never larger than it is.
   * @param {Object[]} eyes the two pictures, see `lens`
   * @param {Object} d difference
   * @returns {void}
   */
  const zoom = (eyes, d) => {
    const boxes = [spot(d, "a"), spot(d, "b")], least = eyes.map((e) => e.box.clientWidth / (e.size()[0] || e.box.clientWidth));
    const s = Math.min(...eyes.map((e, i) => Math.max(least[i], Math.min(least[i] < 1 ? 1.6 : 1, e.box.clientWidth * 0.72 / boxes[i][2], e.box.clientHeight * 0.6 / boxes[i][3]))));
    eyes.forEach((e, i) => e.look(boxes[i], Math.max(least[i], s), d.off === (i ? "b" : "a")));
  };

  /**
   * Fill `body` with two whole screens, in the mode the person picks: side by side in one scroll, one over the other cut at a
   * line that moves, or one at a time. With `side`, a list beside them says each difference with what it was and is, its two answers and, at
   * the foot, what closes the delivery, open only when every one has an answer; a click on one, or on its mark, goes to its place on
   * both screens, and a button hides the marks. Two artboards compared with each other have no delivery (`side.free`), so the list only names the differences.
   * @param {HTMLElement} body where
   * @param {string[]} srcs addresses of the pictures
   * @param {string[]} names what each one is
   * @param {Object[]} list differences, numbered on both screens
   * @param {{list: function(): Object[], say: function(number, string): void, finish: function(): void, delivered: boolean, free: boolean, start: number}} [side]
   * the differences with their answers, what keeps an answer, what sends them all, whether the delivery is closed, whether there is none, and the first one to show
   * @param {string} [first] mode it starts in: side, curtain or toggle
   * @returns {void}
   */
  const wholes = (body, srcs, names, list, side, first = "side") => {
    let on = -1;
    const items = el("ol"), left = el("span", "mono"), foot = el("footer"), aside = el("aside", "ck-list"), main = el("div", "ck-main");
    const paint = () => {
      const closed = side.delivered || side.free, now = side.list(), open = now.filter((d) => !d.answer).length, fixes = now.some((d) => d.answer === "fix");
      items.replaceChildren(...now.map((d, n) => {
        const li = el("li", (n === on ? "on" : "") + (d.answer ? " done" : "")), t = words(d, n), [was, is] = sides(d), go = button("ck-item", d.answer ? (d.answer === "fix" ? "redo" : "ok") : "cmp", "", () => seek(n)), dl = el("dl"), row = el("div", "ck-two");
        go.replaceChildren(el("b", "ck-n", String(n + 1)), el("b", "", t.title));
        go.setAttribute("aria-current", String(n === on));
        if (side.free) { li.append(go); return li; }
        dl.append(el("dt", "", D.wasA), el("dd", "", was), el("dt", "", T.isB), el("dd", "", is));
        li.append(go, dl);
        if (!side.delivered) {
          for (const [kind, icon, text] of [["fix", "redo", T.wFix], ["keep", "ok", T.wKeep]]) { const b = button("b s", icon, text, () => { side.say(n, kind); on = n; paint(); }); b.dataset.answer = kind; b.setAttribute("aria-pressed", String(d.answer === kind)); row.append(b); }
          li.append(row);
        }
        return li;
      }));
      left.textContent = open && !closed ? fill(T.left, { n: open }) : "";
      for (const m of stage.querySelectorAll(".ck-num")) { m.classList.toggle("done", Boolean(now[m.dataset.n].answer)); m.classList.toggle("on", Number(m.dataset.n) === on); }
      if (closed) return;
      const go = button("b ck-close" + (open ? "" : " go"), fixes && !open ? "send" : "ok", fixes && !open ? T.send : T.accept, side.finish);
      go.disabled = open > 0;
      go.dataset.end = fixes ? "send" : "accept";
      foot.replaceChildren(...(open ? [el("p", "", many(T.decide, open))] : []), go);
    };
    const seek = (n) => {
      on = n;
      paint();
      const calm = matchMedia("(prefers-reduced-motion: reduce)").matches || document.documentElement.dataset.effects === "off", m = stage.querySelector(`.ck-num[data-n="${n}"]`);
      if (m) m.scrollIntoView({ block: "center", behavior: calm ? "auto" : "smooth" });
      items.children[n].scrollIntoView({ block: "nearest" });
    };
    const bar = el("div", "ck-bar"), seg = el("div", "ck-seg"), stage = el("div", "ck-stage");
    seg.setAttribute("role", "group");
    seg.setAttribute("aria-label", T.modes);
    const screen = (i) => {
      const f = el("div", "ck-screen"), img = el("img");
      img.src = srcs[i];
      img.alt = names[i];
      f.append(img);
      const loaded = img.decode();
      loaded.then(() => { (f.parentNode.matches("figure") ? f.parentNode : f).style.setProperty("--w", wideOf(img)); stage.style.setProperty("--wide", Math.max(wideOf(img), Number(stage.style.getPropertyValue("--wide")))); }, () => {});
      loaded.then(() => list.forEach((d, n) => {
        const b = i ? d.b : d.a, m = button("ck-num" + (d.off === (i ? "b" : "a") ? " miss" : "") + (side.list()[n].answer ? " done" : "") + (n === on ? " on" : ""), "cmp", "", () => seek(n));
        m.dataset.n = n;
        m.replaceChildren(el("b", "", String(n + 1)));
        m.title = words(d, n).title;
        m.setAttribute("aria-label", m.title);
        const W = img.naturalWidth, H = img.naturalHeight;
        Object.assign(m.style, { left: b[0] / W * 100 + "%", top: b[1] / H * 100 + "%", width: b[2] / W * 100 + "%", height: b[3] / H * 100 + "%" });
        f.append(m);
      }), () => {});
      return f;
    };
    const cap = (i) => { const c = el("figcaption", "ck-cap"); c.append(el("i", "dot " + (i ? "ask" : "sel")), el("b", "", names[i])); return c; };
    const draw = (mode) => {
      for (const b of seg.children) b.setAttribute("aria-pressed", String(b.dataset.m === mode));
      stage.className = "ck-stage " + mode;
      stage.replaceChildren();
      if (mode === "side") {
        for (const i of [0, 1]) { const f = el("figure"); f.append(cap(i), screen(i)); stage.append(f); }
        return;
      }
      const f = el("figure"), caps = el("div", "ck-caps"), pile = el("div", "ck-pile"), under = screen(0), over = screen(1);
      over.classList.add("over");
      caps.append(cap(0), cap(1));
      pile.append(under, over);
      if (mode === "curtain") {
        const r = el("input", "ck-line"), line = el("i", "ck-knife");
        Object.assign(r, { type: "range", min: 0, max: 100, value: 50 });
        r.setAttribute("aria-label", T.line);
        const cut = () => { over.style.clipPath = `inset(0 0 0 ${r.value}%)`; line.style.left = r.value + "%"; };
        r.addEventListener("input", cut);
        cut();
        pile.append(line, r);
      } else {
        const flip = button("b w4", "redo", T.show, () => { const on = pile.classList.toggle("first"); caps.children[0].classList.toggle("off", !on); caps.children[1].classList.toggle("off", on); });
        caps.children[0].classList.add("off");
        caps.append(flip);
      }
      f.append(caps, pile);
      stage.append(f);
    };
    for (const [m, icon] of [["side", "cmp"], ["curtain", "curtain"], ["toggle", "diff"]]) { const b = button("", icon, T[m], () => draw(m)); b.dataset.m = m; seg.append(b); }
    bar.append(seg);
    main.append(bar, stage);
    draw(first);
    if (!side || !list.length) { body.replaceChildren(main); return; }
    const marks = button("b s no ck-eye", "eye", T.marks, () => { const off = stage.parentNode.classList.toggle("bare"); marks.setAttribute("aria-pressed", String(!off)); }), head = el("header"), row = el("div", "ck-both");
    marks.setAttribute("aria-pressed", "true");
    bar.append(marks);
    head.append(el("b", "", many(T.diffs, list.length)), left);
    aside.setAttribute("aria-label", T.list);
    aside.append(head, items, foot);
    row.append(main, aside);
    body.replaceChildren(row);
    on = Math.min(side.start, list.length - 1);
    paint();
  };

  /**
   * Show a message in the middle of a window, with one action at most.
   * @param {HTMLElement} body where
   * @param {string} icon icon name
   * @param {string} title title
   * @param {string} text explanation
   * @param {HTMLElement} [action] its button
   * @returns {void}
   */
  const message = (body, icon, title, text, action) => {
    const m = el("div", "ck-end center");
    m.innerHTML = UI.icon(icon);
    m.append(el("h1", "", title), el("p", "", text));
    if (action) m.append(action);
    body.replaceChildren(m);
  };

  /**
   * Compare two pictures in window `w`, which shows meanwhile the two screens, each under its name and with the light of work in
   * progress, and how much is done. The pictures go up to PICTURES percent and the parts of the screen up to PARTED. Inside each of
   * the two the number moves on its own, slower as it nears the end, which it only passes once that work is done. With reduced
   * motion or the effects off there is no number, only what is being done. It never holds the answer back, and a comparison ready
   * within QUICK_MS shows nothing of this.
   * @param {Object} w window, see `show`
   * @param {string[]} srcs addresses of the two pictures
   * @param {string[][]} names name of each screen and what follows it
   * @param {number} [least] see `Compare.find`
   * @returns {Promise<?Object>} what `Compare.find` found, null when a picture did not load
   */
  const looking = async (w, srcs, names, least) => {
    const view = el("div", "ck-ask"), head = el("div", "ck-q"), h = el("h1"), sub = el("p"), line = el("div", "ck-line"), bar = el("i"), pair = el("div", "ck-pair");
    line.setAttribute("role", "progressbar");
    line.append(bar);
    head.append(h, sub, line);
    let busy = true;
    const shots = srcs.map((src, i) => {
      const s = el("section"), cap = el("div", "ck-cap"), box = el("div", "ck-work"), bone = el("div", "sk"), img = el("img"), at = new URL(src, location.href).searchParams;
      const size = (x, y) => { s.style.setProperty("--w", x + "px"); box.style.aspectRatio = `${x} / ${y}`; };
      if (at.get("w") > 1) size(at.get("w"), at.get("h"));
      bone.append(el("div"), el("div"), el("div"));
      img.alt = names[i][0];
      img.src = src;
      img.decode().then(() => {
        if (!busy) return;
        const on = view.isConnected;
        Waves.work(box, false);
        size(wideOf(img), img.naturalHeight * wideOf(img) / img.naturalWidth);
        bone.replaceWith(img);
        if (on) Waves.work(box, true);
      }, () => {});
      cap.append(el("i", "dot " + (i ? "ask" : "sel")), el("b", "", names[i][0]), el("span", "", names[i][1]));
      box.append(bone);
      s.append(cap, box);
      pair.append(s);
      return box;
    });
    const calm = matchMedia("(prefers-reduced-motion: reduce)").matches || UI.effects() === "off";
    let floor = 0, top = PICTURES, shown = 0, last = 0;
    const write = () => {
      h.textContent = calm ? T.working : fill(T.looking, { n: Math.floor(shown) });
      bar.style.scale = `${(calm ? floor : shown) / 100} 1`;
    };
    const told = ({ pictures: [a, b], part }) => {
      floor = a && b ? PICTURES + ((PARTED - PICTURES) * part) / Compare.PARTS : a || b ? PICTURES / 2 : 0;
      top = a && b ? PARTED : PICTURES;
      sub.textContent = a && b ? fill(T.partOf, { a: Math.min(part + 1, Compare.PARTS), b: Compare.PARTS }) : fill(T.picOf, { a: names[a ? 1 : 0][0] });
      line.setAttribute("aria-valuenow", Math.floor(floor));
      write();
    };
    const step = (now) => {
      if (!busy) return;
      const late = floor - shown > 0.5, to = late ? floor : top - 1;
      if (to > shown) shown += (to - shown) * (1 - Math.exp(-Math.max(0, Math.min(now - last, 100)) / (late ? CATCH_MS : EASE_MS)));
      last = now;
      write();
      requestAnimationFrame(step);
    };
    told({ pictures: [false, false], part: 0 });
    view.append(el("div", "ck-steps"), head, pair);
    w.body.replaceChildren();
    const wait = setTimeout(() => {
      w.body.replaceChildren(view);
      shots.forEach((box) => Waves.work(box, true));
      last = performance.now();
      if (!calm) requestAnimationFrame(step);
    }, QUICK_MS);
    const got = await Compare.find({ img: srcs[0] }, { img: srcs[1] }, told, least).catch(() => null);
    busy = false;
    clearTimeout(wait);
    shots.forEach((box) => Waves.work(box, false));
    return got;
  };

  /**
   * Ask the agent to check artboards against their live pages, through the chat of the canvas.
   * @param {Object[]} arts artboards
   * @returns {Promise<void>}
   */
  const ask = async (arts) => {
    const ok = await host.say(fill(T.askText, { list: arts.map((a) => a.label).join(", ") }));
    host.toast(!ok ? T.failed : arts.length === 1 ? fill(T.askedOne, { name: arts[0].label }) : fill(T.askedAll, { n: arts.length }));
  };

  /**
   * Open the comparison of artboard `id` of the canvas on screen with its live page: one difference at a time, zoomed in on both
   * sides, with two answers, then what the answers do. Without differences, pictures or a page that opened, it says so. A check of an
   * older version, with no list, is compared here, once, when it opens.
   * @param {string} id artboard id
   * @param {boolean} [whole] whether to start with the whole screens
   * @returns {Promise<void>}
   */
  const open = async (id, whole) => {
    const S = host.state(), a = S.artboards.find((x) => x.id === id), c = (S.checks || {})[id];
    if (!a || !c) return;
    let at = 0, draw = () => {}, answer = () => {}, turn = "ask", busy = false, kept = Promise.resolve();
    const w = show([S.title, a.label], "", (e) => {
      if (turn === "ask" && (e.key === "1" || e.key === "2")) { answer(e.key === "1" ? "fix" : "keep"); return true; }
      if (turn !== "whole" && e.key === "ArrowLeft" && at > 0) { at--; draw(); return true; }
      if (turn === "ask" && e.key === "ArrowRight") { at++; draw(); return true; }
      return false;
    });
    const again = () => button("b w3", "redo", T.check, () => { ask([a]); w.close(); });
    if (c.error) { message(w.body, "no", T.errorTitle, c.error, again()); return; }
    const srcs = picturesOf(a, c);
    if (!srcs) { message(w.body, "eye", T.noPicture, T.noPictureText, again()); return; }
    const rev = c.approved_version ?? a.rev;
    D = textsOf(UI.approved(a, rev));
    const names = [[D.you, [fill(T.version, { v: rev }), approvedAt(a, rev)].filter(Boolean).join(", ")], [T.built, when(c.at)]];
    if (!c.found && !said.has(id + c.at)) {
      const got = await looking(w, srcs, names);
      if (dialog !== w) return;
      if (!got) { message(w.body, "eye", T.noPicture, T.noPictureText, again()); return; }
      said.set(id + c.at, { list: got.list, total: got.total, answers: new Map() });
      host.redraw();
    }
    const total = c.found ? c.found.total : said.get(id + c.at).total;
    const list = () => listOf(id, c), rest = total - list().length, delivered = a.state === "delivered";
    w.note.textContent = [total && !delivered ? many(D.ready, total) : "", rest > 0 ? fill(T.more, { n: rest }) : ""].filter(Boolean).join(" ");
    const first = list().findIndex((d) => !d.answer);
    at = first < 0 ? list().length : first;
    const eyes = srcs.map((s, i) => lens(s, names[i][0]));

    const steps = el("div", "ck-steps"), h = el("h1"), sub = el("p"), pair = el("div", "ck-pair"), view = el("div", "ck-ask");
    steps.append(...list().map(() => el("i")));
    const head = el("div", "ck-q");
    head.append(h, sub);
    const choice = (kind, cls, icon, text, key, note) => { const d = el("div", "ck-do"), b = button(cls, icon, text, () => answer(kind)); b.append(el("kbd", "", key)); b.dataset.answer = kind; d.append(b, el("p", "", note)); return d; };
    eyes.forEach((e, i) => {
      const s = el("section"), cap = el("div", "ck-cap");
      cap.append(el("i", "dot " + (i ? "ask" : "sel")), el("b", "", names[i][0]), el("span", "", names[i][1]));
      s.append(cap, e.box, i ? choice("keep", "b ck-big", "ok", T.keep, "2", T.keepNote) : choice("fix", "b go ck-big", "ok", T.keep, "1", T.fixNote));
      pair.append(s);
    });
    const prev = button("b s no ck-prev", "back", T.prev, () => { at--; draw(); });
    view.append(steps, head, pair, prev);

    const aim = () => {
      const d = list()[at];
      if (!d) return;
      zoom(eyes, d);
    };

    const finish = async () => {
      if (busy) return;
      busy = true;
      await kept;
      const fixes = list().map((d, i) => ({ d, i })).filter((x) => x.d.answer === "fix");
      let ok = true;
      if (fixes.length) {
        for (const { d, i } of fixes) {
          if (host.state().comments.some((x) => x.meta && x.meta.check && x.meta.check.at === c.at && x.meta.check.index === i)) continue;
          const box = d.a, size = eyes[0].size(), t = words(d, i), what = [t.title, t.sub].filter(Boolean).join(". ").replace(/\.$/, "");
          const rel = { x: Math.min(1, (box[0] + box[2] / 2) / (size[0] || a.width || 1)), y: Math.min(1, (box[1] + box[3] / 2) / (size[1] || a.height || 1)) };
          const r = await post(`/api/canvas/${S.id}/comments`, { artboard_id: id, anchor: { selector: "body", rel }, text: fill(D.fixText, { what }), author: host.author(), held: false,
            meta: { via: "check", check: { at: c.at, index: i, url: c.url, kind: d.t, names: d.n, approved: d.a, page: d.b } } });
          ok = ok && r.ok;
        }
      } else {
        const all = list().map((d, i) => words(d, i).title).join("; ") || T.nothing;
        const q = await post(`/api/canvas/${S.id}/diverge`, { artboard_id: id, text: `page: ${all}` });
        ok = q.ok && (await post(`/api/comments/${q.body.id}/answer`, { text: "Accept", author: host.author(), held: false })).ok
          && (await post(S.flow ? `/api/canvas/${S.id}/artboards/${id}/state` : `/api/artboards/${id}/state`, { state: "delivered" })).ok;
      }
      busy = false;
      host.toast(!ok ? T.failed : fixes.length ? T.sent : T.accepted);
      host.refresh();
      if (ok) w.close();
    };

    const end = () => {
      const l = list(), fixes = l.filter((d) => d.answer === "fix").length, m = el("div", "ck-end"), ul = el("ul");
      if (!l.length && total === 0 && delivered) { message(w.body, "ok", T.nothing, D.nothingText); return; }
      m.append(el("h1", "", fixes ? many(T.endFix, fixes) : l.length ? T.endKeep : T.nothing), el("p", "", fixes ? T.endFixText : fill(T.endKeepText, { name: a.label })));
      l.forEach((d, i) => {
        const li = el("li"), go = button("", d.answer === "fix" ? "redo" : "ok", "", () => { at = i; draw(); });
        go.append(el("b", "", words(d, i).title), el("span", "", d.answer === "fix" ? T.wFix : T.wKeep));
        li.append(go);
        ul.append(li);
      });
      m.append(ul);
      if (!delivered) { const go = button("b go ck-big", fixes ? "send" : "ok", fixes ? T.send : T.accept, finish); go.dataset.end = fixes ? "send" : "accept"; m.append(go); }
      w.body.replaceChildren(m);
    };

    const swap = button("b w3", "cmp", T.whole, () => {
      if (turn !== "whole") { turn = "whole"; swap.lastChild.textContent = T.one; wholes(w.body, srcs, names.map((n) => n.join(", ")), list(), { list, say, finish, delivered, start: Math.max(0, Math.min(at, list().length - 1)) }); } else { const open = list().findIndex((d) => !d.answer); at = open < 0 ? list().length : open; draw(); }
    });
    w.tools.append(swap);

    draw = () => {
      const l = list(), open = l.findIndex((x) => !x.answer);
      if (at >= l.length && open >= 0 && !delivered) at = open;
      const d = l[at];
      swap.lastChild.textContent = T.whole;
      [...steps.children].forEach((n, i) => { n.className = i === at ? "now" : l[i].answer ? "ok" : ""; });
      if (!d) { turn = "end"; end(); return; }
      const entering = view.parentNode !== w.body, t = words(d, at);
      turn = "ask";
      h.textContent = t.title;
      sub.textContent = t.sub;
      prev.hidden = at === 0;
      for (const b of pair.querySelectorAll("[data-answer]")) b.setAttribute("aria-pressed", String(b.dataset.answer === d.answer));
      if (entering) w.body.replaceChildren(view);
      Promise.all(eyes.map((e) => e.ready)).then(aim, () => { if (dialog === w) message(w.body, "eye", T.noPicture, T.noPictureText, again()); });
    };
    const say = (i, kind) => {
      const mine = said.get(id + c.at) || { list: c.found.list, total, answers: new Map() };
      mine.answers.set(i, kind);
      said.set(id + c.at, mine);
      if (c.found) kept = Promise.all([kept, post(`/api/canvas/${S.id}/artboards/${id}/check`, { at: c.at, index: i, answer: kind }).then((r) => { if (r.status === 409) { host.toast(T.again); w.close(); host.refresh(); } })]);
      host.redraw();
    };
    answer = (kind) => {
      const i = at;
      if (!list()[i]) return;
      say(i, kind);
      const next = list().findIndex((x, n) => n > i && !x.answer), left = list().findIndex((x) => !x.answer);
      at = next >= 0 ? next : left >= 0 ? left : list().length;
      draw();
    };
    new ResizeObserver(() => { if (turn === "ask" && dialog === w) aim(); }).observe(w.body);
    if (delivered || whole) swap.click(); else draw();
  };

  /**
   * Open the comparison of two artboards of the canvas on screen, each under its own name: one difference at a time, zoomed in on
   * both, or the whole screens. There is no delivery to accept, so nothing asks for an answer. Without differences the same view
   * says so, over the two screens as they are, and tells their sizes when those are what differs.
   * @param {Object[]} arts the two artboards
   * @param {string} [whole] mode of the whole screens to start with: side, curtain or toggle
   * @returns {Promise<void>}
   */
  const between = async (arts, whole) => {
    const S = host.state(), srcs = arts.map((a) => host.shot(a)), names = arts.map((a) => a.label || a.id), versionOf = (i) => (S.flow || !arts[i].rev ? "" : fill(T.version, { v: arts[i].rev }));
    let at = 0, list = [], turn = "", draw = () => {};
    const go = (d) => { if (turn !== "one" || !list[at + d]) return false; at += d; draw(); return true; };
    const w = show([S.title, fill(T.pair, { a: names[0], b: names[1] })], "", (e) => (e.key === "ArrowLeft" ? go(-1) : e.key === "ArrowRight" && go(1)));
    const got = await looking(w, srcs, names.map((n, i) => [n, versionOf(i)]), 1);
    if (dialog !== w) return;
    if (!got) { message(w.body, "eye", T.noShot, T.noShotText); return; }
    list = got.list;
    if (got.total > list.length) w.note.textContent = fill(T.more, { n: got.total - list.length });
    const view = el("div", "ck-ask"), steps = el("div", "ck-steps"), head = el("div", "ck-q"), h = el("h1"), sub = el("p"), pair = el("div", "ck-pair"), nav = el("div", "ck-nav"), eyes = srcs.map((s, i) => lens(s, names[i]));
    eyes.forEach((e, i) => {
      const s = el("section"), cap = el("div", "ck-cap");
      cap.append(el("i", "dot " + (i ? "ask" : "sel")), el("b", "", names[i]), el("span", "", versionOf(i)));
      s.append(cap, e.box);
      pair.append(s);
    });
    const prev = button("b w2", "back", T.prev, () => go(-1)), next = button("b w2", "next", T.next, () => go(1));
    const none = !list.length, sizes = arts.map((a, i) => new URL(srcs[i], location.href).searchParams).map((q) => `${q.get("w")} × ${q.get("h")}`);
    steps.append(...list.map(() => el("i")));
    head.append(h, sub);
    nav.hidden = none;
    nav.append(prev, el("span", "mono"), next);
    view.append(steps, head, pair, nav);
    const swap = button("b w3", "cmp", T.whole, () => {
      if (turn === "whole") { draw(); return; }
      turn = "whole";
      swap.lastChild.textContent = T.one;
      wholes(w.body, srcs, names, list, { list: () => list, say: () => {}, finish: () => {}, delivered: false, free: true, start: at }, whole);
    });
    w.tools.append(swap);
    const aim = () => { if (none) eyes.forEach((e) => e.whole()); else zoom(eyes, list[at]); };
    draw = () => {
      const t = !none ? words(list[at], at) : sizes[0] === sizes[1] ? { title: T.nothing, sub: T.alike } : { title: T.onlySize, sub: fill(T.then, { a: sizes[0] + " px", b: sizes[1] + " px" }) };
      turn = "one";
      swap.lastChild.textContent = T.whole;
      [...steps.children].forEach((n, i) => { n.className = i === at ? "now" : ""; });
      h.textContent = t.title;
      sub.textContent = t.sub;
      prev.disabled = at === 0;
      next.disabled = at === list.length - 1;
      nav.children[1].textContent = fill(T.of, { a: at + 1, b: list.length });
      if (view.parentNode !== w.body) w.body.replaceChildren(view);
      Promise.all(eyes.map((e) => e.ready)).then(aim, () => { if (dialog === w) message(w.body, "eye", T.noShot, T.noShotText); });
    };
    new ResizeObserver(() => { if (turn === "one" && dialog === w) aim(); }).observe(w.body);
    if (whole) swap.click(); else draw();
  };

  /**
   * Open artboards as a stack of variations over the whole window: one or two of them large, each with its letter and name, a strip
   * of small pictures to pick from, also with the left and right arrows, and the button that keeps the one on show, or one under
   * each of the two. Keeping one closes the window.
   * @param {Object[]} arts two artboards or more, the first the parent
   * @returns {void}
   */
  const stack = (arts) => {
    const S = host.state(), n = arts.length, letter = (i) => String.fromCharCode(65 + (i % 26)), name = (i) => arts[i].label || arts[i].id;
    let at = Math.max(0, arts.findIndex((a) => host.kept(a.id))), other = (at + n - 1) % n, two = false;
    const step = (d) => { let i = (at + d + n) % n; if (two && i === other) i = (i + d + n) % n; at = i; draw(); return true; };
    const w = show([S.title, name(0)], fill(T.variations, { n }), (e) => (e.key === "ArrowLeft" || e.key === "ArrowRight") && step(e.key === "ArrowLeft" ? -1 : 1));
    const keep = (i) => { const b = button("b w4 go ck-keep", "ok", host.keepText(arts[i].id), () => { w.close(); host.keep(arts[i].id); }); b.disabled = host.kept(arts[i].id); return b; };
    const picture = (i, scale) => { const img = el("img"); img.src = host.shot(arts[i], scale); img.alt = name(i); const q = new URL(img.src).searchParams; img.style.setProperty("--w", q.get("w")); img.style.setProperty("--h", q.get("h")); return img; };
    const seg = el("div", "ck-seg"), end = el("span"), view = el("div", "ck-vars"), strip = el("nav", "ck-strip");
    seg.setAttribute("role", "group");
    seg.setAttribute("aria-label", T.view);
    for (const [k, icon, text] of [[false, "frame", T.single], [true, "cmp", T.two]]) seg.append(button("", icon, text, () => { two = k; if (other === at) other = (at + n - 1) % n; draw(); }));
    w.tools.append(seg, end);
    strip.append(...arts.map((a, i) => {
      const b = el("button", "ck-var"), text = el("span");
      b.type = "button";
      text.append(el("b", "", letter(i)), el("span", "", name(i)));
      b.append(picture(i, 0.5), text);
      b.addEventListener("click", () => { if (two && (i === at || i === other)) return; if (two) other = at; at = i; draw(); });
      return b;
    }));
    const draw = () => {
      const on = two ? [at, other].sort((x, y) => x - y) : [at];
      [...seg.children].forEach((b, i) => b.setAttribute("aria-pressed", String(two === Boolean(i))));
      [...strip.children].forEach((b, i) => b.setAttribute("aria-pressed", String(on.includes(i))));
      view.className = "ck-vars" + (two ? " two" : "");
      view.replaceChildren(...on.map((i) => {
        const f = el("figure"), cap = el("figcaption", "ck-cap");
        cap.append(el("i", "dot " + (host.kept(arts[i].id) ? "sel" : "")), el("b", "", letter(i)), el("span", "", name(i)), el("span", "", host.kept(arts[i].id) ? T.inUse : ""));
        f.append(cap, picture(i), ...(two ? [keep(i)] : []));
        return f;
      }));
      end.replaceChildren(...(two ? [] : [keep(at)]));
      strip.children[at].scrollIntoView({ block: "nearest", inline: "nearest" });
    };
    w.body.replaceChildren(view, strip);
    draw();
  };

  /**
   * Compare artboards of the canvas on screen with each other: two of them difference by difference (see `between`), more than
   * two, or two in mode `family`, as a stack of variations (see `stack`).
   * @param {string[]} ids artboard ids, the first the base or parent; unknown ones are left out
   * @param {string} [mode] diff, side, curtain, blink or family; for two artboards the middle three start with the whole screens
   * @returns {boolean} whether there were two or more to compare
   */
  const compare = (ids, mode) => {
    const arts = ids.map((id) => host.state().artboards.find((a) => a.id === id)).filter(Boolean);
    if (arts.length < 2) return false;
    if (arts.length > 2 || mode === "family") stack(arts); else between(arts, { side: "side", curtain: "curtain", blink: "toggle" }[mode]);
    return true;
  };

  /**
   * Return the address of the picture of artboard `a` kept when a comment was made on it.
   * @param {Object} a artboard
   * @param {{r: *, w: number, h: number, s: number}} old revision, size and scale of that picture
   * @returns {string} address, which answers only while the picture is kept
   */
  const shotBefore = (a, old) => `/api/shot?src=${encodeURIComponent(a.src || "/a/" + a.id)}&r=${encodeURIComponent(old.r)}&w=${old.w}&h=${old.h}&s=${old.s}&only=1`;

  /**
   * Open what comment `c` changed on its artboard: the picture of the version it was made on beside the one of now.
   * @param {Object} c comment with `meta.look`, see `canShow`
   * @returns {Promise<void>}
   */
  const beforeAfter = async (c) => {
    const S = host.state(), a = S.artboards.find((x) => x.id === c.artboard_id), old = c.meta.look;
    const was = shotBefore(a, old);
    const r = await fetch(was).catch(() => null);
    if (host.state()?.id !== S.id) return;
    if (!r || !r.ok) { host.toast(T.beforeGone); return; }
    const w = show([S.title, a.label, T.beforeAfter], c.text);
    wholes(w.body, [was, host.shot(a)], [T.before, T.after], []);
  };

  /**
   * Return whether comment `c` can show its before and after: it kept the version it was made on, and its artboard has another now.
   * @param {Object} c comment
   * @returns {boolean}
   */
  const canShow = (c) => {
    const a = c.meta && c.meta.look && host.state().artboards.find((x) => x.id === c.artboard_id);
    return Boolean(a) && String(a.rev) !== String(c.meta.look.r);
  };

  /**
   * Return the before and after of comment `c` as two small pictures around its pin, which open the whole comparison, or null when it
   * has none. The block leaves when one of the pictures is gone.
   * @param {Object} c comment
   * @param {?{x: number, y: number}} point the pin on the artboard, in pixels; without it the pictures show the top left corner
   * @returns {?HTMLElement}
   */
  const beforePair = (c, point) => {
    if (!canShow(c)) return null;
    const a = host.state().artboards.find((x) => x.id === c.artboard_id), old = c.meta.look, box = el("button", "ck-duo"), at = point || { x: 0, y: 0 };
    box.type = "button";
    box.title = T.beforeAfter;
    for (const [src, text, w, h] of [[shotBefore(a, old), T.before, old.w, old.h], [host.shot(a), T.after, a.width || old.w, a.height || old.h]]) {
      const one = el("span"), view = el("i"), img = el("img"), s = 0.42, place = (len, all, seen) => Math.min(0, Math.max(seen - all * s, seen / 2 - len * s));
      img.alt = "";
      img.src = src;
      img.addEventListener("error", () => box.remove());
      Object.assign(img.style, { width: w * s + "px", left: place(at.x, w, 157) + "px", top: place(at.y, h, 92) + "px" });
      view.append(img);
      one.append(view, text);
      box.append(one);
    }
    box.addEventListener("click", () => beforeAfter(c));
    return box;
  };

  /**
   * Return the button that opens the before and after of comment `c`, or null when it has none.
   * @param {Object} c comment
   * @returns {?HTMLElement}
   */
  const beforeButton = (c) => (canShow(c) ? button("b s no ck-ba", "cmp", T.beforeAfter, () => beforeAfter(c)) : null);

  /**
   * Return the artboards of the canvas on screen whose check waits for the person.
   * @returns {Object[]} artboards
   */
  const waiting = () => { const S = host.state(); return S ? S.artboards.filter((a) => counted(a) && ["diff", "ready"].includes(about(a, S).key) && !UI.cleared("v" + a.id, S.checks[a.id].at)) : []; };

  /**
   * Build the For you card of the check of artboard `a`.
   * @param {Object} a artboard
   * @returns {HTMLElement} the card
   */
  const card = (a) => {
    const s = about(a, host.state()), q = el("div", "bp-q ck-card"), top = el("div", "w"), where = el("span", "wr");
    q.dataset.check = a.id;
    q.dataset.key = "check" + a.id;
    const name = el("button", "bp-go", a.label);
    name.type = "button";
    name.addEventListener("click", () => host.center(a.id));
    where.append(el("i", "dot ask"), name);
    top.append(where, el("time", "", s.c.at ? host.age((Date.now() - new Date(s.c.at)) / 1000) : ""));
    q.append(top, el("div", "tx", s.key === "ready" ? T.cardReady : many(T.cardText, s.n)));
    const left = s.c && s.key === "diff" ? listOf(a.id, s.c).map((d, i) => [d, i]).filter(([d]) => !d.answer) : [];
    if (left.length) {
      const say = left.slice(0, 3).map(([d, i]) => words(d, i).title), text = new Intl.ListFormat(document.documentElement.lang).format(say.map((t, i) => (i && /^\p{Lu}\p{Ll}/u.test(t) ? t[0].toLowerCase() + t.slice(1) : t)));
      q.append(el("div", "got", text + "."));
    }
    const row = el("div", "bp-row one");
    row.append(button("b bp-btn main", ICON[s.key], T["a_" + s.key], () => open(a.id)));
    q.append(row);
    return q;
  };

  /**
   * Return what the strip under artboard `a` says of its check, or null when it has nothing to add to the state of the artboard.
   * @param {Object} a artboard
   * @returns {?{text: string, cls: string, can: boolean, open: boolean}} text, class of the dot, whether there is something to compare
   * and whether differences wait for an answer
   */
  const foot = (a) => {
    if (!counted(a)) return null;
    const s = about(a, host.state()), can = Boolean(s.c && s.c.at);
    return { text: s.key === "diff" ? many(T.diffs, s.n) : ["ready", "now", "error", "changed", "fixing", "asked"].includes(s.key) ? textsOf(UI.approved(a))["s_" + s.key] : "", cls: s.key === "error" ? "rej" : "dev", can, open: s.key === "diff" };
  };

  /**
   * Read the other pages of the file, whose checks the list shows, at most every 5 s, and draw again.
   * @returns {Promise<void>}
   */
  const load = async () => {
    const S = host.state();
    if (!S || !S.file_id || Date.now() - loadedAt < 5000) return;
    loadedAt = Date.now();
    try {
      const f = await (await fetch("/api/files/" + S.file_id)).json(), got = await Promise.all(f.canvases.filter((c) => c.id !== S.id).map((c) => fetch("/api/canvas/" + c.id).then((r) => (r.ok ? r.json() : null))));
      others = new Map(got.filter(Boolean).map((c) => [c.id, c]));
      order = f.canvases.map((c) => c.id);
    } catch (e) { return; }
    draw();
  };

  /**
   * Return every artboard of the file whose delivery is followed (see `counted`) with the state of its check, page by page.
   * @returns {{a: Object, S: Object, s: Object}[]}
   */
  const rows = () => {
    const S = host.state(), all = new Map(others);
    all.set(S.id, S);
    return [...all.values()].sort((x, y) => order.indexOf(x.id) - order.indexOf(y.id)).flatMap((c) => c.artboards.filter(counted).map((a) => ({ a, S: c, s: about(a, c) })));
  };

  /**
   * Do what the button of a row does: compare, show the proof or the error, ask for a check, release, or go to the artboard.
   * @param {{a: Object, S: Object, s: Object}} r row, see `rows`
   * @returns {void}
   */
  const act = ({ a, S, s }) => {
    if (s.key === "changed") { ask([a]); return; }
    const compare = !["now", "none", "fixing", "asked"].includes(s.key) && s.c && s.c.at;
    const then = () => { if (compare) { toggle(true); open(a.id); } else { toggle(false); host.center(a.id); if (s.key === "none") host.release(); } };
    if (S.id === host.state().id) then(); else { pending = { id: S.id, then }; host.go(S.id); }
  };

  /**
   * Draw what is on screen of the checks after the state changed: the row of the left menu, the list when it is open, and the
   * action that waited for another page to load.
   * @returns {void}
   */
  const draw = () => {
    const S = host.state(), nav = document.getElementById("nav-checks");
    if (!S) return;
    if (pending && pending.id === S.id) { const p = pending; pending = null; p.then(); }
    const list = rows(), done = list.filter((r) => r.s.key === "ok").length, sum = fill(T.ofN, { a: done, b: list.length });
    nav.hidden = !list.length && !page;
    nav.classList.toggle("on", Boolean(page));
    nav.innerHTML = UI.icon("ok");
    nav.append(T.checks, el("span", "mono", sum));
    if (!page) return;
    const wait = list.filter((r) => ["diff", "ready", "changed", "error"].includes(r.s.key)).length, head = el("div", "ck-head"), t = el("div");
    t.append(el("h1", "", T.checks), el("p", "", list.length ? [fill(textsOf(list.every((r) => UI.approved(r.a))).sum[done === 1 ? 0 : 1], { a: done, b: list.length }), wait ? many(T.sumWait, wait) : ""].filter(Boolean).join(" ") : ""));
    const all = button("b w2", "redo", T.all, () => ask(rows().filter((r) => !["ok", "none", "dev"].includes(r.s.key)).map((r) => r.a)));
    all.disabled = !list.some((r) => !["ok", "none", "dev"].includes(r.s.key));
    head.append(t, all, bare("no", `${T.close}, Esc`, () => toggle(false)));
    if (!list.length) { const none = el("div", "bp-empty"); none.innerHTML = UI.icon("eye"); none.append(el("b", "", T.none), el("p", "", T.noneText)); page.replaceChildren(head, none); return; }
    const table = el("table", "ck-table"), hr = el("tr"), body = el("tbody"), thead = el("thead");
    for (const h of [T.hArt, T.hApproved, T.hResult, T.hPage, T.hWhen, ""]) hr.append(el("th", "", h));
    thead.append(hr);
    for (const r of list) {
      const { a, s } = r, tr = el("tr"), cell = (cls, ...kids) => { const d = el("td", cls); d.append(...kids); tr.append(d); }, name = el("div", "ck-name"), thumb = el("span", "ck-thumb"), img = el("img"), res = el("span", "ck-res");
      tr.dataset.artboard = a.id;
      img.loading = "lazy";
      img.alt = "";
      img.src = host.shot(a, 0.5);
      img.addEventListener("error", () => img.remove());
      thumb.append(img);
      name.append(thumb, el("b", "", a.label));
      res.append(el("i", DOT[s.key] === "orb" ? "orb" : "dot " + DOT[s.key]), s.key === "diff" ? fill(T.forYou, { t: many(T.diffs, s.n) }) : textsOf(UI.approved(a))["s_" + s.key]);
      cell("", name);
      cell("mono", r.S.flow || !(a.approval && a.approval.rev) ? "" : "v" + a.approval.rev);
      cell("", res);
      cell("mono ck-url", s.c && s.c.url ? s.c.url.replace(/^https?:\/\//, "").replace(/\?.*$/, "") : s.c ? "" : T.noPage);
      cell("ck-when", s.key === "now" ? when(s.c.running) : s.c ? when(s.c.at) : "");
      if (s.key === "dev" || (s.key === "ok" && !(s.c && s.c.at))) cell("");
      else cell("", button("b w2" + (s.key === "diff" || s.key === "ready" ? " main" : ""), ICON[s.key], T["a_" + s.key], () => act(r)));
      body.append(tr);
    }
    table.append(thead, body);
    const top = page.scrollTop;
    page.replaceChildren(head, table);
    page.scrollTop = top;
  };

  /**
   * Open or close the list of the checks of the file, over the canvas and beside the panels.
   * @param {boolean} on whether it shows
   * @returns {void}
   */
  const toggle = (on) => {
    if (on === Boolean(page)) return;
    if (on) {
      page = el("main", "ck-page");
      page.setAttribute("aria-label", T.checks);
      document.body.append(page);
      loadedAt = 0;
      load();
    } else { const old = page; page = null; Motion.leave(old); }
    draw();
  };
  addEventListener("keydown", (e) => { if (e.key === "Escape" && page && !dialog && !e.defaultPrevented) { e.stopPropagation(); toggle(false); } }, true);

  /**
   * Compare artboard `id` with its live page when it was checked.
   * @param {string} id artboard id
   * @returns {boolean} whether there was a check to open
   */
  const tryOpen = (id) => {
    const S = host.state(), a = S && S.artboards.find((x) => x.id === id), c = a && counted(a) && (S.checks || {})[id];
    if (!c || !c.at) return false;
    open(id);
    return true;
  };

  /**
   * Connect the checks to the canvas page.
   * @param {Object} h what the page gives: state() the canvas on screen, shot(artboard, scale) the address of a picture, say(text) sends a chat
   * message, toast(text), refresh(), redraw() draws again without loading, age(seconds) as a short text, author(), center(id), go(canvas id), kept(id) whether the artboard is the one in use or approved, keep(id) keeps it, keepText(id) the words
   * of that button, and release() opens the release menu
   * @returns {void}
   */
  const mount = (h) => { host = h; document.getElementById("nav-checks").addEventListener("click", () => toggle(!page)); };

  /**
   * Use the texts of language `lang`.
   * @param {string} lang "en" or "pt-BR"
   * @returns {void}
   */
  const speak = (lang) => { T = TEXT[lang] || TEXT.en; };

  return { mount, speak, open: tryOpen, compare, waiting, card, foot, beforeButton, beforePair, draw, load, close: () => { if (dialog) dialog.close(true); toggle(false); } };
})();
