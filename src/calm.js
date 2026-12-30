/**
 * Keep Chrome from a layout loop without end, which takes memory until the computer has none left, on a page whose `<svg>` with a
 * `filter` holds another `<svg>` and sits in a box that scrolls. Until the page loads, the inner ones draw past their edge, which avoids
 * it; from then on only those in that place do, so every other page is drawn as it is.
 */
(() => {
  const sheet = new CSSStyleSheet();
  sheet.replaceSync("svg svg { overflow: visible !important }");
  document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  addEventListener("load", () => {
    const rolls = (e, c) => (/auto|scroll/.test(c.overflowX) && e.scrollWidth > e.clientWidth) || (/auto|scroll/.test(c.overflowY) && e.scrollHeight > e.clientHeight);
    for (const inner of document.querySelectorAll("svg svg")) {
      let filtered = false;
      for (let e = inner.parentElement; e; e = e.parentElement) {
        const c = getComputedStyle(e);
        filtered ||= c.filter !== "none";
        if (filtered && rolls(e, c)) { inner.style.setProperty("overflow", "visible", "important"); break; }
      }
    }
    sheet.replaceSync("");
  });
})();
