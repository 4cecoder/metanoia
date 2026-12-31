import Link from "next/link";
import { Guide, Topic } from "../../docs/guide";

export const metadata = { title: "Psalm numbering · Metanoia" };

export default function PsalmNumbers() {
  return (
    <Guide
      title="Why is Psalm 23 here as Psalm 22?"
      intro="Metanoia follows the Greek Septuagint (LXX). Many English Bibles follow the numbering of the Hebrew Masoretic Text (MT). The two traditions sometimes divide the same material differently."
    >
      <Topic title="Match the passage">
        <p>
          Some psalms appear together in one tradition and separately in the
          other. The offset changes across the collection.
        </p>
        <div className="overflow-hidden rounded-xl border bg-card">
          <table className="w-full text-left tabular-nums [&_th]:p-4 [&_td]:p-4">
            <thead>
              <tr>
                <th>Hebrew (MT)</th>
                <th>Metanoia (LXX)</th>
              </tr>
            </thead>
            <tbody>
              {[
                ["1–8", "1–8"],
                ["9 and 10", "9"],
                ["23", "22"],
                ["114 and 115", "113"],
                ["150", "150"],
              ].map(([mt, lxx]) => (
                <tr key={mt} className="border-t">
                  <td>{mt}</td>
                  <td>{lxx}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Topic>
      <Topic title="Look up a Hebrew reference">
        <p>
          On desktop, enter <code>Ps 23 (Heb)</code> in Go to and press Enter.
          On Android, choose Psalms and chapter 22. Check the opening line for
          the image of the Lord as shepherd.
        </p>
        <Link href="/learn/canon">Explore books and editions →</Link>
      </Topic>
    </Guide>
  );
}
