# Noter

Figma-style pinned comments on any web page, from one script tag. MIT.

```html
<script src="noter.js" data-key="checkout"></script>
```

That mounts it with the comments kept in `localStorage` under the key (the page path when there is no `data-key`).
`data-author="Ana"` names who writes; `data-store="https://example.com/notes"` keeps them on a server instead.

## Use

- **Comment** (or the C key) enters comment mode: hovering outlines elements, a click opens a composer pinned to that
  point of that element. Ctrl+Enter sends.
- Click a pin to open its thread: the messages, a reply box and **Resolve** (or **Reopen**).
- **Show resolved** shows the resolved pins, in grey. Esc leaves comment mode or closes the thread.

A pin follows its element across scrolls, reflows and edits: the anchor is a CSS selector (rooted at the nearest `id`
or `data-testid`), the element's text and the click's proportion inside it. When the selector stops matching, the
same tag with the same text is used; when nothing matches, the pin hides until the element comes back.

## From code

```html
<script src="noter.js" data-manual></script>
<script>
  const noter = Noter.mount({ key: "checkout", author: "Ana", store: Noter.http("/api/notes") });
  await noter.ready;
  noter.threads();
</script>
```

`onChange: (threads) => …` in the options is called once the threads are loaded and after every change, and
`noter.unmount()` removes Noter and its listeners from the page (mount it again later if you like).

A store is any object with `load(key)`, returning a Promise of the threads, and `save(key, threads)`, returning a
Promise. `Noter.local()` is the localStorage one; `Noter.http(base)` GETs and PUTs `base/<key>` as JSON (a 404 on GET
means no threads yet).

A thread is:

```json
{ "id": "lx3k9a1b", "status": "open",
  "anchor": { "selector": "#pay > button:nth-of-type(1)", "text": "Pay now", "tag": "button", "rel": { "x": 0.4, "y": 0.5 } },
  "messages": [{ "author": "Ana", "text": "Make it green", "at": "2026-12-04T13:00:00.000Z" }] }
```

The UI lives in a shadow root, so the page's CSS does not reach it and it does not reach the page.
