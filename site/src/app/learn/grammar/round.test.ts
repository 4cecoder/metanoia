import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import type { Card } from "./cards";
import { animalIds } from "./illustrations";
import { gloss, makeRound } from "./round";

const data: Card[] = JSON.parse(
  readFileSync(
    new URL("../../../../../data/greek_cards.json", import.meta.url),
    "utf8",
  ),
);
const words = data.filter((c) => c.id.startsWith("G"));
const animals = words.filter((card) => animalIds.includes(card.id));

test("all vocabulary choices provide English without leaking Greek forms or reference IDs", () => {
  expect(words).toHaveLength(5523);
  expect(
    words.filter(
      (c) => !gloss(c) || /\p{Script=Greek}|\b[GH]\d+/u.test(gloss(c)),
    ),
  ).toEqual([]);
});
test("each animal appears once, with three distinct choices", () => {
  expect(animals).toHaveLength(5);
  const round = makeRound(animals, {}, 1000);
  expect(round.map((q) => q.card.id).sort()).toEqual([...animalIds].sort());
  for (const q of round) {
    expect(q.options).toHaveLength(3);
    expect(new Set(q.options).size).toBe(3);
    expect(q.options).toContain(q.answer);
  }
});
test("past due words come first, followed by new words without repeats", () => {
  const round = makeRound(
    words,
    {
      G1: { days: 2, due: 5000 },
      G4058: { days: 0, due: 2000 },
      G286: { days: 1, due: 1000 },
    },
    2000,
  );
  expect(round[0]?.card.id).toBe("G286");
  expect(round[1]?.card.id).toBe("G4058");
  expect(round.map((q) => q.card.id)).not.toContain("G1");
  expect(new Set(round.map((q) => q.card.greek)).size).toBe(5);
  for (const q of round) {
    expect(new Set(q.options).size).toBe(3);
    expect(q.options).toContain(q.answer);
  }
});
