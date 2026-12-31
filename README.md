<p align="center">
  <img src="docs/media/logo.png" width="112" alt="AnyFeedback logo">
</p>

<h1 align="center">AnyFeedback</h1>

<p align="center"><b>Comment on any artboard like in Figma, and the AI agent that built it fixes it while you watch.</b></p>

<p align="center">
  <a href="https://github.com/mindtec-victorf/anyfeedback/actions/workflows/ci.yml"><img src="https://github.com/mindtec-victorf/anyfeedback/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue.svg" alt="License: AGPL-3.0"></a>
  <br>
  <img src="https://img.shields.io/badge/Linux-supported-FCC624?logo=linux&logoColor=black" alt="Linux">
  <img src="https://img.shields.io/badge/Windows-supported-0078D6?logo=windows&logoColor=white" alt="Windows">
  <img src="https://img.shields.io/badge/WSL-supported-4E9A06?logo=linux&logoColor=white" alt="WSL">
  <br>
  <img src="https://img.shields.io/badge/Claude_Code-plugin-D97757?logo=anthropic&logoColor=white" alt="Claude Code">
  <img src="https://img.shields.io/badge/Codex-CLI-412991?logo=openai&logoColor=white" alt="Codex">
  <img src="https://img.shields.io/badge/Cursor-CLI-000000?logo=cursor&logoColor=white" alt="Cursor">
  <img src="https://img.shields.io/badge/any_agent-JSON_CLI-555555" alt="Any agent">
</p>

![A person groups two places of an artboard in one comment and sends it; the agent answers on the pin, a light runs around the artboard while it works, then the new version appears and the comment is resolved](docs/media/anyfeedback.gif)

Your agent publishes the artboards it builds to a local canvas. You point at what is wrong and write
what you want. The comment lands in that agent's chat, the agent answers on the pin, edits, and
the artboard updates in front of you. No screenshots pasted into the
chat, no "the second button from the left".

- **Point, don't describe.** Click an element, drag an area, right-click for the exact layer, or
  hold Shift to put several places in one comment. The agent gets the selector, the text and the
  artboard, not a guess.
- **Live, both ways.** What you do shows at once, before the server answers. You see when the agent
  receives, starts and finishes each comment, and you can stop it or reorder what comes next.
- **For you.** One panel gathers what waits for you: the agent's questions, finished work to accept
  or send back, and answers to read.
- **Compare.** Put versions side by side, under a curtain, blinking in place, or one difference at a
  time, zoomed in on both. Variations of a screen sit in a stack until you keep one.
- **From approved to built.** Release the approved artboards for development. The agent builds them
  in your project, and `verify` compares the running page with the artboard you approved.
