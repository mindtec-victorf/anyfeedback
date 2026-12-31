# Changelog

## 2.11.3

**After you update**

- The first time it opens, the app copies the database before changing it. It needs free space of about the size of the database, and a large
  one takes more than a minute. An older version refuses the new database and says so.
- A difference you accepted before this version, with no version recorded, has to be accepted again.
- An approval inside a `.anyc` is history: on another computer, approve the artboard there.
- Phone access is off after the update. Each access lasts 8 hours.

**What changes**

- **The database takes much less space:** artboards, their versions and the files of a flow are kept compressed, over what the artboards of a
  canvas share. What the app, an agent and a `.anyc` get back is the same HTML, byte for byte. An older database is converted in the background, and its
  file shrinks at the next opening.
- **An update is installed only when its signature matches:** the release signs `SHA256SUMS`, and the app and `install.sh` check it. An update
  that fails opens the app again and says why.
- **Only you approve:** what an agent marks, what comes in a file or in `flow.json`, and a click inside an artboard never count as your
  approval, and a delivery needs a check against the very version you approved.
- **The local network reaches only what a person does on the phone,** with a limit for each device.
- **An artboard cannot act for you:** it does not write, answer or send a comment without your gesture on the canvas, and a page takes files
  only from its own project.
- **A comment never passes for something else** in what an agent reads.
- **The plugin runs only the installed program:** the copy in Python is gone. Without the program, the skill and the hooks say how to install it.
- **MCP is lighter:** a short list of tools for the daily loop, `verbs` for the others, `run` for one or several verbs in one call, and `erase`
  for what erases something whole. A long `wait` no longer holds the other calls.
- **Agents draw diagrams of a service or an architecture** when you ask how something works: the flow skill has a complete example.
- **A check tells the agent every difference** you see, and what still waits for you.
- **With no agent connected, the canvas says so** and gives the message to send to one. Comment, approve and reject work from the keyboard.
- **Deleting for good takes everything:** attachments, pictures and records.
- **`find-secrets`** lists passwords and keys that older versions kept in the recorded steps of a page. It only reads.
- **Publishing over a screen of a flow keeps the page it had,** as a loose artboard already did, up to 20 for each screen.
- **Every new canvas is born in the one format,** with a flow.
- **A check of a flow counts its cards, wires and steps,** and names each card that cuts its text.
- **The first opening says what it is doing:** the window tells that it is preparing the files, waits for the copy to end, and says what is missing when it fails.
- **An artboard over the limits of a page is refused** and the others stay as they were.
- **An answer you sent is never lost:** the agent cannot close a comment, not even as failed, while it has not read your answer.
- **An agent keeps waiting while the app restarts,** and each reply it reads has its id, so your approval in an answer can be recorded.
- There is no macOS version yet, and the installer no longer looks for one.

## 2.11.2

- **A picture of an artboard no longer takes the memory of the computer:** a page with a filtered icon inside a box that scrolls sent the
  hidden browser into a loop that took more than 200 MB each second. These pages now get their picture, drawn as before.
- **A tab that hangs is closed** when its picture fails, instead of staying open for up to two minutes, and on Windows no tab of the hidden browser
  takes more than 2 GB. The live picture of an artboard whose tab ended goes on in a new one.
- **The pictures of a check are as wide as the artboard:** a phone artboard checked against its built page showed both cut on the right.
- **The list of files opens without reading every canvas:** it asks only for what waits for you, when it opens and each time its window
  comes to the front. The first search inside the files now reads the canvases when you ask for it, several at the same time, so it
  takes longer than the next ones.
- **The loading screen shows how far it got:** the bar moves when the canvas was asked for, when the server answered, when the answer was read
  and when the artboards are in place, and says what it is doing. A light runs over it all the while, also when the page is busy, and stays
  still with reduced motion or with the effects off.
- **Changing canvas with the left menu open is lighter:** the rows of the new canvas take their place without an animation behind the loading
  screen, and arrows that leave from an element are drawn once instead of once for each.
- **Windows installs with the setup `.exe` alone:** `install.ps1` is gone, because antivirus programs block a PowerShell script that
  downloads and runs an installer. The setup no longer uses PowerShell either.

## 2.11.1

- **A closed window frees its memory:** 30 seconds after you close it, the page is let go, and the server goes on in the tray. Opening it
  again brings back the same canvas, place and size. A text you typed and did not send keeps the page loaded.
- **Less work at rest:** a canvas made of a flow is read again only when one of its files changes, waiting for comments no longer reads every
  comment, and the tray counts the questions again only after a change.
- **Where the work goes:** `GET /api/usage`, only on this computer, tells the processor time of each route and background task by hour,
  without any id, name or text.
- **The loading screen shows every time a canvas opens**, not only the first: from the left menu, Back and Forward, the home page or a link,
  the canvas you left goes at once and the screen stays until the new one is in place. A late answer of a canvas you left no longer shows
  over the one you asked for, and a canvas that cannot be read offers the way to the home page while it is asked for again.
- **What you were writing stays when you change canvas:** a comment, with its images, becomes a held draft where you were writing it, and a
  brief that could not be saved waits there, marked as not saved, until you edit it again or reload the page.

## 2.11.0

- **The agent writes on the page:** sections, texts, lists, items to tick, questions, notes and arrows that point at a part of an
  artboard, all with one command, `write`. You move, edit, comment on and delete each one; a tick or an answer reaches the agent.
  What you moved, edited or ticked stays when the agent writes the same list again.
- **An approval is of one version:** the artboard shows who approved it, when and with which words, and you can change what the approval
  covers or undo it. When the artboard changes afterwards, it says so, shows both versions and stays out of the release until you approve again.
- **Approve in words:** write "this one is good" in a comment and the agent records it with `approve`, on the version you saw.
- **Review a folder:** its pages in one list, to see, commented or approved, with what each one waits for. A click on the row opens the
  page, **Next to see** goes to the next one, and you drag the rows into the order you want.
- **What you say in the chat becomes a pin:** the agent pins your feedback on the canvas in your exact words, with `pin`, and the
  conversation says **From chat** next to your name. A quote you did not write is refused. Works in Claude Code; the message is read from
  the conversation on your computer and not copied anywhere else.
- **Back-end diagrams with levels, on the page:** a card opens its summary and goes inside with a double click; AND and OR show where lines
  part and meet, the steps play in order and **What changed** marks what came in, changed and left. The Wireframes | Back-end switch is gone.
- **Walk a path:** the camera goes from artboard to artboard along the arrows, saying what the person clicks at each stop. A click on an arrow
  shows how and when, arrows that return are dashed, and an arrow can join an artboard to a back-end node.
- **Sections:** resize from every side and corner, comment on them, and **Auto arrange** moves them with their artboards and keeps the layout
  of the page.
- **Names, bars and handles on an artboard keep one size** at any zoom, and arrows stay thin when you come close.
- An arrow leaves from its button at any zoom, and follows it when the artboard is republished.
- **For agents:** a whole folder is published at once and only what changed goes up again; a comment arrives with its element and the text it
  has now, and those waiting arrive together; `files --places` finds a text in every artboard and comment; `inbox`, `wait` and `start` print
  less, with everything under `--json`; publishing warns when text is cut.
- **Removed `release --card`:** AnyFeedback no longer runs `devboard`. `release` without a card is unchanged; to tie an artboard to an
  AnyBoard card, link one to the other.
- **The canvas no longer moves by itself** when an artboard loads.
- Opening a file before the home page loads keeps the canvas open, and moving the canvas while it loads no longer fails.

