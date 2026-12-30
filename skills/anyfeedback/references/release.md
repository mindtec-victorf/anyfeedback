# Building what the person released

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

## From the release to its end

`kind=release` covers everything in `anchor.pages`: one entry per canvas, with its `canvas_id` and `artboards`, which `start` lists with their ids. All of them are approved, also the ones the person had not approved before. One line covers the whole release, even when it spans pages.

1. **Answer the pin** with `reply`. If the project or the scope is unclear, ask on it before building.
2. **Record it:** `$RF note --canvas <canvas> --text "Approved and released: <artboard ids and labels>"`, and `$RF file-status --canvas <canvas> --status approved` when it covers the whole file.
3. **Suggest the plan:** a strong model (Opus in Claude Code) writes it from the approved artboards and their briefs, with the work already split among subagents: which parts are independent and run in parallel, which wait for another, and which model each one needs. With the person's yes, plan that way and build from the plan.
4. **`start` the release** while you build: the button reads "In development" and each released artboard gets a blue border running around it. It returns the layout contracts to build from.
5. **Build each artboard** as in the next section, saying on the pin which part you are in ("Large work" in [comments.md](comments.md)). The approved artboard stays untouched until its check passes: show a part of it as a picture on the pin (`$RF shot --url <page> --out part.png`, then `reply --image part.png`).
6. **After another chat verified it, never before,** freeze the artboard from the running app over itself, so the canvas shows what was really built: `$RF publish --canvas <canvas> --artboard <id> --url <page of the running app>`. The approved artboard is what the check compares with: freeze over it too early and it counts as changed, `verify` goes on comparing with the approved version while that is kept, and in a flow, which keeps none, it stops until you publish the approved page back or the person approves the new one. Do it artboard by artboard, as each one passes.
7. **Close the release:** `$RF finish --comment <release id> --text "<what was built, and what stayed out>"`, without `--publish` or `--review`. The borders turn green; a new comment on an artboard takes its border off.

**What does not close it:** delivering every artboard, an answer, `--review`, and `state --state delivered`, which refuses a comment off any artboard. Only `finish`, `resolve` or `fail` ends a release. Before you leave the work, check:

- Every artboard shows `verified` or `divergence_accepted` in `$RF coverage --canvas <canvas>`: `finish` the release. `coverage` does not list an open release, so nothing reminds you. When the person replies on it, it comes back to your inbox: `start` it again. Once you answered it, it is not announced again until then.
- An artboard was rejected meanwhile: leave it out, name it in the summary and `finish` with the others.
- Something waits for the person: keep the release started and say on its pin what waits.
- The build was given up: `$RF fail --comment <release id> --reason "<why>"`.

## Build and prove an approved artboard

**The artboard wins over any text.** When a brief, a route or a card says something else (a page, and the artboard shows a modal), build what the artboard shows and ask the person about the difference.

1. `$RF start` on the release comment returns `release`: that rule and, per artboard, its layout **contract**: `container` (modal, panel, popover or page, with its size and place), `tree` (its components, without text) and `actions`. Each artboard comes with the `canvas` it is on. `$RF release --canvas <canvas> [--url <artboard>=<real page>]` prints it again, with the address each one is checked at.
2. When work on an artboard starts, run `$RF mark --canvas <canvas> --artboard <id> --state developing [--chat <your chat id>]`, from the chat that builds it. It returns `contract`, `briefs` and `html_url` (its HTML): what to build. `changes` lists only what differs from the page frozen from the running system (`selector` is the element now, `base_selector` where it was, `part` or `file` where it is written; on an `added` item `parent` is where to put it in the running page). Take those items to the system and leave the rest alone; `[]` means nothing to take, null that the screen has no base (`changes_error` says why).
3. When it is built, **another chat checks it**: `$RF verify --canvas <canvas> --artboard <approved> --url <page of the running app> [--chat <its chat id>]`. It compares the layouts, whatever the texts, images and records are, and lists each `differences` item with what was approved and what the page shows. Exit 0 and `"ok": true` mean it is proven. The builder may run it too: `matches` tells whether the layouts agree, but `ok` stays false. When the artboard is a state that opens by a click, pass the same `--click` and `--wait` as for `publish`; with the address the artboard was frozen from, they are repeated by themselves. `--mode pixel` compares pictures instead, for a page with the very same content. No mode adds an artboard: the person sees the page inside the approved one. Every run also freezes the page a second time with its personal data replaced and keeps that picture, so the person sees each difference on the canvas and answers it: **Fix it** arrives as a comment with `meta.check` (the address, the place and what differs), **Keep the new one** for all of them arrives as an accepted divergence. With no difference, a passing verify marks the artboard delivered by itself. When the person asks in the chat to check artboards again, run `verify` on each.
4. For each intended difference, post `$RF diverge --canvas <canvas> --artboard <artboard> --text "<item>: <reason>"`, with `<item>` as `differences` names it (`container`, `button`…). Only the person's Accept settles that item; an open or refused one keeps `ok` false.
5. Then run `$RF mark --canvas <canvas> --artboard <id> --state delivered`. It refuses until a verify by another chat passed or a divergence was accepted, and prints the verify command to run. A verify counts only for the version the person approved: when they approve another one, run it again. It also refuses while a difference of the latest check has no answer from the person, or waits for the fix they asked for, and says how many: never answer for them.
6. Before you call the whole canvas done, run `$RF coverage --canvas <canvas>`: each released artboard as `verified`, `divergence_accepted`, `outdated` (it passed against another version than the approved one: run `verify` again), `failed` or `never_checked`, and the comments still open. It exits 0 only when all are proven and none is open.

## The comment of a delivered piece of work

Work built in the real project for a comment is delivered only after `verify` passes, or after the person accepts a divergence: then `$RF state --comment <id> --state delivered`. It refuses without that proof and prints the verify command to run; until then use `--state review`. A comment off any artboard is never delivered, only reviewed. A reply from the person on a delivered or review pin sends it back to your inbox, and `finish`, `resolve` and `state` answer 409 with their words until you have read it.
