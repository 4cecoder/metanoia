import type { ReactNode } from "react";

// Fixed pigments on a dark ground keep the miniature drawings legible in both themes.
const ink = "#162339",
  ivory = "#fff0ca",
  blue = "#92dff6",
  jade = "#50d8ba",
  gold = "#ffbf60";
function Miniature({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <svg
      viewBox="0 0 160 114"
      role="img"
      aria-label={label}
      className="mx-auto h-auto w-36 max-w-full"
      fill="none"
      stroke={ink}
      strokeWidth="2.3"
      strokeLinejoin="round"
      strokeLinecap="round"
    >
      <circle
        cx="80"
        cy="57"
        r="52"
        fill={ink}
        stroke="#486072"
        strokeWidth="1.5"
      />
      <circle
        cx="80"
        cy="57"
        r="46"
        stroke={blue}
        strokeWidth=".7"
        opacity=".2"
        strokeDasharray="2 4"
      />
      <path
        d="M45 19v10m-5-5h10m61 51v8m-4-4h8"
        stroke={gold}
        strokeWidth="1.7"
      />
      <path d="M32 70h.1M118 27h.1M104 17h.1" stroke={blue} strokeWidth="3" />
      {children}
    </svg>
  );
}

function Lamb() {
  return (
    <>
      <path d="M44 92h74M54 97h26m8 0h9" stroke={jade} strokeWidth="1.5" />
      <path d="M53 68v22h8l5-22M88 69l4 21h8V68" fill="#d4ae89" />
      <path
        d="M43 56q-14-7-14 3t16 4M48 69q-11-5-6-16-2-13 12-14 9-11 19-4 11-6 18 4l14 18q6 14-8 16-10 10-20 3-12 8-20-1-7 2-9-6Z"
        fill={ivory}
      />
      <path d="M53 57q-2-9 8-7 5-7 10-1m-8 15q7 6 13-1" stroke="#bc805f" />
      <path
        d="M86 41Q61 31 74 47q7 7 15 2m21-10q23-16 17 2-2 8-15 7"
        fill="#f0b18e"
      />
      <path
        d="M84 38q18-13 30 0l-1 11q-3 15-13 15-13-2-16-26Z"
        fill="#f0c598"
      />
      <path
        d="M82 40q-6-10 6-11 3-11 13-6 11-5 14 7 10 8-1 12-5 4-10-2-9 7-14 0Z"
        fill={ivory}
      />
      <path d="M94 48v1m13-1v1" strokeWidth="3.8" />
      <path d="M99 54h4l-2 2z" fill={ink} />
      <path d="M37 89l-5-8m6 7 3-9m72 10 5-6" stroke={jade} />
    </>
  );
}

function Sheep() {
  return (
    <>
      <path
        d="M57 37Q40 22 30 38T45 60m58-23q16-15 27 1t-15 22"
        fill="#eda783"
      />
      <path
        d="M51 31q-2-15 14-13 14-12 27 0 15-5 17 13 16 5 10 20 13 14 0 26-3 16-18 13-7 13-21 6-12 9-22-6-16 3-18-14-13-10 0-24-5-17 11-21Z"
        fill={ivory}
      />
      <path d="M53 47q-2-20 27-18t27 18l-8 29Q80 97 61 76Z" fill="#46576b" />
      <path
        d="M51 44q-10-9 2-17 5-9 15-5 10-9 21 0 13-4 16 6 13 4 4 16-5 5-12-1-8 8-18 1-9 7-15 0-6 4-13 0Z"
        fill={ivory}
      />
      <path
        d="M64 57q3-4 7 0m18 0q4-4 7 0m-21 9h10l-5 4zM80 70v4m-6 1q6 3 12 0"
        stroke={ivory}
        strokeWidth="2"
      />
      <path
        d="M49 68q-6 6 2 11m57-11q7 7 0 11M75 31q5-8 11 0"
        stroke="#c78e63"
      />
    </>
  );
}

