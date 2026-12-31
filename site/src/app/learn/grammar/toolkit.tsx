"use client";

import { useEffect, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  TableProperties,
  BookOpenText,
  Route,
  Link2,
  ScanText,
  ChartBar,
} from "lucide-react";
import { Listen } from "./cards";

const panel = "space-y-4 rounded-2xl border bg-card p-4 sm:p-6";
const chip =
  "rounded-lg border px-3 py-2 text-sm hover:bg-muted aria-pressed:border-primary aria-pressed:bg-muted aria-pressed:text-primary";
const primary =
  "inline-flex items-center gap-2 rounded-lg bg-primary px-4 py-3 font-semibold text-primary-foreground hover:text-primary-foreground hover:opacity-90";
const topics = [
  ["Articles", "Find the right form of “the”", TableProperties],
  ["Declensions", "See how noun endings change", BookOpenText],
  ["Prepositions", "Trace a path through space", Route],
  ["The word καί", "Follow a connection", Link2],
  ["Guided parsing", "Read one clue at a time", ScanText],
  ["Common words", "Compare frequencies and practice", ChartBar],
] as const;

export function Toolkit({
  back,
  study,
}: {
  back: () => void;
  study: StudyCard;
}) {
  const [topic, open] = useState(-1);
  const [data, setData] = useState<ToolkitData>();
  const [failed, fail] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    fetch((process.env.NEXT_PUBLIC_BASE_PATH ?? "") + "/greek_toolkit.json", {
      signal: controller.signal,
    })
      .then((r) => {
        if (!r.ok) throw new Error();
        return r.json();
      })
      .then(setData)
      .catch(() => {
        if (!controller.signal.aborted) fail(true);
      });
    return () => controller.abort();
  }, []);
  function navigate(index: number) {
    open(index);
    window.scrollTo(0, 0);
  }
  return (
    <article className="mx-auto max-w-2xl space-y-5 leading-7">
      <button
        className="inline-flex items-center gap-2 text-sm text-primary"
        onClick={() => (topic < 0 ? back() : navigate(-1))}
      >
        <ArrowLeft aria-hidden="true" size={17} />
        {topic < 0 ? "Biblical Greek" : "Grammar toolkit"}
      </button>
      {topic < 0 ? (
        <>
          <h1 className="text-4xl">Grammar toolkit</h1>
          <div className="grid gap-3 sm:grid-cols-2">
            {topics.map(([title, subtitle, Icon], i) => (
              <button
                key={title}
                onClick={() => navigate(i)}
                className="flex items-center gap-3 rounded-xl border bg-card p-4 text-left hover:border-primary"
              >
                <Icon
                  className="shrink-0 text-primary"
                  size={22}
                  aria-hidden="true"
                />
                <span>
                  <strong className="block">{title}</strong>
                  <span className="block text-sm text-muted-foreground">
                    {subtitle}
                  </span>
                </span>
                <ArrowRight
                  size={16}
                  aria-hidden="true"
                  className="ml-auto shrink-0"
                />
              </button>
            ))}
          </div>
        </>
      ) : (
        <>
          <h1 className="text-3xl">{topics[topic]?.[0]}</h1>
          {failed ? (
            <p role="alert">
              Couldn’t load the examples. Reopen the toolkit to try again.
            </p>
          ) : !data ? (
            <p role="status">Loading examples…</p>
          ) : (
            <Topic index={topic} data={data} study={study} />
          )}
        </>
      )}
    </article>
  );
}

type StudyCard = (id: string) => void;
type Article = {
  caseName: string;
  hint: string;
  singular: string[];
  plural: string[];
  nounSingular: string;
  nounPlural: string;
  example: string;
  english: string;
};
type Space = Record<
  "id" | "greek" | "meaning" | "phrase" | "english" | "hint",
  string
>;
type Step = {
  word: string;
  question: string;
  choices: string[];
  correct: number;
  why: string;
};
type Parse = { title: string; greek: string; english: string; steps: Step[] };
type Word = {
  id: string;
  greek: string;
  meaning: string;
  count: number;
  forms: string[];
};
type Frequency = {
  id: string;
  title: string;
  total: number;
  tagged: number;
  note: string;
  words: Word[];
};
type ToolkitData = {
  articles: Article[];
  space: Space[];
  parse: Parse[];
  frequency: Frequency[];
};

