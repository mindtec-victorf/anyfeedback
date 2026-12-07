# Artboard contract

What any capturer hands the canvas: a web page frozen by AnySnap, a social media post, a document page, a step of a
recorded process. The canvas does not care where a screen came from. It needs one artboard that follows this contract.

## The artboard

One self-contained HTML document plus its size.

| Field | Required | Meaning |
|---|---|---|
| `label` | yes | Name shown above the screen ("Checkout", "Post 3 of 5", "Invoice p. 2"). |
| `html` | yes | The whole screen as one HTML document, at most 20 MB. |
| `width` | no | Width in CSS px. Default 1100. |
| `height` | no | Height in CSS px, at most 12000. Default 700. |
| `viewport_height` | no | Height of the window the screen was designed for. `vh` units are shown against it. Default 844 below 768 px of width, else 900. |
| `base` | no | Address the HTML was read from (an http(s) URL or a folder). Relative links resolve against it. |
| `x`, `y` | no | Place on the canvas in world px. Default: laid out by the canvas; a republished artboard keeps its place. |
| `artboard_id` | no | Republish over an existing artboard: it keeps its comments and gets a new revision. |

Send it with `POST /api/canvas/{id}/artboards` (see `/api/openapi.json`), the `publish` CLI verb or the `publish` MCP tool.

## What "self-contained" means

The screen runs in a sandboxed iframe with an opaque origin: no cookies, no storage of the canvas, and no `localhost`.
It must not depend on the network. Everything it shows must be inside the document:

- Stylesheets, fonts and images inlined (`<style>`, `data:` URIs). The server inlines what it can reach from `base` and
  lists what it could not in `warnings`.
- Scripts may stay. They run with the opaque origin above.
- No `localhost` addresses. Use `127.0.0.1`; the sandbox blocks `localhost`.
- Canvases (including WebGL) as images, fixed elements where they show in the first screen, form values as attributes.
  AnySnap already does this.
- Personal data replaced before publishing, never after. AnySnap does this too, with fakes of the same shape.

## How comments anchor

People pin comments on elements, areas or the whole screen. Anchors are CSS selectors and proportions of the artboard,
so a capturer helps by keeping a stable DOM:

- Keep meaningful ids, `data-testid` and classes. Do not shuffle the DOM order between revisions.
- A non-web source (an image, a PDF page) can be a single `<img>` wrapped in HTML. Comments then anchor to areas.
- Elements that repeat across screens can be linked under one key (`POST /api/canvas/{id}/links`), so a comment on one
  shows on all of them.

## Revisions

Republishing with the same `artboard_id` raises the revision. The canvas swaps it in with a crossfade once the camera
is still, and comments stay where their anchors still resolve.
