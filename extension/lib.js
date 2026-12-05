(() => {
  /**
   * Return a CSS selector that finds `el` in its document: `#id` when the id is unique, otherwise the shortest chain of
   * `tag:nth-of-type(n)` steps from the nearest ancestor with a unique id (or from `html`).
   * @param {Element} el The element to point at.
   * @returns {string} A selector matching `el` and only it.
   */
  const selector = (el) => {
    const doc = el.ownerDocument;
    const unique = (id) => id && /^[A-Za-z][\w-]*$/.test(id) && doc.querySelectorAll("#" + id).length === 1;
    const steps = [];
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
      if (unique(n.id)) { steps.unshift("#" + n.id); break; }
      const tag = n.localName;
      const same = n.parentElement ? [...n.parentElement.children].filter((c) => c.localName === tag) : [n];
      steps.unshift(same.length > 1 ? `${tag}:nth-of-type(${same.indexOf(n) + 1})` : tag);
    }
    return steps.join(" > ");
  };

  const RULES = [
    [/[\w.+-]+@[\w-]+(\.[\w-]+)+/g, "[email]"],
    [/\b\d{2}\.?\d{3}\.?\d{3}\/?\d{4}-?\d{2}\b/g, "[cnpj]"],
    [/\b\d{3}\.?\d{3}\.?\d{3}-?\d{2}\b/g, "[cpf]"],
    [/(?<![\d-])\b\d{4}(?:[ -]?\d{4}){2,3}(?:[ -]?\d{1,3})?\b/g, "[card]"],
    [/(\+?\d{1,3}[\s.-]?)?\(?\d{2}\)?[\s.-]?\d{4,5}[\s.-]?\d{4}\b/g, "[phone]"],
  ];

  /**
   * Replace personal data in `text` with placeholders: e-mail addresses, CNPJ and CPF numbers, card numbers written as
   * 4-digit groups (12 to 19 digits) and phone numbers become `[email]`, `[cnpj]`, `[cpf]`, `[card]` and `[phone]`.
   * @param {string} text Any text taken from a page.
   * @returns {string} The same text with those values replaced.
   */
  const mask = (text) => RULES.reduce((t, [re, to]) => t.replace(re, to), String(text));

  /**
   * Return the visible text of `el`, with whitespace collapsed, personal data masked and cut to `max` characters with "…".
   * @param {Element} el The commented element.
   * @param {number} [max=120] Longest text kept.
   * @returns {string} A short masked quote of the element.
   */
  const quote = (el, max = 120) => {
    const t = mask((el.innerText || el.textContent || "").replace(/\s+/g, " ").trim());
    return t.length > max ? t.slice(0, max - 1) + "…" : t;
  };

  /**
   * Build the prompt that hands a page's comments to a coding agent: the page title and address (query string and hash
   * dropped, personal data masked), then one numbered item per comment with its selector, the element's quoted text and
   * the comment itself.
   * @param {{title: string, url: string}} page The commented page.
   * @param {{selector: string, quote: string, text: string}[]} notes The comments in the order they were made.
   * @returns {string} Markdown ready to paste in a chat.
   */
  const prompt = (page, notes) => {
    const url = mask(String(page.url).split(/[?#]/)[0]);
    const lines = [`Comments on the page "${mask(page.title)}" (${url}). Make the changes asked for below.`, ""];
    notes.forEach((n, i) => {
      lines.push(`${i + 1}. \`${n.selector}\`${n.quote ? ` ("${n.quote}")` : ""}`, `   ${n.text.trim().replace(/\n+/g, "\n   ")}`);
    });
    return lines.join("\n");
  };

  /**
   * Return the storage key of a page's comments: its address without query string or hash.
   * @param {string} url The page address.
   * @returns {string} The key, `anynote:` followed by the address.
   */
  const key = (url) => "anynote:" + String(url).split(/[?#]/)[0];

  const api = { selector, mask, quote, prompt, key };
  if (typeof module === "object" && module.exports) module.exports = api;
  else globalThis.AnyNote = api;
})();
