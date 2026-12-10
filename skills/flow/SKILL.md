---
name: flow
description: Use when the user wants to map, prototype or review a user flow as artboards joined by arrows — "map the import flow", "show the artboards of this flow", "flow with versions", "prototype the onboarding", "anyflow". Builds a flow folder in the repo (flow.json, one HTML file per artboard and version, arrows with their condition) and opens it on the AnyFeedback canvas, where people comment on artboards and arrows and choose versions while the agent edits the files.
---

# AnyFlow — a user flow as artboards and arrows, kept in Git

Part of the AnyFeedback plugin: it uses its canvas, comments and AnySnap freezing. Set the CLI once per session:

```bash
AF="python3 ${CLAUDE_PLUGIN_ROOT}/skills/flow/scripts/anyflow.py"
```

Every verb prints one JSON line; on failure, `{"error": "..."}` and exit status 1. If the error says AnyFeedback is missing, tell the user to install it and stop.

## 1. Build the flow

A flow is a folder, usually `flows/<name>/` in the project repo. Ids are lowercase letters, digits and hyphens.

```bash
$AF init --flow flows/import --title "Import participants"
$AF add-screen --flow flows/import --id list --label "Imports" --url http://localhost:8010/imports --before "http://localhost:8010/test/session"
$AF add-screen --flow flows/import --id new --label "New import" --file drafts/new.html
$AF add-edge --flow flows/import --from list --to new --label "Clicked New import" --logic "managers only" --selector "a[href$='/new']"
$AF check --flow flows/import
```

- **Artboards of a running app:** `--url` freezes the page with AnySnap (personal data replaced, scripts removed). Artboards of one flow share one stylesheet in `shared/`: fix the CSS there once and every artboard follows. A state with no URL of its own (open menu, dialog): add `--click "<text or selector>"` and `--wait "<selector>"`. An artboard behind a login only a person can do (SSO, two-factor): ask them to sign in on a Chrome started with `--remote-debugging-port=9222` and set `ANYSNAP_CDP=http://127.0.0.1:9222` before `add-screen` or `refresh`; AnySnap then freezes in a tab of that session (AnySnap with `--cdp`).
- **Artboards that do not exist yet:** write one self-contained HTML file and add it with `--file`. Start from a frozen artboard of the same app and edit it, so the look matches.
- **Where the flow splits:** declare it, so the canvas draws a diamond: `$AF add-decision --flow flows/import --id valid --label "File valid?" --from new`, then one arrow per branch from the decision (`add-edge --from valid --to done --label "yes"`). Only add one when the flow really branches on a condition.
- **Arrows:** `--selector` names the element of the source artboard the arrow leaves from (the button or link the person uses); `--logic` is the condition, shown on hover.
- **Sizes:** `--width` and `--height` in px (defaults 1440 × 900).

- **After the app changes:** `$AF refresh --flow flows/import` freezes again every artboard and variant taken with `--url`, with the options it was first taken with, four at a time (`--id list` for one). An artboard that fails keeps its old file and is listed under `failed`.

## 1a. How the back end works (optional)

When the flow needs the back end explained, describe it in the same folder; the canvas gets a **Wireframes | Back-end** switch with the nodes as cards, the wires numbered by step and a step-by-step panel:

```bash
$AF add-node --flow flows/import --id req --kind request --title "POST /imports" --row "body=CSV file"
$AF add-node --flow flows/import --id api --kind server --title "imports-api" --code "parse(csv)"
$AF add-node --flow flows/import --id db --kind db --title "participants" --row "id=uuid" --row "email=text"
$AF add-step --flow flows/import --title "The app uploads the file" --text "The CSV goes to the API with the user's token."
$AF add-wire --flow flows/import --from req --to api --label HTTPS --step 1
$AF add-step --flow flows/import --title "Save the rows" --text "One INSERT per row, in one transaction."
$AF add-wire --flow flows/import --from api --to db --label INSERT --step 2
```

Kinds: request, server, service, queue, worker, db, external. When a node has more than one incoming wire, say how it waits for them: `--join all` (every one must arrive, AND) or `--join any` (one is enough, OR). `add-edge` and `add-wire` take `--color #rgb` to fix one arrow's color; the others follow the canvas palette. `add-step` prints the step's `number`; give it to the wires of that step. When a decision about the back end is yours to ask, post it on the node or wire with AnyFeedback's `ask --node`/`--wire`, with `--option` for the known answers.

## 2. Versions

To propose another version of an artboard, copy its HTML, change it and add it as a variant:

```bash
$AF add-variant --flow flows/import --screen new --id new-upload --label "Upload first" --file flows/import/drafts/new-upload.html
```

The artboard stays the chosen version. People choose on the canvas (the check on a version's label), which writes `chosen` into flow.json; to choose yourself, set `chosen` in flow.json.

## 3. Open it for comments

```bash
$AF open --flow flows/import --chat <your AnyFeedback chat id> --label import
```

Give the user the `url`. From here on, comments, questions and choices follow the AnyFeedback skill: arm its watcher, handle each comment, and edit the files in the flow folder; the canvas reloads an artboard as soon as its file changes, so finish without `--publish`. A comment on an arrow says `edge=<from>→<to>`: change that arrow in flow.json or the artboards it joins. To ask the people something about an artboard or an arrow, use AnyFeedback's `ask`.

**One file, many chats.** Each flow is a page of an AnyFeedback file, and its comments reach the chat that opened it last. To work a page from another chat, run `open` on that flow folder with that chat's id: the page moves to it, with its pending comments, and stays in its file. To add a new flow to an existing file, pass `--file <file id>` (the `file_id` that `open` printed).

## Rules

- Run `check` after editing flow.json by hand.
- Never start the app's servers or change its code to draw an artboard: freeze what runs, or write HTML.
- Never commit the flow folder unless the user asks; it is theirs to review in Git.
