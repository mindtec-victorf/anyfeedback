# flow.json: arrows, decisions and the back end

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

The flow skill has the verbs (`flow-add-edge`, `flow-add-decision`, `flow-add-variant`). They keep `flow.json`, which you read and write with `$RF flow-file --canvas <canvas> --path flow.json`:

```json
{ "version": 1, "title": "Import participants",
  "screens": [
    { "id": "list", "label": "Imports", "file": "screens/list.html", "width": 1440, "height": 900 },
    { "id": "new", "label": "New import", "file": "screens/new.html",
      "variants": [{ "id": "new-b", "label": "Upload first", "file": "variants/new-b.html" }], "chosen": "new" } ],
  "edges": [
    { "id": "list-new", "from": "list", "to": "new", "label": "Clicked New import",
      "logic": "managers only", "from_selector": "a[href$='/new']" } ] }
```

Ids match `^[a-z0-9][a-z0-9-]{0,62}$`; files are single HTML files of the flow (20 MB at most). Any artboard or variant may carry `note`, a caption of up to 200 characters shown under it (what the person does or sees there), and `x` and `y` (world px) to stay at that position; a person dragging an artboard writes them into flow.json, and a person setting an artboard's width writes its `width`. Artboards link files of the flow by relative path (`<link rel="stylesheet" href="../shared/app.css">`, images): the stylesheets of the frozen pages are in `shared/`, and editing one updates every artboard at once. The canvas numbers the artboards along the longest chain of arrows (1, 2, 3; a branch is 2a; between equal chains, the edge listed first wins), lines that path up in one row and dashes arrows that go back or skip a step. An arrow leaves the element `from_selector` of the chosen version and follows it when the artboard is republished. A comment on an artboard has the artboard or variant id as its artboard. If `flow.json` is invalid, the canvas keeps the last valid flow and shows the error.

On a page with `paths` or a back end, clicking an arrow shows how the person goes and when: `how` (the label without it) and `logic`. With `how`, `label` is a short caption that always shows on the line; alone, it shows on hover. `back: true` dashes an arrow that returns.

`paths` are the walks a person plays with **Walk a path**: the camera stops at each artboard or node, saying how it is left. Each arrow leaves from where the one before it arrives:

```json
"edges": [
  { "id": "list-new", "from": "list", "to": "new", "how": "Clicks New order", "logic": "Always", "from_selector": "header .new" },
  { "id": "new-err", "from": "new", "to": "err", "label": "refused", "how": "Shows why", "logic": "The card was refused" },
  { "id": "err-new", "from": "err", "to": "new", "label": "try again", "how": "Clicks Try again", "back": true } ],
"paths": [
  { "id": "refused", "title": "The card is refused", "text": "Goes back with the items kept", "edges": ["list-new", "new-err", "err-new"] } ]
```

Write one path for what goes right and one for each way it fails that the person has to judge.

Where the flow splits on a condition, declare a decision instead of several arrows with `logic`: the canvas draws a diamond with the question after its artboard, and the branches leave from it, each labelled with its answer. A decision shares the ids of the artboards, may set `from_selector` (the element the artboard leaves from) and `x`/`y`, and can lead to another decision.

```json
"decisions": [{ "id": "is-manager", "label": "Is a manager?", "from": "list", "from_selector": "a.new" }],
"edges": [
  { "id": "yes", "from": "is-manager", "to": "new", "label": "Yes" },
  { "id": "no", "from": "is-manager", "to": "denied", "label": "No" } ]
```

Several arrows leaving one artboard, or arriving at one, start and end at points of their own along its border, so each can be followed.

To explain how a service or an architecture works, write a `backend` section in flow.json; `screens` may be empty (a complete file to start from is in the flow skill). The canvas draws it on the page, beside the artboards when an arrow ties them and under them otherwise: each node a card, each wire a line, and `steps` a list with **Play**, which lights each step in turn. Write it whole with `flow-file`:

```json
"backend": {
  "title": "How an order is placed",
  "nodes": [
    { "id": "gw", "kind": "server", "title": "Gateway", "line": "TLS, rate limit", "gets": "Every request", "does": "Blocks more than 20 a second", "gives": "The request, with an id", "source": "infra/gateway.toml", "x": 0, "y": 0 },
    { "id": "api", "kind": "service", "title": "Orders API", "line": "Validates and saves", "change": "changed", "x": 270, "y": 0 },
    { "id": "pay", "kind": "external", "title": "Card provider", "x": 540, "y": -60 },
    { "id": "bank", "kind": "external", "title": "Bank transfer", "x": 540, "y": 60 },
    { "id": "read", "in": "api", "kind": "request", "title": "Read the order" },
    { "id": "save", "in": "api", "kind": "db", "title": "Save it all" } ],
  "wires": [
    { "id": "w1", "from": "gw", "to": "api", "step": 1, "label": "POST" },
    { "id": "w2", "from": "api", "to": "pay", "step": 2, "label": "card", "fork": "any" },
    { "id": "w3", "from": "api", "to": "bank", "step": 2, "label": "transfer", "fork": "any" },
    { "id": "w4", "from": "read", "to": "save" } ],
  "steps": [
    { "title": "The app sends the order", "text": "Items and card, with the user's session." },
    { "title": "Take the payment", "text": "By card or by transfer, never both." } ] },
"edges": [{ "id": "e1", "from": "new", "to": "gw", "label": "HTTPS" }]
```

- `kind` gives the icon and color: request, server, service, queue, worker, db, external, and for what happens in a step done, fail or wait. `icon` changes only the icon (`shield`, `card`, `grid`, `com`…); an unknown one is refused with the names there are.
- `in` puts a node inside another, at any depth. A wire joins nodes inside the same one. Keep each level under about 12 cards and go down for the detail.
- `fork` on the wires that leave a node together: `all` when all happen (AND), `any` when only one does (OR). On the node it is the default of its wires. `join` on a node says the same of the wires that enter it.
- `gets`, `does`, `gives` and `source` are the summary a click opens, with `rows` ([key, value] pairs) and `code`. Without `line` the card shows the first row.
- `change` on a node or a wire (`added`, `changed`, `removed`) feeds **What changed**; a removed one shows only there.
- `x` and `y` count in card units: a card is 190 by 64, and 270 by 170 between cards leaves room for the lines. Without them the canvas places the cards.
- Step N of a wire is the N-th item of `steps`. An arrow of `edges` can start or end at a node of the page, and takes `fork` too.

A comment on a node or a wire is in [comments.md](comments.md).
