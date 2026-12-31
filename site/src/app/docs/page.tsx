import Link from "next/link";

export const metadata = { title: "Guides · Metanoia" };

const guides = [
  [
    "/onboarding",
    "Get started",
    "Install the reader, open John 1 and compare Greek and English.",
  ],
  [
    "/docs/voice",
    "Listen to a passage",
    "Choose a narrator and set up speech on Android or desktop.",
  ],
  [
    "/docs/api",
    "Android deep links",
    "Send someone straight to a chapter or a single verse.",
  ],
  [
    "/docs/database",
    "Offline library",
    "Find your notes, back up your profile and locate the Bible text.",
  ],
  [
    "/docs/architecture",
    "Inside the reader",
    "Follow a request from the interface to the Rust core.",
  ],
  [
    "/onboarding#build",
    "Build from source",
    "Run the desktop app or prepare an Android debug build.",
  ],
] as const;

export default function Docs() {
  return (
    <article className="mx-auto max-w-4xl space-y-9">
      <h1 className="text-4xl font-semibold tracking-tight sm:text-5xl">
        Metanoia guides
      </h1>
      <div className="grid gap-4 sm:grid-cols-2">
        {guides.map(([href, title, description]) => (
          <Link
            key={href}
            href={href}
            className="rounded-2xl border bg-card p-6 transition-colors hover:border-primary"
          >
            <h2 className="flex justify-between gap-3 text-xl font-semibold">
              {title}
              <span className="text-primary" aria-hidden>
                →
              </span>
            </h2>
            <p className="mt-3 leading-7 text-muted-foreground">
              {description}
            </p>
          </Link>
        ))}
      </div>
      <section
        id="faq"
        className="scroll-mt-28 space-y-5 border-t pt-7 leading-7"
      >
        <h2 className="text-2xl font-semibold">Reading questions</h2>
        <div id="analysis" className="scroll-mt-28">
          <h3 className="font-semibold">How do I look up a Greek word?</h3>
          <p className="text-muted-foreground">
            Right-click a New Testament verse on desktop or tap it on Android.
            Choose Study, then select a word to see its dictionary entry.
          </p>
        </div>
        <div>
          <h3 className="font-semibold">Where is Psalm 23?</h3>
          <p className="text-muted-foreground">
            The reader follows Septuagint numbering. Open Psalm 22 for the
            shepherd psalm, or enter <code>Ps 23 (Heb)</code> in Go to on
            desktop.
          </p>
        </div>
      </section>
    </article>
  );
}
