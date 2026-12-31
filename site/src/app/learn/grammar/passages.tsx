"use client";

import { useEffect, useState } from "react";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { Listen } from "./cards";
import { mark, readStudy, type Study } from "./progress";

type Unit = Record<
  | "reference"
  | "greek"
  | "english"
  | "idea"
  | "word"
  | "lemma"
  | "strong"
  | "parse"
  | "clue"
  | "question"
  | "correct"
  | "distractor"
  | "feedback",
  string
>;
type Passage = {
  id: string;
  title: string;
  reference: string;
  summary: string;
  units: Unit[];
};
type Step =
  "whole" | "read" | "meaning" | "form" | "practice" | "feedback" | "complete";
type Position = { passage: Passage; index: number; review: boolean };
const panel = "space-y-5 rounded-2xl border bg-card p-5 sm:p-8";
const primary =
  "rounded-lg bg-primary px-5 py-3 font-semibold text-primary-foreground hover:opacity-90";
const unitId = (p: Passage, i: number) => p.id + ":" + i;
function completed(p: Passage, study: Study) {
  return p.units.filter((_, i) => study.completedUnits.includes(unitId(p, i)))
    .length;
}

function Greek({ unit }: { unit: Unit }) {
  const i = unit.greek.normalize("NFC").indexOf(unit.word.normalize("NFC"));
  const text = unit.greek.normalize("NFC");
  return (
    <p lang="grc" className="text-3xl leading-relaxed text-scripture">
      {i < 0 ? (
        text
      ) : (
        <>
          {text.slice(0, i)}
          <strong className="text-gold">{unit.word}</strong>
          {text.slice(i + unit.word.normalize("NFC").length)}
        </>
      )}
    </p>
  );
}

export function Passages({
  back,
  review = false,
}: {
  back: () => void;
  review?: boolean;
}) {
  const [passages, load] = useState<Passage[]>([]);
  const [failed, fail] = useState(false);
  const [progress, save] = useState<Study>();
  const [volatile, warn] = useState(false);
  const [now, tick] = useState(0);
  const [position, setPosition] = useState<Position>();
  const [step, setStep] = useState<Step>("whole");
  const [correct, setCorrect] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    fetch((process.env.NEXT_PUBLIC_BASE_PATH ?? "") + "/greek_passages.json", {
      signal: controller.signal,
    })
      .then((r) => {
        if (!r.ok) throw new Error();
        return r.json();
      })
      .then((data: Passage[]) => {
        if (
          !Array.isArray(data) ||
          !data.length ||
          data.some((p) => !p.units?.length)
        )
          throw new Error();
        const restored = readStudy();
        load(data);
        save(restored);
        tick(Date.now());
        if (review) {
          const first = findDue(data, restored, Date.now())[0];
          if (first) {
            setPosition(first);
            setStep("practice");
          }
        }
      })
      .catch(() => {
        if (!controller.signal.aborted) fail(true);
      });
    const timer = window.setInterval(() => tick(Date.now()), 30000);
    return () => {
      controller.abort();
      clearInterval(timer);
    };
  }, [review]);
  function go(next: Step) {
    setStep(next);
    window.scrollTo(0, 0);
  }
  function start(pos: Position) {
    setPosition(pos);
    go(pos.review ? "practice" : "whole");
  }
  function list() {
    setPosition(undefined);
    go("whole");
  }
  const due = progress ? findDue(passages, progress, now) : [];
  const heading = (
    <button
      className="inline-flex items-center gap-2 text-sm text-primary"
      onClick={position ? list : back}
    >
      <ArrowLeft size={16} />
      {position ? "All passages" : "Greek school"}
    </button>
  );
  return (
    <article className="mx-auto max-w-2xl space-y-5 leading-7">
      {heading}
      {volatile && (
        <p role="status">
          Storage is unavailable. Progress lasts until you leave passage study.
        </p>
      )}
      {!progress ? (
        <p role="status">
          {failed
            ? "Couldn’t load these readings. Go back and try again."
            : "Loading passages…"}
        </p>
      ) : !position ? (
        <>
          <h1 className="text-4xl">Passage study</h1>
          <p>Read a whole passage, then unpack one thought at a time.</p>
          {due[0] && (
            <button className={primary} onClick={() => start(due[0]!)}>
              Review due thoughts · {due.length}
            </button>
          )}
          <div className="space-y-3">
            {passages.map((p) => {
              const count = completed(p, progress);
              const nextIncomplete = p.units.findIndex(
                (_, i) => !progress.completedUnits.includes(unitId(p, i)),
              );
              const resume =
                progress.resume[p.id] ?? Math.max(0, nextIncomplete);
              return (
                <button
                  key={p.id}
                  className="flex w-full items-center justify-between gap-3 rounded-xl border bg-card p-5 text-left"
                  onClick={() =>
                    start({
                      passage: p,
                      index: p.units[resume] ? resume : 0,
                      review: false,
                    })
                  }
                >
                  <span>
                    <span className="eyebrow">{p.reference}</span>
                    <span className="block text-xl text-scripture">
                      {p.title}
                    </span>
                    <span className="text-sm text-muted-foreground">
                      {count === p.units.length
                        ? "Complete"
                        : count + " / " + p.units.length + " thoughts"}
                    </span>
                  </span>
                  <ArrowRight className="shrink-0 text-primary" />
                </button>
              );
            })}
          </div>
        </>
      ) : (
        <Reading
          key={unitId(position.passage, position.index)}
          {...{ position, step, go, progress, correct, due, start, list }}
          answer={(right) => {
            const { passage, index, review } = position;
            const id = unitId(passage, index);
            const data = volatile ? progress : readStudy();
            const old = data.units[id];
            const time = Math.floor(Date.now() / 1000) * 1000;
            const isDue = old && old.due <= time;
            const days = right
              ? isDue
                ? Math.min(90, Math.max(1, old.days * 2))
                : 1
              : 0;
            // Practicing ahead of schedule cannot postpone an existing review.
            const next =
              right && old && !isDue
                ? old
                : {
                    days,
                    due: time + (days ? days * 86400000 : 600000),
                  };
            const resume = { ...data.resume };
            if (!review)
              resume[passage.id] = right
                ? (index + 1) % passage.units.length
                : index;
            const updated = {
              ...data,
              completedUnits:
                right && !data.completedUnits.includes(id)
                  ? [...data.completedUnits, id]
                  : data.completedUnits,
              resume,
              units: { ...data.units, [id]: next },
            };
            if (!mark("units", id, updated)) warn(true);
            save(updated);
            tick(time);
            setCorrect(right);
            go("feedback");
          }}
          next={() => {
            if (position.review) {
              if (due[0]) start(due[0]);
              else go("complete");
            } else if (position.index + 1 < position.passage.units.length) {
              setPosition({ ...position, index: position.index + 1 });
              go("read");
            } else go("complete");
          }}
        />
      )}
    </article>
  );
}

