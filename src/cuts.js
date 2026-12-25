/**
 * Return the texts of the page that a person sees cut: part of the text shows and the rest is hidden by an ancestor that clips
 * it (`overflow` hidden or clip, an ellipsis included) or by the side of a page that does not scroll. Text a person can scroll to,
 * wholly hidden text and text drawn in an svg do not count, nor does a line cut by less than 30% of its height.
 * @returns {{responsive: boolean, found: Array<{selector: string, text: string}>}} one entry per element, in page order, with
 *   whether the page adapts to a narrow window: it sets a viewport and has a width media query, or a stylesheet that cannot be read
 */
const cutTexts = () => {
  const path = (el) => {
    const parts = [];
    for (let cur = el; cur && cur !== document.body && cur.nodeType === 1; cur = cur.parentElement) {
      if (cur.id) return ["#" + CSS.escape(cur.id), ...parts].join(" > ");
      for (const a of ["data-testid", "data-rf"]) if (cur.hasAttribute(a)) return [`[${a}="${cur.getAttribute(a).replace(/"/g, '\\"')}"]`, ...parts].join(" > ");
      let i = 1;
      for (let s = cur.previousElementSibling; s; s = s.previousElementSibling) if (s.tagName === cur.tagName) i++;
      parts.unshift(`${cur.tagName.toLowerCase()}:nth-of-type(${i})`);
    }
    return ["body", ...parts].join(" > ");
  };
  const hides = (v) => v === "hidden" || v === "clip", scrolls = (v) => v === "auto" || v === "scroll";
  const isCut = (el, t) => {
    const w = t.right - t.left, line = t.line * 0.3;
    if (w < 1 || t.bottom - t.top < 1) return false;
    let x = true, y = true, out = getComputedStyle(el).position;
    if (out === "fixed") return false;
    for (let a = el; a && (x || y); a = a.parentElement) {
      const s = getComputedStyle(a), page = a === document.body || a === document.documentElement;
      if (a !== el && out === "absolute") { if (s.position === "static" && s.transform === "none") continue; out = ""; }
      const r = a.getBoundingClientRect();
      const b = page ? { l: 0, r: innerWidth, t: -Infinity, b: Infinity }
        : { l: r.left + a.clientLeft, r: r.left + a.clientLeft + a.clientWidth, t: r.top + a.clientTop, b: r.top + a.clientTop + a.clientHeight };
      if (s.display !== "inline") {
        const seen = Math.min(t.right, b.r) - Math.max(t.left, b.l) >= 4 && Math.min(t.bottom, b.b) - Math.max(t.top, b.t) >= 4;
        if (x && hides(s.overflowX)) { if (!seen) return false; if (t.right > b.r + 2 || t.left < b.l - 2) return true; }
        if (y && !page && hides(s.overflowY)) { if (!seen) return false; if (t.bottom > b.b + line || t.top < b.t - line) return true; }
        if (scrolls(s.overflowX)) x = false;
        if (scrolls(s.overflowY)) y = false;
      }
      if (s.position === "fixed") return false;
      if (s.position === "absolute") out = "absolute";
    }
    return false;
  };
  const found = new Map(), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const el = n.parentElement;
    if (!n.data.trim() || found.has(el) || el.closest("svg, script, style, noscript, template") || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
    const range = document.createRange();
    range.selectNodeContents(n);
    const rects = [...range.getClientRects()].filter((r) => r.width > 0);
    if (!rects.length) continue;
    const t = { left: Math.min(...rects.map((r) => r.left)), right: Math.max(...rects.map((r) => r.right)), top: Math.min(...rects.map((r) => r.top)), bottom: Math.max(...rects.map((r) => r.bottom)), line: rects[0].height };
    if (isCut(el, t)) found.set(el, { selector: path(el), text: el.textContent.replace(/\s+/g, " ").trim().slice(0, 200) });
  }
  const adapts = (rules) => [...rules].some((r) => (r.media && /width/.test(r.media.mediaText)) || (r.cssRules && adapts(r.cssRules)));
  const sheets = [...document.styleSheets].some((s) => { try { return /width/.test(s.media.mediaText) || adapts(s.cssRules); } catch (e) { return true; } });
  return { responsive: !!document.querySelector("meta[name=viewport i]") && sheets, found: [...found.values()] };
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
 * Return where the arrows that leave from the elements `sels` pick (see `seek`) start.
 * @param {string[]} sels selectors
 * @returns {Object<string, ({x: number, y: number, off: boolean, hidden: boolean}|null)>} by selector, the middle of the right side of its element in px,
 *   whether it is disabled and whether it does not show; null when the page has none
 */
const ports = (sels) => Object.fromEntries(sels.map((s) => {
  const el = seek(s), r = el && el.getBoundingClientRect();
  return [s, el ? { x: Math.round(r.right), y: Math.round(r.top + r.height / 2), off: el.matches(":disabled, [aria-disabled=true]"), hidden: !r.width || !el.checkVisibility({ visibilityProperty: true }) } : null];
}));
