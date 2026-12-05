const jsdoc = require("eslint-plugin-jsdoc");

module.exports = [
  {
    files: ["**/*.js"],
    plugins: { jsdoc },
    languageOptions: { ecmaVersion: 2023, sourceType: "script", globals: { chrome: "readonly", globalThis: "readonly", module: "writable", require: "readonly" } },
    rules: {
      "no-inline-comments": "error",
      "line-comment-position": ["error", { position: "above" }],
      "no-warning-comments": ["error", { terms: ["todo", "fixme", "xxx", "hack", "workaround"], location: "anywhere" }],
      "jsdoc/require-jsdoc": "error",
      "jsdoc/require-param-type": "error",
    },
  },
];
