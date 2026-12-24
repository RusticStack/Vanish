// What the snooze choices mean, without a screen. Names follow SnoozePresetSetting of the server.

export const days = [
  { id: "today", label: "Today" },
  { id: "tomorrow", label: "Tomorrow" },
  { id: "monday", label: "Monday" },
  { id: "tuesday", label: "Tuesday" },
  { id: "wednesday", label: "Wednesday" },
  { id: "thursday", label: "Thursday" },
  { id: "friday", label: "Friday" },
  { id: "saturday", label: "Saturday" },
  { id: "sunday", label: "Sunday" },
] as const;

export type SnoozeDay = (typeof days)[number]["id"];
export type SnoozePreset = { kind: "after"; minutes: number } | { kind: "at"; day: SnoozeDay; /** "HH:MM" */ time: string };

export const units = { minutes: 1, hours: 60, days: 24 * 60 } as const;
export type Unit = keyof typeof units;

export function splitMinutes(minutes: number): { amount: number; unit: Unit } {
  for (const unit of ["days", "hours"] as const) if (minutes % units[unit] === 0) return { amount: minutes / units[unit], unit };
  return { amount: minutes, unit: "minutes" };
}

const weekdays: readonly SnoozeDay[] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

/** When a choice made at `now` wakes the thread; null for a time of today that has passed. */
export function wakeTime(preset: SnoozePreset, now: Date): number | null {
  if (preset.kind === "after") return now.getTime() + preset.minutes * 60_000;
  const [hours, minutes] = preset.time.split(":").map(Number) as [number, number];
  let ahead = 0;
  if (preset.day === "tomorrow") ahead = 1;
  // A weekday is its next one after today.
  else if (preset.day !== "today") ahead = ((weekdays.indexOf(preset.day) - now.getDay() + 6) % 7) + 1;
  const wake = new Date(now.getFullYear(), now.getMonth(), now.getDate() + ahead, hours, minutes).getTime();
  return wake > now.getTime() ? wake : null;
}

/** Why a menu leaves a choice out right now, for each of them. */
export function problems(presets: readonly SnoozePreset[], now: Date): (string | null)[] {
  const seen = new Set<number>();
  return presets.map((preset) => {
    const wake = wakeTime(preset, now);
    if (wake === null) return "Passed for today";
    if (seen.has(wake)) return "Same time as an option above";
    seen.add(wake);
    return null;
  });
}

const suggestions: readonly SnoozePreset[] = [
  { kind: "after", minutes: 60 },
  { kind: "after", minutes: 180 },
  { kind: "at", day: "today", time: "18:00" },
  { kind: "at", day: "tomorrow", time: "09:00" },
  { kind: "at", day: "monday", time: "09:00" },
  { kind: "after", minutes: 30 },
  { kind: "at", day: "saturday", time: "09:00" },
  { kind: "after", minutes: 24 * 60 },
];

/** The list with one more choice, the first usual one that it lacks. */
export function addPreset(presets: readonly SnoozePreset[]): SnoozePreset[] {
  const has = new Set(presets.map((preset) => JSON.stringify(preset)));
  return [...presets, suggestions.find((preset) => !has.has(JSON.stringify(preset))) ?? { kind: "after", minutes: 60 }];
}