## 2.9.3

- **Updating while the app is in use:** one server runs per data folder, a newer version takes over after the requests in
  progress, the command line waits during an install, and the window says it is starting instead of closing.
- **Open in the app:** the canvas page has a button for it, and the app opens only canvas addresses.
- **The window shows the version** next to its name.
- **Compare:** shows its progress, opens in one layout, no longer misses a small change, and shows both artboards whole when
  nothing differs.
- **Flow arrows:** lighter over the screens, hop over each other where they cross, return arrows run in their own lane and the
  label stays off the content.
- **Full screen:** the bar drags and snaps to six places.
- **Canvas grid:** follows the zoom and shows the pixels from 400%.
- **An animated artboard reloads** from the clicked frame straight to the new page.
- **The Editing glow** stays with light effects.
- **Texts and sections go in the `.anyc`:** exporting a file no longer leaves them out.
- **No blank artboards when opening a large file.**
- **The artboard under the mouse opens:** it no longer stays on "opening".
- **The menu stays open** while the agent publishes.
- **A new revision waits for the camera to stop** before it comes in.
- **The wave of light effects** covers the whole artboard, not only a strip.
- **Narrow windows:** the header and the panel fit.

## 2.9.2

- **A dragged artboard stays where you drop it:** the others move to make room.
- **No blank artboards while opening:** an artboard without a picture yet waits with the import animation.
- **Compare is faster and keeps each screen at its width:** it finds the differences sooner, never waits again for a page that
  never stops, and no longer enlarges a phone screen.
- **Shortcuts after typing in an artboard:** the keys go back to the canvas when you leave the artboard.
- **Full screen:** it opens and closes from the artboard area.
- **No Mac files in this version:** GitHub does not build or test for Mac for now. On Apple Silicon, the 2.9.1 release has the
  `.dmg`.

## 2.9.1

- **An animated artboard rests on its final scene:** an artboard seen from afar no longer keeps a picture taken halfway through its
  entrance.
- **Shortcuts come back after typing in an artboard:** once its live page leaves the screen, C and the other keys work again without
  a click on the canvas.
- **Compare says when you approved:** the approved side shows the time next to its version.
- **The chat names the agent:** by the last name it gave, also after it leaves.
- **Full screen and "AnyFeedback stopped":** the bar and the two buttons have the approved look and sizes.

## 2.9.0

- **A new look, dark only:** the home, the canvas, its menus and its panels share one set of colors, icons and controls. The light
  theme is gone; a browser that kept it opens dark. **Effects: Light** in the settings uses less of the graphics card.
- **What you do shows at once:** a comment, a reply, a resolve, an approval, a new name or a file sent to the trash is on the screen
  before the server answers. When the server refuses a change, it is taken back and the screen says so. A text is never lost: it
  stays with "Not sent. Your text is kept." and **Try again**, and one still on its way when the page closes goes out when it opens.
- **For you:** the side panel and the home gather what waits for you: questions of the agent, finished work to accept or send back,
  and answers to read. You answer right there, five at a time, and what is older than 72 hours folds away.
- **Side panel with For you, Chat and Brief:** For you also shows what the agent is doing, with **Stop** and the comments up next,
  which you can put in another order. The brief of the artboard, the page and the file is edited in place.
- **One comment for many places:** hold Shift, click each place, on one or more artboards, and release Shift to write.
- **Release for development in three sizes:** every approved artboard, the page or the whole file, with a preview of what goes
  and why the others stay. Undo takes the whole release back.
- **Variations in a stack:** the variations of a screen sit on top of each other, one at a time; press S or run `layout --mode side`
  to spread them, and keep the one you approve.
- **Reject in one click:** rejecting an artboard no longer asks for a reason, and **Ask for a change** is an answer of its own.
- **Earlier versions:** the last 20 versions of each artboard are kept. Open them from the More menu, or go back in time on the timeline.
- **One difference at a time:** after `verify`, the canvas shows what the live page has different from the approved artboard, one
  difference at a time, zoomed in on both sides, with two answers: Fix it, which reaches the agent as a comment on the spot, and
  Keep the new one. The strip under the artboard says how many there are, and For you and the new Checks page of the file list
  them. `verify` answers as before; it now freezes the page a second time, to keep its picture.
- **A delivery waits for every answer:** an artboard, or a comment on it, is not marked delivered while a difference of its latest
  `verify` has no answer from the person or waits for a fix they asked for; the refusal says how many. With no difference, a
  passing `verify` marks the artboard delivered by itself.
- **No loose copy of the page:** `verify --mode pixel` no longer adds "<artboard> · Delivered" beside the approved artboard: the page
  is seen inside it. `delivered_artboard` is now the approved artboard and `compare_url` opens the comparison there. The copies
  already made stay.
- **Before and after:** work the agent finished shows the artboard as it was when you commented beside how it is now.
- **Stop an import, and try a page again:** **Stop** ends a running import and keeps the pages that arrived. A page that failed is
  captured again from the canvas, and one with missing images says so.
- **Duplicate:** Ctrl+D or the right-click menu copies an artboard.
- **Home:** search files and folders with Ctrl+K, and press Enter to look inside artboards, comments and briefs. Folders have a page of
  their own, Settings has the shortcuts and the language, and the first run shows the two steps to connect an agent.
- **On the phone:** the home and the canvas fit 390 px, with the comment button, the pages in a sheet and the questions one by one.
- **When AnyFeedback stops:** the page says your files are safe, **See what happened** tells when the last answer came, and **Start
  again** in the app starts it without closing the window.
- **Faster to open and to move:** a canvas opens from the pictures already kept and going between the home and a canvas no longer
  freezes the window. Publishing no longer reads the HTML of every artboard.
- **For agents:** a comment that comes with `stopped: true` was stopped by the person: leave it and take the next one. `compare` opens
  one difference at a time by default for two artboards; `--mode side` shows the whole screens.
- **A shorter skill:** the agent answers the pin first, works on one request at a time and shows large work part by part; a release
  now has a clear end. The rest is in `references/`, read only when the task needs it.

## 2.8.0

- **Imported screens hold their place:** `flow-import` shows every screen at once, in its final place and size, waiting. Each
  turns into its page when it arrives, and one that fails, or an import that stops, says so. Nothing moves afterwards, and a
  waiting screen, its border and its shadow move as one piece while you zoom.
- **Imported pages show one by one:** `flow-import` puts each page on the canvas as soon as AnySnap reports it, and its picture
  is drawn while the next pages are captured. With an AnySnap that knows `--as-ready`, a slow page no longer holds the ones
  after it. It waited for the whole batch before. When the capture stops halfway, the
  pages already shown stay and the others come back in `failed`; before, nothing was imported.
- **Only what changed is drawn again:** the revision of an artboard kept in the app comes from what it draws, not from the
  time of its files. Moving images and blocks to shared files keeps the pictures, and editing a part redraws only the
  artboards that hold it. The pictures made by older versions are drawn once more.
- **What is in view is drawn first:** a screen out of view gets its picture only while none in view is being drawn and the
  camera is still. A picture an edit already replaced is no longer drawn when its turn comes.
- **Pictures are ready sooner:** a page with nothing left to change on its own is drawn as soon as its fonts and images are ready,
  not 300 ms later. A page with a script, an animation or media of its own keeps that time.
- **Fonts and images of a flow load faster:** the server no longer reads the whole flow for each file a page asks for.
- **AnySnap starts without npm:** an installed AnySnap of at least the pinned version is recognized by its package.json, and the
  pinned one is installed once in the state folder when there is none. Before, every command that froze a page ran npx.
