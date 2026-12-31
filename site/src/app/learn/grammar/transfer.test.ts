import { expect, test } from "bun:test";
import { mergeProgress, parseProgress } from "./transfer";

const fixture = {
  format: "metanoia.greek.v1",
  learner: "olive-42",
  device: "phone",
  lessons: ["first"],
  completedUnits: ["race:0"],
  cards: { G3056: { due: 1800000000000, days: 1 } },
  units: { "race:0": { due: 1800000000000, days: 1 } },
  history: {
    "20800": { lessons: ["first"], cards: ["G3056"], units: ["race:0"] },
  },
};
const parse = (overrides: object = {}) =>
  parseProgress(JSON.stringify({ ...fixture, ...overrides }));

test("combines daily activity and completions across devices without duplication", () => {
  const desktop = parse();
  const phone = parse({
    lessons: ["light"],
    completedUnits: ["word:1"],
    history: { "20800": { lessons: ["light"], cards: [], units: [] } },
    // The card reviews tie, while the thought was reviewed earlier on the phone.
    cards: { G3056: { due: 1800086400000, days: 2 } },
    units: { "race:0": { due: 1800000001000, days: 10 } },
  });
  const merged = mergeProgress(phone, desktop);
  expect(merged.lessons).toEqual(["first", "light"]);
  expect(merged.completedUnits).toEqual(["race:0", "word:1"]);
  expect(merged.cards.G3056?.days).toBe(2);
  expect(merged.units["race:0"]?.days).toBe(1);
  expect(merged.history["20800"]?.lessons).toEqual(["first", "light"]);
  expect(mergeProgress(desktop, phone)).toEqual(merged);
  expect(mergeProgress(merged, desktop)).toEqual(merged);
});

test("ten-minute retry supersedes an older long interval", () => {
  const retry = parse({ cards: { G3056: { days: 0, due: 1799999999000 } } });
  expect(mergeProgress(parse(), retry).cards.G3056?.days).toBe(0);
});

test("ignores unrelated app data and rejects invalid or oversized files", () => {
  expect(parse({ reminders: true })).toEqual(parse());
  for (const invalid of [
    { cards: [] },
    { cards: { G1: { days: 366, due: 1000 } } },
    { history: { 20800: { cards: [] } } },
    { lessons: ["__proto__"] },
    { units: { race: { days: 0, due: 600000 } } },
    { units: { "race:0": { days: 0, due: 600001 } } },
    { format: "unknown" },
    { history: undefined },
    { completedUnits: ["race:0", null] },
  ])
    expect(() => parse(invalid)).toThrow();
  expect(() => parseProgress(" ".repeat(8 * 1024 * 1024 + 1))).toThrow();
});

test("requires both aliases, blocks another learner and keeps the local device", () => {
  const local = parse({ learner: " Olive-42 ", device: "Laptop" });
  expect(local.learner).toBe("olive-42");
  expect(mergeProgress(local, parse()).device).toBe("laptop");
  expect(() => mergeProgress(local, parse({ learner: "guest" }))).toThrow();
  expect(() => parse({ learner: undefined })).toThrow();
  expect(() => parse({ device: "" })).toThrow();
  expect(() => parse({ device: "bad alias" })).toThrow();
  expect(() => parseProgress("{")).toThrow();
});
