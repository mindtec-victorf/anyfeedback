# Artboards of a running system, and warnings

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

## Freeze a page

**After a change to the running app, republish only the artboards it touched.** To freeze several new pages, use one `flow-import` call: it freezes them in one browser, four at a time (`$RF flow-import --canvas <canvas> --pages pages.json`, where pages.json is a list of `{"id", "label", "url", "width"?, "height"?, "steps"?}`, with `steps` like `[{"click": "Edit"}, {"wait": ".modal"}, {"fill": {"selector": "#cpf", "value": "123"}}, {"select": {"selector": "#uf", "value": "ES"}}]`). It prints `{imported, failed}`. A page of a system that runs on this computer gets the link of the commit checked out in the folder you run it from in its brief.

To review artboards of an app that already runs (local, staging), freeze them instead of writing HTML by hand:

```bash
$RF publish --canvas <canvas> --label "Imports" --url http://127.0.0.1:8010/imports --width 1440 \
  --before "http://127.0.0.1:8010/test/session?profiles=1,2"
```

Every artboard keeps the size you give it with `--width` and `--height` (a new one without `--height` gets the viewport height: 900 px, or 844 below 768 px wide); a taller page does not grow the artboard, it scrolls inside it, as in a browser window (the person clicks into the artboard and scrolls it with the wheel; outside, the wheel pans the canvas). Set both to the screen the page is for.

