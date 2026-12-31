import Link from "next/link";
import { Guide, Topic } from "../../docs/guide";

export const metadata = { title: "Compare Greek and English · Metanoia" };

export default function Corpus() {
  return (
    <Guide
      title="Compare Greek and English"
      intro="Open John 1 in Parallel to put the Robinson–Pierpont Greek New Testament beside the World English Bible. You can follow a repeated word even if you’re new to Greek."
    >
      <Topic title="Find the repeated word">
        <p>
          In the desktop reader, choose the overlapping squares to open
          Parallel. In verse 1, look for the same five letters three times.
        </p>
        <div className="flex flex-wrap items-baseline gap-5 rounded-xl border bg-card p-6 font-serif text-3xl">
          <span lang="grc" className="text-primary">
            λόγος
          </span>
          <span className="text-base italic text-muted-foreground">logos</span>
          <span>Word</span>
        </div>
        <p>
          Read each English phrase that contains <em>Word</em>. What does each
          phrase add to the first one?
        </p>
      </Topic>
      <Topic title="Look up the word">
        <p>
          Right-click the verse on desktop or tap it on Android. Choose{" "}
          <strong>Study</strong>, then select <span lang="grc">λόγος</span> for
          its dictionary entry. Compare the possible meanings with the one the
          English translation uses here.
        </p>
      </Topic>
      <Topic title="Return to the passage">
        <p>
          Move down to John 1:14 and find the same word again. Write a note
          about what has changed since verse 1.
        </p>
        <Link href="/learn">Keep a reading journal →</Link>
      </Topic>
    </Guide>
  );
}
