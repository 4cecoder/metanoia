import Link from "next/link";
import { Guide, Topic } from "../docs/guide";

export const metadata = { title: "Reading guide · Metanoia" };

export default function Learn() {
  return (
    <Guide
      title="Keep a reading journal"
      intro="Start with five verses and one question. Save both in the reader so you can pick up the thread next time."
    >
      <Topic title="Study Greek grammar">
        <p>
          Follow a word from its sentence to its ending, then try a question and
          a spelling exercise.
        </p>
        <Link href="/learn/grammar">Open Greek Grammar →</Link>
      </Topic>
      <Topic title="Read John 1:1–5">
        <p>
          On desktop, enter <code>Jn 1:1</code> in Go to. On Android, tap the
          book name and choose John, then chapter 1. Choose English Bible and
          notice how the passage moves from the Word to life to light.
        </p>
        <Link href="/learn/corpus">Compare the Greek and English text →</Link>
      </Topic>
      <Topic title="Leave yourself a question">
        <p>
          Right-click verse 5 on desktop or tap it on Android. Highlight the
          phrase about light, bookmark the verse and add a note.
        </p>
        <blockquote className="rounded-xl border bg-card p-6 font-serif text-xl italic">
          Where else does John talk about light and darkness?
        </blockquote>
      </Topic>
      <Topic title="Follow the thought">
        <p>
          Search for <em>light</em> in English. Read John 8:12 and add a second
          observation to your note. Next time, return to <strong>Notes</strong>{" "}
          on desktop or <strong>Library</strong> on Android.
        </p>
      </Topic>
      <Topic title="Explore the editions">
        <ul className="space-y-2">
          <li>
            <Link href="/history">Why the Septuagint?</Link>
          </li>
          <li>
            <Link href="/learn/lxx-vs-mt">Compare Psalm numbers</Link>
          </li>
          <li>
            <Link href="/learn/canon">Find books and editions</Link>
          </li>
          <li>
            <Link href="/learn/english">Read in English</Link>
          </li>
        </ul>
      </Topic>
    </Guide>
  );
}