`--url` freezes the page with [AnySnap](https://github.com/mindtec-victorf/anysnap): it renders in a headless browser so its scripts run (icons, menus, data), then becomes one self-contained file with no scripts, stylesheets, fonts and images inlined, form values kept and height measured. **The artboard and the `.anyc` carry the real data of the page**, personal data included: tell the user before sharing either. `--before` opens URLs first in the same session (a test-login route); `--state <file>` loads a saved session, such as the storageState file `anysso login <url> --json` returns. `$RF snapshot --url ... --out file.html` only writes the file, a cheap base to edit on top of. `$RF shot --url <url> --out file.png [--width 1280 --height 800]` takes a PNG picture of any page with the Chrome or Edge installed here (no download), at any width (390 lays out as a phone); add `--state <storageState file>` for a page behind a login: its cookies are loaded only for the domains it names and deleted when the picture is taken, and its localStorage is not loaded. `$RF shot --canvas <canvas> --artboard <id> --out file.png` gives the picture the canvas shows of that artboard, at its own size (a flow screen with its parts); look at it to check an artboard yourself. After changing the app, `finish --publish <artboard id>=<url>` freezes and republishes it (pass the same `--before`/`--state` to `finish`). Needs AnySnap: a global one (`npm i -g github:mindtec-victorf/anysnap`) of at least the release this version pins is used; without it, the first freeze installs that release once in the state folder (`~/.anyfeedback`) and the next ones start it with no network. `ANYFEEDBACK_ANYSNAP` overrides the command. AnySnap runs with the system CA store (`NODE_USE_SYSTEM_CA=1`), so it works on networks that inspect TLS. At most `ANYFEEDBACK_MAX_SNAPSHOTS` freezes (default 2) run at once across every command on this machine; the others wait for a free slot, so firing many `publish --url` in parallel is safe.

**A state with no URL of its own** (an open menu, a drawer tab, a dialog): add `--click "<visible text or CSS selector>"` and `--wait "<selector of the open state>"` to `publish`, `finish`, `snapshot` or `verify`. Both repeat and run in the order given (`--click A --wait B --click C` clicks C once B shows); each waits up to 60 s for a visible match, so a first route compile of a dev server is covered, and `">> nth=<n>"` at the end picks the n-th visible match, from 0. A step that fails names its selector and says how many elements matched and how many were visible. `publish --artboard <id>` with no `--url` freezes the artboard again with the address and the steps it was frozen with. The text of a `--fill` is never kept: `publish --artboard`, `flow-refresh` and `verify` ask for it again, with the same `--fill "<selector>=<text>"`. A field that is not a password shows its text in the frozen page. To type or choose in a form first, add `--fill "<selector>=<text>"` (types in the field) and `--select "<selector>=<value or label>"` (picks an option of a `<select>`); both fire `input` and `change`, join the same ordered steps, end the selector at the first `=` outside brackets (`--fill "input[name=cpf]=123"`) and take `>> nth=<n>`. A custom select (Select2) is a `--click`. AnySnap cannot press keys or drag; for those states, freeze the closest state and `patch` it.

**An animated canvas** (a WebGL or 2D animation, a particle or dither effect): freezing keeps one still frame of it. Add `--clip "<CSS selector of the canvas>"` (repeatable) to `$RF snapshot --url <page> --out page.html` and AnySnap records it as a looping video in its place; then `publish --file page.html`. Set the length with `--clip-seconds <n>` (1 to 30, default 3): one full cycle of the animation, or long enough that the jump back is not noticed. Only name canvases that move: the freeze takes that much longer.

## Warnings

**Check `warnings` in every `publish`, `finish`, `snapshot` and `flow-*` result.** An empty list means the artboard will look as frozen. Each entry starts with a code and a colon (`vh: the page uses vh; ...`) and names a problem to fix before showing the artboard. One that several pages of a call share is shown once, with `(the same on N more)`:

- **`localhost`, localhost in the URL:** use `127.0.0.1`. `localhost` can resolve to `::1` and miss a server that listens on IPv4 only, and then the styles stay out.
- **`not-inlined`, files that could not be inlined:** every artboard is frozen when it is published. Its stylesheets, scripts, images and the files its CSS points at are read once, from the page's folder (`--file`) or site (`--url`), and written into the artboard, so it never depends on a server or a folder. From the computer it takes only styles, scripts, images, fonts and media inside the project of the page: the folder with the nearest `.git` above it, or its own folder when there is none. Files left out are named here; the artboard shows without them. Make them reachable and publish again.
- **`vh`, the page uses `vh`:** an artboard on the canvas is as tall as its page, so `100vh` would grow with it. The canvas shows `vh`, `dvh`, `svh` and `lvh` as pixels of a window 900 px tall (844 px below 768 px wide). The warning comes only when that window is not as tall as the artboard, and names the `--viewport-height <px>` to give; `--keep-vh` leaves `vh` alone. In `flow.json` it is the artboard's `viewport_height` (0 leaves `vh` alone); a variant takes its screen's unless it has its own.
- **`network`, resources still on the network:** the frozen page still loads these http(s) addresses and shows without them when that server is off. `$RF flow-check --canvas <canvas>` reports each one as `network: <files>: <url>`; it must print none before `export`.
- **`arrow`, from `flow-check`:** an arrow has no `from_selector`, or its element is missing, hidden or disabled on the screen, so it leaves the edge of the artboard. Give it the button the person clicks.
- **`height-cap`, height at the 12000 px cap:** AnySnap cut the bottom of the page.
- **`origin-mismatch`, from AnySnap:** the page was opened at one local host (`127.0.0.1:3000`) and asked for resources at another on the same port (`localhost:3000`, usually the app's `APP_URL`). AnySnap fetched them from the host you opened, so the CSS is in; set the app URL to match.
- **`no-hydration`, from AnySnap:** a request under `/_next/` failed or got a 4xx or 5xx, so the Next.js page was frozen without its JavaScript. On `next dev`, add the host to `allowedDevOrigins` in `next.config`, then freeze again.

- **`cut-text: card <id>`, from `flow-file` and `flow-check`:** a back-end card cuts its title or line. Shorten it to the length named and put the rest in `gets`, `does` or `gives`.
- **`cut-text`, text a person sees cut:** at 1440 px, or at 390 px on a page that adapts to it. It is read after the publish answers, so it comes as a line of `watch` (`warning=cut-text canvas= artboard= label= :: <width>px at="<selector>" "<text>"`), or, without a watch, in the `warnings` of the next `publish` or `start` on that canvas. Each one is told once, until the text changes.

`--ignore-warning <code>` (repeatable, on any verb) leaves a code you already know about out of the output.

## An artboard that takes the place of another

Publishing over it (`--artboard <id>`) keeps its comments. When the new one is another artboard, or goes to another page, add `--replaces <id>`, or `--replaces <canvas>/<id>`: the comments move with their replies and the old one is archived. The person's approval stays with the old one.

## A folder of pages

`$RF publish --canvas <canvas> --dir <folder>` prints `{published, unchanged, conflicts, failed}`. A file is known by its folder and name; its label is its `<title>`. A change in a stylesheet, script or image it links counts. `conflicts` are files you changed whose artboard was edited on the canvas or removed: nothing is overwritten, and `why` says how to go on. A file in `failed` does not stop the others (exit 1).

An `artboards.json` in the folder says how each new artboard is born; every field is optional. For one already on the canvas it changes nothing, so what the person moved or renamed stays: use `move`, `brief` or `publish --artboard <id> --label`.

```json
{ "list.html": { "label": "Customers", "x": 0, "y": 0, "width": 1440, "height": 900, "brief": "for managers; ..." } }
```

## Size of an artboard

`--width` and `--height` set it. A new artboard without them gets 1440×900. Republishing an artboard (`--artboard`, `finish --publish`) keeps its own width, height and viewport height when you leave them out.
