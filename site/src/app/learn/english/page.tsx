import Link from "next/link";
import { Guide, Topic } from "../../docs/guide";

export const metadata = { title: "Read in English · Metanoia" };

export default function English() {
  return (
    <Guide
      title="Read in English"
      intro="English Bible brings two translations together. Knowing where the text comes from can help when a familiar phrase is hard to find."
    >
      <Topic title="Old Testament · Brenton">
        <p>
          Brenton translated the Greek Septuagint into English. If your printed
          Bible uses Hebrew Psalm numbers, try <code>Ps 23 (Heb)</code> in Go to
          on desktop to find the shepherd psalm.
        </p>
        <Link href="/learn/lxx-vs-mt">Compare the two numbering systems →</Link>
      </Topic>
      <Topic title="New Testament · World English Bible">
        <p>
          Choose English Bible, open Search and enter <em>living water</em>.
          Read John 4 alongside John 7. Who hears the invitation in each
          passage?
        </p>
        <p>
          If a phrase returns no results, search for a single word such as{" "}
          <em>water</em>. Open the surrounding verses to see how this edition
          renders the passage.
        </p>
        <Link href="/learn/corpus">Compare the English with Greek →</Link>
      </Topic>
    </Guide>
  );
}
