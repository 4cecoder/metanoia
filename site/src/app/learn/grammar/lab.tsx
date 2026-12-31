"use client";
import { Toolkit } from "./toolkit";
import { LessonCue } from "./illustrations";
import { Passages } from "./passages";
import { mark, studyStats, lessonKey as progressKey, day } from "./progress";
import { Transfer } from "./transfer";
import Link from "next/link";
import { Cards, getReviewStats, Listen } from "./cards";
import { Daily } from "./daily";
import {
  ArrowRight,
  BookOpen,
  GraduationCap,
  Library,
  RotateCcw,
  Sun,
  BookOpenText,
  ChartNoAxesColumn,
  Shapes,
} from "lucide-react";
import { useEffect, useState } from "react";

type Lesson = Record<
  | "id"
  | "title"
  | "reference"
  | "corpus"
  | "passage"
  | "word"
  | "meaning"
  | "translation"
  | "term"
  | "explanation"
  | "question"
  | "correct"
  | "distractor"
  | "feedback",
  string
>;
type Engine = {
  memory: WebAssembly.Memory;
  input: (slot: number) => number;
  distance: (a: number, b: number) => number;
};

const wasm = process.env.NEXT_PUBLIC_BASE_PATH + "/greek.wasm";
function check(engine: Engine, guess: string, answer: string) {
  const words = [guess.trim(), answer].map((s) => s.normalize("NFD"));
  if (words.some((w) => w.length > 96)) return "Please enter just one word.";
  const [a, b] = words.map((word, i) => {
    new Uint16Array(engine.memory.buffer, engine.input(i), 96).set(
      word.split("").map((c) => c.charCodeAt(0)),
    );
    return word.length;
  });
  const n = engine.distance(a!, b!);
  if (n === 0) return "Correct letters! The printed form is " + answer + ".";
  return n === 1
    ? "One letter away. Check the ending."
    : n + " letter changes to go. Try again.";
}

const modules = [
  "First letters",
  "Read a word",
  "Sentence roles",
  "How verbs work",
  "Time and commands",
  "More verb forms",
  "Reading practice",
  "Reading the structure",
  "Particles and connections",
  "Conjugating verbs",
  "Translate into English",
];
type Page =
  | "menu"
  | "report"
  | "toolkit"
  | "passages"
  | "thoughtReview"
  | "modules"
  | "lesson"
  | "quiz"
  | "feedback"
  | "spell"
  | "explain"
  | "alphabet"
  | "words"
  | "review"
  | "daily";

const primary =
  "rounded-lg bg-primary text-primary-foreground hover:text-primary-foreground font-semibold py-3 px-5";
const panel = "rounded-2xl bg-card border p-6 sm:p-8 space-y-5";
function Spelling({ lesson }: { lesson: Lesson }) {
  const [guess, type] = useState("");
  const [result, show] = useState("");
  const [engine, load] = useState<Engine | null>(null);
  const [failed, fail] = useState(false);
  useEffect(() => {
    fetch(wasm)
      .then((r) => r.arrayBuffer())
      .then((bytes) => WebAssembly.instantiate(bytes))
      .then(({ instance }) => load(instance.exports as unknown as Engine))
      .catch(() => fail(true));
  }, []);
  return (
    <form
      className={panel}
      onSubmit={(e) => {
        e.preventDefault();
        if (engine) show(check(engine, guess, lesson.word));
      }}
    >
      <label htmlFor="spelling" className="text-xl">
        Copy{" "}
        <strong lang="grc" className="text-gold">
          {lesson.word}
        </strong>{" "}
        · {lesson.meaning}
      </label>
      <div className="flex gap-2">
        <input
          lang="el"
          required
          autoComplete="off"
          id="spelling"
          className="min-w-0 flex-1 rounded-lg border p-3 text-xl"
          value={guess}
          onChange={(e) => {
            type(e.target.value);
            show("");
          }}
        />
        <button disabled={!engine} className={primary}>
          Check
        </button>
      </div>
      <div className="flex flex-wrap gap-1">
        {Array.from("αβγδεζηθικλμνξοπρσςτυφχψω").map((l) => (
          <button
            type="button"
            onClick={() => {
              type(guess + l);
              show("");
            }}
            className="rounded border w-10 h-11 font-serif text-xl"
            key={l}
          >
            {l}
          </button>
        ))}
        <button
          type="button"
          className="px-3"
          onClick={() => {
            type("");
            show("");
          }}
        >
          Clear
        </button>
      </div>
      <p role="status">
        {failed
          ? "Spelling practice needs WebAssembly."
          : result || "Accents are optional. Type ι for iota subscript."}
      </p>
      <a className="text-sm text-primary" download href={wasm}>
        Download WebAssembly
      </a>
    </form>
  );
}

