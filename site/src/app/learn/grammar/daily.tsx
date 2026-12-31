"use client";

import { useEffect, useState } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { CardCredit, Listen, type Card } from "./cards";

type Verse = Record<"passage" | "translation" | "reference", string>;

// Count local calendar days from the Unix epoch, independent of DST.
function localDay(date: Date) {
  return (
    Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86_400_000
  );
}

async function load<T>(file: string, signal: AbortSignal): Promise<T[]> {
  const response = await fetch(
    (process.env.NEXT_PUBLIC_BASE_PATH ?? "") + file,
    { signal },
  );
  if (!response.ok) throw new Error();
  return response.json();
}

export function Daily({
  back,
  study,
}: {
  back: () => void;
  study: (id: string) => void;
}) {
  const [screen, show] = useState<"word" | "verse">("word");
  const [today, setToday] = useState<{
    date: string;
    word: Card;
    verse: Verse;
  }>();
  const [failed, fail] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    let timer: number;
    Promise.all([
      load<Card>("/greek_cards.json", controller.signal),
      load<Verse>("/greek_daily.json", controller.signal),
    ])
      .then(([cards, verses]) => {
        if (controller.signal.aborted) return;
        const update = () => {
          const now = new Date();
          const day = localDay(now);
          const word = cards[24 + (day % 5523)];
          const verse = verses[day % 28];
          if (!word || !verse) {
            fail(true);
            return;
          }
          setToday({
            date: now.toLocaleDateString(undefined, {
              month: "long",
              day: "numeric",
            }),
            word,
            verse,
          });
          const midnight = new Date(now);
          midnight.setHours(24, 0, 0, 0);
          timer = window.setTimeout(update, midnight.getTime() - now.getTime());
        };
        update();
      })
      .catch(() => {
        if (!controller.signal.aborted) fail(true);
      });
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, []);
  return (
    <div className="mx-auto max-w-xl space-y-5">
      <button
        className="inline-flex items-center gap-2 text-sm text-primary"
        onClick={back}
      >
        <ArrowLeft size={16} />
        Greek school
      </button>
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h1 className="font-serif text-3xl">Daily Greek</h1>
        <span className="text-sm text-muted-foreground">{today?.date}</span>
      </div>
      {!today || failed ? (
        <p role="status">
          {failed
            ? "Couldn’t load today’s reading. Go back and try again."
            : "Loading today’s reading…"}
        </p>
      ) : (
        <>
          <div className="grid grid-cols-2 rounded-lg border p-1">
            {(["word", "verse"] as const).map((item) => (
              <button
                key={item}
                aria-pressed={item === screen}
                className="rounded-md px-2 py-2 text-sm aria-pressed:bg-muted aria-pressed:text-primary"
                onClick={() => show(item)}
              >
                {item === "word" ? "Word of the day" : "Verse of the day"}
              </button>
            ))}
          </div>
          {screen === "word" ? (
            <>
              <section className="space-y-4 rounded-2xl border bg-card p-6 text-center">
                <p className="eyebrow">Strong’s {today.word.id}</p>
                <p
                  className="text-4xl leading-relaxed text-scripture sm:text-5xl"
                  lang="grc"
                >
                  {today.word.greek}
                </p>
                <p className="text-gold">{today.word.reading}</p>
                <Listen text={today.word.greek} />
                <p className="border-t pt-4 text-lg">{today.word.meaning}</p>
                <button
                  className="inline-flex items-center gap-2 rounded-lg bg-primary px-5 py-3 font-semibold text-primary-foreground hover:opacity-90"
                  onClick={() => study(today.word.id)}
                >
                  Study this word <ArrowRight size={17} />
                </button>
              </section>
              <p className="text-xs text-muted-foreground">
                <CardCredit />
              </p>
            </>
          ) : (
            <section className="space-y-4 rounded-2xl border bg-card p-6">
              <p className="eyebrow">{today.verse.reference}</p>
              <p className="text-2xl leading-relaxed text-scripture" lang="grc">
                {today.verse.passage}
              </p>
              <Listen text={today.verse.passage} />
              <p className="border-t pt-4 font-serif text-xl leading-relaxed">
                {today.verse.translation}
              </p>
            </section>
          )}
        </>
      )}
    </div>
  );
}