function Dove() {
  return (
    <>
      <path
        d="M81 53Q75 25 51 11q-3 17 4 28l-9-5q-2 12 11 21Z"
        fill="#97bdcb"
      />
      <path
        d="M100 39q10-10 22 4l11 4-12 4Q104 82 76 76L43 95l2-9-11 2 4-9-14-2 39-17Z"
        fill="#f5f4e6"
      />
      <path d="M106 44q2-3 4 0-2 4-4 0Z" fill={ink} />
      <path d="M120 42l13 5-13 4Z" fill={gold} />
      <path
        d="M93 58Q76 30 24 29q7 12 20 16l-14-1q5 10 21 13l-10 1q7 12 31 12 10 0 16-5"
        fill="#d9eced"
      />
      <path
        d="M46 45q15 3 24 11m-17 1 11 4M55 79l-10 7"
        stroke="#7599b4"
        strokeWidth="1.7"
      />
      <path d="M126 47q-8 16 7 27" stroke={jade} />
      <path
        d="M125 58q4-10 16-7-3 10-16 7m3 8q-12-9-18 0 10 6 18 0"
        fill={jade}
        strokeWidth="1.3"
      />
    </>
  );
}

function Fish() {
  return (
    <>
      <path
        d="M44 88q9 6 20 0t20 0 20 0m-47 7q7 5 16 1M98 24a5 5 0 1 0 0-.1M114 32a3 3 0 1 0 0-.1"
        stroke={blue}
        strokeWidth="1.5"
      />
      <path
        d="M44 55Q35 37 15 38q11 17 0 38 24-1 32-15M55 43q9-20 30-24l15 22m-34 31 11 13 14-10"
        fill={gold}
      />
      <path d="M40 58q54-51 96 0-42 49-96 0Z" fill={jade} />
      <path d="M44 59q43 13 86 1-39 37-86-1Z" fill={ivory} stroke="none" />
      <path
        d="M103 39q-17 18 1 37M129 64q-7 0-9-4M56 51l5 6-5 5m12-17 5 6-5 6m12-16 5 6-5 6M38 57l-11-6m10 10-11 5"
        strokeWidth="1.8"
      />
      <path d="M91 58 73 68q12 5 18-10Z" fill={gold} />
      <circle cx="113" cy="51" r="5" fill={ivory} />
      <circle cx="114" cy="51" r="2" fill={ink} />
    </>
  );
}

function Lion() {
  return (
    <>
      <path
        d="m80 5 14 8 15-1 7 12 13 8-2 15 9 14-12 10-4 16-16 5-10 12-14-2-14 2-10-12-16-5-4-16-12-10 9-14-2-15 13-8 7-12 15 1Z"
        fill="#c6653e"
      />
      <path
        d="M54 33q-5-11-13-5-8 9 7 16m58-11q5-11 13-5 8 9-7 16"
        fill={gold}
      />
      <path d="M65 25q15-8 30 0l17 16-9 26-12 16H69L57 67l-9-26Z" fill={gold} />
      <path d="m58 43 13 5-2 13m33-18-13 5 2 13M65 50l2 2m28-2-2 2M76 13l4 6 4-6M46 54l-6 11m74-11 6 11M54 75l-1 8m53-8 1 8" />
      <path d="M80 59q-18-8-18 7t18 8q18 7 18-8t-18-7Z" fill={ivory} />
      <path d="M73 60h14l-7 7Z" fill={ink} />
      <path d="M80 66v8M65 66l-15-1m15 5-14 5m44-9 15-1m-15 5 14 5" />
    </>
  );
}

