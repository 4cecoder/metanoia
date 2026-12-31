"use client";

import { mark, cardKey as key, interval, type Schedule } from "./progress";
import { useEffect, useState } from "react";
import { Play } from "./play";
import { makeRound, type Question } from "./round";
import { Picture, animalIds } from "./illustrations";
import {
  Gamepad2,
  PawPrint,
  ArrowLeft,
  ChevronLeft,
  ChevronRight,
  Volume2,
} from "lucide-react";

export type Card = Record<
  "id" | "greek" | "reading" | "meaning" | "hint",
  string
>;
type Props = {
  mode: "alphabet" | "words" | "review";
  initialId?: string;
  back: () => void;
};
const names =
  "άλφα βήτα γάμμα δέλτα έψιλον ζήτα ήτα θήτα γιώτα κάππα λάμδα μι νι ξι όμικρον πι ρο σίγμα ταυ ύψιλον φι χι ψι ωμέγα".split(
    " ",
  );
const titles = {
  alphabet: "Greek alphabet",
  words: "Greek vocabulary",
  review: "Daily review",
};
const button =
  "rounded-lg border px-4 py-2 hover:bg-muted disabled:cursor-default disabled:opacity-40";

function readSchedule(): Schedule {
  try {
    const entries = Object.entries(
      JSON.parse(localStorage.getItem(key) || "{}") as Schedule,
    );
    return Object.fromEntries(
      entries.filter(
        ([id, item]) =>
          /^(A([1-9]|1\d|2[0-4])|G\d+)$/.test(id) &&
          Number.isFinite(item?.due) &&
          Number.isFinite(item?.days) &&
          item.days >= 0,
      ),
    );
  } catch {
    return {};
  }
}

export function getReviewStats(): { due: number; studied: number } {
  const records = Object.values(readSchedule());
  const now = Date.now();
  return {
    due: records.filter((r) => r.due <= now).length,
    studied: records.length,
  };
}

function normalize(text: string) {
  return text
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replaceAll("ς", "σ");
}

export function Listen({ text }: { text: string }) {
  const [blocked, setBlocked] = useState(false);
  useEffect(() => {
    if (
      !("speechSynthesis" in window) ||
      !("SpeechSynthesisUtterance" in window)
    )
      return;
    const synth = window.speechSynthesis;
    const check = () => {
      const voices = synth.getVoices();
      setBlocked(
        voices.length > 0 && !voices.some((v) => /^el(-|$)/i.test(v.lang)),
      );
    };
    check();
    synth.addEventListener("voiceschanged", check);
    return () => {
      synth.removeEventListener("voiceschanged", check);
      synth.cancel();
    };
  }, []);
  if (
    blocked ||
    typeof window === "undefined" ||
    !window.speechSynthesis ||
    !window.SpeechSynthesisUtterance
  )
    return (
      <p className="text-sm text-muted-foreground">
        Modern Greek audio unavailable on this device.
      </p>
    );
  return (
    <button
      className="inline-flex items-center gap-2 text-sm text-primary"
      onClick={() => {
        const synth = window.speechSynthesis;
        const utterance = new SpeechSynthesisUtterance(text);
        utterance.lang = "el-GR";
        utterance.voice =
          synth.getVoices().find((v) => /^el(-|$)/i.test(v.lang)) ?? null;
        utterance.rate = 0.85;
        utterance.onerror = (e) => {
          if (!["canceled", "interrupted"].includes(e.error)) setBlocked(true);
        };
        synth.cancel();
        synth.speak(utterance);
      }}
    >
      <Volume2 size={17} />
      Listen · Modern Greek
    </button>
  );
}

export function Cards(props: Props) {
  return <Deck key={props.mode + props.initialId} {...props} />;
}

