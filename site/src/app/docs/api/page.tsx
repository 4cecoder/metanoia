import { Commands, Guide, Topic } from "../guide";

export const metadata = { title: "Android deep links · Metanoia" };

export default function DeepLinks() {
  return (
    <Guide
      title="Android deep links"
      intro="A passage link opens the installed Android reader at a book, chapter and optional verse. Try these examples on your phone."
    >
      <Topic title="Choose a passage">
        <p>
          Use the book name followed by a positive chapter number. Add a verse
          number after the last slash to select a verse.
        </p>
        <ul className="divide-y rounded-xl border bg-card px-5">
          {[
            ["Genesis 1", "Genesis/1"],
            ["John 3:16", "John/3/16"],
            ["1 Corinthians 13:4", "1Corinthians/13/4"],
          ].map(([label, path]) => (
            <li
              key={path}
              className="flex flex-wrap justify-between gap-2 py-4"
            >
              <a href={`metanoia://bible/${path}`}>{label}</a>
              <code className="text-sm text-muted-foreground">
                metanoia://bible/{path}
              </code>
            </li>
          ))}
        </ul>
      </Topic>
      <Topic title="Share a web link">
        <p>
          The Android manifest also accepts{" "}
          <code>https://metanoia.bytecats.codes/bible/John/3/16</code>. Android
          checks the signing certificate against the Digital Asset Links file on
          that domain. If verification fails, the browser may open instead. Use
          the custom scheme above for direct app links.
        </p>
      </Topic>
      <Topic title="Test with Android Debug Bridge">
        <p>
          With the app installed and your test device connected, run this
          command and check that the reader opens John 3.
        </p>
        <Commands>{`adb shell am start -a android.intent.action.VIEW \\
  -d "metanoia://bible/John/3/16" com.bytecats.metanoia`}</Commands>
        <p>
          For a chapter link, remove <code>/16</code>. To check the parser
          locally, run <code>cargo test -p metanoia-state --test link</code>{" "}
          from <code>rust/</code>.
        </p>
      </Topic>
    </Guide>
  );
}
