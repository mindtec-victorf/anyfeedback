(() => {
  if (globalThis.__anynote) { globalThis.__anynote.close(); return; }
  const N = globalThis.AnyNote, KEY = N.key(location.href);

  /**
   * Turn what extension storage holds for the page into Noter threads: threads stay as they are, and a comment saved by
   * earlier versions ({selector, quote, text, fx, fy}) becomes an open thread with that text as its first message.
   * @param {Array} saved Stored items, or undefined.
   * @returns {Array} Noter threads.
   */
  const asThreads = (saved) => (Array.isArray(saved) ? saved : []).map((n, i) => (n.messages ? n : {
    id: `old${i}`, status: "open",
    anchor: { selector: n.selector, text: n.quote || "", tag: "", rel: { x: n.fx || 0, y: n.fy || 0 } },
    messages: [{ author: "You", text: n.text, at: new Date(0).toISOString() }],
  }));

  const store = {
    load: (k) => chrome.storage.local.get(k).then((v) => asThreads(v[k])),
    save: (k, threads) => chrome.storage.local.set({ [k]: threads }),
  };

  const host = document.createElement("anyfeedback-layer");
  const root = host.attachShadow({ mode: "closed" });
  root.innerHTML = `<style>
    :host { all: initial; }
    * { box-sizing: border-box; font: 13px/1.4 system-ui, sans-serif; }
    .bar { position: fixed; left: 16px; bottom: 16px; z-index: 2147483647; display: flex; gap: 6px; align-items: center; background: #111; color: #fff; padding: 6px 8px; border-radius: 10px; box-shadow: 0 6px 24px #0004; }
    .bar b { padding: 0 6px; font-weight: 600; }
    .bar button { border: 0; border-radius: 6px; padding: 6px 10px; background: #2a2a2a; color: #fff; cursor: pointer; }
    .bar button:focus-visible { outline: 2px solid #fff; outline-offset: 2px; }
  </style>
  <div class="bar" role="toolbar" aria-label="AnyFeedback">
    <b>AnyFeedback</b>
    <button type="button" data-act="copy">Copy prompt</button>
    <button type="button" data-act="clear">Clear</button>
    <button type="button" data-act="close" aria-label="Close">✕</button>
  </div>`;
  const copyBtn = root.querySelector('[data-act="copy"]');
  let notes = [], noter = null;

  /**
   * Keep the open threads as prompt notes ({selector, quote, text}, the text being every message of the thread) and publish
   * them on the layer element for agents that read the page: `data-notes` holds them as JSON and `data-prompt` the prompt
   * "Copy prompt" would copy. Both exist only while the layer is open.
   * @param {Array} threads Noter threads.
   * @returns {void}
   */
  const publish = (threads) => {
    notes = threads.filter((t) => t.status !== "resolved").map((t) => ({
      selector: t.anchor.selector, quote: t.anchor.text || "", text: t.messages.map((m) => m.text).join("\n"),
    }));
    host.dataset.notes = JSON.stringify(notes);
    host.dataset.prompt = notes.length ? N.prompt({ title: document.title, url: location.href }, notes) : "";
    copyBtn.textContent = notes.length ? `Copy prompt (${notes.length})` : "Copy prompt";
  };

  /**
   * Mount Noter on the page with the page's threads from extension storage, in comment mode.
   * @returns {void}
   */
  const start = () => {
    noter = globalThis.Noter.mount({ key: KEY, store, author: "You", onChange: publish });
    noter.ready.then(() => noter.setMode(true));
  };

  /**
   * Remove the layer and Noter from the page; the comments stay saved for the page.
   * @returns {void}
   */
  const close = () => {
    noter.unmount();
    host.remove();
    delete globalThis.__anynote;
  };

  root.querySelector(".bar").addEventListener("click", async (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.act === "copy" && notes.length) {
      await navigator.clipboard.writeText(host.dataset.prompt);
      b.textContent = "Copied";
      setTimeout(() => { copyBtn.textContent = `Copy prompt (${notes.length})`; }, 1200);
    }
    if (b.dataset.act === "clear") { await store.save(KEY, []); noter.unmount(); start(); }
    if (b.dataset.act === "close") close();
  });
  document.documentElement.append(host);
  globalThis.__anynote = { close };
  start();
})();
