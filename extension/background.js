/**
 * Open or close the comment layer on the active tab when the toolbar button (or Alt+Shift+C) is used.
 * @param {{id: number}} tab The tab the button was pressed on.
 * @returns {Promise<void>}
 */
const toggle = async (tab) => {
  await chrome.scripting.executeScript({ target: { tabId: tab.id }, files: ["lib.js", "noter.js", "content.js"] }).catch(() => null);
};
chrome.action.onClicked.addListener(toggle);
