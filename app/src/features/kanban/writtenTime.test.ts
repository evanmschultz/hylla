import { describe, expect, it } from "vitest";
import { writtenTime } from "./formatWrittenTime";

const now = new Date(2026, 9, 18, 16, 0);
const at = (day: number, year = 2026) =>
  new Date(year, 9, day, 14, 5).toISOString();

describe("writtenTime", () => {
  it("uses a 24-hour clock by default", () => {
    expect(writtenTime(at(18), "24", now)).toBe("14:05");
  });
  it("uses calendar days, including across midnight", () => {
    expect(writtenTime(at(17), "24", now)).toBe("Yesterday 14:05");
    expect(writtenTime(at(16), "24", now)).toBe("2 days ago 14:05");
    expect(writtenTime(at(18), "24", new Date(2026, 9, 19, 0, 1))).toBe(
      "Yesterday 14:05",
    );
  });
  it("uses a short date after the recent days and a year only outside this year", () => {
    expect(writtenTime(at(8), "24", now)).toBe("8 Oct 14:05");
    expect(writtenTime(at(8, 2025), "24", now)).toBe("8 Oct 2025 14:05");
  });
  it("offers a 12-hour clock without changing the day", () => {
    expect(writtenTime(at(17), "12", now)).toBe("Yesterday 2:05 PM");
  });
  it("pads minutes and 24-hour midnight without losing noon", () => {
    const midnight = new Date(2026, 9, 18, 0, 0).toISOString();
    const noon = new Date(2026, 9, 18, 12, 9).toISOString();
    expect(writtenTime(midnight, "24", now)).toBe("00:00");
    expect(writtenTime(midnight, "12", now)).toBe("12:00 AM");
    expect(writtenTime(noon, "12", now)).toBe("12:09 PM");
    expect(
      writtenTime(new Date(2026, 9, 18, 9, 3).toISOString(), "24", now),
    ).toBe("09:03");
  });
  it("ends relative dates after six calendar days", () => {
    expect(writtenTime(at(12), "24", now)).toBe("6 days ago 14:05");
    expect(writtenTime(at(11), "24", now)).toBe("11 Oct 14:05");
  });
  it("uses yesterday across a year boundary", () => {
    expect(
      writtenTime(
        new Date(2025, 11, 31, 23, 59).toISOString(),
        "24",
        new Date(2026, 0, 1, 0, 1),
      ),
    ).toBe("Yesterday 23:59");
  });
  it("keeps an unreadable recorded value instead of guessing", () => {
    expect(writtenTime("soon", "24", now)).toBe("soon");
  });
  it("does not call a future date yesterday", () => {
    expect(writtenTime(at(19), "24", now)).toBe("19 Oct 14:05");
  });
});
