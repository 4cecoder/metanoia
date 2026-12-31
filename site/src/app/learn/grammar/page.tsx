import { readFileSync } from "node:fs";
import { Lab } from "./lab";

export const metadata = {
  alternates: {
    canonical: "https://4cecoder.github.io/metanoia/learn/grammar/",
  },
  description:
    "Learn the Greek alphabet, vocabulary and grammar through short lessons and connected passages, 5,523 Strong’s entries, spaced review and daily Bible passages.",
  title:
    "Learn Biblical Greek · Alphabet, Grammar and Strong’s Flashcards | Metanoia",
};
export default function Grammar() {
  const lessons = JSON.parse(readFileSync("../data/greek_school.json", "utf8"));
  return <Lab lessons={lessons} />;
}
