---
name: flow
description: Use when the user wants to see how something works or moves, drawn on a canvas they can comment on. (1) Diagram of an architecture, a service or a back end, read from the code — "explain how this service processes an order", "draw the architecture", "show what happens in the back end when someone clicks Save". (2) User flow as artboards joined by arrows — "map the import flow", "import these screens", "flow with versions", "prototype the onboarding", "anyflow". Not for a question that two lines of text answer.
---

# The flow of a canvas

Uses the `$RF` CLI set up in the anyfeedback skill. Every canvas is a flow kept in the app: `flow.json`, one HTML file per screen in `screens/` and per other version in `variants/`, the shared pieces in `parts/` and the stylesheets, fonts and images in `shared/`. Each verb takes `--canvas <canvas>` and prints one JSON line; on failure `{"error","message","saved"}` and exit status 1. Ids are lowercase letters, digits and hyphens.

## Diagram of a service or an architecture

Draw it when the answer is a path through three or more parts (services, queues, databases, providers), or when the person asks to see it. Answer in the chat, with no canvas, when they ask for one fact, one value, one function or the cause of an error.

A canvas with only a diagram, and no screens, is valid. Read the code first, then write the whole `flow.json` once:

```bash
$RF open --title "How an order is placed" --chat <your AnyFeedback chat id> --label order   # prints the canvas id
cat > <temp folder>/flow.json <<'EOF'                               # outside the person's project
{ "version": 1, "title": "How an order is placed", "screens": [], "edges": [], "backend": {
  "title": "How an order is placed",
  "nodes": [
    { "id": "form", "kind": "request", "title": "Order form", "line": "Sends the order", "x": 0, "y": 0 },
    { "id": "api", "kind": "service", "title": "Orders API", "line": "Validates and saves", "gets": "Items and payment", "does": "Takes the stock and writes the order", "gives": "The order id, or 409 when out of stock", "source": "api/orders.js", "x": 270, "y": 0 },
    { "id": "db", "kind": "db", "title": "Postgres", "line": "orders, stock", "x": 540, "y": -85 },
    { "id": "queue", "kind": "queue", "title": "Orders queue", "x": 540, "y": 85 },
    { "id": "worker", "kind": "worker", "title": "Billing worker", "line": "Charges and notifies", "source": "worker/index.js", "x": 810, "y": 85 } ],
  "wires": [
    { "id": "w1", "from": "form", "to": "api", "label": "POST", "step": 1 },
    { "id": "w2", "from": "api", "to": "db", "label": "transaction", "step": 2 },
    { "id": "w3", "from": "api", "to": "queue", "label": "order id", "step": 3 },
    { "id": "w4", "from": "queue", "to": "worker", "step": 4 } ],
  "steps": [
    { "title": "The form sends the order", "text": "Items and payment, with the session." },
    { "title": "The API saves it", "text": "Stock and order in one transaction." },
    { "title": "The API queues it", "text": "The person already has an answer here." },
    { "title": "The worker charges", "text": "Then it updates the order and sends the email." } ] } }
EOF
$RF flow-file --canvas <canvas> --path flow.json --from <temp folder>/flow.json   # refuses an invalid file and says why
$RF open-canvas --canvas <canvas>   # shows it and prints its url
```

- `kind`: request, server, service, queue, worker, db, external; inside a step, done, fail, wait. `step` N is the N-th item of `steps`, which **Play** lights in turn.
- Write in the person's language, one card per part and at most 12 on a level. A card cuts a `title` over 16 characters and a `line` over 20: the rest goes in `gets`, `does` and `gives`, which a click opens, and the code behind the card in `source`.
- `flow-file` is the check: shorten each text its `warnings` name (`cut-text: card <id>: ...`) and write the file again before you show it. To look at the cards, `$RF shot --canvas <canvas> --out <file>.png`.
- On a canvas that has screens, save the file with `--out <temp folder>/flow.json`, add `backend` and write it back with `--from`.
- Cards inside a card, AND and OR, icons, placing and what changed: the anyfeedback skill, references/flow.md.
- In the chat, give the link and two or three lines with the main path, not the diagram again in text.

