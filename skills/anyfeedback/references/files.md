# Files, folders and `.anyc`

`$RF` is the CLI set up in [SKILL.md](../SKILL.md).

A file groups canvases, like a Figma file: one file per topic. `open` without `--file` starts a new file
titled like the canvas (asked twice, while the first is empty, it returns the first with `existing: true`), so a new topic never lands in the file of an earlier one; another page of the same topic goes into
that topic's file with `--file <file id>` (the `file_id` the first canvas returned). Before publishing into a canvas you
already have, check that the artboard is about its topic; when it is not, create a new canvas. The home page
(`/` on the canvas server) lists the files with a preview, their open comments and questions, and a search over files,
canvases, artboards and comments. The left menu of a canvas lists only the canvases of its file, which people see as its pages.

- `--file "<title or id>"` on `open` puts the canvas in that file (created when missing), for another page
  of the same topic or to share one file between chats.
- `--folder "<name>"` on `open` puts a file that is still in Drafts into that folder of the home page
  (created when missing), for example the repo or client name; a file the person already filed stays where it is.
  `$RF folders` lists the folders and `$RF move-file --file <file id> --folder <name>` moves a file when the person asks
  (an empty `--folder` puts it back in Drafts).
- `$RF files --q "<text>" --places` finds a text in the artboards (names and what they show) and in the comments, and prints
  `{places, more}`: each with `file`, `canvas`, `artboard`, `label`, the words around it and, in a comment, its number.
- `$RF coverage --file <file id>` gives the person's decision in one call: each artboard of every page under `approved`, `rejected`,
  `commented` or `to_see`, with its waiting `requests` and `changed` when it changed after the approval. `choose` names versions of one artboard that are both approved: ask which one stays.
  It exits 0 only when all are approved.
- `$RF files [--q <text>]` lists the files; `$RF export --file <file id> --out <name>.anyc` saves one as `.anyc`;
  `$RF import --path <name>.anyc [--chat <chat-id>]` loads one as a new file. People do the same from the home page
  (download button on each file, Import .anyc or drop the file on the page). A canvas travels
  with its whole flow; an old `.anyc` saved without it says so in `warnings`.
- Canvases of a file are listed by title, numbers in order ("Artboard 2" before "Artboard 10"), until someone drags one in the
  left menu; from then on that order holds. `$RF rename-canvas --canvas <id> --title "<title>"` renames one ; `$RF move-canvas --canvas <id> [--file <file id>] [--position <n>]` moves it to another file
  and/or to place n (1 = first); `$RF delete-canvas --canvas <id>` moves it to the trash, where it stays 14 days, and
  `$RF restore-canvas --canvas <id>` brings it back. People do the same by right-clicking a canvas in the left menu, and
  restore it from the home trash.