- **A frozen page keeps its data:** every command that freezes a page copies the data it shows, personal data included. It was
  replaced by fakes before, and some pages were refused. The artboard and the `.anyc` carry the real data.
- **`vh` in a class name:** only the lengths of CSS declarations become pixels, so a rule such as `.min-h-\[70vh\]` still
  matches its element. Selectors, `@media` conditions, strings, `url()` and comments stay as they are.
- **The fonts of an imported site show:** `.otf` and `.woff` files of a flow answer the sandboxed screens as `.woff2` and
  `.ttf` did, so the artboard is no longer drawn with a system font.
- **One kind of canvas:** the artboards of a canvas, their versions, the parts they share, the arrows and the stylesheets
  live in the app's database, with no folder on disk. `open --title` starts one; `open --flow <dir>` copies a flow folder
  into it once; every `flow-*` verb, `publish`, `finish`, `outline`, `get-node`, `patch` and `changes` take `--canvas`.
  An artboard of a flow is approved, rejected, hidden, marked delivered and deleted like any other. `flow-file` reads and
  writes one file of a flow. Canvases shown from a folder, and loose artboards, stay as they are until
  `python skills/anyfeedback/scripts/into_app.py --file <file id> --backup <dir>` converts the file they are in.
- **Parts of any size, inside one another:** `part-list` lists the parts of a canvas and suggests smaller components the
  artboards repeat, `part-get` reads one, `part-extract` makes a part of any element, `part-patch` changes it on every
  artboard and `part-detach` frees one artboard. A part may hold other parts, each use with its own `<af-set>`; parts that
  hold each other in a circle are an error naming them.
- **`vh` on an artboard of a flow:** shown with the artboard's own viewport height, kept as `viewport_height` in flow.json,
  else 844 px below 768 px wide and 900 px for the others, in the page and in the stylesheets it shares with others. Phone
  screens of flows used 900 px before. `--viewport-height` and `--keep-vh` work on any canvas, and the `.anyc` carries the height.
- **Flow folders on `\\wsl.localhost`:** a command that finds the lock folder of the last one still being deleted waits for it
  instead of failing with "Access is denied".
- **`edit`:** opens an artboard in your editor; each save goes back to the app and the canvas reloads.
- **A new capture keeps the edited page:** `flow-refresh` and `publish --artboard <id>` keep the page they replace when it
  was edited; `history` lists those pages.
- **A capture of a local system links its commit:** the artboard's brief gets the link of the commit checked out in the
  folder the capture runs from.
- **The delivery follows the artboard:** `start` on a release, `mark --state developing` and `contract` return the layout
  contract of an artboard: its container (modal, panel, popover or page) with size and place, its components without text and
  its actions, with the rule that the artboard wins over any text.
- **`verify` compares layouts by default:** a side panel does not pass for an approved modal, and other texts, images and
  records do not fail a page. An accepted divergence settles the item it names. `--mode pixel` compares pictures as before.
  A verify counts only when another chat than the builder runs it (`--chat`, by default the Claude session).
- **`coverage`:** tells which released artboards are verified, accepted, failed or never checked, and which comments are open.
- **`release --card <board>/<card id>`:** adds to an AnyBoard card one `check:` reference per released artboard.
- **`changes`, what to take back to the system:** a flow screen frozen from a URL keeps that page as its base (`base/`,
  one file per hash, travels in the `.anyc`). `changes --flow <dir> --screen <id>` prints only what differs from it, as
  JSON in a fixed order: texts, classes, styles, attributes, elements added or removed and stylesheet rules, each with
  its selector and the part or stylesheet it is in. `mark --canvas <canvas> --artboard <screen> --state developing`
  includes the list. Screens frozen before this version have no base until they are frozen again.
- **Briefs with links:** the file, the page and each artboard (a flow screen included) keep a brief text and links to code,
  cards or commits, edited in the **Brief** panel of the canvas or with `brief --link/--unlink`. They travel in the
  `.anyc`, and `flow-refresh` links each screen it freezes to the commit of its repository.
- **`outline`, `get-node` and `patch`:** the agent edits one element instead of reading the whole artboard. `outline`
  lists the blocks of an artboard (a flow screen with its parts placed) with the selectors pins record, in 2 KB at most
  (`--selector` opens one block, `--budget` sets the size); `get-node` prints the HTML of one element (`--styles` adds
  its computed style from Chrome); `patch` replaces one element (`--html`, `--html-file`), its text (`--text`) or one
  attribute (`--attr`), keeps every other byte, and the canvas updates: a published artboard gets a new revision, a
  flow screen or the part holding the element is written. Built on lol_html 2; the same tools come through `mcp`.
- **Pins at any level:** a click pins the element under the cursor, a container included, and a click on the page
  background pins the whole artboard (`anchor.board`, `target=board` on the watcher line, the pin in its top-left
  corner). The right-click list shows the whole artboard and the containers above and the children under the cursor
  below; hovering one outlines it on the artboard, choosing one pins it. Every pin carries `anchor.trail`, the selectors
  of its nearest containers. The text tool still edits only an element with text.
- **Edits on the canvas survive a live update:** a canvas state read before an edit was saved no longer undoes a new
  width, name, position or section, nor closes the editor of a text just added, and an update that arrives while a
  screen is being renamed keeps the typed name.

## 2.7.2

- **Lighter snapshot browser:** pins AnySnap v1.9.1, whose Chrome runs without a GPU process and without zygotes: about
  100 MB less per browser; a 20-publish stress peaks at 1.43 GiB with one freeze slot (2.15 GiB with two).
- **bench_snap.py:** runs on a binary without `flow-import` (the flow path is skipped with a warning), discards a
  warm-up import and takes medians, and stops at once when the server serves no canvas page.

## 2.7.1

- **https assets are inlined when publishing with a base:** the server fetches https stylesheets, fonts and images
  with TLS and the operating system's certificate store, so an `html` + `base` publish behind an antivirus or proxy
  that inspects TLS embeds them instead of warning `not-inlined`.

## 2.7.0

- **`shot` as the canvas shows it:** `shot --canvas <id> --artboard <id>` writes the picture the canvas shows of that
  artboard, at its own width and height; a flow screen comes with its parts. `shot --url` keeps any width, 390 included
  (it drew at 500 px and cut before). `shot --url --state <storageState file>` loads the file's cookies, each only for
  its own domain, in a browser context used for that picture alone and disposed of afterwards, also when the picture
  fails; cookies are never printed, and the file's localStorage is not loaded.

- **Warnings with a code:** each warning starts with its code and a colon: `localhost`, `vh`, `network`, `height-cap`,
  `not-inlined`, and from AnySnap `origin-mismatch` (resources asked at another local host on the same port) and
  `no-hydration` (a `/_next/` request failed). `flow-add-screen`, `flow-add-variant`, `flow-import` and `flow-refresh`
  return the warnings of each page they freeze, as `snapshot` does, and `flow-check` gives `network: <file>: <url>`.
- **`--ignore-warning <code>`:** a global option, repeatable, that leaves that code out of every `warnings` list.
- **A warning once per round:** `flow-import`, `flow-refresh` and `publish-many` show a warning on the first page that
  has it and not again on the next pages. Needs AnySnap 1.9.0, now the pinned version.

