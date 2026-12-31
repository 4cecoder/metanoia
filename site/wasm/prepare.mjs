import { copyFileSync } from "node:fs";
for (const file of [
  "greek_cards.json",
  "greek_cards.LICENSE.md",
  "greek_daily.json",
  "greek_passages.json",
  "greek_toolkit.json",
])
  copyFileSync("../data/" + file, "public/" + file);
copyFileSync("../docs/images/greek-lab.png", "public/greek-lab.png");