function Topic({
  index,
  data,
  study,
}: {
  index: number;
  data: ToolkitData;
  study: StudyCard;
}) {
  switch (index) {
    case 0:
      return <Articles rows={data.articles} />;
    case 1:
      return <Declensions rows={data.articles} />;
    case 2:
      return <Spatial items={data.space} />;
    case 3:
      return <Kai />;
    case 4:
      return <Parsing items={data.parse} />;
    default:
      return <FrequencyChart corpora={data.frequency} study={study} />;
  }
}

function Switch({
  options,
  active,
  choose,
  label,
}: {
  options: string[];
  active: number;
  choose: (i: number) => void;
  label: string;
}) {
  return (
    <div role="group" aria-label={label} className="flex flex-wrap gap-2">
      {options.map((o, i) => (
        <button
          className={chip}
          aria-pressed={i === active}
          key={o}
          onClick={() => choose(i)}
        >
          {o}
        </button>
      ))}
    </div>
  );
}

const genders = ["Masculine", "Feminine", "Neuter"];
function Articles({ rows }: { rows: Article[] }) {
  const [number, select] = useState(0);
  const [cell, focus] = useState([0, 0] as [number, number]);
  const key = number ? "plural" : "singular";
  const row = rows[cell[0]]!;
  const article = row[key][cell[1]]!;
  return (
    <>
      <p>
        Greek has several ways to say “the”. Choose a form to see its case,
        gender and number.
      </p>
      <Switch
        label="Grammatical number"
        options={["Singular", "Plural"]}
        active={number}
        choose={select}
      />
      <table className="w-full border-separate border-spacing-1 text-center">
        <caption className="sr-only">Definite article · {key}</caption>
        <thead>
          <tr>
            <th className="text-left text-sm font-normal">Case</th>
            {genders.map((g) => (
              <th
                key={g}
                scope="col"
                className="text-xs font-normal text-muted-foreground sm:text-sm"
              >
                <span className="sm:hidden">{g.slice(0, 3)}.</span>
                <span className="hidden sm:inline">{g}</span>
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={r.caseName}>
              <th scope="row" className="w-1/3 text-left text-sm font-medium">
                {r.caseName}
              </th>
              {r[key].map((form, j) => (
                <td key={j}>
                  <button
                    lang="grc"
                    aria-label={[form, r.caseName, genders[j], key].join(", ")}
                    aria-pressed={cell[0] === i && cell[1] === j}
                    onClick={() => focus([i, j])}
                    className="min-h-11 w-full rounded-lg border bg-card px-1 py-2 text-xl aria-pressed:border-primary aria-pressed:bg-muted aria-pressed:text-primary"
                  >
                    {form}
                  </button>
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <section aria-live="polite" className={panel}>
        <p className="eyebrow">
          {row.caseName} · {genders[cell[1]]} · {key}
        </p>
        <div className="flex flex-wrap items-center gap-4">
          <span lang="grc" className="text-3xl text-gold">
            {article}
          </span>
          <Listen text={article} />
        </div>
        <p>{row.hint}</p>
        <p className="border-t pt-3 text-sm text-muted-foreground">
          Same case with a masculine noun ·{" "}
          <span lang="grc" className="text-lg text-scripture">
            {number ? row.nounPlural : row.nounSingular}
          </span>
        </p>
      </section>
    </>
  );
}

function Declensions({ rows }: { rows: Article[] }) {
  const [index, choose] = useState(0);
  const row = rows[index]!;
  return (
    <>
      <p>
        A noun changes form to show case and number. Its pattern of changes is a{" "}
        <strong>declension</strong>. Follow <span lang="grc">λόγος</span>{" "}
        (“word”) through the second declension.
      </p>
      <Switch
        options={rows.map((r) => r.caseName)}
        active={index}
        choose={choose}
        label="Noun case"
      />
      <section className={panel} aria-live="polite">
        <div className="grid grid-cols-2 divide-x text-center">
          {[row.nounSingular, row.nounPlural].map((phrase, i) => (
            <div key={i} className="space-y-2">
              <p className="eyebrow">{i ? "Plural" : "Singular"}</p>
              <p className="text-xl sm:text-3xl" lang="grc">
                {phrase.split(/(?<=λόγ)/u).map((part, k) =>
                  k ? (
                    <strong
                      className="text-gold underline underline-offset-4"
                      key={k}
                    >
                      {part}
                    </strong>
                  ) : (
                    part
                  ),
                )}
              </p>
            </div>
          ))}
        </div>
        <p>{row.hint}</p>
        <div className="space-y-2 border-t pt-4">
          <p lang="grc" className="text-2xl leading-relaxed text-scripture">
            {row.example}
          </p>
          <p>{row.english}</p>
          <Listen text={row.example} />
        </div>
      </section>
      <p className="text-sm text-muted-foreground">
        Look at both the article and the ending. Other nouns can follow
        different patterns.
      </p>
    </>
  );
}

const paths: Record<string, string> = {
  over: "M29 71Q120 -39 211 71",
  under: "M29 70Q120 180 211 70",
  around: "M153 25A68 54 0 1 1 90 23",
  into: "M25 70H120",
  out: "M120 70H215",
  through: "M25 70H215",
  beside: "M184 115V25",
};

function PositionDiagram({ item }: { item: Space }) {
  const d = paths[item.id];
  return (
    <svg
      role="img"
      aria-label={item.meaning + " relative to the circle"}
      className="mx-auto h-32 w-full max-w-xs"
      viewBox="0 0 240 140"
      fill="none"
    >
      <defs>
        <marker
          id="toolkit-direction"
          markerHeight="6"
          markerWidth="6"
          refX="5"
          refY="3"
          orient="auto"
        >
          <path fill="var(--gold)" d="M0 0 6 3 0 6 1.5 3Z" />
        </marker>
      </defs>
      <circle
        cx="120"
        cy="70"
        r="36"
        fill="var(--selection)"
        stroke="var(--accent)"
        strokeWidth="2.2"
      />
      <circle
        cx="120"
        cy="70"
        r="30"
        stroke="var(--line)"
        strokeDasharray="3 4"
      />
      {d ? (
        <path
          d={d}
          markerEnd="url(#toolkit-direction)"
          stroke="var(--gold)"
          strokeLinecap="round"
          strokeWidth="3.4"
        />
      ) : (
        <circle cx="120" cy="70" r="9" fill="var(--gold)" />
      )}
    </svg>
  );
}

function Spatial({ items }: { items: Space[] }) {
  const [index, choose] = useState(0);
  const item = items[index]!;
  return (
    <>
      <Switch
        label="Spatial relationship"
        options={items.map((s) => s.id)}
        active={index}
        choose={choose}
      />
      <section className={panel + " text-center"} aria-live="polite">
        <PositionDiagram item={item} />
        <p className="text-3xl text-gold" lang="grc">
          {item.greek}
        </p>
        <p>{item.meaning}</p>
        <div className="border-t pt-4 space-y-2">
          <p lang="grc" className="text-2xl">
            {item.phrase}
          </p>
          <p>{item.english}</p>
          <Listen text={item.phrase} />
        </div>
        <p className="text-sm text-muted-foreground">{item.hint}</p>
      </section>
    </>
  );
}

function Question({
  step,
  next,
  label,
}: {
  step: Step;
  next: () => void;
  label: string;
}) {
  const [picked, pick] = useState<number>();
  const right = picked === step.correct;
  return (
    <fieldset className="space-y-3">
      <legend className="mb-2 text-lg font-semibold text-scripture">
        {step.question}
      </legend>
      {step.choices.map((choice, i) => (
        <button
          key={i}
          disabled={right}
          onClick={() => pick(i)}
          aria-pressed={i === picked}
          className={chip + " block w-full text-left disabled:cursor-default"}
        >
          {choice}
        </button>
      ))}
      {picked !== undefined && (
        <div role="status" className="space-y-3 border-t pt-3">
          <p>
            <strong className="text-gold">
              {right ? "Correct. " : "Try once more. "}
            </strong>
            {step.why}
          </p>
          {right && (
            <button className={primary} onClick={next}>
              {label}
              <ArrowRight size={17} aria-hidden="true" />
            </button>
          )}
        </div>
      )}
    </fieldset>
  );
}

const kaiExamples = [
  {
    reference: "Genesis 1:1",
    left: "τὸν οὐρανὸν",
    right: "τὴν γῆν",
    english: "the sky and the earth",
    correct: 0,
    why: "The verb “made” has two objects. The conjunction joins the sky and the earth.",
  },
  {
    reference: "Philippians 2:9",
    left: "Διὸ",
    right: "ὁ Θεὸς αὐτὸν ὑπερύψωσε",
    english: "Therefore God also highly exalted him",
    correct: 1,
    why: "The new action follows the description of humility. Here καί adds emphasis to what God did in response.",
  },
];
function Kai() {
  const [index, choose] = useState(0);
  const [show, translate] = useState(false);
  const ex = kaiExamples[index]!;
  return (
    <>
      <p>
        Read both sides of <span lang="grc">καί</span>. It often joins two
        things. Sometimes it adds emphasis. Before another word you’ll often see{" "}
        <span lang="grc">καὶ</span> with a grave accent.
      </p>
      <section className={panel}>
        <p className="eyebrow">
          {ex.reference} · {index + 1} of {kaiExamples.length}
        </p>
        <p lang="grc" className="text-2xl leading-relaxed text-scripture">
          {ex.left} <strong className="text-gold">καὶ</strong> {ex.right}
        </p>
        <Listen text={[ex.left, "καὶ", ex.right].join(" ")} />
        <Question
          key={index}
          step={{
            word: "καὶ",
            question: "Which reading fits here?",
            choices: ["and", "also"],
            correct: ex.correct,
            why: ex.why,
          }}
          label={index === 0 ? "Next example" : "Start again"}
          next={() => {
            choose(1 - index);
            translate(false);
          }}
        />
        <button
          className="text-sm text-primary"
          aria-expanded={show}
          onClick={() => translate(!show)}
        >
          {show ? "Hide translation" : "Reveal translation"}
        </button>
        {show && <p>{ex.english}</p>}
      </section>
    </>
  );
}

function Parsing({ items }: { items: Parse[] }) {
  const [index, choose] = useState(0);
  const [n, move] = useState(0);
  const item = items[index]!;
  const step = item.steps[n];
  const offset = step ? item.greek.indexOf(step.word) : -1;
  return (
    <>
      <label className="block text-sm text-muted-foreground">
        Example
        <select
          className="mt-1 block w-full rounded-lg border bg-card px-3 py-3 text-base text-foreground"
          value={index}
          onChange={(e) => {
            choose(Number(e.target.value));
            move(0);
          }}
        >
          {items.map((p, i) => (
            <option key={p.title} value={i}>
              {p.title}
            </option>
          ))}
        </select>
      </label>
      <section className={panel}>
        <p className="eyebrow">
          {step ? "Step " + (n + 1) + " of " + item.steps.length : "Complete"}
        </p>
        <p lang="grc" className="text-2xl leading-relaxed">
          {!step || offset < 0 ? (
            item.greek
          ) : (
            <>
              {item.greek.slice(0, offset)}
              <strong className="text-gold">{step.word}</strong>
              {item.greek.slice(offset + step.word.length)}
            </>
          )}
        </p>
        {step ? (
          <>
            {offset < 0 && (
              <p lang="grc" className="text-xl text-gold">
                {step.word}
              </p>
            )}
            <Question
              key={index + "-" + n}
              step={step}
              next={() => move(n + 1)}
              label={
                n + 1 === item.steps.length ? "See translation" : "Next clue"
              }
            />
          </>
        ) : (
          <>
            <p>{item.english}</p>
            <Listen text={item.greek} />
            <div className="flex flex-wrap gap-4">
              <button
                className={primary}
                onClick={() => {
                  choose((index + 1) % items.length);
                  move(0);
                }}
              >
                Next example
              </button>
              <button onClick={() => move(0)}>Try again</button>
            </div>
          </>
        )}
      </section>
    </>
  );
}

function FrequencyChart({
  corpora,
  study,
}: {
  corpora: Frequency[];
  study: StudyCard;
}) {
  const [index, choose] = useState(0);
  const corpus = corpora[index]!;
  return (
    <>
      <Switch
        label="Corpus"
        options={corpora.map((c) => c.id.toUpperCase())}
        active={index}
        choose={choose}
      />
      <h2 className="text-xl">{corpus.title}</h2>
      <WordList key={corpus.id} corpus={corpus} study={study} />
    </>
  );
}

function generateRound(words: Frequency["words"]) {
  const random = [...words];
  for (let i = random.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [random[i], random[j]] = [random[j]!, random[i]!];
  }
  const round = random.slice(0, 5).map((w) => {
    const choices = Array.from(new Set(random.map((r) => r.meaning)))
      .filter((s) => s !== w.meaning)
      .slice(0, 2);
    const correct = Math.floor(Math.random() * (choices.length + 1));
    choices.splice(correct, 0, w.meaning);
    return {
      word: w.greek,
      question: "Which meaning fits?",
      choices,
      correct,
      why: w.greek + " · " + w.meaning,
    };
  });
  return round;
}

function WordList({ corpus, study }: { corpus: Frequency; study: StudyCard }) {
  const [level, setLevel] = useState(0);
  const [selected, select] = useState(0);
  const [quiz, start] = useState<Step[]>();
  const [n, move] = useState(0);
  const count = [10, 25, 50][level]!;
  const words = corpus.words.slice(0, count);
  const sum = words.reduce((total, w) => total + w.count, 0);
  const percent = ((100 * sum) / corpus.total).toFixed(1);
  const page = Math.floor(selected / 5) * 5;
  const word = words[selected]!;
  function play() {
    const round = generateRound(words);
    move(0);
    start(round);
  }
  if (quiz) {
    const step = quiz[n];
    return (
      <section className={panel}>
        {step ? (
          <>
            <p className="eyebrow">
              Top {count} · Word {n + 1} of {quiz.length}
            </p>
            <p className="text-4xl text-scripture" lang="grc">
              {step.word}
            </p>
            <Question
              key={n}
              step={step}
              next={() => move(n + 1)}
              label={n + 1 === quiz.length ? "Finish" : "Next word"}
            />
          </>
        ) : (
          <>
            <h2 className="text-2xl">Five words practiced</h2>
            <button className={primary} onClick={play}>
              Practice again
            </button>
          </>
        )}
        <button
          className="block text-sm text-primary"
          onClick={() => start(undefined)}
        >
          Back to chart
        </button>
      </section>
    );
  }
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Switch
          label="Number of words"
          options={["Top 10", "Top 25", "Top 50"]}
          active={level}
          choose={(i) => {
            setLevel(i);
            select(0);
          }}
        />
        <button className="text-primary" onClick={play}>
          Practice 5 →
        </button>
      </div>
      <p className="text-sm">
        <strong className="text-xl text-gold">{percent}%</strong> of all word
        occurrences come from these {words.length} entries. This measures
        repetition. Understanding also depends on context and grammar.
      </p>
      <section className={panel}>
        <div className="space-y-1">
          {words.slice(page, page + 5).map((w, i) => (
            <button
              key={w.id}
              aria-pressed={page + i === selected}
              onClick={() => select(page + i)}
              className="grid min-h-11 w-full grid-cols-[1.1fr_1fr_auto] items-center gap-3 rounded-lg px-2 text-left hover:bg-muted aria-pressed:bg-muted"
            >
              <span className="text-lg" lang="grc">
                {w.greek}
              </span>
              <span className="h-2 rounded-full bg-muted" aria-hidden="true">
                <span
                  className="block h-full min-w-0.5 rounded-full bg-primary"
                  style={{ width: (w.count / words[0]!.count) * 100 + "%" }}
                />
              </span>
              <span className="min-w-14 text-right text-sm">
                {w.count.toLocaleString()}
              </span>
            </button>
          ))}
        </div>
        <div className="flex items-center justify-between gap-3 text-sm">
          <button
            disabled={!page}
            className="disabled:opacity-40"
            onClick={() => select(page - 5)}
          >
            ← Previous
          </button>
          <span>
            {page + 1}–{Math.min(page + 5, words.length)} of {words.length}
          </span>
          <button
            disabled={page + 5 >= words.length}
            className="disabled:opacity-40"
            onClick={() => select(page + 5)}
          >
            Next →
          </button>
        </div>
        <div className="space-y-2 border-t pt-4" aria-live="polite">
          <p>
            <strong lang="grc" className="text-xl text-gold">
              {word.greek}
            </strong>{" "}
            · {word.meaning}
          </p>
          {!!word.forms.length && (
            <p className="text-sm text-muted-foreground">
              Forms ·{" "}
              <span lang="grc">{word.forms.slice(0, 5).join(" · ")}</span>
            </p>
          )}
          <button
            className="text-sm text-primary"
            onClick={() => study(word.id)}
          >
            Study card {word.id} →
          </button>
        </div>
      </section>
      <details className="text-sm text-muted-foreground">
        <summary className="cursor-pointer">About these counts</summary>
        <p className="mt-2">
          {corpus.tagged.toLocaleString()} tagged words out of{" "}
          {corpus.total.toLocaleString()} total. {corpus.note}
        </p>
      </details>
    </>
  );
}