- **Real artboards too.** `publish --url` freezes a page of a running app into one self-contained
  file with [AnySnap](https://github.com/mindtec-victorf/anysnap), with the data the
  page shows, personal data included.
- **Any agent.** A small CLI that answers in JSON. Claude Code gets a plugin with skills and hooks; Codex, Cursor or anything with a shell uses the same commands.
- **Local.** One small server on `127.0.0.1`, with no account. Your artboards and comments stay on
  your machine.
- **On your phone.** The phone button shows a QR code: a phone on the same Wi-Fi opens the canvas with
  a secret link, pans and pinches with the fingers and pins comments with a tap.

## Install

In Claude Code:

```
/plugin marketplace add mindtec-victorf/anyfeedback
/plugin install anyfeedback@anyfeedback
```

Or run it from a clone:

```bash
git clone https://github.com/mindtec-victorf/anyfeedback
claude --plugin-dir ./anyfeedback
```

Then install the native binary once. It goes to `~/.anyfeedback/bin`, and the hooks and the skills use it from then on.
Without it nothing else works: the hooks and the skills only say how to install it.

**Windows:** download
[AnyFeedback-x86_64-pc-windows-msvc-setup.exe](https://github.com/mindtec-victorf/anyfeedback/releases/latest/download/AnyFeedback-x86_64-pc-windows-msvc-setup.exe)
in the browser and open it yourself. It installs the desktop app, where agents open canvases, and the binary. Do not have an
agent run it: from inside the Claude desktop app, Windows puts the app in a private folder that the shortcut does not use.
The setup carries no Windows code-signing certificate, so Windows may warn of an unknown publisher; `SHA256SUMS` in the
[release](https://github.com/mindtec-victorf/anyfeedback/releases/latest) has its hash. From then on, the app installs an
update only when the release signature matches.

**Linux:** run the installer from the plugin folder. It needs `openssl`, and checks the download against the release's
signed `SHA256SUMS`.

```bash
sh install.sh
```

There is no macOS version yet.

With Claude Code in WSL, install only on Windows: the hook and the skill in WSL use the binary installed there, so WSL and
the desktop app share one server and one database. `install.sh` in WSL is not needed.

To freeze pages of a running app (`publish --url`), you also need Node.js and a Chromium:
`npm i -g playwright && npx playwright install chromium`. AnySnap itself installs on the first freeze.

## Use

Ask the agent for an artboard with comments, for example *"prototype the customers list and open it
in AnyFeedback"*. The agent:

1. opens a canvas and publishes the artboards, from HTML it wrote or from pages of a running app;
2. opens the canvas for you, in the desktop app or the browser, and watches its inbox (`watch`);
3. for each comment, replies with what it will do, runs `start` (its live status shows on the pin),
   changes the element with `patch`, and runs `finish` (replies and resolves).

You comment on the canvas:

| Action | How |
| --- | --- |
| Comment mode on/off | **C**, or the bubble in the toolbar (right-click the button to change the key) |
| Comment on an element | click it |
| Comment on an area | drag a rectangle |
| Pick the exact layer | right-click, then choose from the layer list |
| Several places, one comment | hold **Shift** while clicking, release to write |
| Comment on the canvas itself | click empty canvas ("where is the detail artboard?") |
| Save for later | **Enter**, or **Esc** (keeps what you wrote as a draft on its pin) |
| Send to the agent now | **Ctrl+Enter** (**Cmd+Enter** on a Mac browser) |
| Send the saved ones | right-click the canvas or an artboard |
| Pan / zoom | wheel pans; **Ctrl+wheel** or pinch zooms |
| Fit everything / 100% | **Shift+1** / **Shift+0** |
| Close the open comment | **Esc**, or the × on the comment (comment mode stays on) |
| Leave comment mode | **V**, or the arrow in the toolbar (right-click the button to change the key) |
| Compare two artboards | **D**, or Compare in the toolbar |
| Arrange every artboard again | the grid button in the toolbar |

The toolbar also switches every artboard between 1920, 1440, 768 and 390 px wide.
Set `ANYFEEDBACK_LANG=pt-BR` for the canvas in Portuguese.

Only pages served by AnyFeedback itself may write to its API. To let a tool of your own write too (a browser
extension, for example), list its exact origins in `ANYFEEDBACK_ORIGINS`, separated by commas:
`ANYFEEDBACK_ORIGINS=chrome-extension://<id>,moz-extension://<uuid>`. Anything listed can create canvases and comments.

The home page (`http://127.0.0.1:4780/`) shows what waits for you and your files, one per topic, in folders. **Ctrl+K**
searches files, artboards, comments and briefs. Download a file as `.anyc`, or import one with the button or by dropping
it on the page.

A flow can also explain its back end on the same page: requests, servers, queues, workers and databases are cards that open to what
is inside them, with a step-by-step you can play. The agent posts its doubts on
the canvas, on an artboard, a node, a wire or the canvas as a whole, usually with options to answer in one click.

Reply in a comment's thread to ask for more; the agent gets your answer with the whole thread.
In Claude Code, when the session resumes, a hook tells the chat its id and any comments
still pending. After `/clear` the chat is a new one and the comments stay with the
earlier chat: the new one is told how many wait there, with the command that brings
each canvas to it, and takes none by itself, since two chats may work in one folder.
It knows only the chats of the same folder that Claude Code still keeps a transcript of.

## Flows

Every canvas is a flow kept in the app: its artboards and their versions, the parts they share (a header, a card, a
button), the arrows between them with their condition, and their stylesheets. Change a part once and every artboard
that shows it follows. `edit` opens an artboard in your own editor, and each save goes back to the canvas. A canvas
leaves and comes back as one `.anyc` file, and a flow folder made elsewhere can be imported. Ask for it in plain words
("map the import flow"); the `flow` skill (formerly AnyFlow) has the details.

## Works with other agents

The engine is the CLI; nothing in it is specific to Claude Code. Add the portable guide to the
instructions file your agent reads:

```bash
~/.anyfeedback/bin/anyfeedback agent-guide >> AGENTS.md
```

The agent picks a chat id (for example `codex-customers`) and loops on
`anyfeedback wait --chat <id>`, a blocking call that returns as soon as comments arrive. It
needs no background watcher and no hook.

Agents that speak MCP (Claude Desktop, Cursor, Codex and others) can use the same verbs as tools:
`anyfeedback mcp` serves them over stdio: a short list of tools for the daily loop (`open`, `publish`, `wait`, `start`,
`finish`...), `verbs`, which tells every other verb, `run`, which runs any of them, one or several in one call, and `erase`
for what erases something whole. The guide comes as the server's instructions.

```json
{ "mcpServers": { "anyfeedback": { "command": "anyfeedback", "args": ["mcp"] } } }
```

| Client | Where the entry goes |
|---|---|
| Claude Desktop | Settings > Developer > Edit Config (`claude_desktop_config.json`), the JSON above |
| Cursor | `~/.cursor/mcp.json` or `.cursor/mcp.json` in the project, the JSON above |
| Codex | `~/.codex/config.toml`: `[mcp_servers.anyfeedback]`, `command = "anyfeedback"`, `args = ["mcp"]` |
| Claude Code | `claude mcp add anyfeedback -- anyfeedback mcp`, or the plugin, which needs no MCP |

Use the full path of the binary (`~/.anyfeedback/bin/anyfeedback`).

AnyFeedback has no AI inside and no account. The agent you already use does the work, on your own AI plan;
AnyFeedback only carries the artboards and the comments between it and the people.

Clients that connect by URL use the running server instead: `http://127.0.0.1:4780/mcp`
(Streamable HTTP, JSON answers, local addresses only).

Anything else can call the local HTTP API directly: the running server describes it at
`http://127.0.0.1:4780/api/openapi.json`.

A canvas can live inside another local page (Storybook, local docs, a dev server):
`<iframe src="http://127.0.0.1:4780/c/<canvas id>"></iframe>`. Only pages on `127.0.0.1` or `localhost` may
frame it; the files page cannot be framed.

## Works on

Linux, Windows and WSL. CI tests Linux and Windows.
The program needs nothing else. Node.js and a
Chromium are needed only to freeze running pages; Playwright for Python only to run the tests.

## Learn more

- [SKILL.md](skills/anyfeedback/SKILL.md): how the agent works, with the details in
  [references/](skills/anyfeedback/references).
- `anyfeedback agent-guide`: the short guide for any agent.
- [skills/flow/SKILL.md](skills/flow/SKILL.md): flows of artboards and arrows.
- [CHANGELOG.md](CHANGELOG.md): what is new in each version.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to help.

## License

The code is licensed under the [AGPL-3.0](LICENSE): anyone may use, study, change and redistribute it.

Anyone who offers the software as a network service, changed or not, must publish the source code of their changes under the AGPL.

A commercial license is available for companies that cannot use the AGPL or want other terms. To ask for one, open an issue in this repository titled "Commercial license".