## 1. Import the screens (the only step that needs Chrome)

```bash
$RF open --title "Import participants" --chat <your AnyFeedback chat id> --label import   # prints the canvas id
echo '[{"id":"list","label":"Imports","url":"http://127.0.0.1:8010/imports"},{"id":"new","label":"New import","url":"http://127.0.0.1:8010/imports/new"}]' > pages.json
$RF flow-import --canvas <canvas> --pages pages.json
```

- `flow-import` freezes all pages in one browser (scripts removed; the screens and the `.anyc` carry the real data of the pages, personal data included) and prints `{imported, failed}` (each imported screen with its `warnings`, a warning shared by several pages only on the first). Each page shows on the canvas as soon as it is frozen, before the command ends; if the capture stops halfway, the pages already shown stay and the others are in `failed`: import only those again. Each page takes `id`, `label`, `url` and optionally `width`, `height` and `steps` (`[{"click": "<text or selector>"}, {"wait": "<selector>"}, {"fill": {"selector": "<css>", "value": "<text>"}}, {"select": {"selector": "<css>", "value": "<value or label>"}}, ...]`, run in order; the older `click` and `wait` still work). Add `--before <login url>` or `--state <storageState.json>` when the app needs a session; use `127.0.0.1`, not `localhost`.
- One screen: `$RF flow-add-screen --canvas <canvas> --id list --label "Imports" --url <page>`. A state with no URL (open menu, dialog): add `--click "<text or selector>"`, `--wait "<selector>"`, `--fill "<selector>=<text>"` and `--select "<selector>=<value or label>"`, repeatable and run in the order given; `flow-refresh` repeats them. The text of a `--fill` is never kept: give it again with `flow-refresh --id <screen> --fill "<selector>=<text>"`. A field that is not a password shows its text in the frozen page, as the app does. A screen that does not exist yet: `--file draft.html` instead of `--url`.
- Each stylesheet of the app is one file in `shared/`, shared by every screen that loads it; fonts and images are files in `shared/assets/`. The flow needs no network.
- A login only a person can do: ask them to sign in on a Chrome started with `--remote-debugging-port=9222` and set `ANYSNAP_CDP=http://127.0.0.1:9222`.

## 2. Show it

```bash
$RF open-canvas --canvas <canvas>
```

Run it yourself the first time you show the canvas, then leave its `url` as a link in the chat: in a browser, that page has an **Open in the app** button. From here comments, questions and choices follow the anyfeedback skill (watcher, answer the pin, `start`, `finish`): a change to a prototype shows at once, with no tests unless the person asks.

A flow folder made before (or received from someone) comes in with `$RF open --flow <folder> --chat <chat id>`: the canvas holds a copy, and the folder is not read again.

## 3. Edit a screen

1. Change one element with `$RF patch --canvas <canvas> --artboard <id> --selector <sel>` and `--html`, `--text` or `--attr`; `outline` gives the selectors. When the element is in a part, the part changes, and with it every screen that shows it.
2. Change the CSS of all screens at once: `$RF flow-file --canvas <canvas>` lists the files, `--path shared/<name>.css --out app.css` saves one and `--from app.css` writes it back. The same verb reads and writes a whole screen, a part or `flow.json`; it refuses a change that leaves the flow invalid.
3. The canvas updates by itself, with nothing to publish or freeze. Close the comment with `finish`, without `--publish`, before you take the next one.

A person who prefers their own editor runs `$RF edit --canvas <canvas> --artboard <id>`: each save goes back to the canvas.

A comment on an arrow says `edge=<from>→<to>`: change that arrow in `flow.json` (`flow-file`) or the screens it joins.

## 4. Edit a part

A piece shared by several screens (header, menu, modal, card, button) lives once in `parts/<name>.html`. A screen, or another part, places it with a marker; the server swaps the marker for the part's content, with no element around it, so pins on it keep their place:

