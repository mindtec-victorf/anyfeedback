# Contributing to AnyFeedback

Thanks for helping. AnyFeedback lets people comment on the screens an AI agent builds and sends
each comment to that agent's chat.

## Ground rules

- **Nothing internal.** No real company, client, hostname, person or personal data in the repo or
  in an issue. Use `Acme`, `example.com` and `localhost`.
- **English only**, in code, docs and commits. The only exception is the Brazilian Portuguese
  translation of the canvas UI.
- **No comments** in code other than a function's docstring or JSDoc.
- **Standard library only** for the engine (`skills/anyfeedback/scripts/`).
- **A test for every change**, written to fail first.

## Running the tests

Requires Python 3.10 or newer, pytest and Playwright for Python. The snapshot tests also need
Node.js 22.13+ and AnySnap.

```bash
pip install pytest playwright
python -m playwright install chromium
npm i -g playwright && npx playwright install chromium && npm i -g github:mindtec-victorf/anysnap#v1.0.0
python -m pytest skills/anyfeedback/tests hooks/tests -q
```

Tests run against a server on a free port with a temporary `ANYFEEDBACK_HOME`, and never touch
your real state. CI runs them on Linux and Windows.

## Layout

```
.claude-plugin/                     plugin and marketplace manifests
hooks/session_start.py              tells the chat its id and pending comments
skills/anyfeedback/SKILL.md         the agent-facing reference
skills/anyfeedback/scripts/
  anyfeedback.py   the CLI (and the portable agent guide)
  server.py        local HTTP server, SSE events, long-poll inbox
  store.py         SQLite store under ~/.anyfeedback
  snapshot.py      freezing running screens with AnySnap
skills/anyfeedback/assets/
  canvas.html             the canvas
  style.css               colors, text sizes, buttons, fields, pins, top bar and toolbar of every page
  ui.js                   the icon set and the light that follows the mouse
  waves.js                the wave over an artboard that changed and the light of one being worked on
  anyfeedback-bridge.js   injected into each artboard: picking, anchors, layers
docs/media/make/hero.py             records the README GIF
```

## Updating the README GIF

```bash
python docs/media/make/hero.py
```

It drives the real canvas and CLI against a demo screen and needs `ffmpeg`.

## Pull requests

Small and focused, with tests. Opening a pull request means you accept the [CLA](CLA.md).
