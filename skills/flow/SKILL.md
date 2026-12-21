---
name: flow
description: Use when the user wants to map, prototype or review a user flow as artboards joined by arrows — "map the import flow", "import these screens", "flow with versions", "prototype the onboarding", "anyflow". The flow folder (flow.json, one HTML file per screen, shared/ CSS) is the source: import the screens of a running app once, then edit the files and the AnyFeedback canvas follows live.
---

# Flow folder — the source of the canvas

Uses the `$RF` CLI set up in the anyfeedback skill (section 1). Every `flow-*` verb only reads and writes the folder (no server) and prints one JSON line; on failure `{"error": "..."}` and exit status 1. A flow is a folder (paths are relative to the current directory), usually `flows/<name>/`, holding `flow.json`, one HTML file per screen, `shared/` (CSS and assets) and `parts/`. Ids are lowercase letters, digits and hyphens. Tell the user to put `.flow.lock` (in the folder) in `.gitignore`.

## 1. Import the screens (the only step that needs Chrome)

```bash
$RF flow-init --flow flows/import --title "Import participants"
echo '[{"id":"list","label":"Imports","url":"http://127.0.0.1:8010/imports"},{"id":"new","label":"New import","url":"http://127.0.0.1:8010/imports/new"}]' > pages.json
$RF flow-import --flow flows/import --pages pages.json
```

- `flow-import` freezes all pages in one browser (personal data replaced, scripts removed) and prints `{imported, failed}` (each imported screen with its `warnings`, a warning shared by several pages only on the first). Each page takes `id`, `label`, `url` and optionally `width`, `height` and `steps` (`[{"click": "<text or selector>"}, {"wait": "<selector>"}, {"fill": {"selector": "<css>", "value": "<text>"}}, {"select": {"selector": "<css>", "value": "<value or label>"}}, ...]`, run in order; the older `click` and `wait` still work). Add `--before <login url>` or `--state <storageState.json>` when the app needs a session; use `127.0.0.1`, not `localhost`.
- One screen: `$RF flow-add-screen --flow flows/import --id list --label "Imports" --url <page>`. A state with no URL (open menu, dialog): add `--click "<text or selector>"`, `--wait "<selector>"`, `--fill "<selector>=<text>"` and `--select "<selector>=<value or label>"`, repeatable and run in the order given; `flow-refresh` repeats them. A screen that does not exist yet: `--file draft.html` instead of `--url`.
- Each stylesheet of the app is one file in `shared/`, shared by every screen that loads it; fonts and images are files in `shared/assets/`. The folder needs no network.
- A login only a person can do: ask them to sign in on a Chrome started with `--remote-debugging-port=9222` and set `ANYSNAP_CDP=http://127.0.0.1:9222`.

## 2. Open it

```bash
$RF open --flow flows/import --chat <your AnyFeedback chat id> --label import
$RF open-canvas --canvas <canvas from open>
```

Give the user the app, not the `url`. From here comments, questions and choices follow the anyfeedback skill (watcher, `start`, `finish`).

## 3. Edit a screen

