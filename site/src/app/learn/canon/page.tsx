import Link from "next/link";
import { Guide, Topic } from "../../docs/guide";

export const metadata = { title: "Books and editions · Metanoia" };

export default function Canon() {
  return (
    <Guide
      title="Books and editions"
      intro="A canon describes which books a tradition includes. An edition tells you which text you’re reading. Those two choices affect where you find a passage and how it reads."
    >
      <Topic title="Find a book">
        <p>
          Choose <strong>Books</strong> on desktop or tap the current book name
          on Android. Metanoia follows an Orthodox book order. If you’re used to
          another order, look for the title instead of counting forward from a
          familiar book.
        </p>
        <p>
          The reader’s catalog includes deuterocanonical books such as Tobit,
          Judith and 1 and 2 Maccabees. The text available for each book depends
          on the installed edition.
        </p>
      </Topic>
      <Topic title="Choose an edition">
        <p>
          In the desktop release, both reading options use Brenton’s English
          Septuagint for the Old Testament. The New Testament changes with your
          selection.
        </p>
        <dl className="divide-y rounded-xl border bg-card px-5">
          <div className="py-4">
            <dt className="font-semibold">Greek Bible</dt>
            <dd>Robinson–Pierpont Greek New Testament</dd>
          </div>
          <div className="py-4">
            <dt className="font-semibold">English Bible</dt>
            <dd>World English Bible New Testament</dd>
          </div>
        </dl>
        <Link href="/learn/english">Read in English →</Link>
      </Topic>
    </Guide>
  );
}