- **Fill and select steps:** `--fill "<selector>=<text>"` and `--select "<selector>=<value or label>"` join `--click` and
  `--wait` in `snapshot`, `publish`, `finish`, `verify`, `flow-add-screen` and `flow-add-variant`, run in the order of the
  command line, and `steps` takes `{"fill": {"selector", "value"}}` and `{"select": {"selector", "value"}}` in
  `flow-import` and `publish-many`. A flow `source` and an artboard's recipe keep them, so `flow-refresh` and a republish
  with `--artboard` repeat them. Needs AnySnap 1.7.0, now the pinned version.
- **Clicks and waits in order:** `--wait` repeats in `snapshot`, `publish`, `finish`, `verify`, `flow-add-screen` and
  `flow-add-variant`, and the `--click` and `--wait` steps reach AnySnap in the order of the command line. Each step
  waits for a visible match, `">> nth=<n>"` picks the n-th one, and a step that fails says how many elements matched
  and how many were visible. Needs AnySnap 1.6.0, now the pinned version.
- **Steps per page:** `flow-import` and `publish-many` take `"steps": [{"click": ...}, {"wait": ...}]` per page. A
  flow `source` and an artboard's recipe keep `steps`, so `flow-refresh` and a republish with `--artboard` repeat
  them in order; an older `source` or recipe with `click` and `wait` still freezes again, with the clicks first.

## 2.6.0

- **Errors are JSON on stdout:** every failing command prints `{"error": ..., "message": ...}` on stdout and keeps the
  `anyfeedback: <message>` line on stderr. Exit 1 for runtime errors, 2 for usage errors; an HTTP error is
  `http_<status>`.
- **WSL calls the Windows `.exe` reliably:** the launcher converts WSL paths given to `--flow`, `--state`, `--file`,
  `--pages`, `--path`, `--out` and `--css-dir` to Windows paths, retries up to 3 times when the `.exe` fails with a
  WSL transport error (`accept4 failed`) before writing anything, and prints `wsl_transport` when it gives up.
  `watch` streams each line as it arrives.
- **Flow folders on `\\wsl.localhost`:** where the file system cannot lock a file, the `flow-*` verbs lock the folder
  with a `.flow.lock.d` directory instead (taken over after 30 s if its owner died).
- **A claimed pin stays claimed while the agent works:** `watch`, `wait` and `status --comment` keep the claim alive;
  a silent agent loses it after `ANYFEEDBACK_CLAIM_TTL` seconds (900 by default). A new `watch` marks pins it already
  delivered with `redelivered=1`.
- **AnySnap v1.5.1:** Google Fonts and other https assets are inlined behind an antivirus or proxy that inspects TLS.

## 2.5.0

- **Import finds the shared parts:** `flow-extract-parts --flow <dir>` moves the blocks the screens repeat (header,
  navigation, footer) to `parts/` and points every screen at them, with `<af-set>` for what differs between screens
  (the active menu item). Every screen assembles back to the same bytes. `flow-import` and `flow-refresh` run it and
  report it under `extracted`. A part edited by hand is never overwritten: a refresh writes a new part beside it. A
  screen whose tags do not balance is left as it was and listed under `skipped`.

## 2.4.0

- **Shared parts, assembled live:** a screen of a flow can place `<af-part src="parts/header.html">` (and swap one exact
  passage with `<af-set from to>`). The server assembles the screen under `/f/`, so editing a part restyles every screen
  that uses it in about a second, with no freezing again. A missing part shows an error strip on that screen only, and
  `flow-check` names the screen and the part. Parts outside `parts/`, a `parts/` that is a symbolic link and an assembled
  screen over 20 MB are refused.
- **The pinned AnySnap is used:** an `anysnap` on the PATH runs only when its `--version` is at least the pinned release;
  otherwise the pinned release runs through npx. AnySnap runs with `NODE_USE_SYSTEM_CA=1`, so it downloads and captures
  on networks that inspect TLS with their own certificate authority.

## 2.3.0

- **The screens of a flow share one base:** the `flow-*` verbs freeze with AnySnap 1.5.0, which writes each stylesheet
  once in `shared/` and each font and image once in `shared/assets/`, linked by a relative path. Ten screens weigh
  4.0 MB instead of 43.4 MB, and a second screen adds about 2 KB instead of 4.3 MB. Editing a shared stylesheet restyles
  every screen that uses it. Fonts and images the browser already received are reused, so a large font served slowly
  still lands in the folder.
- **Fonts in a flow folder load:** the server sends fonts under `/f/` with `Access-Control-Allow-Origin: *`, as it does
  for blobs, since the screens run with an opaque origin.

## 2.2.0

- **The flow folder is the source, with no Python:** the `flow-*` verbs (`flow-init`, `flow-import`, `flow-add-screen`,
  `flow-add-variant`, `flow-add-edge`, `flow-add-decision`, `flow-add-node`, `flow-add-wire`, `flow-add-step`,
  `flow-refresh`, `flow-check`) are part of the binary and of the MCP server, so the flow works on Windows from the `.exe`.
  `flow-import` freezes many pages in one AnySnap run: 10 screens import in 3.4 s instead of 78.8 s as loose artboards.
  The verbs refuse non-http addresses and never follow symbolic links.
- **The `.anyc` of a flow carries the whole folder** (format version 3): it opens on another machine without the original
  folder or the app it came from, in a new folder under `flows/`. Each file is stored once. An `.anyc` of version 1 or 2
  never binds a canvas to a local folder.
- **The skill teaches the flow folder as the default:** import once, then edit the screen HTML or the CSS in `shared/`
  and the canvas follows within a second, with no `publish` and no freezing again.

## 2.1.15

- **The server no longer falls over under load:** a busy server is waited for instead of being taken for dead, so a
  second server is never started beside it; at most 2 page freezes run at once across processes
  (`ANYFEEDBACK_MAX_SNAPSHOTS`), and a killed freeze frees its slot; `watch` keeps running and retries when the server
  goes away, without printing again the comments it already printed. Under 20 simultaneous `publish --url`, memory went
  from 13.5 GB to 2.7 GB with no failure.
- **`bench_snap.py`** measures the weight and time of freezing pages, as loose artboards and as a flow folder.

## 2.1.14

- **Update from the tray:** the tray menu has "Update AnyFeedback". On Windows it downloads the latest release's setup,
  checks it against `SHA256SUMS`, installs it silently (the `anyfeedback` command too) and reopens the app; on macOS and
  Linux it opens the release page. The item shows each step and says when the app is already up to date.

## 2.1.13

- **The Windows installer alone gives a working install:** the setup .exe now carries the `anyfeedback` command and puts it
  in `~/.anyfeedback/bin`, so the desktop app and the command are always the same version.
- **A server of another version is never reused:** `/api/health` reports the server's version, and the app and the command
  stop a recorded server of another version and start their own. An app updated over an older server no longer shows
  "not found" in place of the canvas.

## 2.1.12

- **Touchpad scroll and pinch move the canvas everywhere in the desktop app:** over the empty space between artboards the
  webview delivered no touchpad events to the page, so nothing moved there. The app now shows every page inside a
  full-window frame (the new `/app` page), where those events always arrive, as they already did over the artboards.

## 2.1.11

- **Touchpad pinch zooms only the canvas in the desktop app, for real:** the webview turns a touchpad pinch into Ctrl+wheel
  events the page cannot cancel, so the app now has the webview honour each page's viewport meta tag, which locks the
  page scale at 1; the canvas zooms from those events and the interface stays at 100%. The home page can no longer be
  pinch-zoomed either.

## 2.1.10

- **The desktop app no longer freezes when it opens a canvas:** it stops setting the webview's zoom back to 100% on
  every zoom change, which fought the zoom the webview restores for the page and blocked the window; the pages still
  cancel Ctrl+wheel and Ctrl+plus, minus and zero.

