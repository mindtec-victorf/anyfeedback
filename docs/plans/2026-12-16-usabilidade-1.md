# Usability package 1 (anf-usabilidade-1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix what a person reviewing on the canvas trips over today: phones opening artboards at desktop width, comments that have no pin until their artboard loads, and no way to open a canvas on one artboard; and close card 83 with a test.

**Architecture:** Everything lives in the canvas page (`skills/anyfeedback/assets/canvas.html`, one inline script) and its Playwright e2e file. Only Task 3b touches the two CLIs (Rust and Python), which mirror each other. No server, store or bridge change.

**Tech Stack:** Vanilla JS in `canvas.html`, pytest + Playwright for Python (Chromium), Rust CLI (`src/cli.rs`), Python CLI (`skills/anyfeedback/scripts/anyfeedback.py`).

**Spec:** devboard board `anyfeedback`, parent card `anf-usabilidade-1`, subtasks `82`, `54`, `anf-abrir-canvas-focado`, `83`. There is no spec file; the findings below are the spec.

## Findings that shaped the package (measured on `main` at e03d97f, 2026-12-16)

| Card | Finding | Result |
|---|---|---|
| 56 size chip per artboard | Already on `main`: `test_size_chip_on_a_label_resizes_only_that_artboard_and_the_toolbar_resizes_all` passes. | Out of the package. |
| 49 panel of unseen replies | Already on `main`: `unseen()`, `markSeen()`, tab "Replies"; `test_panel_lists_agent_replies_not_seen_yet_and_opens_the_comment` and `test_opening_a_reply_when_zoomed_out_…` pass. | Out of the package. |
| 82 device button | The button rule ("on" when every artboard has that width) is not the bug. Merge 05091c8 dropped the line `if (!prev && TOUCH && innerWidth < 600) widthAll(390);` from `refresh()`. On a 390 px phone the artboard now opens at 1100 px, no `[data-dev]` is on, and a tap zooms to scale 0.33, below `LIVE_MIN` 0.4, so the page unloads within 300 ms. | Task 1. |
| 83 cache churn | Not reproduced: 0 iframes added or removed across 11 re-renders (8 status posts, 3 comments) at zoom 0.7, 0.38, 0.21 and 1.72 with 6 artboards. `test_phone_tap_zooms…`, which the card calls flaky, fails because of the bug of card 82: it passes only when it reads the button before the page unloads. | Task 4: a guard test, code only if the test fails. |
| 54 pins when zoomed out (final) | Its own note admits the limit, and it reproduces: 6 artboards with one comment each show 3 pins, because `drawPins` skips a comment with no position and only the 3 loaded pages (`LAZY_KEEP`) report positions. | Task 2, in place of card 49. |
| anf-abrir-canvas-focado (todo) | `open-canvas` takes only `--canvas`; the page reads only `?comment=` and `?compare=`. | Task 3, in place of card 56. It is a small feature, not a bug: no other open bug of the canvas was left in `todo` or `final`. |

## Global Constraints

- Do not touch cards or code of 64 (memory), 84, 85, 87 (AnySnap), 78, 79, 80 (parent 81, another session).
- Code, comments and test names in English, as in the files. Every new or changed function keeps the JSDoc block style of `canvas.html`.
- UI strings live in the `L` tables of `canvas.html` in EN and PT-BR; add both when adding one.
- Run e2e with the Python engine (no `ANYFEEDBACK_BIN`), which serves `canvas.html` from disk:
  `uv run --no-project --with pytest --with playwright==1.61.0 python -m pytest skills/anyfeedback/tests/test_canvas_e2e.py -q -p no:cacheprovider -k "<expr>"`
  (`playwright==1.61.0` matches the Chromium 1228 installed on this machine; in CI plain `python -m pytest` works.)
- Baseline on `main` for the whole file (6 min 54 s): 82 passed, 7 skipped, 4 failed. The 4 failures are not ours and must not be "fixed" here: `test_send_feedback_is_immediate_then_received` (fails 3 of 3 alone), and three that need a Chrome for `/api/shot`: `test_zoom_in_the_app_shows_the_captured_still_of_each_screen`, `test_compare_opens_from_the_agent_link_…`, `test_home_lists_files_searches_and_opens_a_canvas`. A task is done when its own tests pass and the whole file shows no failure outside these 4.
- PR #11 (`fix/wsl-porta-do-app`) is open and changes `src/cli.rs`. Task 3b starts from `main` after that PR merges, or rebases on it.
- One commit per task, message in the repo style (`fix(canvas): …`, `feat(cli): …`). Do not push.

