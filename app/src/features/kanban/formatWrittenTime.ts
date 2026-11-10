export type ClockFormat = "24" | "12";

export function writtenTime(
  at: string,
  clock: ClockFormat,
  now = new Date(),
): string {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return at;
  const hours = date.getHours();
  const minutes = String(date.getMinutes()).padStart(2, "0");
  const time =
    clock === "12"
      ? `${hours % 12 || 12}:${minutes} ${hours < 12 ? "AM" : "PM"}`
      : `${String(hours).padStart(2, "0")}:${minutes}`;
  // Calendar dates, not elapsed hours: daylight saving days are not all 24 hours.
  const day = (d: Date) => Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
  const ago = (day(now) - day(date)) / 86_400_000;
  if (ago === 0) return time;
  if (ago === 1) return `Yesterday ${time}`;
  if (ago >= 2 && ago <= 6) return `${ago} days ago ${time}`;
  const short = date.toLocaleDateString("en-GB", {
    day: "numeric",
    month: "short",
    ...(date.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }),
  });
  return `${short} ${time}`;
}