## 2.1.9

- **Touchpad pinch zooms only the canvas in the desktop app:** the app keeps the webview's own zoom control on, as the
  browser does, so the pinch reaches the canvas as Ctrl+wheel the page cancels; with that control off, the webview took
  the Ctrl+wheel for itself and the pinch scaled the whole window.

## 2.1.8

- **WSL uses only the Windows app's database:** with the Windows app installed, the CLI in WSL always goes through the
  app's server, waits up to 60 s for it to start and never starts a server of its own, so canvases no longer split
  between two databases.
- **Touchpad pinch zooms the canvas in the desktop app again:** the app turns the webview's pinch gesture back on, so the
  pinch reaches the canvas; the interface still stays at 100%.
- **An unknown canvas says so:** opening a canvas the server does not know shows "Canvas not found" with a link to the
  home page, instead of loading forever.

## 2.1.7

- **WSL no longer hangs starting the Windows app:** the CLI starts the app without waiting for cmd.exe, which from WSL
  stays open while the app runs, and then waits for the app's server.

## 2.1.6

- **Pinch over a loading artboard no longer scales the app:** every artboard cancels Ctrl+wheel from its first line,
  and the desktop app sets any pinch scale of the page back to 100%.

## 2.1.5

- **Only the canvas zooms:** in the desktop app, touchpad pinch, Ctrl+wheel and Ctrl+plus or minus never scale the
  interface; the page stays at 100% and only the canvas zooms.

## 2.1.4

- **WSL finds the Windows app on any port:** the CLI in WSL reads the port from the server.json the Windows app writes,
  so it reaches the app when the app took another port than 4780 (WSL in mirrored networking mode shares the ports
  with Windows).

## 2.1.3

- **One server and one database under WSL:** inside WSL, when the AnyFeedback desktop app is installed on Windows, the
  CLI starts that app (hidden in the tray) instead of a server of its own, so WSL and Windows always share the app's
  database. `open-canvas` run in WSL opens the canvas in the Windows app.
- **WSL uses the Windows install:** the hook and the skill run the native binary that is installed, the one of this system
  or, inside WSL, the Windows one, so a WSL agent needs only `install.ps1` on Windows.

## 2.1.2

- **The agent answers right away and delegates:** the skill has the agent reply on the pin and in the chat before it
  reads any file, give the edits to subagents (a cheaper model for small changes) and, after a release, record what was
  approved and suggest a plan by a strong model already split among subagents.
- **The status tag fits the pin header:** the blue status tag is at most 160 px wide, with an ellipsis and the full text
  on hover, so the header buttons stay inside the thread.

## 2.1.1

- **Republishing keeps a screen's decided state:** republishing a screen with new HTML no longer drops its approved,
  chosen or delivered state.
- **The server rests when no page is watching:** it scans a flow folder only while a page watches that canvas, instead
  of walking every folder every second.
- **The canvas bridge sleeps when nothing animates:** the animation-pacing loop stops waking the renderer while no
  artboard is animating.
- **An open canvas stops burning CPU in the background:** the canvas pauses its looping animations when the window loses
  focus and resumes them on return.
- **Idle pause leaves finite animations to finish:** only the looping animations pause, so entrance and feedback
  animations still play out.
- **Resolve a comment without deleting it:** a ✓ Resolved button closes a comment — it leaves the pending list, stays
  kept and can be reopened; on the canvas pin and the side-panel card.
- **Answered comments count in the amber badge.**

## 2.1.0

- **Pins keep a state:** a pin is doing, delivered with proof, or waiting for your review, and its ring says which — a blue
  ring while the agent works, solid blue when it is ready for review, amber when the agent is asking you something; the
  centre stays white in dark mode too.
- **Publish many at once:** `publish-many` freezes several pages in one browser and publishes each.
- **Freeze an artboard again:** `publish --artboard` freezes one artboard from the page it came from.
- **The phone's tools bar:** on a phone the tools bar is the only menu and pulls up into the pages and comments panels.
- **Pins follow the scroll:** a pin follows the scroll inside an artboard, and going to a pin scrolls it back into view.
- **Delivered needs proof:** an artboard marked delivered needs a passing verify or an accepted divergence; an empty brief
  is asked for before work starts.

## 2.0.0

- **License:** changed from PolyForm Shield 1.0.0 to AGPL-3.0, with a commercial license available.
- **Folders on the home page:** a side list with All files, Drafts and your folders. Create, rename and delete folders
  (deleting one sends its files back to Drafts); move a file with Move to… or by dragging its card onto a folder. New
  files start in Drafts, or in the folder an agent names with `--folder` on `create-canvas` or `open`; `folders` and `move-file` (CLI and
  MCP) list folders and move a file by folder name. Routes: `GET/POST /api/folders`, `/api/folders/{id}/rename|delete`, `/api/files/{id}/move`.
- **Zoomed-out canvases stay light:** on a canvas with more than 24 screens, a screen narrower than 240 px on screen
  shows its picture instead of the live page, and the page comes back when you zoom in.
- **Lighter on the phone:** on a touch screen this holds for any canvas, so a phone loads only the screens it can read
  and shows the others as pictures at the phone width.
- **Faster canvas pictures:** the Rust engine takes `/api/shot` pictures in a browser it keeps running (about 1 s for
  the first, then about 0.25 s); the browser closes after two idle minutes. `anyfeedback shot` still starts its own.
- **`anyflow refresh`:** screens and variants taken from a URL remember how (`source` in flow.json), and `refresh`
  freezes them again after the app changes, four at a time; a screen that fails keeps its old file.
- **Your own tools may write:** `ANYFEEDBACK_ORIGINS` lists exact origins (a browser extension of your own, for example)
  allowed to write to the API; it is empty unless set, so only pages served by AnyFeedback write.
- **Versions fold into their screen:** a screen with versions shows one at a time with `1/3` in its label; ‹ › cycle
  through them in place with a slide, and ⤢ unfolds them side by side on a shared backdrop (⤡ folds them back, remembered per canvas). The
  versions not chosen are no longer shown as archived; the check still chooses one.
- **Warns about resources left on the network:** `snapshot`, `publish --url` and `finish` say how many stylesheets, icons or images still load from an http(s) address, naming the first.
- **One file, many chats:** `anyflow open --file <id>` adds a flow page to an existing file; opening a page from another chat moves it, with its comments, to that chat.
- **Pictures with the installed browser:** `shot --url --out` takes a PNG with the Chrome or Edge already installed (`ANYFEEDBACK_CHROME` overrides). The server serves `/api/shot` the same way, cached per revision, and in a browser the canvas shows that picture on screens unloaded far from the view.
- **Fixed arrow color:** `add-edge` and `add-wire` take `--color #rgb|#rrggbb`; that arrow keeps its color whatever the palette.
- **AND/OR in the back end:** `add-node --join all|any` records whether a node waits for every incoming wire or for
  any one. The canvas draws it where the wires meet: a UML bar (AND) or empty diamond (OR) by default; right-click the
  arrows button to switch to a diamond with the word, BPMN gateways, a word on each arrow, or solid and dashed lines.
- **Arrow colors:** the same menu sets one color for every arrow (the default) or a color per arrow, and the palette
  (theme, vivid, calm, warm). Both are kept per file in this browser.
- **Screens no longer stay blank:** a screen whose first load finished could keep its loading state for good, so the
  canvas showed an empty frame; it now always shows once loaded.