## Models, order and parallelism

| Order | Task | Card | Model | Why this model | Files |
|---|---|---|---|---|---|
| 1 | Task 1: phones open artboards at 390 | 82 | Sonnet | One line restored, one test unskipped, one assertion added. | `canvas.html` (`refresh`), `test_canvas_e2e.py` (phone tests) |
| 2 | Task 2: every comment has a pin | 54 | Opus | State logic inside `drawPins` and `goTo`, with clustering and lazy loading around it. | `canvas.html` (`drawPins`, `goTo`, CSS), `test_canvas_e2e.py` |
| 3 | Task 3a: `?artboard=` link | anf-abrir-canvas-focado | Sonnet | One branch in `openFromLink`, formula copied from `goTo`. | `canvas.html` (`openFromLink`), `test_canvas_e2e.py` |
| 3 | Task 3b: `open-canvas --artboard` | anf-abrir-canvas-focado | Sonnet | Four files, but each edit is the same one-line change mirrored, fully specified below. | `src/cli.rs`, `scripts/anyfeedback.py`, `tests/test_cli.py`, `SKILL.md` |
| 4 | Task 4: guard test for card 83 | 83 | Sonnet (Opus only if the test fails and Step 3 runs) | Test only. | `test_canvas_e2e.py` (+ `canvas.html` only if it fails) |

- **Parallel with no shared file:** Task 3b with any other task.
- **Parallel in separate worktrees, merged in order 1 then 2:** Tasks 1 and 2. Both edit `canvas.html` and `test_canvas_e2e.py`, in regions far apart (`refresh` near line 3682 and the phone tests near 1180, against `drawPins` near 2147, `goTo` near 2946 and a new test after line 1642).
- **Not parallel:** Task 3a edits `openFromLink`, eight lines above the line Task 1 restores: run it after Task 1 merges. Task 4 runs last, on the merged tree, because its test must hold with Tasks 1 to 3 in.
- Suggested waves: wave 1 = Tasks 1, 2, 3b; wave 2 = Task 3a; wave 3 = Task 4 and the whole-file run.

## Review Focus

1. A phone where the person already chose another width in this visit: a later `refresh()` must not force 390 again (the restored line runs only on the first state, `!prev`).
2. A tablet or a touch laptop (`TOUCH` true, `innerWidth` 768 or more): artboards keep their own width.
3. A comment whose artboard is hidden or archived, or a verdict comment that `askPositions` leaves out: no approximate pin appears for it.
4. Opening from the panel a comment that only has an approximate pin: the canvas must still zoom to the artboard and wait for the real pin, not centre on the approximate one.
5. `?artboard=` with an id that is not on the canvas, or together with `?comment=`: the page opens as it does today, and `comment` wins.

Tests for 1, 2 are in Task 1; 3, 4 in Task 2; 5 in Task 3a.

---

### Task 1: Phones open artboards at 390 px (card 82) — Sonnet

**Files:**
- Modify: `skills/anyfeedback/assets/canvas.html` (`refresh`, near line 3682)
- Test: `skills/anyfeedback/tests/test_canvas_e2e.py` (lines 1180 to 1245)

**Decision recorded for card 82:** the toolbar button stays "on" when every artboard shows that width. "On by viewport" has no meaning on a desktop, where the viewport matches no preset, and the current rule is what card 56 needs (a chip on one artboard turns the toolbar button off: the widths are mixed). No change to line 3480 nor to `sizeRadial`.

- [ ] **Step 1: Unskip and tighten the tests**

Remove the `@pytest.mark.skip(...)` line above `test_phone_shows_screens_at_phone_width`. In `test_phone_tap_zooms_to_the_screen_and_comment_tap_pins_the_element`, right after the `assert abs(box["width"] - (390 - 24)) < 2` line, add:

