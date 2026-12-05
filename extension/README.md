# AnyFeedback for the browser

Comment on any web page and hand the comments to your coding agent. Works in Chrome, Edge and Firefox (128+).

## Install from this folder

- **Chrome or Edge:** open `chrome://extensions`, turn on Developer mode, choose **Load unpacked** and pick this folder.
- **Firefox:** open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick `manifest.json`.

## Use

1. Press the AnyFeedback button (or Alt+Shift+C) on the page.
2. Click any element, write the comment, press Enter. Click a pin to edit it; an empty text removes it.
3. **Copy prompt** puts every comment in the clipboard: the page address, each element's selector and text, and what to change. Paste it in the chat.

An agent that drives the browser (Claude in Chrome, Playwright and others) reads the comments while the layer is open:
`document.querySelector("anyfeedback-layer").dataset.notes` holds them as JSON, and `.dataset.prompt` the same prompt
**Copy prompt** gives. The page's own scripts can read them too while the layer is open.

Comments stay saved per page (address without query string), so they are there when you come back. E-mails, CPF, CNPJ,
phone and card numbers in the copied text become placeholders. Nothing leaves the browser.

## Next

Sending the page and its comments straight to a canvas (a new canvas, a chosen chat) comes with AnyFeedback Cloud.

## Check

```
npm ci
npm test
npm run lint
```
