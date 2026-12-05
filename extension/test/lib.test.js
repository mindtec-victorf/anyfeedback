const test = require("node:test");
const assert = require("node:assert");
const N = require("../lib.js");

test("personal data is masked", () => {
  assert.strictEqual(N.mask("ana@x.com.br 123.456.789-09 12.345.678/0001-95 (27) 99876-5432 4111 1111 1111 1111"), "[email] [cpf] [cnpj] [phone] [card]");
  assert.strictEqual(N.mask("Total 2024: 15 itens"), "Total 2024: 15 itens");
});

test("the prompt lists each comment with its selector and drops the query string", () => {
  const p = N.prompt({ title: "Pedidos de ana@x.com", url: "https://app.test/pedidos?token=abc#top" }, [
    { selector: "#save", quote: "Salvar", text: "Botão maior" },
    { selector: "main > p", quote: "", text: "linha 1\nlinha 2" },
  ]);
  assert.strictEqual(p, 'Comments on the page "Pedidos de [email]" (https://app.test/pedidos). Make the changes asked for below.\n\n1. `#save` ("Salvar")\n   Botão maior\n2. `main > p`\n   linha 1\n   linha 2');
});

test("the storage key ignores query string and hash", () => {
  assert.strictEqual(N.key("https://a.test/x?y=1#z"), "anynote:https://a.test/x");
});
