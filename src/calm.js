/**
 * Keep Chrome from a layout loop without end, which takes memory until the computer has none left, on a page where an `<svg>` inside
 * another has a `filter` of its own and sits in a box that scrolls (`overflow` auto or scroll). Those, and until the page loads every
 * `<svg>` inside another, draw past their edge, which avoids it; every other page is drawn as it is. The page is looked at when it
 * loads, when the window changes size and when an element, a `class` or a `style` changes. An `<svg>` in a shadow tree, and one that
 * gets into that place by another way (another attribute, `:hover`), is left as it is.
 */
(() => {
  const sheet = new CSSStyleSheet();
  sheet.replaceSync("svg svg { overflow: visible !important }");
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  const scrolls = (e) => { const c = getComputedStyle(e); return /auto|scroll/.test(c.overflowX + c.overflowY); };
  const ease = () => {
    for (const inner of document.querySelectorAll("svg svg")) {
      if (getComputedStyle(inner).filter === "none") continue;
      let e = inner.parentElement;
      while (e && !scrolls(e)) e = e.parentElement;
      if (e && inner.style.getPropertyPriority("overflow") !== "important") inner.style.setProperty("overflow", "visible", "important");
    }
  };
  new MutationObserver(ease).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style"] });
  addEventListener("resize", ease);
  addEventListener("load", () => { ease(); sheet.replaceSync(""); });
})();