```python
    page.wait_for_timeout(600)
    assert page.locator(f'iframe[data-artboard="{a}"]').count() == 1
```

Add two tests after `test_phone_shows_screens_at_phone_width`:

```python
def test_phone_keeps_a_width_the_person_chose_after_the_canvas_updates(phone):
    page, base, c, a = phone
    page.evaluate("document.querySelector('[data-dev=\"768\"]').click()")
    api(base, "POST", f"/api/canvas/{c}/status", {"text": "Editing", "artboards": [a]})
    page.wait_for_timeout(600)
    assert page.locator(f'.ab[data-id="{a}"] .frame').evaluate("n => n.style.width") == "768px"


def test_touch_screen_wider_than_a_phone_keeps_the_artboard_width(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "T", "chat_id": "chat-x", "chat_label": "p"})["id"]
    a = api(base, "POST", f"/api/canvas/{c}/artboards", {"label": "A", "html": PAGE_A})["id"]
    ctx = browser.new_context(viewport={"width": 820, "height": 1180}, has_touch=True, is_mobile=True)
    page = ctx.new_page()
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{a}"] .frame').wait_for()
    page.wait_for_timeout(600)
    assert page.locator(f'.ab[data-id="{a}"] .frame').evaluate("n => n.style.width") == "1100px"
    ctx.close()
```

- [ ] **Step 2: Run and see the phone tests fail**

Run with `-k "phone_shows_screens or phone_tap_zooms or phone_keeps_a_width or touch_screen_wider"`.
Expected: `phone_shows_screens` FAILS (`[data-dev="390"]` has no class `on`), `phone_tap_zooms` FAILS on the new assertion (count 0); the other two pass.

- [ ] **Step 3: Restore the line in `refresh()`**

In `refresh`, right after the line `prev = S; S = data; if (undoable) undoable.mask(S); diffLog(); render();` add:

```js
        if (!prev && TOUCH && innerWidth < 600) widthAll(390);
```

Add to the JSDoc of `widthAll` one sentence: a phone (touch screen narrower than 600 px) starts with every artboard at 390.

- [ ] **Step 4: Run the phone tests**

Run with `-k "phone or touch_screen_wider"`. Expected: all pass, 5 runs in a row for `phone_tap_zooms` (`for i in 1 2 3 4 5; do …; done`).

- [ ] **Step 5: Commit**

```bash
git add skills/anyfeedback/assets/canvas.html skills/anyfeedback/tests/test_canvas_e2e.py
git commit -m "fix(canvas): a phone opens the artboards at 390 again"
```

---

### Task 2: Every comment on an artboard has a pin, loaded or not (card 54) — Opus

**Files:**
- Modify: `skills/anyfeedback/assets/canvas.html` (`drawPins` near line 2147, `goTo` near 2946, the `.pin` CSS)
- Test: `skills/anyfeedback/tests/test_canvas_e2e.py` (new test after `test_pins_close_together_group_when_zoomed_out_and_n_jumps_to_what_waits_for_me`)

**Interfaces:**
- Produces: CSS class `approx` on a `.pin` whose position is not known yet. Nothing else depends on it.

**Behavior:**
- In `drawPins`, a comment with a frame (`frames.get(c.artboard_id)`) and no entry in `pos` no longer hits `continue`. It gets a pin with class `approx` at `left: 12 + 28 * i` px, `top: 12px` of the frame, where `i` counts the comments of that artboard without a position, in `number` order. Only comments that `askPositions` would ask for (same filter: not a verdict other than `rejected`).
- When the real position arrives, the same pin element moves there and loses `approx` (the function rebuilds `className`, so do not append `approx` when `p` came from `pos`).
- An `approx` pin draws no area box and is never `lost`.
- CSS: `.pin.approx` has a dashed outline, the only visual difference.
- In `goTo`, `pinOf()` treats an `approx` pin as no pin, in both places it is used: the zoom-and-load branch still runs, and `land` keeps waiting (up to its 3 s) while the pin is `approx`.
- `shortcut:` positions are not kept between visits; if people ask for the real spot before the page loads, store the last position per comment.

- [ ] **Step 1: Write the failing test**

