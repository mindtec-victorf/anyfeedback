/**
 * Read the layout contract of the page: its viewport, its root container, the tree of its components without text, its
 * actions and the counts a delivery is compared by.
 *
 * The container is the last dialog shown; else the largest opaque box over a translucent layer that covers the viewport;
 * else the last raised box (positioned above the page, with a shadow) that is on top at its centre; else the page. Its kind
 * is told by its box, never by its `position`, since a frozen page holds fixed elements as absolute ones: `panel` when it
 * runs along one edge of the viewport (with that `side`), `page` when it covers the viewport, `popover` for a raised box
 * with no layer under it and `modal` for the rest. For a page the components are those of its main region when it has one,
 * and navigation is left out.
 *
 * Siblings with the same tag and class that hold no form field, rows and list items are one repeated piece: their components
 * count once, marked `each`, so the number of records on the page changes nothing. Buttons and links whose text is only a
 * number or an arrow are page numbers and are left out.
 * @returns {{viewport: number[], container: Object, tree: string, actions: Object[], parts: Object<string, number>}}
 */
function layoutContract() {
  const W = innerWidth, H = innerHeight;
  const LEAF = new Set(["button", "link", "input", "select", "textarea", "checkbox", "radio", "switch", "tab", "menuitem", "heading"]);
  const FIELD = "input:not([type=hidden]), select, textarea";
  const ROLES = { button: "button", link: "link", tab: "tab", menuitem: "menuitem", checkbox: "checkbox", radio: "radio", switch: "switch", combobox: "select",
    listbox: "select", textbox: "input", searchbox: "input", spinbutton: "input", slider: "input", heading: "heading", table: "table", grid: "table", form: "form",
    navigation: "nav", banner: "header", contentinfo: "footer", main: "main", complementary: "aside", list: "list", tablist: "tabs", dialog: "dialog", alertdialog: "dialog", menu: "menu" };
  const TAGS = { BUTTON: "button", A: "link", SELECT: "select", TEXTAREA: "textarea", TABLE: "table", FORM: "form", NAV: "nav", HEADER: "header", FOOTER: "footer",
    MAIN: "main", ASIDE: "aside", UL: "list", OL: "list", DIALOG: "dialog", H1: "heading", H2: "heading", H3: "heading", H4: "heading", H5: "heading", H6: "heading" };

  /**
   * Return the component `e` is, or "" for an element that only lays out others.
   * @param {Element} e
   * @returns {string}
   */
  const kindOf = (e) => {
    const role = ROLES[(e.getAttribute("role") || "").trim()];
    if (role) return role;
    if (e.tagName !== "INPUT") return TAGS[e.tagName] || "";
    const t = (e.getAttribute("type") || "text").toLowerCase();
    return t === "hidden" ? "" : t === "checkbox" || t === "radio" ? t : ["submit", "button", "reset", "image"].includes(t) ? "button" : "input";
  };

  const box = (e) => e.getBoundingClientRect();
  const full = (e) => { const r = box(e); return r.width >= W * 0.95 && r.height >= H * 0.95; };
  const placed = (e) => ["fixed", "absolute"].includes(getComputedStyle(e).position);

  /**
   * Return whether `e` is drawn, with an area and inside the width of the viewport.
   * @param {Element} e
   * @returns {boolean}
   */
  const seen = (e) => {
    const r = box(e);
    return r.width > 0 && r.height > 0 && r.left < W && r.right > 0 && e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  };

  /**
   * Return how opaque the background of `e` is, from 0 to 1, its own opacity included.
   * @param {Element} e
   * @returns {number}
   */
  const alpha = (e) => {
    const s = getComputedStyle(e), c = s.backgroundColor, o = parseFloat(s.opacity);
    if (s.backgroundImage !== "none") return o;
    const m = c.match(/\/\s*([\d.]+%?)\s*\)$/) || c.match(/^rgba\([^,]+,[^,]+,[^,]+,\s*([\d.]+)\)$/);
    return o * (m ? parseFloat(m[1]) / (m[1].endsWith("%") ? 100 : 1) : 1);
  };

  const all = [...document.body.querySelectorAll("*")].filter(seen);

  /**
   * Return the largest box of `list` with an opaque background that does not cover the viewport, or null.
   * @param {Element[]} list
   * @returns {?Element}
   */
  const largest = (list) => list.filter((e) => !full(e) && alpha(e) >= 0.9)
    .reduce((a, e) => (!a || box(e).width * box(e).height > box(a).width * box(a).height ? e : a), null);

  /**
   * Return the element that holds what the page asks attention for and whether it is over a layer that dims the page.
   * @returns {{el: ?Element, over: boolean}}
   */
  const find = () => {
    const d = all.filter((e) => e.matches("dialog, [role=dialog], [role=alertdialog], [aria-modal=true]")).pop();
    if (d) return { el: full(d) && alpha(d) < 0.9 ? largest(all.filter((e) => d.contains(e))) || d : d, over: true };
    const layer = all.filter((e) => placed(e) && full(e) && alpha(e) > 0.1 && alpha(e) < 0.95).pop();
    if (layer) {
      const el = largest(all.filter((e) => e !== layer && (layer.contains(e) || layer.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING)));
      if (el) return { el, over: true };
    }
    const raised = all.filter((e) => {
      const r = box(e);
      if (!placed(e) || full(e) || getComputedStyle(e).boxShadow === "none" || alpha(e) < 0.9 || r.width * r.height < W * H * 0.02) return false;
      if (e.matches("nav, header, footer") || e.querySelector("nav")) return false;
      const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
      return !!top && e.contains(top);
    });
    return { el: raised.pop() || null, over: false };
  };

  /**
   * Return the container of the contract, told by the box of `el`.
   * @param {?Element} el
   * @param {boolean} over whether a layer dims the page under it
   * @returns {{kind: string, says: string}}
   */
  const describe = (el, over) => {
    if (!el || full(el)) return { kind: "page", says: "page" };
    const r = box(el), gap = { left: r.left, right: W - r.right, top: r.top, bottom: H - r.bottom }, at = (s) => gap[s] <= 24;
    const c = { x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) };
    const size = `${c.width}x${c.height}`;
    const side = r.height >= H * 0.9 && at("left") !== at("right") ? (at("left") ? "left" : "right")
      : r.width >= W * 0.9 && at("top") !== at("bottom") ? (at("top") ? "top" : "bottom") : "";
    if (side) return { kind: "panel", says: `panel on the ${side} ${size}`, side, ...c };
    const centered = Math.abs(gap.left - gap.right) <= W * 0.06 && Math.abs(gap.top - gap.bottom) <= H * 0.12;
    const kind = over ? "modal" : "popover";
    return { kind, says: `${centered ? "centered " : ""}${kind} ${size}`, centered, ...c };
  };

  const words = (e) => (e.getAttribute("aria-label") || e.innerText || e.value || "").replace(/\s+/g, " ").trim();
  const { el, over } = find();
  const container = describe(el, over);
  const isPage = container.kind === "page";
  const actions = [], parts = {};

  /**
   * Return the components under `e` as nodes {kind, n, each, kids}, those of a repeated piece once.
   * @param {Element} e
   * @param {boolean} each whether `e` is in a repeated piece
   * @param {boolean} again whether `e` repeats a piece whose actions are already listed
   * @returns {Object[]}
   */
  const walk = (e, each, again) => {
    const groups = new Map();
    for (const c of e.children) {
      const key = kindOf(c) ? c : c.matches("tr, li, [role=row], [role=listitem], [role=option]") ? c.tagName
        : c.getAttribute("class") && !c.querySelector(FIELD) ? `${c.tagName}.${c.getAttribute("class")}` : c;
      groups.set(key, [...(groups.get(key) || []), c]);
    }
    const out = [];
    for (const [key, list] of groups) {
      const many = typeof key === "string" && (list.length > 1 || list[0].matches("li, tbody > tr, [role=listitem]"));
      const found = list.map((c, i) => node(c, each || many, again || (many && i > 0)));
      if (!many) { out.push(...found.flat()); continue; }
      const best = new Map();
      for (const nodes of found) {
        const mine = new Map();
        for (const n of nodes) mine.set(n.kind, mine.has(n.kind) ? { ...n, n: mine.get(n.kind).n + n.n } : n);
        for (const [k, n] of mine) if (!best.has(k) || best.get(k).n < n.n) best.set(k, n);
      }
      out.push(...best.values());
    }
    return out;
  };

  /**
   * Return the nodes `c` gives: itself with what it holds, or only what it holds when it is no component.
   * @param {Element} c
   * @param {boolean} each whether `c` is in a repeated piece
   * @param {boolean} again whether `c` repeats a piece whose actions are already listed
   * @returns {Object[]}
   */
  const node = (c, each, again) => {
    const kind = kindOf(c), r = box(c);
    if (!c.checkVisibility({ checkOpacity: !c.matches(FIELD), checkVisibilityCSS: true })) return [];
    if (kind && r.width > 0 && (r.left >= W || r.right <= 0)) return [];
    if (!kind) return walk(c, each, again);
    if (kind === "nav" && isPage) return [];
    if (LEAF.has(kind)) {
      const name = words(c).slice(0, 60);
      if ((kind === "button" || kind === "link") && /^[\d.,…‹›«»<>\s]+$/.test(name)) return [];
      if (!again && ["button", "link", "tab", "menuitem"].includes(kind) && !actions.some((a) => a.kind === kind && a.name === name)) {
        actions.push({ kind, name, ...(each ? { each: true } : {}) });
      }
      return [{ kind, n: 1, each, kids: [] }];
    }
    const kids = walk(c, each, again);
    const cols = kind === "table" ? Math.max(0, ...[...c.querySelectorAll("tr, [role=row]")].slice(0, 20).map((row) => row.children.length)) : 0;
    return [{ kind, n: 1, each, kids, cols }];
  };

  /**
   * Return `nodes` as indented lines, one per component, equal neighbours that hold nothing on one line with their count,
   * and add them to `parts`.
   * @param {Object[]} nodes
   * @param {string} pad indentation of the lines
   * @returns {string}
   */
  const write = (nodes, pad) => {
    const lines = [];
    let last = { key: "", n: 0 };
    for (const n of nodes) {
      const key = n.kind + (n.each ? " in each item" : ""), bare = !n.kids.length && !n.cols;
      parts[key] = (parts[key] || 0) + n.n;
      if (n.cols) parts["table columns"] = Math.max(parts["table columns"] || 0, n.cols);
      const same = bare && last.key === key;
      const count = n.n + (same ? last.n : 0);
      if (same) lines.pop();
      lines.push(`${pad}${key}${n.cols ? ` of ${n.cols} columns` : ""}${count > 1 ? ` x${count}` : ""}`);
      if (n.kids.length) lines.push(write(n.kids, pad + "  "));
      last = { key: bare ? key : "", n: count };
    }
    return lines.join("\n");
  };

  const main = document.querySelector("main, [role=main]");
  const root = !isPage ? el : main && seen(main) ? main : document.body;
  const tree = write(walk(root, false, false), "");
  return { viewport: [W, H], container, tree, actions: actions.slice(0, 60), parts };
}
