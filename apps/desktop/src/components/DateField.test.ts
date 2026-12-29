import { describe, expect, it } from "vitest";
import { addDays, addMonths, clampDay, dayText, firstDayOfWeek, inRange, monthGrid, normalizeShortYear, parseDay } from "./DateField";

describe("the date picker's calendar", () => {
  it("reads only real days", () => {
    expect(parseDay("2025-02-28")).toEqual({ year: 2025, month: 2, day: 28 });
    expect(parseDay("2025-02-29")).toBeNull();
    expect(parseDay("2024-02-29")).toEqual({ year: 2024, month: 2, day: 29 });
    expect(parseDay("")).toBeNull();
    expect(dayText({ year: 2025, month: 3, day: 4 })).toBe("2025-03-04");
  });

  it("normalizes WebKit's short years and leaves longer years alone", () => {
    expect(normalizeShortYear("0018-03-03")).toBe("2018-03-03");
    expect(normalizeShortYear("0099-12-31")).toBe("2099-12-31");
    expect(normalizeShortYear("0000-01-01")).toBe("0000-01-01");
    expect(normalizeShortYear("2018-03-03")).toBe("2018-03-03");
    expect(normalizeShortYear("2018-03")).toBe("2018-03");
  });

  it("steps days and months across their ends", () => {
    expect(dayText(addDays({ year: 2024, month: 12, day: 31 }, 1))).toBe("2025-01-01");
    expect(dayText(addMonths({ year: 2025, month: 1, day: 31 }, 1))).toBe("2025-02-28");
    expect(dayText(addMonths({ year: 2025, month: 1, day: 15 }, -1))).toBe("2024-12-15");
  });

  it("lays a month out in six weeks from the locale's first weekday", () => {
    // 1 February 2025 is a Saturday.
    const monday = monthGrid(2025, 2, 1);
    expect(monday).toHaveLength(42);
    expect(dayText(monday[0])).toBe("2025-01-27");
    const sunday = monthGrid(2025, 2, 7);
    expect(dayText(sunday[0])).toBe("2025-01-26");
    expect(dayText(sunday[6])).toBe("2025-02-01");
  });

  it("bounds by min and max", () => {
    expect(inRange({ year: 2025, month: 1, day: 1 }, "2025-01-01", "2025-12-31")).toBe(true);
    expect(inRange({ year: 2026, month: 1, day: 1 }, undefined, "2025-12-31")).toBe(false);
    expect(inRange({ year: 2014, month: 1, day: 18 }, "2014-01-19")).toBe(false);
  });

  it("keeps the cursor on a day that can be picked: paging, a year or a month past min or max lands on the bound", () => {
    const day = (s: string) => parseDay(s)!;
    // Paging back into the month min starts in.
    expect(dayText(clampDay(day("2014-01-01"), "2014-01-19"))).toBe("2014-01-19");
    // This year picked from a later month than max's.
    expect(dayText(clampDay(day("2026-12-01"), undefined, "2026-06-15"))).toBe("2026-06-15");
    // A month picked inside the bounds stays.
    expect(dayText(clampDay(day("2026-03-01"), "2014-01-19", "2026-06-15"))).toBe("2026-03-01");
    // A bound that is no date bounds nothing.
    expect(dayText(clampDay(day("2026-03-01"), "soon", "2026-13-40"))).toBe("2026-03-01");
  });

  it("starts the week where the locale does", () => {
    expect(firstDayOfWeek("en-US")).toBe(7);
    expect(firstDayOfWeek("de-DE")).toBe(1);
  });
});
