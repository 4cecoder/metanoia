import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
const { instance } = await WebAssembly.instantiate(
  readFileSync("public/greek.wasm"),
);
const { input, memory, distance } = instance.exports;
function compare(a, b) {
  const lengths = [a, b].map((s, i) => {
    const word = s.normalize("NFD");
    assert.ok(word.length <= 96);
    new Uint16Array(memory.buffer, input(i), 96).set(
      word.split("").map((c) => c.charCodeAt(0)),
    );
    return word.length;
  });
  return distance(...lengths);
}
for (const { word } of JSON.parse(
  readFileSync("../data/greek_school.json", "utf8"),
)) {
  assert.equal(compare(word, word), 0);
  assert.equal(compare(word, word.toUpperCase()), 0);
}
assert.equal(compare("θεός", "ΘΕΟΣ"), 0);
assert.equal(compare("ἀρχῇ", "αρχη"), 1);
assert.equal(compare("θεός", "θεοῦ"), 1);
assert.equal(compare("ἔχῃ", "ἔχει"), 1);
assert.equal(distance(97, 0), -1);
