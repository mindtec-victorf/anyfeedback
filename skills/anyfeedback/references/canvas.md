# The canvas: open, show, versions, notes

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

## Open and fill

An artboard gets its id from its label (`empty-state`). The import moves the header, menu, footer and modal blocks the artboards share into parts by itself; `$RF part-list --canvas <canvas>` suggests the smaller ones (a button, a card) and `part-extract` makes one a part. After that you edit: an element with `patch`, a part with `part-patch` (every artboard that shows it follows), a stylesheet with `flow-file` (work loop). The canvas updates by itself. A new capture (`publish --artboard <id>`, `flow-refresh`) replaces the page: an edited one stays in `$RF history --canvas <canvas> --artboard <id>` and `kept` in the answer names it; run it only when the person asks, or to show a released artboard as built ([release.md](release.md)).

A flow folder or a `.anyc` that already exists comes in once and is not read again: `$RF open --flow <folder> --chat <chat-id>` copies the folder into a new canvas, `$RF import --path <file>.anyc` loads the file. `$RF export --file <file id> --out <name>.anyc` takes it out.

## Briefs

Give each new file, page (canvas) and artboard its brief as you create it: the goal, the person's tastes and what matters, in about 800 characters. The design itself stays on the artboards; the brief holds only what they cannot show.

```bash
$RF brief --canvas <canvas> --whole-file --text "..."   # the file
$RF brief --canvas <canvas> --text "..."                # the page
$RF brief --canvas <canvas> --artboard <id> --text "..." # one artboard
```

Read the briefs before you start work on a file: `$RF brief --canvas <canvas> [--artboard <id>]` returns that brief with the briefs that hold it. The inbox names only the empty ones (`brief_missing`); `inbox --json` carries the texts. When a comment changes what the person wants, edit only the sentence of the brief that changed, never rewrite the rest. An older file without briefs keeps none until the person asks for them; then write them from its comments, notes and artboards.

## Show it

Open the canvas for the user with `$RF open-canvas --canvas <canvas>` (the `id` that `open` printed): it opens in the AnyFeedback desktop app (smooth zoom, artboards stay live), or in the browser only when the app is not installed (`opened` says which). Tell them to use the app, not the browser; the `url` is only the address to come back to. To review on a phone, they press the phone button on the canvas and scan the QR code with a phone on the same Wi-Fi; `$RF phone --canvas <canvas>` does the same and prints the link with its key and a text QR code. Send that link only to the person: it opens the canvas to anyone on the network who has it. The access ends by itself after 8 hours, and `$RF phone --off` closes it before. Tell them how to comment: **C** turns comment mode on, click pins an element, dragging marks an area, right-click lists the layers. **Enter** (or **Esc**) saves the comment for later, **Ctrl+Enter** sends it to you right away, **T** edits a text of an artboard in place (the change goes to you as a suggestion), **V** goes back to moving, and right-click on the canvas or an artboard sends the saved ones (all, or only that artboard). The width presets and the side grip resize an artboard to check responsiveness.

Choose your picture on the canvas once: `$RF avatar --chat <chat-id> --text "🦊"` (a letter or an emoji), or `--image logo.svg` (an svg, png, jpg, webp or gif up to 128 KB); `--clear` goes back to the initials.

A chat keeps one watch: arming a new one ends the previous watch of this chat by itself (it prints `anyfeedback: a newer watch of chat <chat-id> took over; this watch ends`) and lists every open comment again with `redelivered=1`, so no comment is lost.

A person who wants to edit in their own editor runs `$RF edit --canvas <canvas> --artboard <id>`: each save goes back to the canvas. `$RF flow-file --canvas <canvas>` without `--path` lists the files (`flow.json`, `screens/`, `variants/`, `parts/`, `shared/`); `--path` alone prints one.

## Versions and parts

1. Another version of an artboard is its variant: `$RF flow-add-variant --canvas <canvas> --screen <id> --id <id>-b --label "Version B · Cards" --file b.html` (or `--url`). The canvas shows the versions side by side and the person chooses one.
2. A piece the versions share is a part: `$RF part-extract --canvas <canvas> --artboard <id> --selector ".filters" --name filters` places it wherever the same piece repeats, with the texts that differ kept per use. `$RF part-patch --canvas <canvas> --part filters --selector <sel> --text "..."` then changes all of them at once.
3. Arrange the canvas as it reads best: `publish ... --x <px> --y <px>` places a new artboard, and `$RF move --canvas <canvas> --artboard <id> --x <px> --y <px>` moves one (world px; a 1440 px artboard is 1440 wide, and artboards sit about 80 px apart). Without a position an artboard joins the row. People drag artboards by their name; their positions are kept, so read them from the canvas before moving artboards they placed.

