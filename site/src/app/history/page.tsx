import Link from "next/link";
import { Guide, repository, Topic } from "../docs/guide";

export const metadata = { title: "Why the Septuagint? · Metanoia" };

export default function History() {
  return (
    <Guide
      title="Why the Septuagint?"
      intro="The Septuagint is an ancient Greek translation of the Hebrew Scriptures. Metanoia follows this tradition in the order of its books and the numbering of its Psalms."
    >
      <Topic title="Reading across the Testaments">
        <p>
          New Testament writers often drew on Greek Scripture. To explore one
          example, read Isaiah 7:14 and then Matthew 1:23. Notice which words
          Matthew repeats and how he introduces the quotation.
        </p>
        <p>
          When comparing translations, write down the edition and reference
          alongside the words you want to revisit. This is particularly helpful
          when <Link href="/learn/lxx-vs-mt">Psalm numbers differ</Link>.
        </p>
      </Topic>
      <Topic title="From the printed page to the reader">
        <p>
          The desktop reader currently presents the Old Testament in Brenton’s
          English translation of the Septuagint. Its Greek New Testament uses
          the Robinson–Pierpont edition.
        </p>
        <p>
          The project is preparing a Greek Old Testament from scans of H. B.
          Swete’s printed edition. Optical character recognition produces a
          draft. Proofreaders check the results against the scanned pages.
        </p>
        <a href={repository + "/blob/master/docs/SWETE_OCR.md"}>
          See the Swete transcription project →
        </a>
      </Topic>
    </Guide>
  );
}
