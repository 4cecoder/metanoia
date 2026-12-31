// Daily totals count distinct activities, so a retry never inflates progress.
export type Report = Record<"lessons" | "cards" | "units", string[]>;
export type Schedule = Record<string, { due: number; days: number }>;
export type Study = {
  history: Record<string, Report>;
  units: Schedule;
  completedUnits: string[];
  resume: Record<string, number>;
};
export const studyKey = "metanoia.greek.study.v1";
export const lessonKey = "metanoia.lessons.v1";
export const cardKey = "metanoia.greek.cards.v1";
export const day = 86_400_000;
export function localDay(date = new Date()) {
  return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / day;
}
export function interval(days: number) {
  return days ? days * day : 600_000;
}
export function readStudy(): Study {
  try {
    const data = JSON.parse(
      localStorage.getItem(studyKey) || "null",
    ) as Study | null;
    if (
      data?.units &&
      data.history &&
      data.resume &&
      Array.isArray(data.completedUnits)
    )
      return data;
  } catch {}
  return { units: {}, resume: {}, history: {}, completedUnits: [] };
}
export function mark(activity: keyof Report, id: string, data = readStudy()) {
  const report = (data.history[localDay()] ??= {
    lessons: [],
    cards: [],
    units: [],
  });
  if (!report[activity].includes(id)) report[activity].push(id);
  try {
    localStorage.setItem(studyKey, JSON.stringify(data));
    return true;
  } catch {
    return false;
  }
}
export function studyStats() {
  const { history, units } = readStudy();
  const now = Date.now();
  const today = localDay();
  const due = Object.values(units).filter((item) => item?.due <= now).length;
  const recent = Object.entries(history)
    .filter(([n]) => Number(n) < today)
    .sort(([a], [b]) => Number(b) - Number(a))
    .slice(0, 7);
  return { report: history[today], recent, due };
}