const animals = {
  G286: ["A lamb", Lamb],
  G4058: ["A dove or pigeon carrying an olive branch", Dove],
  G3023: ["A lion with a copper mane", Lion],
  G2486: ["A fish swimming through ripples", Fish],
  G4263: ["A sheep with a woolly fleece", Sheep],
} as const;
export const animalIds = Object.keys(animals);
function Ladder() {
  return (
    <>
      <path d="M40 91h80M53 98h38" stroke={jade} />
      <path d="M50 89 80 21l30 68M72 23h16" stroke={gold} strokeWidth="6" />
      <path
        d="M75 40h10m-17 14h24M62 68h36M56 81h48"
        stroke={ivory}
        strokeWidth="3"
      />
      <path d="M61 28h-8m4-4v8m47 15h10m-5-5v10" stroke={blue} />
    </>
  );
}
function Sunrise() {
  return (
    <>
      <circle cx="80" cy="62" r="29" fill="#754b38" />
      <circle cx="80" cy="62" r="21" fill={gold} />
      <g stroke={gold} strokeWidth="2">
        {[-90, -60, -30, 0, 30, 60, 90].map((a) => (
          <path key={a} transform={`rotate(${a} 80 62)`} d="M80 21v8" />
        ))}
      </g>
      <path d="M36 67q13-15 42 1 20-15 46-9v23H36Z" fill={ink} stroke="none" />
      <path
        d="M36 67q13-15 42 1 20-15 46-9m-86 17h84M51 84h25m9 0h24M66 92h28"
        stroke={jade}
      />
      <path d="m60 42 7 6 6-6M70 35l4 3 4-3" stroke={ivory} />
    </>
  );
}
function Bridge() {
  return (
    <>
      <path d="M25 63q54-49 110 0v12l-24-3q-29-39-62 0l-24 3Z" fill={gold} />
      <path
        d="M21 58q59-53 118 0M46 42l4 7m10-14 3 9m17-13v10m17-6-2 8m19-1-4 7"
        stroke={ivory}
      />
      <path
        d="M37 82q10-5 20 0t20 0 20 0 20 0M53 91q9-5 18 0t18 0 18 0"
        stroke={blue}
      />
      <path d="M63 63h34m-6-5 6 5-6 5m-22 0-6-5 6-5" stroke={jade} />
    </>
  );
}
function Porch() {
  return (
    <>
      <path d="m40 35 40-20 40 20Z" fill={ivory} />
      <path d="M48 42h64M54 43v42m52-42v42" stroke={gold} strokeWidth="7" />
      <path d="M43 89h74m-79 6h84" stroke={ivory} />
      <path d="M67 84V64a13 13 0 0 1 26 0v20" stroke={jade} strokeWidth="3" />
    </>
  );
}
function Trident() {
  return (
    <>
      <path
        d="M80 22v73M54 35q0 29 26 29t26-29"
        stroke={gold}
        strokeWidth="5"
      />
      {[54, 80, 106].map((x) => (
        <path
          key={x}
          transform={`translate(${x} ${x === 80 ? 15 : 27})`}
          d="M-7 13 0-2l7 15-7-3Z"
          fill={ivory}
          stroke="none"
        />
      ))}
      <path
        d="M43 77q9-6 18 0t18 0 18 0 18 0M54 86q9-5 18 0m17 0q9-5 18 0"
        stroke={jade}
      />
    </>
  );
}

const pictures: Record<string, readonly [string, () => ReactNode]> = {
  ...animals,
  A11: ["An open ladder makes a capital lambda", Ladder],
  A16: ["Two posts support the lintel of a porch like capital pi", Porch],
  A23: ["A three-pronged trident traces capital psi", Trident],
  G2250: ["Day breaks over the hills", Sunrise],
  G5457: ["Sunlight spreads across the water", Sunrise],
  G2532: ["A bridge joins two banks like the conjunction and", Bridge],
};
export function Picture({ id }: { id: string }) {
  const entry = pictures[id];
  if (!entry) return null;
  const [label, Drawing] = entry;
  return (
    <Miniature label={label}>
      <Drawing />
    </Miniature>
  );
}