When the user picks a version, run `$RF mark --canvas <canvas> --artboard <chosen> --state chosen`: the other versions of that artboard step back by themselves. Marking it is not an approval, and without one the artboard cannot be delivered: ask the person to approve it on the canvas. People can also open the versions and click **Keep this one**, which approves it too. `--state archived` hides an artboard.

To show a change or let the person choose between versions, open a comparison: `$RF compare --canvas <canvas> --artboards <base>,<other>[,...] --mode <mode>`. Pick the mode that shows it best: `diff` for a small visual change (one difference at a time, zoomed in on both), `curtain` or `blink` for a before/after of the same layout, `side` for different layouts, `family` for a parent and its variants, one or two at a time (the person keeps the one that stays). The person opens the same view with Compare on an artboard.

## Parallel builds

The canvas plays a short swarm animation (about one second) by itself whenever an artboard is born or republished; you do not need to do anything for it.

When several artboards are independent (a first version of many artboards, or a full rework), build them in parallel with one subagent per artboard. Each subagent can show where it is working with `$RF cursor --canvas <canvas> --agent <name> --artboard <id> --selector "<selector>" --action select|type|click --text "<doing>"` and leaves with `--leave`.

## Resume, take over, notes

- To take over a canvas that belongs to another chat, run `$RF adopt --canvas <canvas> --chat <chat-id> --label <label>`. Its pending comments move here. The session context names the canvases of other chats of this folder with pending comments: those chats may still be at work, so tell the person and adopt only with their yes.
- Keep the file's situation current on its home card: `$RF file-status --canvas <canvas> --status doing|approved|delivered|rejected|abandoned` (the person can change it too).
- `$RF share-url --canvas <canvas>` prints the canvas URL again; `$RF open-canvas --canvas <canvas>` opens it again in the app.
- Keep what the next round must know on the canvas, not in your head: `$RF note --canvas <canvas> --text "<what and why>" [--artboard <id>]` leaves a note the person never sees (decisions, which version is the base, files that build each artboard); `--drop <n>` removes note n. When you come back to a canvas, run `$RF notes --canvas <canvas>` first.

## Write on the page

When a few words beside the artboards settle more than the chat does (what you understood, options, what comes next), write them there; the artboards stay the subject.

```
$RF write --canvas <canvas> --from page.json      # add, or change by id; all or none
$RF write --canvas <canvas> --drop n1 --drop q1   # remove, with their arrows
```

```json
[{"id": "s1", "kind": "section", "text": "Your call", "color": "amber", "x": 0, "y": 0, "w": 1500, "h": 1200},
 {"id": "t1", "kind": "text", "size": "title", "text": "Late orders are hard to find", "x": 40, "y": 150, "w": 1400},
 {"id": "l1", "kind": "list", "items": ["2 orders passed 24 h", "1 awaits payment"], "x": 40, "y": 280, "w": 1400},
 {"id": "c1", "kind": "check", "items": ["Keep the four blocks", "Remove Export"], "x": 40, "y": 500, "w": 1400},
 {"id": "q1", "kind": "question", "text": "Where does the block go?", "options": ["On the right", "On top"], "x": 40, "y": 800, "w": 1400},
 {"id": "n1", "kind": "note", "text": "Only a number", "x": 1700, "y": 1000, "w": 750},
 {"id": "a1", "kind": "arrow", "from": {"shape": "n1"}, "to": {"artboard": "<id>", "selector": ".late"}}]
```

- To change one, send its id and only the fields that change. What the person moved, edited or ticked stays when you write the same value again; another value replaces it. A shape they deleted comes back if you write it again: read the page first.
- An option may be `{"text": "On the right", "icon": "right"}`; an unknown icon is refused with the names there are.
- `write` prints what is on the page.
- Ticks arrive as a comment `kind=shape via=ticks` with the whole list; an answer arrives as a reply to the question.
- Heights are automatic, except a section's. Open the page and look: nothing may cover an artboard or its name.
