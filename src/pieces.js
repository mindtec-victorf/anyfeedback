/**
 * Read the pieces a person sees on the page, whatever elements hold them: its controls, its texts, its pictures and its
 * lists, each once, from top to bottom.
 *
 * A control is an element with the role of one, or a short text in a box of its own with a background or a border. A list is
 * three or more rows, items or equal neighbours stacked in one column that hold at least two texts each and no form field; it
 * counts as one piece with the height of its rows and the texts of its header, so its records change nothing.
 * @returns {{size: number[], pieces: Object[]}} `size` the width and height of the whole page and `pieces`, at most 600, each
 * {k: button, link, input, text, picture or list, n: its name, at most 40 characters, or "", b: its box [x, y, width, height],
 * c: text colour, g: background colour, both [red, green, blue], or null for no background, f: font size, w: font weight} and,
 * for a list, r: the median height of its rows and h: the texts of its header
 */
function readPieces() {
  const ROLES = { button: "button", tab: "button", menuitem: "button", checkbox: "input", radio: "input", switch: "input", combobox: "input", textbox: "input",
    searchbox: "input", spinbutton: "input", slider: "input", link: "link", img: "picture" };
  const TAGS = { BUTTON: "button", SUMMARY: "button", A: "link", INPUT: "input", SELECT: "input", TEXTAREA: "input", IMG: "picture", SVG: "picture", CANVAS: "picture", VIDEO: "picture" };
  const FIELD = "input:not([type=hidden]), select, textarea";
  const out = [], ink = document.createElement("canvas").getContext("2d", { willReadFrequently: true }), seenColors = new Map();
  ink.canvas.width = ink.canvas.height = 1;

  /**
   * Return colour `c` as [red, green, blue] over white, or null when it is transparent.
   * @param {string} c CSS colour
   * @returns {?number[]}
   */
  const color = (c) => {
    if (!seenColors.has(c)) {
      ink.clearRect(0, 0, 1, 1);
      ink.fillStyle = c;
      ink.fillRect(0, 0, 1, 1);
      const [r, g, b, a] = ink.getImageData(0, 0, 1, 1).data, k = a / 255;
      seenColors.set(c, a < 13 ? null : [r, g, b].map((v) => Math.round(v * k + 255 * (1 - k))));
    }
    return seenColors.get(c);
  };
  const clean = (t) => (t || "").replace(/\s+/g, " ").trim().slice(0, 40);
  const rect = (r) => [r.left + scrollX, r.top + scrollY, r.width, r.height].map(Math.round);
  const shown = (e) => getComputedStyle(e).display === "contents" || e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  const seen = (e) => {
    const r = e.getBoundingClientRect();
    return r.width > 0 && r.height > 0 && r.left < innerWidth && r.right > 0 && shown(e);
  };
  const own = (e) => [...e.childNodes].filter((n) => n.nodeType === 3 && n.data.trim());
  const texts = (e) => { let n = 0; for (const x of [e, ...e.querySelectorAll("*")]) if (own(x).length && ++n > 1) break; return n; };
  const boxed = (e, s) => {
    const r = e.getBoundingClientRect(), side = (k) => parseFloat(s[`border${k}Width`]) > 0 && color(s[`border${k}Color`]);
    return r.height >= 18 && r.height <= 64 && r.width <= 360 && (!!color(s.backgroundColor) || (side("Top") && side("Bottom") && side("Left") && side("Right")));
  };

  /**
   * Add piece `k` named `n` with box `b`, drawn as element `e` is.
   * @param {string} k kind
   * @param {string} n name
   * @param {number[]} b box
   * @param {Element} e element
   * @param {Object} [more] other fields
   * @returns {void}
   */
  const add = (k, n, b, e, more) => {
    const s = getComputedStyle(e);
    if (out.length < 600 && b[2] > 0 && b[3] > 0 && b[0] < innerWidth && b[0] + b[2] > 0) out.push({ k, n: clean(n), b, c: color(s.color), g: k === "text" ? null : color(s.backgroundColor), f: Math.round(parseFloat(s.fontSize)), w: Number(s.fontWeight) || 400, ...more });
  };

  /**
   * Return the rows of `e` when it is a list, else null.
   * @param {Element} e
   * @returns {?Element[]}
   */
  const rowsOf = (e) => {
    const kids = [...e.children].filter(seen);
    if (kids.length < 3) return null;
    const groups = new Map();
    for (const c of kids) { const key = c.tagName === "TR" ? "TR" : `${c.tagName}.${c.getAttribute("class") || ""}`; groups.set(key, [...(groups.get(key) || []), c]); }
    const rows = [...groups.values()].reduce((a, g) => (g.length > a.length ? g : a), []);
    if (rows.length < 3 || rows.some((c) => c.querySelector(FIELD))) return null;
    const body = rows.filter((c) => !c.querySelector(":scope > th"));
    const at = body.map((c) => c.getBoundingClientRect());
    if (body.length < 2 || body.some((c) => texts(c) < 2)) return null;
    return at.every((r, i) => !i || (Math.abs(r.left - at[0].left) < 2 && r.top >= at[i - 1].bottom - 2)) ? body : null;
  };

  /**
   * Add the pieces `e` shows, itself or what it holds.
   * @param {Element} e
   * @returns {void}
   */
  const walk = (e) => {
    if (["SCRIPT", "STYLE", "NOSCRIPT", "TEMPLATE", "HEAD"].includes(e.tagName) || !shown(e)) return;
    const s = getComputedStyle(e), tag = e.tagName.toUpperCase();
    const kind = ROLES[(e.getAttribute("role") || "").trim()] || TAGS[tag] || "", mine = own(e);
    const named = e.getAttribute("aria-label") || e.getAttribute("title") || e.getAttribute("alt");
    if (kind === "picture") { const r = e.getBoundingClientRect(); if (r.width >= 40 && r.height >= 24) add(kind, named, rect(r), e); return; }
    if (kind === "input") { add(kind, named || (e.labels && e.labels[0] && e.labels[0].innerText) || e.getAttribute("placeholder"), rect(e.getBoundingClientRect()), e); return; }
    if (kind === "button" || (kind === "link" && e.children.length < 3)) { add(kind, named || e.innerText, rect(e.getBoundingClientRect()), e); return; }
    if (mine.length && e.children.length < 2 && e.innerText.length <= 40 && !["TD", "TH", "TR", "LI", "BODY"].includes(tag) && boxed(e, s)) { add("button", e.innerText, rect(e.getBoundingClientRect()), e); return; }
    const rows = rowsOf(e);
    if (rows) {
      const table = e.closest("table") || e, heights = rows.map((c) => c.getBoundingClientRect().height).sort((a, b) => a - b);
      add("list", table.getAttribute("aria-label") || "", rect(table.getBoundingClientRect()), e,
        { r: Math.round(heights[heights.length >> 1]), h: [...table.querySelectorAll("th, [role=columnheader]")].filter(seen).map((c) => clean(c.innerText)).slice(0, 20) });
      return;
    }
    if (tag === "THEAD" && e.parentElement.querySelectorAll("tbody > tr").length > 1) return;
    if (mine.length) {
      const range = document.createRange();
      range.setStart(mine[0], 0);
      range.setEnd(mine[mine.length - 1], mine[mine.length - 1].data.length);
      const r = range.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) add("text", mine[0].data, rect(r), e);
    }
    for (const c of e.children) walk(c);
  };

  walk(document.body);
  const root = document.documentElement;
  return { size: [root.clientWidth, Math.max(root.scrollHeight, document.body.scrollHeight)], pieces: out };
}