export function Lab({ lessons }: { lessons: Lesson[] }) {
  const [page, set] = useState<Page>("menu");
  const [index, select] = useState(0);
  const [initial, startCard] = useState<string>();
  const [passed, pass] = useState(false);
  const [done, save] = useState<string[]>([]);
  const [stats, update] = useState({ due: 0, studied: 0 });
  const [today, updateStudy] = useState<ReturnType<typeof studyStats>>();
  useEffect(() => {
    if (page !== "menu" && page !== "report") return;
    const refresh = () => {
      updateStudy(studyStats());
      update(getReviewStats());
    };
    const frame = requestAnimationFrame(refresh);
    const timer = setInterval(refresh, 30_000);
    window.addEventListener("focus", refresh);
    return () => {
      cancelAnimationFrame(frame);
      clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [page]);
  const [volatile, warn] = useState(false);
  function go(p: Page) {
    set(p);
    window.scrollTo(0, 0);
  }
  function back() {
    history.replaceState(null, "", location.pathname);
    startCard(undefined);
    update(getReviewStats());
    go("menu");
  }
  function study(id: string) {
    startCard(id);
    go(id.startsWith("A") ? "alphabet" : "words");
  }
  useEffect(() => {
    const restore = () => {
      try {
        const list = JSON.parse(localStorage.getItem(progressKey) || "[]");
        if (Array.isArray(list))
          save(lessons.map((l) => l.id).filter((id) => list.includes(id)));
      } catch {
        warn(true);
      }
      update(getReviewStats());
      const id = location.hash.slice(1);
      if (/^[GA]\d+$/.test(id)) {
        startCard(id);
        set(id.startsWith("A") ? "alphabet" : "words");
      }
    };
    const frame = requestAnimationFrame(restore);
    window.addEventListener("hashchange", restore);
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("hashchange", restore);
    };
  }, [lessons]);
  const l = lessons[index]!;
  const next = lessons.findIndex((item) => !done.includes(item.id));
  function begin(i: number) {
    select(i);
    go("lesson");
  }
  function answer(s: string) {
    const right = s === l.correct;
    pass(right);
    if (right && !mark("lessons", l.id)) warn(true);
    if (right && !done.includes(l.id)) {
      const updated = [...done, l.id];
      save(updated);
      try {
        localStorage.setItem(progressKey, JSON.stringify(updated));
      } catch {
        warn(true);
      }
    }
    go("feedback");
  }
  const pos = l.passage.indexOf(l.word);
  const options = [l.correct, l.distractor];
  if (index % 2) options.reverse();
  const menu = [
    [
      "passages",
      "Passage study",
      today?.due ? today.due + " thoughts due" : "Read in context",
      BookOpenText,
    ],
    ["report", "Daily report", "Practice & progress", ChartNoAxesColumn],
    ["alphabet", "Alphabet", "24 letters", BookOpen],
    ["daily", "Today’s Greek", "Word & verse", Sun],
    ["words", "Vocabulary", "5,523 Greek words", Library],
    [
      "review",
      "Card review",
      stats.due + " due · " + stats.studied + " studied",
      RotateCcw,
    ],
  ] as const;
  if (page === "toolkit") return <Toolkit back={back} study={study} />;
  if (page === "passages" || page === "thoughtReview")
    return <Passages back={back} review={page === "thoughtReview"} />;
  if (page === "report") {
    const activities = [
      ["Lessons completed", today?.report?.lessons],
      ["Cards graded", today?.report?.cards],
      ["Thoughts practiced", today?.report?.units],
    ] as const;
    return (
      <article className="mx-auto max-w-xl space-y-5">
        <button className="text-primary" onClick={back}>
          ← Biblical Greek
        </button>
        <h1 className="text-4xl">Daily report</h1>
        <section className={panel}>
          <p className="eyebrow">
            Today ·{" "}
            {new Date().toLocaleDateString(undefined, {
              month: "long",
              day: "numeric",
            })}
          </p>
          <dl className="divide-y">
            {activities.map(([label, items]) => (
              <div key={label} className="flex justify-between gap-4 py-3">
                <dt>{label}</dt>
                <dd className="font-semibold text-gold">
                  {items?.length ?? 0}
                </dd>
              </div>
            ))}
          </dl>
          <p className="text-sm text-muted-foreground">
            Each item counts once per day in this browser.
          </p>
        </section>
        <h2 className="text-xl">Due now</h2>
        <div className="grid grid-cols-2 gap-3">
          <button
            className="rounded-xl border bg-card p-4"
            onClick={() => go("review")}
          >
            Cards · {stats.due}
          </button>
          <button
            className="rounded-xl border bg-card p-4"
            onClick={() => go(today?.due ? "thoughtReview" : "passages")}
          >
            Thoughts · {today?.due ?? 0}
          </button>
        </div>
        {!!today?.recent.length && (
          <section className={panel}>
            <h2 className="text-xl">Recent study days</h2>
            {today.recent.map(([n, r]) => (
              <div
                key={n}
                className="flex flex-wrap justify-between gap-2 text-sm"
              >
                <time>
                  {new Date(Number(n) * day).toLocaleDateString(undefined, {
                    timeZone: "UTC",
                    month: "short",
                    day: "numeric",
                    year: "numeric",
                  })}
                </time>
                <span className="text-muted-foreground">
                  {r.lessons.length} lessons · {r.cards.length} cards ·{" "}
                  {r.units.length} thoughts
                </span>
              </div>
            ))}
          </section>
        )}
      </article>
    );
  }
  if (page === "words" || page === "alphabet" || page === "review")
    return <Cards mode={page} initialId={initial} back={back} />;
  if (page === "daily") return <Daily study={study} back={back} />;
  return (
    <article className="mx-auto max-w-2xl space-y-6 leading-7">
      {volatile && <p>Progress is available for this visit only.</p>}
      {page === "menu" ? (
        <>
          <div className="flex items-center justify-between">
            <p className="eyebrow">Learning studio</p>
            <Link className="text-sm" href="/learn">
              Reading guide →
            </Link>
          </div>
          <h1 className="text-4xl sm:text-5xl">Biblical Greek</h1>
          <section className={panel}>
            <div className="flex items-center justify-between gap-3">
              <span className="flex items-center gap-2 text-primary">
                <GraduationCap />
                Grammar
              </span>
              <span className="text-sm">
                {done.length} / {lessons.length} lessons
              </span>
            </div>
            <progress
              className="block h-1.5 w-full accent-primary"
              value={done.length}
              max={lessons.length}
            />
            <h2 className="text-2xl">
              {next < 0 ? "All lessons complete" : lessons[next]!.title}
            </h2>
            <div className="flex items-center flex-wrap gap-5">
              <button
                className={primary}
                onClick={() => begin(Math.max(next, 0))}
              >
                {next < 0
                  ? "Practice again"
                  : done.length
                    ? "Continue"
                    : "Start here"}
              </button>
              <button onClick={() => go("modules")}>All modules →</button>
              <button
                className="inline-flex items-center gap-2 text-primary"
                onClick={() => go("toolkit")}
              >
                <Shapes size={18} aria-hidden="true" />
                Grammar toolkit
              </button>
            </div>
          </section>
          <div className="grid gap-3 sm:grid-cols-2">
            {menu.map(([mode, name, caption, Icon]) => (
              <button
                key={mode}
                onClick={() => go(mode)}
                className="flex items-center gap-4 rounded-2xl border bg-card px-5 py-4 text-left"
              >
                <Icon className="text-primary" />
                <span>
                  {name}
                  <small className="block text-muted-foreground">
                    {caption}
                  </small>
                </span>
                <ArrowRight className="ml-auto" size={16} />
              </button>
            ))}
          </div>
          <Transfer
            onImport={(ids) => {
              save(lessons.map((l) => l.id).filter((id) => ids.includes(id)));
              updateStudy(studyStats());
              update(getReviewStats());
            }}
          />
        </>
      ) : (
        <>
          <button className="text-primary" onClick={back}>
            ← Biblical Greek
          </button>
          {page === "modules" ? (
            <>
              <h1 className="text-3xl">Choose a module</h1>
              {modules.slice(0, Math.ceil(lessons.length / 4)).map((m, n) => {
                const group = lessons.slice(n * 4, n * 4 + 4);
                return (
                  <details key={m} className="rounded-lg border bg-card p-4">
                    <summary className="cursor-pointer">
                      {n + 1}. {m} ·{" "}
                      {group.filter((item) => done.includes(item.id)).length}/4
                    </summary>
                    {group.map((item, i) => (
                      <button
                        key={item.id}
                        className="mt-3 block text-left text-primary"
                        onClick={() => begin(n * 4 + i)}
                      >
                        {done.includes(item.id) ? "✓ " : ""}
                        {item.title}
                      </button>
                    ))}
                  </details>
                );
              })}
            </>
          ) : (
            <>
              <p className="eyebrow">
                {modules[Math.floor(index / 4)]} · {(index % 4) + 1} of 4
              </p>
              <h1 className="text-3xl">{l.title}</h1>
              {page === "lesson" && (
                <section className={panel}>
                  <p className="text-sm">
                    {l.corpus} · {l.reference}
                  </p>
                  <p
                    lang="grc"
                    className="font-serif text-3xl leading-relaxed text-scripture"
                  >
                    {l.passage.slice(0, pos)}
                    <strong className="text-gold">{l.word}</strong>
                    {l.passage.slice(pos + l.word.length)}
                  </p>
                  <p>{l.translation}</p>
                  <Listen text={l.word} />
                  <div>
                    <button className={primary} onClick={() => go("explain")}>
                      Explore {l.word}
                    </button>
                  </div>
                </section>
              )}
              {page === "explain" && (
                <section className={panel}>
                  <p className="font-serif text-2xl">
                    {l.word} · {l.meaning}
                  </p>
                  <h2 className="text-xl">{l.term}</h2>
                  <LessonCue id={l.id} />
                  <p>{l.explanation}</p>
                  <button className={primary} onClick={() => go("quiz")}>
                    Try a question
                  </button>
                </section>
              )}
              {page === "quiz" && (
                <section className={panel}>
                  <p lang="grc" className="font-serif text-2xl">
                    {l.passage}
                  </p>
                  <p>{l.question}</p>
                  {options.map((o) => (
                    <button
                      className="block w-full rounded-lg border p-3 text-left"
                      key={o}
                      onClick={() => answer(o)}
                    >
                      {o}
                    </button>
                  ))}
                </section>
              )}
              {page === "feedback" && (
                <section className={panel}>
                  <h2 className="text-2xl">
                    {passed ? "Correct!" : "Take another look"}
                  </h2>
                  <p>{l.feedback}</p>
                  <div className="flex flex-wrap gap-4">
                    <button
                      className={primary}
                      onClick={() =>
                        passed
                          ? index === lessons.length - 1
                            ? back()
                            : begin(index + 1)
                          : go("explain")
                      }
                    >
                      {passed
                        ? index === lessons.length - 1
                          ? "Finish"
                          : "Next lesson"
                        : "Review the clue"}
                    </button>
                    <button onClick={() => go("spell")}>
                      Practice spelling
                    </button>
                  </div>
                </section>
              )}
              {page === "spell" && <Spelling lesson={l} />}
              {page !== "lesson" && (
                <button
                  onClick={() =>
                    go(
                      page === "spell"
                        ? "feedback"
                        : page === "feedback"
                          ? "quiz"
                          : page === "quiz"
                            ? "explain"
                            : "lesson",
                    )
                  }
                >
                  ← Previous step
                </button>
              )}
            </>
          )}
        </>
      )}
    </article>
  );
}