```python
def test_a_comment_on_an_artboard_not_loaded_yet_still_has_a_pin_and_opens_from_the_panel(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Six", "chat_id": "chat-x", "chat_label": "p"})["id"]
    arts = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"A{i}", "html": f'<p data-testid="t">page {i}</p>'})["id"] for i in range(6)]
    ids = [api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": a, "anchor": {"selector": '[data-testid="t"]'}, "text": f"note {i}", "author": "V"})["id"] for i, a in enumerate(arts)]
    api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": arts[5], "anchor": {"kind": "verdict", "verdict": "approved"}, "text": "ok", "author": "V"})
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("iframe[data-artboard]")).to_have_count(3, timeout=8000)
    expect(page.locator(".pin:not(.canvas-pin)")).to_have_count(6)
    expect(page.locator(".pin.approx")).to_have_count(3)
    expect(page.locator(f'.ab[data-id="{arts[5]}"] .pin')).to_have_count(1)
    page.locator("#t-q").click()
    page.locator('.bp-tabs button[data-tab="queue"]').click()
    page.locator(".bp-q", has_text="note 5").locator(".bp-go").click()
    expect(page.locator(".thread")).to_have_attribute("data-id", str(ids[5]), timeout=6000)
    expect(page.locator(f'.pin[data-id="{ids[5]}"]')).not_to_have_class(re.compile("approx"))
    box = page.locator(f'.pin[data-id="{ids[5]}"]').bounding_box()
    assert abs(box["x"] + box["width"] / 2 - 800) < 220
    page.close()
```

If the body of the verdict comment is refused by the API, read `test_canvas_e2e.py` for how the verdict tests create one and use that call; the assertion stays (one pin on `arts[5]`).

- [ ] **Step 2: Run it and see it fail**

Run with `-k "not_loaded_yet_still_has_a_pin"`. Expected: FAIL, 3 pins instead of 6.

- [ ] **Step 3: Implement the behavior above in `drawPins`, `goTo` and the CSS**

- [ ] **Step 4: Run the new test and the neighbours**

Run with `-k "not_loaded_yet_still_has_a_pin or group_when_zoomed_out or zoomed_out_brings or not_seen_yet or comment_flow or pages_far"`. Expected: all pass.

- [ ] **Step 5: Look at it in headless Chromium**

With the same 6-artboard canvas, take one screenshot at open and one after `Control+Minus` four times (`page.screenshot(path=…)` into the scratchpad). Check by eye: three dashed pins sit in a row at the top left of their artboards, and no pin floats outside a frame.

- [ ] **Step 6: Commit**

```bash
git add skills/anyfeedback/assets/canvas.html skills/anyfeedback/tests/test_canvas_e2e.py
git commit -m "fix(canvas): a comment on an artboard not loaded yet has a pin"
```

---

### Task 3a: `?artboard=<id>` opens the canvas on that artboard (card anf-abrir-canvas-focado) — Sonnet

Run after Task 1 is merged.

**Files:**
- Modify: `skills/anyfeedback/assets/canvas.html` (`openFromLink`, near line 3660)
- Test: `skills/anyfeedback/tests/test_canvas_e2e.py` (new test after `test_opening_a_reply_when_zoomed_out_…`)

**Interfaces:**
- Produces: URL `/c/<canvas>?artboard=<artboard id>`, consumed by Task 3b.

**Behavior:** in `openFromLink`, when there is no `comment` in the query and `artboard` names an artboard that has a box (`cv.box(id)`), call `cv.look` with the same fit `goTo` uses: `z = Math.min(1, Math.max(LIVE_MIN, Math.min(sr.width * 0.85 / b.w, sr.height * 0.85 / b.h)))`, centred on the artboard horizontally and on its top `Math.min(b.h, sr.height / z)` vertically; then `lazyCheck()`. An unknown id does nothing. Update the JSDoc of `openFromLink`.

- [ ] **Step 1: Write the failing test**

