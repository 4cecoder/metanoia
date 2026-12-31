"use client";

import { useState } from "react";
import { ArrowRight, Check, RotateCcw, Trophy } from "lucide-react";
import { Picture } from "./illustrations";
import type { Question } from "./round";

const primary =
  "inline-flex items-center gap-2 rounded-lg bg-primary px-5 py-3 text-sm font-semibold text-primary-foreground hover:text-primary-foreground hover:opacity-90";

export function Play({
  questions,
  grade,
  again,
  exit,
}: {
  questions: Question[];
  grade: (q: Question, correct: boolean) => void;
  again: () => void;
  exit: () => void;
}) {
  const [step, setStep] = useState(0);
  const [answer, choose] = useState("");
  const [score, setScore] = useState(0);
  const q = questions[step];
  const right = answer === q?.answer;
  const total = questions.length;
  if (!q)
    return (
      <section
        className="space-y-5 rounded-2xl border bg-card p-6 text-center"
        aria-live="polite"
      >
        <Trophy aria-hidden="true" className="mx-auto text-gold" size={42} />
        <h2 className="text-3xl">
          {score} / {total} correct
        </h2>
        <p>
          {score === total
            ? "Perfect round!"
            : "Missed words return for review in 10 minutes."}
        </p>
        <div className="flex flex-wrap items-center justify-center gap-4">
          <button
            className={primary}
            onClick={() => {
              setStep(0);
              setScore(0);
              again();
            }}
          >
            <RotateCcw aria-hidden="true" size={17} />
            Play again
          </button>
          <button onClick={exit}>Back to cards</button>
        </div>
      </section>
    );
  return (
    <section className="space-y-5 rounded-2xl border bg-card p-5 sm:p-7">
      <div className="flex items-center justify-between gap-2 text-sm">
        <span className="eyebrow">
          Word {step + 1} of {total}
        </span>
        <span>{score} correct</span>
        <button className="text-muted-foreground" onClick={exit}>
          Exit round
        </button>
      </div>
      <progress
        className="block h-1.5 w-full accent-primary"
        aria-label="Round progress"
        value={step + Number(!!answer)}
        max={total}
      />
      <p
        key={q.card.id}
        aria-live="polite"
        className="text-center text-4xl leading-relaxed text-scripture"
        lang="grc"
      >
        {q.card.greek}
      </p>
      {!answer ? (
        <fieldset className="space-y-2">
          <legend className="mb-3">Which meaning fits?</legend>
          {q.options.map((option) => (
            <button
              className="block w-full rounded-lg border p-3 text-left hover:bg-muted"
              key={option}
              onClick={() => {
                const correct = option === q.answer;
                choose(option);
                if (correct) setScore(score + 1);
                grade(q, correct);
              }}
            >
              {option}
            </button>
          ))}
        </fieldset>
      ) : (
        <div className="space-y-4 text-center" role="status">
          <Picture id={q.card.id} />
          <h2 className="inline-flex items-center gap-2 text-xl">
            {right ? (
              <>
                <Check size={21} aria-hidden="true" />
                Correct!
              </>
            ) : (
              "Remember this pairing"
            )}
          </h2>
          <p className="text-gold">
            {q.card.reading} · {q.answer}
          </p>
          {!right && q.card.hint && (
            <p className="text-sm text-muted-foreground">{q.card.hint}</p>
          )}
          <button
            className={primary}
            onClick={() => {
              choose("");
              setStep(step + 1);
            }}
          >
            {step + 1 === total ? "See score" : "Next word"}
            <ArrowRight size={16} aria-hidden="true" />
          </button>
        </div>
      )}
    </section>
  );
}
