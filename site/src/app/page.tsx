import Link from "next/link";
import {
  ArrowRight,
  Download,
  Headphones,
  Languages,
  Bookmark,
} from "lucide-react";
import { Reader } from "@/components/reader";

const guides = [
  [
    Languages,
    "Compare the texts",
    "Trace a Greek word across verses and open its dictionary entry.",
    "/learn/corpus",
  ],
  [
    Headphones,
    "Listen to a chapter",
    "Choose a narrator and follow the passage on Android or desktop.",
    "/docs/voice",
  ],
  [
    Bookmark,
    "Keep a reading journal",
    "Save a verse, highlight a phrase or leave a question for tomorrow.",
    "/learn",
  ],
] as const;

export default function Home() {
  return (
    <>
      <div className="grid items-center gap-12 py-6 md:grid-cols-2 lg:gap-20 lg:py-14">
        <section>
          <p className="eyebrow">Offline Bible study</p>
          <h1 className="mt-6 text-5xl leading-[1.04] tracking-tight sm:text-6xl lg:text-[4.6rem]">
            Read Scripture
            <br />
            <em className="text-primary">side by side.</em>
          </h1>
          <p className="mt-6 max-w-md text-lg leading-relaxed text-muted-foreground">
            Explore the Greek New Testament alongside English and read Brenton’s
            Septuagint. Keep the text and your notes on your device.
          </p>
          <div className="mt-8 flex flex-wrap items-center gap-6">
            <a
              className="flex items-center gap-2 rounded-lg bg-primary px-5 py-3 font-semibold text-background hover:text-background hover:opacity-90"
              href="#download"
            >
              <Download size={18} /> Get Metanoia
            </a>
            <Link href="/learn" className="flex items-center gap-2">
              Start reading <ArrowRight size={17} />
            </Link>
          </div>
        </section>
        <Reader />
      </div>
      <div className="mt-10 grid gap-8 border-y py-10 md:grid-cols-3">
        {guides.map(([Icon, title, summary, url]) => (
          <Link key={url} href={url} className="group">
            <Icon className="text-primary" strokeWidth={1.5} />
            <h2 className="mt-5 flex items-center gap-3 text-2xl">
              {title}
              <ArrowRight
                size={16}
                className="transition-transform group-hover:translate-x-1"
              />
            </h2>
            <p className="mt-2 leading-relaxed text-muted-foreground">
              {summary}
            </p>
          </Link>
        ))}
      </div>
      <section id="download" className="py-14">
        <p className="eyebrow">Downloads</p>
        <h2 className="my-5 text-4xl">Choose your device</h2>
        <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
          {[
            ["Android", "2026.12.13/metanoia-android-2026.12.13.apk"],
            ["Windows · x64", "2026.12.01/Metanoia-2026.12.01-windows-x64.zip"],
            [
              "Mac · Apple silicon",
              "2026.12.01/Metanoia-2026.12.01-macos-arm64.zip",
            ],
            ["Linux · x64", "2026.12.01/Metanoia-2026.12.01-linux-x64.tar.gz"],
          ].map(([name, file]) => (
            <a
              key={name}
              className="flex items-center justify-between rounded-lg border bg-card p-5"
              href={
                "https://github.com/4cecoder/metanoia/releases/download/" + file
              }
            >
              {name}
              <Download size={16} />
            </a>
          ))}
        </div>
        <a
          className="mt-5 inline-block text-sm underline underline-offset-4"
          href="https://github.com/4cecoder/metanoia#download-metanoia"
        >
          Installation instructions and Gentoo downloads
        </a>
      </section>
    </>
  );
}