function goodInterval(days: number) {
  return Math.min(365, Math.max(2, Math.ceil(days * 2)));
}
function Deck({ mode, initialId, back }: Props) {
  const [cards, setCards] = useState<Card[]>([]);
  const [records, setRecords] = useState<Schedule>({});
  const [now, tick] = useState(0);
  const [id, select] = useState(initialId);
  const [round, play] = useState<Question[]>();
  const [animals, theme] = useState(false);
  const [query, search] = useState("");
  const [shown, reveal] = useState(false);
  const [failed, fail] = useState(false);
  const [temporary, warn] = useState(false);
  const review = mode === "review";
  useEffect(() => {
    const controller = new AbortController();
    fetch((process.env.NEXT_PUBLIC_BASE_PATH ?? "") + "/greek_cards.json", {
      signal: controller.signal,
    })
      .then((response) => {
        if (!response.ok) throw new Error();
        return response.json();
      })
      .then((data: Card[]) => {
        if (!Array.isArray(data) || !data.length) throw new Error();
        setRecords(readSchedule());
        tick(Date.now());
        setCards(
          data.filter(
            (c) => review || c.id.startsWith(mode === "alphabet" ? "A" : "G"),
          ),
        );
      })
      .catch(() => {
        if (!controller.signal.aborted) fail(true);
      });
    const timer = setInterval(() => tick(Date.now()), 30_000);
    return () => {
      controller.abort();
      clearInterval(timer);
    };
  }, [mode, review]);
  const pool = review
    ? cards
        .filter((c) => (records[c.id]?.due ?? Infinity) <= now)
        .sort((a, b) => records[a.id]!.due - records[b.id]!.due)
    : animals
      ? cards.filter((c) => animalIds.includes(c.id))
      : cards;
  const term = normalize(query.trim());
  const exact = pool.find((c) => c.id.toLowerCase() === term);
  const matches = exact
    ? [exact]
    : term
      ? pool.filter((c) =>
          normalize(
            [
              c.id,
              c.greek,
              c.reading,
              c.meaning,
              c.id === "G4058" ? "dove" : "",
            ].join(" "),
          ).includes(term),
        )
      : pool;
  const index = Math.max(
    0,
    matches.findIndex((c) => c.id === id),
  );
  const card = matches[index];
  const studied = pool.filter((c) => records[c.id]).length;
  const previous = card ? (records[card.id]?.days ?? 0) : 0;
  const grades = [
    ["Again", 0],
    ["Hard", Math.min(365, Math.max(1, Math.ceil(previous * 1.2)))],
    ["Good", goodInterval(previous)],
    ["Easy", Math.min(365, Math.max(4, Math.ceil(previous * 3)))],
  ] as const;
  function move(next?: Card) {
    select(next?.id);
    reveal(false);
  }
  function record(target: Card, days: number) {
    const time = Math.floor(Date.now() / 1000) * 1000;
    const next = {
      ...records,
      [target.id]: { days, due: time + interval(days) },
    };
    try {
      localStorage.setItem(key, JSON.stringify(next));
    } catch {
      warn(true);
    }
    if (!mark("cards", target.id)) warn(true);
    setRecords(next);
    tick(time);
  }
  function startRound() {
    search("");
    move();
    play(makeRound(pool, records, Date.now()));
  }
  function rate(days: number) {
    if (!card) return;
    record(card, days);
    if (term) search("");
    const position = pool.indexOf(card);
    move(pool[position + 1] ?? (review ? undefined : pool[0]));
  }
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
        <h1 className="font-serif text-3xl">{titles[mode]}</h1>
        {!!cards.length && (
          <span className="text-sm text-muted-foreground">
            {review
              ? pool.length + " due"
              : studied + " / " + pool.length + " studied"}
          </span>
        )}
      </div>
      {round ? (
        <Play
          questions={round}
          grade={({ card }, correct) =>
            record(
              card,
              correct ? goodInterval(records[card.id]?.days ?? 0) : 0,
            )
          }
          again={startRound}
          exit={() => play(undefined)}
        />
      ) : (
        <>
          {mode === "words" && (
            <div className="flex flex-wrap gap-2 items-center justify-between">
              <div className="inline-flex gap-2 rounded-xl border p-1 text-sm">
                {["All words", "Animals"].map((label, i) => (
                  <button
                    key={label}
                    aria-pressed={animals === (i === 1)}
                    className="inline-flex items-center gap-2 rounded-lg px-4 py-2 aria-pressed:bg-muted aria-pressed:text-primary"
                    onClick={() => {
                      theme(i === 1);
                      search("");
                      move();
                    }}
                  >
                    {i === 1 && <PawPrint size={16} aria-hidden="true" />}
                    {label}
                  </button>
                ))}
              </div>
              {pool.length >= 5 && (
                <button
                  className="inline-flex gap-2 items-center rounded-lg border border-primary/50 py-2 px-3 text-primary text-sm hover:bg-muted"
                  onClick={startRound}
                >
                  <Gamepad2 aria-hidden="true" size={18} />
                  Play 5 words
                </button>
              )}
            </div>
          )}
          {!!pool.length && (
            <input
              type="search"
              className="w-full rounded-lg border bg-card px-4 py-3"
              aria-label="Search cards"
              placeholder={
                mode === "alphabet"
                  ? "Find a letter"
                  : "Greek, English or Strong’s number"
              }
              value={query}
              onChange={(e) => {
                search(e.target.value);
                move();
              }}
            />
          )}
          {card ? (
            <>
              <section
                className="space-y-5 rounded-2xl border bg-card px-4 py-7 text-center"
                aria-live="polite"
              >
                <div className="flex items-center justify-between text-sm text-muted-foreground">
                  <button
                    aria-label="Previous card"
                    className={button}
                    disabled={index === 0}
                    onClick={() => move(matches[index - 1])}
                  >
                    <ChevronLeft size={18} />
                  </button>
                  <span>
                    {index + 1} / {matches.length} · {card.id}
                  </span>
                  <button
                    aria-label="Next card"
                    className={button}
                    disabled={index === matches.length - 1}
                    onClick={() => move(matches[index + 1])}
                  >
                    <ChevronRight size={18} />
                  </button>
                </div>
                <p
                  lang="grc"
                  className="text-4xl leading-relaxed text-scripture sm:text-5xl"
                >
                  {card.greek}
                </p>
                <Listen
                  key={card.id}
                  text={
                    card.id.startsWith("A")
                      ? (names[Number(card.id.slice(1)) - 1] ?? card.greek)
                      : card.greek
                  }
                />
                {shown ? (
                  <div className="space-y-3 border-t pt-5">
                    <Picture id={card.id} />
                    <p className="text-gold">{card.reading}</p>
                    <p className="text-lg">{card.meaning}</p>
                    {card.id === "G4058" && (
                      <p className="text-sm text-primary">
                        Also translated “dove”.
                      </p>
                    )}
                    {card.hint && (
                      <p className="text-sm text-muted-foreground">
                        {card.hint}
                      </p>
                    )}
                    <div className="grid grid-cols-2 gap-2 pt-3 sm:grid-cols-4">
                      {grades.map(([label, days]) => (
                        <button
                          key={label}
                          className={button}
                          onClick={() => rate(days)}
                        >
                          {label}
                          <span className="block text-xs text-muted-foreground">
                            {days
                              ? days + (days === 1 ? " day" : " days")
                              : "10 min"}
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                ) : (
                  <div>
                    <button
                      onClick={() => reveal(true)}
                      className="rounded-lg bg-primary px-6 py-3 font-semibold text-primary-foreground hover:opacity-90"
                    >
                      Reveal answer
                    </button>
                  </div>
                )}
              </section>
            </>
          ) : (
            <p role="status">
              {failed
                ? "Couldn’t load the cards. Go back and try again."
                : !cards.length
                  ? "Loading cards…"
                  : term
                    ? "No cards match your search."
                    : studied
                      ? "You’re up to date. Come back when more cards are due."
                      : "Rate an alphabet or vocabulary card to start your review."}
            </p>
          )}
        </>
      )}
      <p className="text-xs text-muted-foreground">
        {temporary
          ? "Storage unavailable. Progress lasts until you leave this deck."
          : "Progress is saved in this browser."}{" "}
        {mode !== "alphabet" && <CardCredit />}
      </p>
    </div>
  );
}

export function CardCredit() {
  return (
    <>
      Strong’s ·{" "}
      <a className="underline" href="https://github.com/openscriptures/strongs">
        Open Scriptures
      </a>{" "}
      ·{" "}
      <a
        className="underline"
        href="https://creativecommons.org/licenses/by-sa/4.0/"
      >
        CC BY-SA
      </a>
    </>
  );
}