- **Embed a canvas locally:** pages on `127.0.0.1` or `localhost` can show a canvas in an iframe
  (`/c/<id>`); other sites still cannot frame it, nor the files page.
- **Noter 0.1 (MIT):** `packages/noter`, pinned comments on any web page from one script tag: comment mode (C),
  threads with replies, Resolve and Reopen, pins that follow their elements, and a store in localStorage or over HTTP;
  `onChange` reports the threads after every change and `unmount()` takes Noter off the page.
  The canvas does not use it yet.
- **Release workflow:** a `v*` tag builds the CLI for Windows, Linux (x86_64, arm64) and macOS (Intel, Apple),
  the app installers (Windows setup, macOS dmg, Linux AppImage) and `SHA256SUMS`, and opens a draft release with them;
  the asset names are the ones `install.ps1` and `install.sh` download. A tag that differs from the crate version stops it.
- **MCP over HTTP:** the local server answers MCP at `http://127.0.0.1:4780/mcp`, with the same tools as
  `anyfeedback mcp`; only local addresses and pages of the canvas's own origin reach it.
- **`add-decision` in the flow skill:** declares where a flow splits (a diamond after a screen); `add-edge` takes
  decisions as ends for the branches.
- **AnyFlow joins the plugin:** the `flow` skill (flows of screens and arrows kept in Git, with the back-end view's
  `add-node`, `add-wire` and `add-step`) now ships inside AnyFeedback and uses its engine directly; no second plugin.
- **Smooth while screens update:** a new revision of a screen loads only once the camera has been still for 250 ms,
  so panning and zooming stay smooth while the agent republishes (3 screens every 0.5 s: 31 to 57 fps while panning).
- **OpenAPI:** the local server describes its API at `/api/openapi.json` (OpenAPI 3.1): files, canvases, flows,
  comments, agent status, cursors, questions and notes, with the body of every POST.
- **MCP:** `anyfeedback mcp` serves every verb of the CLI as an MCP tool over stdio (`create_canvas`, `publish`,
  `wait`, `start`, `finish`, `note`...), with the agent guide as the server's instructions, so Claude Desktop, Cursor,
  Codex or any MCP client drives the canvas without a shell. Every verb now has a description in `--help`.
- **Pages switch in place:** clicking a page in the left menu shows it without reloading the canvas; its camera and time
  window come back as last left, live updates follow it, and Back returns to the previous page. Ctrl/Cmd-click still opens
  a new tab.
- **Agent notes:** `note --canvas <id> --text ... [--artboard <id>]` leaves the agent a note on a canvas that the person
  never sees, `notes --canvas <id>` lists them and `note --drop <n>` removes one, so the next round starts from what the
  last one decided.