```python
def test_artboard_link_opens_the_canvas_with_that_artboard_in_the_middle(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Six", "chat_id": "chat-x", "chat_label": "p"})["id"]
    arts = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"A{i}", "html": f"<p>page {i}</p>"})["id"] for i in range(6)]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}?artboard={arts[5]}")
    page.frame_locator(f'iframe[data-artboard="{arts[5]}"]').locator("p").wait_for(timeout=8000)
    box = page.locator(f'.ab[data-id="{arts[5]}"] .frame').bounding_box()
    stage = page.locator("#stage").bounding_box()
    assert abs(box["x"] + box["width"] / 2 - (stage["x"] + stage["width"] / 2)) < 4
    cam = lambda: page.evaluate("document.getElementById('world').style.transform")
    page.goto(f"{base}/c/{c}")
    page.locator(f'.ab[data-id="{arts[0]}"] .frame').wait_for()
    _settle(page)
    plain = cam()
    page.goto(f"{base}/c/{c}?artboard=nope")
    page.locator(f'.ab[data-id="{arts[0]}"] .frame').wait_for()
    _settle(page)
    assert cam() == plain
    page.close()
```

- [ ] **Step 2: Run it and see it fail**

Run with `-k "artboard_link_opens"`. Expected: FAIL, the page of `arts[5]` never loads (it is the sixth artboard, outside the view).

- [ ] **Step 3: Implement the branch in `openFromLink`**

- [ ] **Step 4: Run** with `-k "artboard_link_opens or zoomed_out_brings or compare_opens"`. Expected: the first two pass; `compare_opens` stays as in the baseline (fails without Chrome for `/api/shot`).

- [ ] **Step 5: Commit**

```bash
git add skills/anyfeedback/assets/canvas.html skills/anyfeedback/tests/test_canvas_e2e.py
git commit -m "feat(canvas): ?artboard= opens the canvas on that artboard"
```

---

### Task 3b: `open-canvas --artboard <id>` in both CLIs (card anf-abrir-canvas-focado) — Sonnet

Parallel with every other task. Start from `main` after PR #11 merges.

**Files:**
- Modify: `src/cli.rs` (`Verb::OpenCanvas`, lines 139 and 1014)
- Modify: `skills/anyfeedback/scripts/anyfeedback.py` (parser line 372, verb line 593)
- Modify: `skills/anyfeedback/SKILL.md` (line 208, one clause: `--artboard <id>` opens it on that artboard)
- Test: `skills/anyfeedback/tests/test_cli.py` (after `test_open_canvas_hands_the_address_to_the_recorded_app`)

**Interfaces:**
- Consumes: the URL of Task 3a.
- Produces: `open-canvas --canvas <c> [--artboard <a>]` prints `{"url": ".../c/<c>?artboard=<a>", "opened": ...}`. Without `--artboard` the output is unchanged. An artboard that is not in `artboards` of `GET /api/canvas/<c>` exits with `anyfeedback: no artboard <a> on canvas <c>` (the message `compare` already uses), and opens nothing.

- [ ] **Step 1: Write the failing test**

```python
def test_open_canvas_with_an_artboard_puts_it_in_the_address_and_refuses_one_that_is_not_there(env, anyfeedback_home, tmp_path):
    c = cli(env, "create-canvas", "--title", "T", "--chat", "chat-x", "--label", "l")["id"]
    page = tmp_path / "a.html"
    page.write_text("<p>a</p>")
    a = cli(env, "publish", "--canvas", c, "--label", "A", "--file", str(page))["id"]
    out = cli(env, "open-canvas", "--canvas", c, "--artboard", a)
    assert out["url"].endswith(f"/c/{c}?artboard={a}")
    with pytest.raises(Exception, match="no artboard nope on canvas"):
        cli(env, "open-canvas", "--canvas", c, "--artboard", "nope")
```

Read how the neighbouring tests call `publish` and how they assert a refused command (the `cli` helper may return the error text instead of raising); keep the two assertions, adapt the calls.

- [ ] **Step 2: Run it and see it fail**

`uv run --no-project --with pytest --with playwright==1.61.0 python -m pytest skills/anyfeedback/tests/test_cli.py -q -p no:cacheprovider -k "open_canvas"`. Expected: the new test FAILS (unknown argument `--artboard`).

- [ ] **Step 3: Add the optional argument in both CLIs**

