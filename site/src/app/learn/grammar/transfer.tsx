"use client";

import { useState } from "react";
import {
  cardKey,
  lessonKey,
  studyKey,
  interval,
  readStudy,
  type Schedule,
  type Report,
} from "./progress";

const format = "metanoia.greek.v1";
const limit = 8 * 1024 * 1024;
type Identity = { learner: string; device: string };
const identityKey = "metanoia.greek.identity.v1";
const aliasPattern = /^[a-z0-9][a-z0-9_-]{2,39}$/;
function normalize(value: unknown) {
  check(typeof value === "string");
  const result = value.trim().toLowerCase();
  check(aliasPattern.test(result));
  return result;
}
function identity(data: unknown): Identity {
  object(data);
  return { learner: normalize(data.learner), device: normalize(data.device) };
}
function boundIdentity() {
  const raw = localStorage.getItem(identityKey);
  return raw === null ? undefined : identity(JSON.parse(raw));
}

type Snapshot = Identity & {
  format: typeof format;
  lessons: string[];
  completedUnits: string[];
  cards: Schedule;
  units: Schedule;
  history: Record<string, Report>;
};

function check(ok: unknown): asserts ok {
  if (!ok) throw new Error("Invalid progress file");
}
function object(value: unknown): asserts value is Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value));
}
const lessonId = /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,79}$/;
const unitId = /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,79}:(0|[1-9]\d{0,4})$/;
const cardId = /^(A([1-9]|1\d|2[0-4])|G[1-9]\d{0,3})$/;
function ids(value: unknown, pattern: RegExp) {
  check(
    Array.isArray(value) &&
      value.every((id) => typeof id === "string" && pattern.test(id)),
  );
  return Array.from(new Set<string>(value));
}
function schedule(value: unknown, pattern: RegExp): Schedule {
  object(value);
  return Object.fromEntries(
    Object.entries(value).map(([id, record]) => {
      check(pattern.test(id));
      object(record);
      const { due, days } = record;
      check(
        typeof due === "number" &&
          Number.isSafeInteger(due) &&
          due >= 0 &&
          due <= 8640000000000000 &&
          due % 1000 === 0,
      );
      check(
        typeof days === "number" &&
          Number.isInteger(days) &&
          days >= 0 &&
          days <= 365,
      );
      return [id, { due, days }];
    }),
  );
}
export function parseProgress(raw: string): Snapshot {
  check(new TextEncoder().encode(raw).length <= limit);
  const data: unknown = JSON.parse(raw);
  object(data);
  check(data.format === format);
  object(data.history);
  const history: Snapshot["history"] = {};
  for (const [date, activity] of Object.entries(data.history)) {
    check(/^(0|[1-9]\d{0,7})$/.test(date));
    object(activity);
    history[date] = {
      lessons: ids(activity.lessons, lessonId),
      cards: ids(activity.cards, cardId),
      units: ids(activity.units, unitId),
    };
  }
  return {
    format,
    ...identity(data),
    lessons: ids(data.lessons, lessonId),
    completedUnits: ids(data.completedUnits, unitId),
    cards: schedule(data.cards, cardId),
    units: schedule(data.units, unitId),
    history,
  };
}
function union(a: string[], b: string[]) {
  return Array.from(new Set([...a, ...b])).sort();
}
function mergeSchedule(local: Schedule, other: Schedule) {
  const result = { ...local };
  for (const [id, record] of Object.entries(other)) {
    const old = local[id];
    const time = record.due - interval(record.days);
    const previous = old ? old.due - interval(old.days) : -Infinity;
    if (
      !old ||
      time > previous ||
      (time === previous && record.days > old.days)
    )
      result[id] = record;
  }
  return result;
}
export function mergeProgress(local: Snapshot, other: Snapshot): Snapshot {
  check(local.learner === other.learner);
  const history = { ...local.history };
  for (const [date, r] of Object.entries(other.history)) {
    const old = history[date];
    history[date] = old
      ? {
          lessons: union(old.lessons, r.lessons),
          cards: union(old.cards, r.cards),
          units: union(old.units, r.units),
        }
      : r;
  }
  return {
    format,
    ...identity(local),
    history,
    lessons: union(local.lessons, other.lessons),
    completedUnits: union(local.completedUnits, other.completedUnits),
    cards: mergeSchedule(local.cards, other.cards),
    units: mergeSchedule(local.units, other.units),
  };
}

function snapshot(labels: Identity) {
  const existing = boundIdentity();
  check(!existing || existing.learner === labels.learner);
  const { completedUnits, units, history } = readStudy();
  const cards: Schedule = JSON.parse(localStorage.getItem(cardKey) || "{}");
  // Old browser builds kept fractional seconds and uncapped intervals.
  for (const item of Object.values(cards)) {
    item.days = Math.min(365, item.days);
    item.due = Math.floor(item.due / 1000) * 1000;
  }
  const lessons = JSON.parse(localStorage.getItem(lessonKey) || "[]");
  return parseProgress(
    JSON.stringify({
      format,
      ...labels,
      lessons,
      completedUnits,
      cards,
      units,
      history,
    }),
  );
}
function apply(data: Snapshot) {
  const { cards, lessons, history, completedUnits, units } = data;
  const resume = { ...readStudy().resume };
  for (const [passage, index] of Object.entries(resume)) {
    if (completedUnits.includes(passage + ":" + index)) delete resume[passage];
  }
  const changes = [
    [identityKey, JSON.stringify(identity(data))],
    [lessonKey, JSON.stringify(lessons)],
    [cardKey, JSON.stringify(cards)],
    [studyKey, JSON.stringify({ resume, history, completedUnits, units })],
  ] as const;
  const before = changes.map(([key]) => localStorage.getItem(key));
  let written = 0;
  try {
    for (const [key, value] of changes) {
      localStorage.setItem(key, value);
      written++;
    }
  } catch (error) {
    while (written > 0) {
      written--;
      const [key] = changes[written]!;
      const previous = before[written];
      if (previous == null) localStorage.removeItem(key);
      else localStorage.setItem(key, previous);
    }
    throw error;
  }
}

