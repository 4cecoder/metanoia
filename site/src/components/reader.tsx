"use client";
import { useState } from "react";
import { ChevronLeft, ChevronRight, BookOpen } from "lucide-react";
const verses = [
  [
    "Ἐν ἀρχῇ ἦν ὁ λόγος, καὶ ὁ λόγος ἦν πρὸς τὸν θεόν, καὶ θεὸς ἦν ὁ λόγος.",
    "In the beginning was the Word, and the Word was with God, and the Word was God.",
  ],
  [
    "Οὗτος ἦν ἐν ἀρχῇ πρὸς τὸν θεόν.",
    "The same was in the beginning with God.",
  ],
  [
    "Πάντα δι’ αὐτοῦ ἐγένετο, καὶ χωρὶς αὐτοῦ ἐγένετο οὐδὲ ἕν ὃ γέγονεν.",
    "All things were made through him. Without him, nothing was made that has been made.",
  ],
] as const;
export function Reader() {
  const [index, setIndex] = useState(0);
  const [greek, english] = verses[index]!;
  return (
    <section
      aria-label="Parallel reading sample"
      className="rounded-2xl border bg-card p-6 shadow-2xl shadow-black/15 sm:p-9"
    >
      <div className="flex items-center gap-3 border-b pb-5">
        <BookOpen size={18} className="text-primary" />
        <span className="font-semibold text-lg">John 1:{index + 1}</span>
        <button
          className="ml-auto rounded-full border p-2"
          aria-label="Previous verse"
          onClick={() => setIndex((index + 2) % 3)}
        >
          <ChevronLeft size={16} />
        </button>
        <button
          className="rounded-full border p-2"
          aria-label="Next verse"
          onClick={() => setIndex((index + 1) % 3)}
        >
          <ChevronRight size={16} />
        </button>
      </div>
      <div aria-live="polite" className="pt-6 sm:min-h-72">
        <p className="eyebrow">Greek</p>
        <p
          lang="grc"
          className="mt-3 font-serif text-[22px] leading-relaxed text-scripture"
        >
          {greek.split(/(λόγος)/).map((part, i) =>
            part === "λόγος" ? (
              <span className="text-gold" key={i}>
                {part}
              </span>
            ) : (
              part
            ),
          )}
        </p>
        <p className="eyebrow mt-6">World English Bible</p>
        <p className="mt-3 font-serif text-[19px] leading-relaxed text-scripture">
          {english.split(/(Word)/).map((part, i) =>
            part === "Word" ? (
              <span className="text-gold" key={i}>
                {part}
              </span>
            ) : (
              part
            ),
          )}
        </p>
      </div>
    </section>
  );
}