```html
<af-part src="parts/header.html">
  <af-set from="&lt;h1&gt;Imports" to="&lt;h1&gt;New import"></af-set>
</af-part>
```

1. Work with parts by name: `$RF part-list --canvas <canvas>` lists them, with the screens that show each, and suggests smaller components the screens repeat; it changes nothing. `$RF part-get --canvas <canvas> --part header` prints one with its selectors. `$RF part-patch --canvas <canvas> --part header --selector <sel> --text "..."` changes it on every screen. `$RF part-extract --canvas <canvas> --artboard <id> --selector <sel> --name <name>` makes a suggested piece, or any element, a part. `$RF part-detach --canvas <canvas> --artboard <id> --part header` frees one screen from it.
2. `<af-set>` swaps, for this use only, one text of the part for another; its `from` must appear exactly once in the part. Write `"`, `<`, `>` and `&` as `&quot;`, `&lt;`, `&gt;` and `&amp;`.
3. `flow-import` and `flow-refresh` end by moving every `<header>`, `<nav>`, `<aside>`, `<footer>` and `<dialog>` that two or more screens share into `parts/` (the active menu item becomes an `<af-set>`); `extracted` in their output lists the parts. `$RF flow-extract-parts --canvas <canvas>` does it alone and prints `{parts, screens, skipped}`. It never overwrites a part: after a part was edited by hand, a refresh writes a new one (`header-2.html`) and names it. A screen in `skipped` keeps its blocks. Before the parts, they move each base64 image or font of 2 KB or more that two or more screens repeat inline (`data:`) into one file `shared/assets/<sha>.<ext>`, linked by a relative path (`images` in the output; `flow-add-screen` does it too); `$RF flow-extract-images --canvas <canvas> --dry-run` lists what it would move, and without `--dry-run` it moves it. `$RF flow-check` warns `repeated` for each header, menu, footer or modal several screens repeat without a part.
4. A part may hold other parts, each use with its own `<af-set>`; parts that hold each other in a circle are an error that names them. A missing part, a path outside `parts/` or a bad `from` shows a red banner on the screen and makes `flow-check` fail, naming the screen and the part.

## 5. Edges, decisions and versions

```bash
$RF flow-add-edge --canvas <canvas> --from list --to new --label "Clicked New import" --logic "managers only" --selector "a[href$='/new']"
$RF flow-add-decision --canvas <canvas> --id valid --label "File valid?" --from new --selector "button.send"
$RF flow-add-variant --canvas <canvas> --screen new --id new-upload --label "Upload first" --file drafts/new-upload.html
```

`--selector` is the element the arrow leaves from; `--selector "text=Send"` picks the button by what it says, also inside a web component; of several matches the visible one counts, so one arrow serves the phone and the desktop. `--logic` is the condition, shown on hover. Without `--id`, a short id is made from the label. Add a decision only where the flow really branches, then one `flow-add-edge` per branch from it. People choose a variant on the canvas.

## 6. Refresh and share

- `$RF flow-refresh --canvas <canvas> [--id <screen>]` freezes the imported screens again from their URLs, in place of the edited ones. The page each one had stays in `$RF history --canvas <canvas> --artboard <screen>`, as after every publish over a screen, and `kept` in the answer lists the edited ones with their edits. Run it only when the user asks, never on your own.
- `$RF changes --canvas <canvas> --screen <screen>` lists what was edited since the screen was frozen from its URL: texts, classes, styles, elements added or removed, stylesheet rules. The frozen pages are in `base/`; never edit them.
- `$RF flow-check --canvas <canvas>` validates the flow. It must print no `warnings` (`network: <files>: <url>` is a `localhost` or app URL left; `arrow: ...` an arrow that leaves no button the screen shows; `repeated: ...` a block without a part; `cut-text: ...` a card that cuts its text) before exporting.
- `$RF export --file <file id> --out flow.anyc` writes a `.anyc` with the whole flow; it opens elsewhere with no app and no network.

## Rules

- Never start the app's servers or change its code to draw a screen: import what runs, or write HTML.