export function Transfer({
  onImport,
}: {
  onImport: (lessons: string[]) => void;
}) {
  const [message, report] = useState("");
  const [pending, preview] = useState<Snapshot>();
  const [learner, setLearner] = useState("");
  const [device, setDevice] = useState("");
  const [locked, lock] = useState(false);
  const [busy, reading] = useState(false);
  const labels = {
    learner: learner.trim().toLowerCase(),
    device: device.trim().toLowerCase(),
  };
  const valid =
    aliasPattern.test(labels.learner) && aliasPattern.test(labels.device);
  function restore() {
    try {
      const saved = boundIdentity();
      if (saved) {
        setLearner(saved.learner);
        setDevice(saved.device);
        lock(true);
      }
    } catch {
      report("Cannot read your device identity. Check browser storage.");
    }
  }
  function download() {
    try {
      const file = new Blob([JSON.stringify(snapshot(labels))], {
        type: "application/json",
      });
      localStorage.setItem(identityKey, JSON.stringify(labels));
      restore();
      const a = document.createElement("a");
      a.href = URL.createObjectURL(file);
      a.download = "greek-progress.json";
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 30000);
      report(
        "Transfer greek-progress.json to your other device, then import it there.",
      );
    } catch {
      report("Couldn’t export progress. Check browser storage.");
    }
  }
  async function inspect(file: File) {
    preview(undefined);
    report("");
    if (file.size > limit) {
      report("Choose a file up to 8 MiB.");
      return;
    }
    try {
      reading(true);
      const data = parseProgress(await file.text());
      const bound = boundIdentity();
      if (
        data.learner !== labels.learner ||
        (bound && bound.learner !== labels.learner)
      ) {
        report(
          "This file belongs to a different learner. No progress was changed.",
        );
        return;
      }
      preview(data);
      report(
        "From " +
          data.device +
          " for " +
          data.learner +
          " · " +
          data.lessons.length +
          " lessons · " +
          Object.keys(data.cards).length +
          " cards · " +
          data.completedUnits.length +
          " completed thoughts",
      );
    } catch {
      report("Invalid or unlabelled file. Choose a Metanoia Greek export.");
    } finally {
      reading(false);
    }
  }
  function merge() {
    if (!pending) return;
    try {
      const data = mergeProgress(snapshot(labels), pending);
      check(new TextEncoder().encode(JSON.stringify(data)).length <= limit);
      apply(data);
      restore();
      onImport(data.lessons);
      preview(undefined);
      report(
        "Progress merged. Export again to bring the combined progress back to your other device.",
      );
    } catch {
      report(
        "Couldn’t save the merged progress. Check available browser storage.",
      );
    }
  }
  return (
    <details
      className="rounded-xl border bg-card p-5"
      onToggle={(e) => {
        if (e.currentTarget.open) restore();
      }}
    >
      <summary className="cursor-pointer text-primary">
        Transfer progress offline
      </summary>
      <div className="mt-4 space-y-4 text-sm">
        <p>
          Use the same private learner code on each device and a different
          device name. No real names needed. Your first export or confirmed
          merge locks this browser to that learner.
        </p>
        <div className="grid gap-3 sm:grid-cols-2">
          <label>
            Learner code
            <input
              className="mt-1 block w-full rounded-lg border px-3 py-2 disabled:opacity-60"
              autoComplete="off"
              placeholder="olive-42"
              value={learner}
              disabled={locked || busy || !!pending}
              onChange={(e) => setLearner(e.target.value)}
            />
          </label>
          <label>
            Device name
            <input
              className="mt-1 block w-full rounded-lg border px-3 py-2"
              autoComplete="off"
              placeholder="laptop"
              value={device}
              disabled={busy || !!pending}
              onChange={(e) => setDevice(e.target.value)}
            />
          </label>
        </div>
        <p className="text-muted-foreground">
          Use 3–40 letters or digits. Hyphens and underscores are allowed after
          the first character. The file includes these labels, lessons, cards,
          passages and study dates. Save it in a private folder or a trusted
          network share.
        </p>
        <div className="flex flex-wrap gap-3">
          <button
            disabled={!valid || busy || !!pending}
            className="rounded-lg border px-4 py-2 disabled:opacity-40"
            onClick={download}
          >
            Export progress
          </button>
          <label className="cursor-pointer rounded-lg border px-4 py-2 focus-within:outline has-disabled:opacity-40">
            Import progress
            <input
              className="sr-only"
              type="file"
              disabled={!valid || busy || !!pending}
              accept=".json,application/json"
              onChange={(event) => {
                const file = event.target.files?.[0];
                event.target.value = "";
                if (file) void inspect(file);
              }}
            />
          </label>
        </div>
        <p role="status">{message}</p>
        {pending && (
          <div className="flex gap-5">
            <button
              className="rounded-lg bg-primary px-4 py-2 text-primary-foreground"
              onClick={merge}
            >
              Merge progress
            </button>
            <button
              onClick={() => {
                preview(undefined);
                report("");
              }}
            >
              Cancel
            </button>
          </div>
        )}
      </div>
    </details>
  );
}
