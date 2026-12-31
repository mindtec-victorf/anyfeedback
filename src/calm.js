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