// A slash marks the letters to underline. Keep each Greek word together so
// assistive technology reads it as one word, even when an ending is accented.
type Part = readonly [string, string];
const subject: Part = ["ὁ πατὴρ", "the Father"];
const verb: Part = ["ἀγαπᾷ", "loves"];
const object: Part = ["τὸν υἱόν", "the Son"];
const roles: Part[] = [subject, verb, object];
const diagrams: Record<string, Part[]> = {
  round: [["λ/ό/γ/ο/ς", "two omicrons"]],
  sigma: [
    ["/σ/ῶμα", "initial"],
    ["λόγο/ς", "final"],
  ],
  article: [
    ["/ὁ", "the"],
    ["λόγος", "word"],
  ],
  begin: [
    ["ἐν", "in"],
    ["ἀρχῇ", "the beginning"],
  ],
  subject: [["/ὁ πατὴρ", "subject"], verb, object],
  object: [subject, verb, ["/τὸν υἱόν", "object"]],
  order: [
    ["ἐποίησεν", "made"],
    ["/ὁ θεὸς", "subject"],
    ["τὸν οὐρανὸν", "the sky"],
  ],
  genitive: [
    ["θε/ὸς", "God"],
    ["θε/οῦ", "of God"],
  ],
  dative: [
    ["ἀρχ/ή", "dictionary"],
    ["ἐν ἀρχ/ῇ", "after ἐν"],
  ],
  voice: roles,
  parse: roles,
  "apply-two": roles,
  "apply-four": [
    ["ἐν ἀρχῇ", "setting"],
    ["ἦν", "state"],
    ["ὁ λόγος", "subject"],
  ],
  "particle-gar": [
    ["οἶδε", "he knows"],
    ["/γὰρ", "for"],
    ["ὁ πατήρ", "the Father"],
  ],
  "conjugate-i": [
    ["λέγ/ω", "I say"],
    ["λέγ/εις", "you say"],
    ["λέγ/ει", "she says"],
  ],
  "conjugate-we": [
    ["λέγ/ομεν", "we say"],
    ["λέγ/ετε", "you all say"],
    ["λέγ/ουσιν", "they say"],
  ],
  "conjugate-mood": [
    ["τρέχ/ο/μεν", "we run"],
    ["τρέχ/ω/μεν", "let us run"],
  ],
  "conjugate-stem": [
    ["/λαμβ/άνω", "I receive"],
    ["ἔ/λαβ/ον", "they received"],
  ],
  purpose: [
    ["ἔχ/ει", "has"],
    ["ἔχ/ῃ", "may have"],
  ],
};
const cues: Record<string, string> = {
  first: "A11",
  and: "G2532",
  light: "G5457",
  structure: "G2250",
  "third-command": "G5457",
};
export function LessonCue({ id }: { id: string }) {
  const cue = cues[id];
  if (cue) return <Picture id={cue} />;
  const parts = diagrams[id];
  if (!parts) return null;
  return (
    <figure
      aria-label="Greek word patterns"
      className="flex flex-wrap items-baseline justify-evenly gap-x-4 gap-y-3 border-y py-4 text-center"
    >
      {parts.map(([word, label]) => (
        <div key={word} className="min-w-14">
          <span
            lang="grc"
            className="block whitespace-nowrap text-xl text-scripture"
          >
            {word.split("/").map((section, i) =>
              i % 2 ? (
                <strong
                  key={i}
                  className="text-gold underline decoration-1 underline-offset-4"
                >
                  {section}
                </strong>
              ) : (
                section
              ),
            )}
          </span>
          <svg
            viewBox="0 0 80 12"
            className="my-1 h-3 w-full text-primary"
            preserveAspectRatio="none"
            fill="none"
            stroke="currentColor"
            aria-hidden="true"
          >
            <path
              d="M2 1Q2 6 8 6H34Q40 6 40 11Q40 6 46 6H72Q78 6 78 1"
              strokeWidth="1.3"
            />
          </svg>
          <span className="text-sm text-muted-foreground">{label}</span>
        </div>
      ))}
    </figure>
  );
}