function findDue(passages: Passage[], data: Study, now: number) {
  return passages
    .flatMap((passage) =>
      passage.units.map((_, index) => ({ passage, index, review: true })),
    )
    .filter(
      ({ passage, index }) =>
        (data.units[unitId(passage, index)]?.due ?? Infinity) <= now,
    );
}

function Reading({
  position,
  step,
  go,
  progress,
  correct,
  due,
  start,
  list,
  answer,
  next,
}: {
  position: Position;
  step: Step;
  go: (s: Step) => void;
  progress: Study;
  correct: boolean;
  due: Position[];
  start: (p: Position) => void;
  list: () => void;
  answer: (right: boolean) => void;
  next: () => void;
}) {
  const { passage: p, index, review } = position;
  const unit = p.units[index]!;
  const saved = progress.units[unitId(p, index)];
  const options = [unit.correct, unit.distractor];
  if (index % 2) options.reverse();
  const whole = step === "whole" || step === "complete";
  const [compare, show] = useState(false);
  const [cuts, markCuts] = useState<number[]>([]);
  const words = p.units.flatMap((unit, i) => {
    const tokens = unit.greek.trim().split(/\s+/);
    return tokens.map((word, j) => ({
      word,
      suggested: j === tokens.length - 1 && i < p.units.length - 1,
    }));
  });
  return (
    <>
      <p className="eyebrow">
        {review ? "Review · " : ""}
        {whole ? p.reference : unit.reference}
        {!whole && " · Thought " + (index + 1) + " of " + p.units.length}
      </p>
      <h1 className="text-3xl">
        {step === "complete"
          ? review
            ? "Review complete"
            : "Read it together"
          : p.title}
      </h1>
      <section className={panel} aria-live="polite">
        {whole ? (
          <>
            {review ? (
              <p>You’ve practiced all the thoughts due now.</p>
            ) : (
              <>
                {step === "whole" ? (
                  <>
                    <p className="text-sm text-muted-foreground">
                      {compare
                        ? "Your breaks appear in gold. Blue strokes show one possible reading. Other divisions can make sense too."
                        : "Tap the final word of each thought to mark a pause. Tap again to undo."}
                    </p>
                    <p
                      lang="grc"
                      className="text-2xl leading-loose text-scripture"
                    >
                      {words.map(({ word, suggested }, i) => (
                        <span key={i}>
                          {i === words.length - 1 ? (
                            word
                          ) : (
                            <button
                              disabled={compare}
                              aria-pressed={cuts.includes(i)}
                              className="rounded-sm px-1 aria-pressed:bg-muted aria-pressed:text-gold disabled:cursor-default"
                              onClick={() =>
                                markCuts(
                                  cuts.includes(i)
                                    ? cuts.filter((n) => n !== i)
                                    : [...cuts, i],
                                )
                              }
                            >
                              {word}
                            </button>
                          )}
                          {cuts.includes(i) && (
                            <span className="text-gold"> /</span>
                          )}
                          {compare && suggested && (
                            <span className="text-primary"> |</span>
                          )}{" "}
                        </span>
                      ))}
                    </p>
                    <button
                      className="block text-primary"
                      onClick={() => show(!compare)}
                    >
                      {compare ? "Edit my breaks" : "Compare thought breaks"}
                    </button>
                  </>
                ) : (
                  <p
                    lang="grc"
                    className="text-2xl leading-loose text-scripture"
                  >
                    {p.units.map((u) => u.greek).join(" ")}
                  </p>
                )}
                <Listen text={p.units.map((u) => u.greek).join(" ")} />
                {(step === "complete" || compare) && <p>{p.summary}</p>}
                {step === "whole" && !compare && (
                  <p className="text-sm text-muted-foreground">
                    The guided reading suggests one way to divide the passage.
                  </p>
                )}
                {step === "complete" && (
                  <details>
                    <summary className="cursor-pointer text-primary">
                      Read the translation
                    </summary>
                    <p className="pt-3">
                      {p.units.map((u) => u.english).join(" ")}
                    </p>
                  </details>
                )}
              </>
            )}
            {step === "whole" ? (
              <div className="flex flex-wrap gap-4">
                <button className={primary} onClick={() => go("read")}>
                  {index
                    ? "Resume thought " + (index + 1)
                    : "Start with the first thought"}
                </button>
                {index > 0 && (
                  <button
                    onClick={() => {
                      start({ ...position, index: 0 });
                      go("read");
                    }}
                  >
                    From the beginning
                  </button>
                )}
              </div>
            ) : (
              <button className={primary} onClick={list}>
                Choose a passage
              </button>
            )}
          </>
        ) : (
          <>
            <Greek unit={unit} />
            {step === "read" && (
              <>
                <Listen text={unit.greek} />
                <p>What does this thought add to the passage?</p>
                <button className={primary} onClick={() => go("meaning")}>
                  Reveal translation
                </button>
              </>
            )}
            {step === "meaning" && (
              <>
                <p className="font-serif text-xl">{unit.english}</p>
                <p className="border-t pt-4">{unit.idea}</p>
                <button className={primary} onClick={() => go("form")}>
                  Explore <span lang="grc">{unit.word}</span>
                </button>
              </>
            )}
            {step === "form" && (
              <>
                <div>
                  <p className="eyebrow">Dictionary form · {unit.strong}</p>
                  <p lang="grc" className="mt-2 text-2xl">
                    {unit.lemma}
                  </p>
                </div>
                <p>{unit.parse}</p>
                <p className="border-l-2 border-gold pl-4">
                  <strong className="text-gold">Memory cue</strong>
                  <br />
                  {unit.clue}
                </p>
                <button className={primary} onClick={() => go("practice")}>
                  Practice this form
                </button>
              </>
            )}
            {step === "practice" && (
              <>
                <h2 className="text-xl">{unit.question}</h2>
                {options.map((option) => (
                  <button
                    className="block w-full rounded-lg border p-3 text-left hover:bg-muted"
                    key={option}
                    onClick={() => answer(option === unit.correct)}
                  >
                    {option}
                  </button>
                ))}
              </>
            )}
            {step === "feedback" && (
              <>
                <h2 className="text-2xl">
                  {correct ? "Correct!" : "Take another look"}
                </h2>
                <p>{unit.feedback}</p>
                {saved && (
                  <p className="text-sm text-muted-foreground">
                    Next review ·{" "}
                    {new Date(saved.due).toLocaleString(undefined, {
                      month: "short",
                      day: "numeric",
                      hour: "numeric",
                      minute: "2-digit",
                    })}
                  </p>
                )}
                <button
                  className={primary}
                  onClick={correct ? next : () => go("form")}
                >
                  {!correct
                    ? "Review the form"
                    : review
                      ? due.length
                        ? "Next review"
                        : "Finish review"
                      : index + 1 === p.units.length
                        ? "Finish passage"
                        : "Next thought"}
                </button>
              </>
            )}
          </>
        )}
      </section>
      {!whole && (
        <details>
          <summary className="cursor-pointer text-sm text-primary">
            See the whole passage
          </summary>
          <p lang="grc" className="mt-3 text-xl leading-loose">
            {p.units.map((u, i) => (
              <span key={i} className={i === index ? "text-gold" : ""}>
                {u.greek}{" "}
              </span>
            ))}
          </p>
        </details>
      )}
    </>
  );
}