- **Hide the arrows:** a button next to the eye (and an item in the eye's menu on touch screens) hides the arrows of a flow;
  the choice is kept per file.
- **Pages:** the left menu and the home call the canvases of a file pages.
- **Organize the canvases of a file:** the left menu lists the canvases by title, numbers in order, until someone drags one
  to a new place; that order then holds. Right-click a canvas to rename it in place or move it to the trash with Undo; the
  home trash lists trashed canvases to restore or delete for good, and they are deleted for good after 14 days. A canvas
  takes the title of its flow. Agents get `rename-canvas`, `move-canvas --position`, `delete-canvas` and `restore-canvas`.
- **Smooth zoom in the desktop app:** each time the camera stops, and after the person clicks, types, scrolls or resizes in a
  screen, the app takes a picture of the window as drawn (the real pixels, at the resolution shown) and keeps the part of each
  screen in view as its still. While the camera zooms, the canvas shows the stills instead of redrawing the live pages at
  every step (7 heavy screens: 27 to about 135 fps on an integrated GPU); the live pages come back when it stops, and a screen
  unloaded away from the view shows its still. In a browser the live pages stay as they are.
- **Review on the phone:** the phone button on the canvas turns on access from the local network and shows a QR code; a
  phone on the same Wi-Fi opens the canvas with a secret key in the link, and nothing else on the network gets in. Turning it
  off stops it, and the next links get a new key. On a touch screen one finger drags the canvas, two fingers pinch to zoom, a
  tap zooms to a screen, and in comment mode a tap pins the element under the finger; the touch
  toolbar has four big buttons, and holding one opens a radial menu of round icons (slide to an option and lift, or lift
  first and tap one): the cursor picks Move, Comment, Area (drag to mark one) or Multiple, and a tap switches between Move
  and the last comment tool; the screen button picks a width for every screen; the eye hides all comments, shows archived
  ones or opens the timeline; the three dots switch dark mode, center the screens or arrange them. The composer and the
  conversation open as a bottom drawer that follows the finger: drag it down or flick it to close, tap the dimmed canvas
  to close it; it rises above the keyboard, and the canvas pans the tapped target above it. A phone shows the screens at phone width.
  Screens that load styles, fonts or images from a site running on the computer (`http://localhost:8000/...`) look the
  same on the phone: the network link forwards those files from that site, read-only.
- **Canvases open in the app:** `open-canvas --canvas <id>` opens a canvas for the person in the AnyFeedback desktop app, and a running app goes there and comes forward; without the app it falls back to the browser. The skill now tells agents to open canvases this way.
- **Shortcuts you choose:** C turns comment mode on and V goes back to moving, outside text fields; right-click the comment
  or move button in the toolbar and press another key, with any modifiers, to change it. The choice is kept in the browser.
- **Lighter live status:** the white breath of a screen being worked on is painted inside the dither frames, and a
  republished screen passes through white by dimming the old revision, so neither adds a layer over the screen (panning
  with 3 screens at work: about 62 to 94 fps).
- **Time ruler by kind:** the ruler shows comments (blue), replies (green) and the agent's questions (amber) as separate
  dots, with a toggle per kind; a pin shows when one of its items is of a kind shown and inside the window. The window is
  kept as ages before now, so "the last 10 min" stays the last 10 min, and pins age out of it as time passes.
- **Navigation without reloads:** screens stay loaded on a canvas of up to 24 screens, and on a bigger one within a stage
  around the view, so panning back and forth never reloads them. The bridge, the canvas scripts and a flow's shared files
  carry an ETag and come back as an empty 304 when unchanged.
- **Screens cached by revision:** a screen addressed with its revision (`?r=`) is served as immutable, so reopening a
  canvas loads its screens from the browser cache instead of downloading them again (18 MB down to 0.7 MB on a 15-screen
  canvas).
- **Comments with every message:** a UserPromptSubmit hook brings the comments that reached no agent yet into the context
  of each message the person sends, so an agent gets them without a watcher running. It never starts a server.
- **Release for development:** a button in the canvas top bar tells the agent the screens are approved (the chosen
  version of each, or every screen not archived), after 5 s with Undo. The agent gets it as `kind=release` and builds them
  in the real project; the button then shows waiting, in development and developed. Clicking it stamps the button and
  flies an outline of each screen into the agent's chip. Released screens get a blue border that runs around them while
  the agent works and turns solid green when it finishes, after it republishes each screen with a snap of the built page; a
  new comment from a person removes the border. The border is square and keeps its thickness at any zoom.
- **Zoom:** Ctrl+wheel keeps zooming over screens that reload under the pointer, and a touchpad pinch zooms by the scale of
  the gesture, in the browser and in the desktop app.
- **Pins stick to content:** a comment dropped on empty space or on the page background sticks to the closest element with
  content (text, image, control) instead of the whole page container, so it follows that element when the layout changes.
- **Arrows go around screens:** an arrow that would cross a screen, and every arrow going back, is routed around the screens
  with right angles, each in its own lane so arrows never share a line.
- **The chat chip tells the truth:** the dot on the chat chip is green only while an agent of that chat is listening (it
  runs `watch`, seen by its long-poll of the inbox in the last 40 seconds) and grey with "agent offline" otherwise; the
  canvas JSON and `/api/agents` carry `listening`, and the rail colors an agent while it listens or works. The header now
  reads chat, phone, then the release button on the far right, with an icon for each state and a lift on hover.
- **Ctrl+Enter sends what is held:** outside a text field, Ctrl+Enter (Cmd+Enter on a Mac) sends every held comment of the
  canvas, also while the focus is inside a screen; the send button shows the shortcut.
- **Agent rail:** a thin column on the left of the file list and of the canvas shows one round badge per agent (per
  chat), in its color while it works and grey and faded while it is idle. An agent with a question for you pulses and
  shows how many; clicking opens the canvas at that question. Hovering shows the question with a reply field, or what the
  agent is doing and its files; right-click opens the latest file, replies, copies the chat id or hides the agent until it
  changes. `GET /api/agents` lists them. A canvas address with `?comment=<id>` opens that comment.
- **Pending comments on the rail:** a badge shows in blue how many of your comments still wait for that agent, and its
  hover card lists them: click one to open its canvas at the comment, or the check to mark it resolved. An agent closes
  with `resolve --comment <id>` the comments settled in the chat instead of on the canvas.
- **Trash:** a file card on the home page has a trash button; the file leaves the list at once (Undo in the notice) and
  waits in the Trash tab, where it can be restored or deleted now. After 14 days it is deleted for good, with its canvases,
  screens and comments. `POST /api/files/<id>/trash`, `/restore` and `/purge`; `GET /api/files?trash=1` lists the trash.
- **`vh` keeps the size of a window:** a screen on the canvas is as tall as its page, so a page built with `100vh` grew with
  its own frame until it turned into one huge hero. The canvas now shows `vh`, `dvh`, `svh` and `lvh` as pixels of a window 900
  px tall (844 px below 768 px wide), in `<style>`, style attributes and the CSS files of a flow. `publish` and `finish` take
  `--viewport-height <px>` to change that height for a screen and `--keep-vh` to leave `vh` alone.
- **Every screen is a file:** publishing freezes the screen. Its stylesheets (with their `@import`), scripts, images and the
  files its CSS points at are read once, from the page's folder or site, and written into it, so it never depends on a server
  or a folder again.
- **Warnings for the agent:** `publish`, `finish` and `snapshot` return `warnings`: a URL on `localhost` (use 127.0.0.1),
  files that could not be inlined, a page that uses `vh`, and a page height at AnySnap's
  12000 px cap. Republishing an artboard with `--file` keeps its width and height when `--width` and `--height` are left out,
  instead of going back to 1100×700.
- **Send covers the whole file:** the Send button (and Ctrl+Enter) of a canvas delivers the held comments of every canvas
  in the same file, and counts them all.
- **Edit text on the screen:** the text tool (T) edits a text of a screen in place; Enter or a click outside keeps it as a
  held comment that suggests the new text (`via=edit`, `meta.edit` with `before` and `after`), Esc drops it. The screen
  shows the new text underlined, with the old one as its tip, until the comment is resolved.
- **The agent picks its picture:** `avatar --chat <id> --text 🦊`, `--image logo.svg` or `--clear` sets the agent's badge
  on the rail to a letter, an emoji or an image (svg, png, jpg, webp, gif up to 128 KB, shown as an image so an svg runs no script).
- **Decisions in a flow:** `flow.json` takes `decisions` (`id`, `label`, `from`, optional `from_selector`, `x`, `y`); the
  canvas draws each as a diamond with its question, level with its screen, joined to it by an arrow, and the branches leave
  from its corner. Dragging a diamond writes its position into flow.json.
- **Arrows that share a screen stay apart:** arrows leaving one screen start at points of their own along its border, in
  the order of where they go, and turn at columns of their own; arrows arriving at the same point of a screen are spread
  along its border.
- **Arrows stay off the screens:** in a row of screens close together, an arrow that goes around keeps to the space
  between them instead of running across the screens on its way, and a line cut under a crossing stops 3 px from the
  line over it.
- **The Windows installer brings the app:** `install.ps1` also downloads the desktop app installer, checks it against
  `SHA256SUMS`, installs it silently and starts the app in the tray (`-NoApp` skips it). A running engine no longer blocks
  the install: the old binary is set aside and removed on a later install.
- **Crossing arrows read as two:** where two arrows cross, the one on top jumps over the other with a small arc and the
  one below is cut around it.
- **Desktop app:** `app/` is AnyFeedback as a Tauri app. It opens the home page in its own window, reuses the running
  server or serves one itself, and keeps a tray icon that shows a red dot and the count of the agents' questions waiting
  for a person. Closing the window keeps it in the tray; the tray menu turns starting with the system on or off.
- **Native binary in the plugin:** `install.ps1` (Windows) and `install.sh` (macOS, Linux) download the release
  binary, check it against `SHA256SUMS` and install it to `~/.anyfeedback/bin`. The SessionStart hook and the skill use
  it when it is there and fall back to the Python CLI when it is not.
- **Files and home page:** canvases live in files, like Figma files. Each chat gets its own file, and `--file` on
  `create-canvas` or `open` picks or creates another. The server's home page lists the files with a live preview of
  the first screen, open comments, the agent's questions and how long ago they changed, with a search over files,
  canvases, screens and comments; titles are renamed in place. The left menu of a canvas lists only its file's
  canvases, with a link back to every file.
- **.anyc:** download a file as `.anyc` (an SQLite file marked as AnyFeedback, each distinct HTML stored once) from the
  home page or the left menu, or with `export`; import one with the button, by dropping it on the home page, or with
  `import`. Existing canvases are grouped into one file per chat on the first start.
- **Back-end view:** a `backend` section in flow.json (nodes, numbered wires and steps) adds a Wireframes | Back-end
  switch to the canvas. Nodes are cards tinted by kind (request, server, service, queue, worker, db, external) that
  follow the light or dark theme; the step-by-step panel walks through the flow lighting each step. People comment
  on nodes and wires like on screens, and dragging a node writes its position into flow.json.
- **Agent's questions with options:** `ask` takes `--option` (repeatable) and `--suggest`, so people answer with one
  click, and works on back-end nodes (`--node`), wires (`--wire`) or with no place at all. A panel lists every open
  question with its options and a box for another answer; the dock shows how many are waiting.

## 1.3.0

- **Time ruler:** right-click the eye and the toolbar turns into a ruler from the oldest comment to now, one dot
  per comment on a log scale. Two handles bound the window of comments shown (drag the band between them to slide
  it); hovering a dot highlights its pin. Done, Esc or a click outside brings the tools back and keeps the window;
  the eye stays lit while a filter applies, and turning the comments back on with it shows all of them. Each canvas
  remembers its window in the browser for the next visit. It replaces
  the slider of 1.2.0.
- **Undo instead of dialogs:** removing a comment and arranging the screens happen at once, with a notice that
  offers Undo (or Ctrl+Z) for 5 s before the change is saved. Arranging moves only screens; comments stay on
  their elements.
- **Canvases menu shows only this chat:** the left menu lists the canvases of the same chat, not every canvas on
  the server.
- **The canvas opens where you left it:** each canvas remembers its camera in the browser and opens there, at 100%
  with the first screen at the top left the first time, with no zoom-out animation; it no longer refits when
  screens arrive or the window resizes. Shift+1 still fits everything.

## 1.2.0

- **Present without comments:** the eye button in the toolbar hides every pin and area; turning comment mode on
  shows them again.
- **Comment timeline:** a slider next to the eye shows only the comments created after its mark, with how far back
  it reaches and how many comments it shows; at its start it shows all of them.
- **Remove a comment:** the trash button in the open comment deletes it with its replies, after a confirmation.
- **Answers stand out:** `finish --answer` closes a question as answered; its pin is a purple speech bubble that
  stays in full colour, and the thread says Answered. The open thread no longer covers the toolbar.
- **Screens never overlap:** a screen that grows or is resized pushes its neighbours right or down instead of covering
  them, and the grid button in the toolbar arranges every screen again (forgetting the positions set by hand).
- **Esc keeps comment mode on:** it closes the composer, the open comment or a menu, and never switches back to
  moving; Alt+Shift+V does.
- **Cheaper working effect:** each frame of the dither is computed once, in a 4-second loop, and shared by every
  screen being edited (about 12 times less script with 12 screens at work).
- **Pages load near the view:** on a canvas of more than 6 screens, a screen far from the view (beyond 30% of the
  screen size around it) unloads its page and loads it again when it comes near; its frame, size and pins stay.
- **Canvases menu:** a button left of the logo opens a side menu with every canvas (its chat, a flow tag and its
  open comments); the canvas steps aside while it is open.
- **Esc keeps drafts:** Esc keeps what you wrote as a draft on its pin (held, like Enter). The open comment has a ×.
- **Move mode on Alt+Shift+V**, next to comment mode on Alt+Shift+C.
- **Resolved comments step back:** their pins are faint, never dashed, and the archive button now hides them
  together with archived screens.

## 1.1.0

- **Agent questions:** `ask` pins a question from the agent on an element of a screen or on an arrow; the pin
  shows "?" and the person's answer in its thread reaches the agent like a comment (`via=agent answer=yes`).
- **Faster canvas:** the working dither paints at the size it shows on screen, waiting pins pulse three times
  instead of forever, and the open thread follows its pin only while something moves. On a canvas with 12
  screens and 40 comments, idle work drops about tenfold and a live status costs a twelfth of what it did.
- **Comments on arrows:** in comment mode, clicking an arrow of a flow pins a comment on it; the pin follows the
  arrow and the watcher line says `kind=edge edge=<from>→<to>`.
- **Widths:** the toolbar and each screen's label offer 1920, 1440, 768 and 390 px with clearer icons, and they
  resize every screen; clicking the number by the wrench on a screen's label (or dragging its side) sets the width of
  that screen alone and saves it, in flow.json for a flow folder.
- **Choose a version on the canvas:** in a flow folder, hovering an archived version shows **Choose**; it writes
  `chosen` into flow.json (atomically) and the arrows follow the new version.
- **Hide archived screens:** a toolbar button hides archived versions and remembers the choice in the browser;
  a hidden screen's chosen variant takes its place and its arrows.
- **Snapshots with shared CSS:** `snapshot --css-dir <dir>` asks AnySnap to put the head CSS in one shared file,
  so screens frozen into a flow folder share it (needs an AnySnap with `--css-dir`).
- **Shared assets in flow folders:** screens are served at their path in the folder, so they can link a
  shared stylesheet or image by relative path; changing a shared file reloads every screen.
- **Place screens anywhere:** people drag a screen by its name and it stays where it was dropped; agents use
  `publish --x --y` and `move`. Positions are kept in the database, or as `x` and `y` in flow.json for a
  flow folder (written atomically). A drag over another screen keeps the pointer, and starting one stops
  the automatic fit.
- **Steady threads:** an open comment thread no longer flickers while the camera moves or live events arrive;
  it follows its pin and pops in only when it opens.
- **Flow folders:** `open --flow <folder> --chat <id>` opens a canvas that reads `flow.json`, its screens and
  variants from disk and follows every change live. Arrows leave the element named by `from_selector`; files
  outside the folder are refused; an invalid `flow.json` keeps the last valid flow and shows the error;
  comments on screens that left the flow stay in the inbox and are counted on the canvas.
- **Prototype edges:** edges are blue right-angle lines with rounded corners, above the screens, with a dot
  at the start; they arrive level with where they start. The label shows only on hover, and
  hovering it shows the edge's logic.
- **Flow layout in AnyCanvas:** with edges, screens go to columns by their longest path (cycles
  included), variants sit right of their screen, and labelled curves join them; a back edge runs below.
  Edges report clicks with their position along the curve, and `setPort` starts one inside the source.
- **States without a URL:** `publish`, `finish` and `snapshot` pass `--click` (repeatable) and `--wait` to
  AnySnap, so an open menu, tab or dialog can be frozen; the skill explains the recipe.
- **AnyCanvas:** the camera and the row of artboards live in `assets/anycanvas.js`, a stateless canvas
  library the page mounts (`AnyCanvas.mount`). The automatic fit no longer fires after the person
  moved the camera during its 260 ms wait.
- **Windows:** the engine runs on native Windows; CI tests Linux and Windows.
- **Rejected writes:** a request refused for its host, origin or content type now gets its 403 or 415
  answer instead of a connection reset.

## 1.0.0

AnyFeedback puts Figma-style comments on any screen and delivers them to the agent chat that built it.

- **Canvas:** a local page on `127.0.0.1` shows the screens (artboards) an agent publishes, side by
  side, on an infinite canvas: the wheel pans, Ctrl+wheel or pinch zooms, Shift+1 fits, Shift+0
  goes to 100%. Light and dark theme; English and Brazilian Portuguese (`ANYFEEDBACK_LANG=pt-BR`).
- **Comments:** Alt+Shift+C turns comment mode on. Click pins an element, dragging marks an area,
  right-click picks the exact layer, Shift groups several places in one comment, and a click on the
  empty canvas comments on the canvas itself. Enter saves, Ctrl+Enter sends; saved comments go out
  together from the right-click menu.
- **Inbox per chat:** each canvas belongs to one chat. `watch` prints one line per new comment,
  `wait` blocks until comments arrive, `inbox` lists them, and `adopt` moves a canvas to another
  chat. Claims expire, so a comment is never stuck.
- **Live status:** `start` claims a comment and shows what the agent is doing, with a pulsing pin
  and a dither scan on the screens being worked on; `finish` republishes, replies on the pin,
  resolves and clears the status. Republished screens crossfade to the new version.
- **Threads:** people answer the agent in a comment's thread; the answer reaches the agent with the
  whole thread.
- **Versions:** several versions side by side, a skeleton while one is generating, `link` to mark
  shared parts across versions, `mark` to choose one and archive the others.
- **Devices:** desktop, tablet (768) and phone (390) presets for every artboard at once, and a side
  grip to resize one.
- **Real screens:** `publish --url` and `snapshot` freeze a page of a running app with AnySnap into
  one self-contained file with personal data replaced by fakes; `--before` and `--state` give it a
  session.
- **Parallel builds:** `cursor` shows a named agent cursor on the element it is working on.
- **SessionStart hook:** tells the chat its id and any pending comments when a session starts or
  resumes.
- **Any agent:** `agent-guide` prints a portable guide for Codex, Cursor or any agent with a shell.
- **Safety:** the server listens on 127.0.0.1 only, rejects foreign origins and hosts, accepts only
  JSON, serves screens in a sandbox (CSP `sandbox allow-scripts`), escapes comment text, and caps uploads at
  20 MB.
