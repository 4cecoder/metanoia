import type { Card } from "./cards";
import type { Schedule } from "./progress";

export type Question = { card: Card; answer: string; options: string[] };

function shuffle<T>(items: T[]) {
  for (let end = items.length - 1; end > 0; end--) {
    const pick = Math.floor(Math.random() * (end + 1));
    [items[pick], items[end]] = [items[end]!, items[pick]!];
  }
  return items;
}

// Use one English sense for the choice. Full entries include derivations and
// cross-references which sometimes contain the very Greek form being tested.
const short: Record<string, string> = {
  G80: "a brother",
  G158: "a reason or crime",
  G162: "to capture",
  G386: "a resurrection",
  G452: "Annas",
  G716: "a chariot",
  G821: "to maltreat",
  G839: "tomorrow",
  G846: "self",
  G1207: "second-first",
  G1336: "continuous",
  G1577: "an assembly",
  G1744: "to slip in",
  G1849: "authority",
  G1887: "on the next day",
  G1966: "the following day or night",
  G1986: "to draw over",
  G2062: "a reptile",
  G2079: "at the point of death",
  G2250: "day",
  G2411: "the temple precincts",
  G2659: "a prickling sensation",
  G2945: "all around",
  G2983: "to receive or take",
  G3360: "as far as",
  G3697: "of what kind",
  G3714: "mountainous",
  G3740: "as often as",
  G3741: "holy or devout",
  G4005: "Pentecost",
  G4058: "a dove or pigeon",
  G4066: "the surrounding region",
  G4137: "to fill",
  G4138: "fullness",
  G4158: "a robe reaching the ankles",
  G4241: "to be fitting",
  G4263: "a sheep",
  G4287: "fixed beforehand",
  G4342: "to persevere",
  G4365: "to approach",
  G4462: "my teacher",
  G4555: "a sardine stone",
  G4561: "flesh",
  G4637: "to dwell or pitch a tent",
  G4793: "to compare",
  G4811: "to accuse falsely",
  G4862: "with or together",
  G5033: "as soon as possible",
  G5034: "speed",
  G5037: "both or also",
  G5053: "to die",
  G5056: "an end or goal",
  G5222: "a meeting",
  G5537: "to give a divine message",
  G5591: "natural or bodily",
  G5594: "to breathe",
  G5608: "to purchase",
};
export function gloss(card: Card) {
  if (short[card.id]) return short[card.id]!;
  const parts = card.meaning.split(";").map((part) => part.trim());
  const sense =
    parts.find((part) => part && !/\b[GH]\d+|\p{Script=Greek}/u.test(part)) ??
    card.meaning;
  return sense
    .replace(/[\s,:]+$/, "")
    .replace(/^properly, /, "")
    .trim();
}
const comparable = (s: string) =>
  s
    .normalize("NFD")
    .toLowerCase()
    .replace(/^(a|the|an|to) /, "")
    .replace(/[^\p{L}\p{N}]/gu, "");

export function makeRound(
  pool: Card[],
  records: Schedule,
  now: number,
): Question[] {
  const due: Card[] = [],
    fresh: Card[] = [],
    later: Card[] = [];
  for (const card of pool) {
    const rec = records[card.id];
    if (!rec) fresh.push(card);
    else if (rec.due <= now) due.push(card);
    else later.push(card);
  }
  const oldest = (a: Card, b: Card) => records[a.id]!.due - records[b.id]!.due;
  const targets: Card[] = [];
  const seen = new Set<string>();
  for (const card of [
    ...shuffle(due).sort(oldest),
    ...shuffle(fresh),
    ...shuffle(later).sort(oldest),
  ]) {
    const word = comparable(card.greek);
    if (seen.has(word)) continue;
    seen.add(word);
    targets.push(card);
    if (targets.length === 5) break;
  }
  const distractors = shuffle([...pool]);
  return targets.map((card) => {
    const answer = gloss(card);
    const options = [answer];
    const used = new Set([comparable(answer)]);
    const start = Math.floor(Math.random() * distractors.length);
    for (let i = 0; i < distractors.length && options.length < 3; i++) {
      const candidate = distractors[(start + i) % distractors.length]!;
      if (comparable(candidate.greek) === comparable(card.greek)) continue;
      if (pool.length >= 10 && seen.has(comparable(candidate.greek))) continue;
      const meaning = gloss(candidate);
      const key = comparable(meaning);
      if (!key || used.has(key)) continue;
      used.add(key);
      options.push(meaning);
    }
    return { card, answer, options: shuffle(options) };
  });
}