1. Edit the screen's HTML in the folder, the part in `parts/` (see 4) or the CSS in `shared/` (one edit restyles every screen that uses it).
2. The canvas reloads the changed file by itself in about 1 s (the stylesheet's name in `shared/` is a hash: list the folder; to check a change, fetch `<server>/f/<canvas>/screens/<id>.html`). Do not run `publish` and do not freeze again.
3. Reply on the comment with `finish` and no `--publish`.

A comment on an arrow says `edge=<from>→<to>`: change that arrow in flow.json or the screens it joins.

## 4. Edit a part

A piece shared by several screens (header, menu, modal) lives once in `parts/<name>.html`. A screen places it with a marker; the server swaps the marker for the file's content, with no element around it, so pins on it keep their place:

```html
<af-part src="parts/header.html">
  <af-set from="&lt;h1&gt;Imports" to="&lt;h1&gt;New import"></af-set>
</af-part>
```

1. Before editing a screen, search `parts/` for the text you are changing. When it is there, edit the part: every screen that uses it changes on the canvas in about 1 s.
2. `<af-set>` swaps, for this screen only, one text of the part for another; its `from` must appear exactly once in the part. Write `"`, `<`, `>` and `&` as `&quot;`, `&lt;`, `&gt;` and `&amp;`.
3. `flow-import` and `flow-refresh` end by moving every `<header>`, `<nav>`, `<aside>`, `<footer>` and `<dialog>` that two or more screens share into `parts/` (the active menu item becomes an `<af-set>`); `extracted` in their output lists the parts. `$RF flow-extract-parts --flow flows/import` does it alone and prints `{parts, screens, skipped}`. It never overwrites a part: after a part was edited by hand, a refresh writes a new one (`header-2.html`) and names it. A screen in `skipped` keeps its blocks. Before the parts, they move each base64 image or font of 2 KB or more that two or more screens repeat inline (`data:`) into one file `shared/assets/<sha>.<ext>`, linked by a relative path (`images` in the output; `flow-add-screen` does it too); `$RF flow-extract-images --flow flows/import --dry-run` lists what it would move, and without `--dry-run` it moves it. A flow made before parts existed: `$RF flow-check` warns `repeated` for each header, menu, footer or modal several screens repeat without a part; `$RF flow-migrate --flow <dir> --dry-run` (repeat `--flow`, or `--linked` for every flow folder a canvas of this machine shows) lists per folder the images and parts it would move, and without `--dry-run` it copies each folder whole to `--backup` (default `<home>/backups/migrate-<time>`) with its `report.json` before moving them; every screen keeps its bytes through the parts step (`same_after_parts`).
4. A part never holds `<af-part>`. A missing part, a path outside `parts/` or a bad `from` shows a red banner on the screen and makes `flow-check` fail, naming the screen and the part.

## 5. Edges, decisions and versions

```bash
$RF flow-add-edge --flow flows/import --from list --to new --label "Clicked New import" --logic "managers only" --selector "a[href$='/new']"
$RF flow-add-decision --flow flows/import --id valid --label "File valid?" --from new
$RF flow-add-variant --flow flows/import --screen new --id new-upload --label "Upload first" --file drafts/new-upload.html
```

`--selector` is the element the arrow leaves from; `--logic` is the condition, shown on hover. Add a decision only where the flow really branches, then one `flow-add-edge` per branch from it. People choose a variant on the canvas (it writes `chosen` into flow.json).

## 6. Back end (optional)

`flow-add-node --id api --kind server --title "imports-api" [--row k=v] [--code ...] [--join all|any]`, `flow-add-step --title ... --text ...` (prints `number`), `flow-add-wire --from req --to api --label HTTPS --step 1`. Kinds: request, server, service, queue, worker, db, external. The canvas gets a Wireframes | Back-end switch.

## 7. Refresh and share

- `$RF flow-refresh --flow flows/import [--id <screen>]` freezes the imported screens again from their URLs and **overwrites every edit made to them**. Run it only when the user asks, never on your own.
- `$RF changes --flow flows/import --screen <screen>` lists what was edited since the screen was frozen from its URL: texts, classes, styles, elements added or removed, stylesheet rules. The frozen pages are in `base/`; never edit them.
- `$RF flow-check --flow flows/import` validates the folder. It must print no `warnings` (each is `network: <file>: <url>`, a `localhost` or app URL left) before exporting.
- `$RF export --file <file id> --out flow.anyc` writes a `.anyc` with the whole folder; it opens elsewhere with no app and no network.

## Rules

- Run `flow-check` after editing flow.json by hand.
- Never start the app's servers or change its code to draw a screen: import what runs, or write HTML.
- Never commit the flow folder unless the user asks.