Rust: `OpenCanvas { #[arg(long)] canvas: String, #[arg(long)] artboard: Option<String> }`; the arm reuses the `GET /api/canvas/{canvas}` it already makes to check the id. Python mirrors it. Update the help text of the verb in both.

- [ ] **Step 4: Run** the same command, then `cargo test` and `cargo build`, then the same pytest with `ANYFEEDBACK_BIN=$PWD/target/debug/anyfeedback`. Expected: pass on both engines.

- [ ] **Step 5: Commit**

```bash
git add src/cli.rs skills/anyfeedback/scripts/anyfeedback.py skills/anyfeedback/SKILL.md skills/anyfeedback/tests/test_cli.py
git commit -m "feat(cli): open-canvas --artboard opens the canvas on that artboard"
```

---

### Task 4: A re-render reloads no artboard page (card 83) — Sonnet

Run last, on the tree with Tasks 1 to 3 merged.

**Files:**
- Test: `skills/anyfeedback/tests/test_canvas_e2e.py` (after `test_pages_far_from_the_view_or_too_small_unload_and_come_back`)
- Modify only if Step 2 fails: `skills/anyfeedback/assets/canvas.html` (`render`, line 3454)

- [ ] **Step 1: Write the test**

```python
def test_a_re_render_neither_unloads_nor_reloads_an_artboard_page(browser, base):
    c = api(base, "POST", "/api/canvas", {"title": "Six", "chat_id": "chat-x", "chat_label": "p"})["id"]
    arts = [api(base, "POST", f"/api/canvas/{c}/artboards", {"label": f"A{i}", "html": f"<p>page {i}</p>"})["id"] for i in range(6)]
    page = browser.new_page(viewport={"width": 1600, "height": 900})
    page.goto(f"{base}/c/{c}")
    expect(page.locator("iframe[data-artboard]")).to_have_count(3, timeout=8000)
    _settle(page)
    page.evaluate("""() => { window.__n = 0; const has = (n) => n.tagName === 'IFRAME' || (n.querySelector && n.querySelector('iframe'));
        new MutationObserver((ms) => { for (const m of ms) for (const n of [...m.addedNodes, ...m.removedNodes]) if (has(n)) __n++; })
            .observe(document.getElementById('world'), { childList: true, subtree: true }); }""")
    for i in range(8):
        api(base, "POST", f"/api/canvas/{c}/status", {"text": f"step {i}", "artboards": [arts[i % 6]]})
        page.wait_for_timeout(200)
    for i in range(3):
        api(base, "POST", f"/api/canvas/{c}/comments", {"artboard_id": None, "text": f"c{i}", "author": "V", "anchor": {"kind": "canvas", "x": 50 * i, "y": -80}})
        page.wait_for_timeout(200)
    page.wait_for_timeout(1200)
    assert page.evaluate("__n") == 0
    page.close()
```

- [ ] **Step 2: Run it**, 5 times in a row, with `-k "re_render_neither_unloads"`. Expected: PASS 5 of 5 (it passed on `main` in the measurement that opened this plan). Then go to Step 4.

- [ ] **Step 3 (only if Step 2 fails; hand to Opus):** in `render`, replace the unconditional `keepCache = { key: "", ids: new Set() };` by a reset that happens only when the layout changed: keep a module variable `layoutSig`, computed right after `cv.set` as `S.artboards.map((a) => { const b = cv.box(a.id); return b ? `${a.id}:${b.x},${b.y},${b.w},${b.h}` : a.id; }).join("|")`, and reset `keepCache` when it differs from the last one. Update the JSDoc of `nearView`. The test of commit 2da5b36 that this line fixed (an artboard laid out after the cache was built still loads) is `test_pages_far_from_the_view_or_too_small_unload_and_come_back`: it must stay green.

- [ ] **Step 4: Run the whole file once.** Expected: no failure outside the 4 of the baseline.

- [ ] **Step 5: Commit and close the card with the evidence**

```bash
git add skills/anyfeedback/tests/test_canvas_e2e.py
git commit -m "test(canvas): a re-render reloads no artboard page"
```

Note on card 83: the count measured, and that the two tests still flaky under a parallel 14-minute run (`comment_on_an_edge…` in `test_flow.py`, `test_rename_a_screen…`) are a test-reliability matter, outside this package.
