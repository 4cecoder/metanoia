import { contentArchive, Guide, repository, Topic } from "../guide";

export const metadata = { title: "Offline library · Metanoia" };

export default function Database() {
  return (
    <Guide
      title="Your offline library"
      intro="Metanoia stores the Bible text separately from personal notes, highlights and bookmarks. Keep a copy of your profile before changing computers."
    >
      <Topic title="Back up a desktop profile">
        <p>
          Close Metanoia and copy the entire folder for your operating system,
          including <code>user.db</code>. On Linux, use{" "}
          <code>$XDG_DATA_HOME/Metanoia</code> if you have set that variable.
        </p>
        <dl className="divide-y rounded-xl border bg-card px-5">
          {[
            ["Windows", "%APPDATA%\\Metanoia"],
            ["macOS", "~/Library/Application Support/Metanoia"],
            ["Linux", "~/.local/share/Metanoia"],
          ].map(([system, path]) => (
            <div
              key={system}
              className="grid gap-1 py-4 sm:grid-cols-[8rem_1fr]"
            >
              <dt className="font-semibold">{system}</dt>
              <dd>
                <code className="text-sm">{path}</code>
              </dd>
            </div>
          ))}
        </dl>
      </Topic>
      <Topic title="Find the Bible text">
        <p>
          Desktop releases include a content folder. The Android app copies its
          bundled databases into private storage on first launch and refreshes
          them when the content version changes.
        </p>
        <p>
          The content folder holds <code>core.db</code> for the library and a{" "}
          <code>witness-*.db</code> file for each edition. Search uses{" "}
          <code>index.db</code>. Word studies draw on <code>analysis.db</code>{" "}
          and the lexicon databases.
        </p>
      </Topic>
      <Topic title="Use another content folder">
        <p>
          For a desktop source build, extract the{" "}
          <a href={contentArchive}>content archive</a> and point{" "}
          <code>METANOIA_CONTENT_DIR</code> at the directory containing{" "}
          <code>core.db</code>. A path supplied with <code>--content-dir</code>{" "}
          takes precedence.
        </p>
        <a
          href={
            repository +
            "/blob/master/docs/DEVELOPMENT.md#build-content-from-source"
          }
        >
          Build a library from source →
        </a>
      </Topic>
    </Guide>
  );
}
