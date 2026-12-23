# flow.json: arrows, decisions and the back end

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

The flow skill has the verbs (`flow-add-edge`, `flow-add-decision`, `flow-add-variant`, `flow-add-node`…). They keep `flow.json`, which you read and write with `$RF flow-file --canvas <canvas> --path flow.json`:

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

Ids match `^[a-z0-9][a-z0-9-]{0,62}$`; files are single HTML files of the flow (20 MB at most). Any artboard or variant may carry `note`, a caption of up to 200 characters shown under it (what the person does or sees there), and `x` and `y` (world px) to stay at that position; a person dragging an artboard writes them into flow.json, and a person setting an artboard's width writes its `width`. Artboards link files of the flow by relative path (`<link rel="stylesheet" href="../shared/app.css">`, images): the stylesheets of the frozen pages are in `shared/`, and editing one updates every artboard at once. The canvas numbers the artboards along the longest chain of arrows (1, 2, 3; a branch is 2a; between equal chains, the edge listed first wins), lines that path up in one row and dashes arrows that go back or skip a step. An arrow leaves the element `from_selector` of the chosen version and its label and logic show on hover. A comment on an artboard has the artboard or variant id as its artboard. If `flow.json` is invalid, the canvas keeps the last valid flow and shows the error.

Where the flow splits on a condition, declare a decision instead of several arrows with `logic`: the canvas draws a diamond with the question after its artboard, and the branches leave from it, each labelled with its answer. A decision shares the ids of the artboards, may set `from_selector` (the element the artboard leaves from) and `x`/`y`, and can lead to another decision.

```json
"decisions": [{ "id": "is-manager", "label": "Is a manager?", "from": "list", "from_selector": "a.new" }],
"edges": [
  { "id": "yes", "from": "is-manager", "to": "new", "label": "Yes" },
  { "id": "no", "from": "is-manager", "to": "denied", "label": "No" } ]
```

Several arrows leaving one artboard, or arriving at one, start and end at points of their own along its border, so each can be followed.

To explain how the back end works, add a `backend` section to the same flow.json. The canvas then shows a **Wireframes | Back-end** switch; the back-end view draws each node as a card, each wire as an arrow numbered by its step, and lists the steps on the right with a **Walk through** button that lights each step in turn:

```json
"backend": {
  "nodes": [
    { "id": "req", "kind": "request", "title": "POST /orders", "rows": [["body", "{items, card}"]] },
    { "id": "api", "kind": "server", "title": "orders-api", "code": "validate(body)
reserve(items)" },
    { "id": "db", "kind": "db", "title": "orders", "rows": [["id", "uuid"], ["status", "text"]] } ],
  "wires": [
    { "id": "w1", "from": "req", "to": "api", "step": 1, "label": "HTTPS" },
    { "id": "w2", "from": "api", "to": "db", "step": 2, "label": "INSERT" } ],
  "steps": [
    { "title": "The app sends the order", "text": "Items and card go to the API with the user's token." },
    { "title": "Save the order", "text": "One INSERT, in the same transaction as the reservation." } ] }
```

`kind` is one of request, server, service, queue, worker, db or external. `rows` are short key/value pairs, `code` a few lines shown in monospace, and step N of a wire is the N-th item of `steps`. Dragging a node writes its `x` and `y` into flow.json. A comment on a node or a wire is in [comments.md](comments.md).
