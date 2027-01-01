import { afterEach, describe, expect, it } from "vitest";
import { addDays, addMonths, barred, between, dayAfter, monthsTo, press, weekdayOf, weeksOf } from "./calendarRange";
import { dayOf, daysIn, edgesOf, periodLabel, validPeriod } from "./telemetry";

const TODAY = "2027-01-01";
/** Both presses of a period, as the calendar makes them. */
const pick = (a: string, b: string, today = TODAY) => press(b, press(a, null, today).start, today).period;

describe("a month", () => {
  it("weeks from Monday, without the neighbours' days", () => {
    expect(weeksOf("2026-12")[0]).toEqual([null, "2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04", "2026-12-05", "2026-12-06"]);
    expect(weeksOf("2026-12").flat().filter(Boolean)).toHaveLength(31);
    // 1 February 2027 is a Monday: four whole weeks.
    expect(weeksOf("2027-02")).toHaveLength(4);
    expect(weeksOf("2026-08")).toHaveLength(6);
  });
  it("February has its 29th in a leap year alone", () => {
    const last = (m: string) => weeksOf(m).flat().filter(Boolean).pop();
    expect(["2024-02", "2026-02", "2028-02", "2100-02", "2000-02"].map(last)).toEqual(["2024-02-29", "2026-02-28", "2028-02-29", "2100-02-28", "2000-02-29"]);
    expect(addDays("2024-02-28", 1)).toBe("2024-02-29");
    expect(daysIn(pick("2024-02-28", "2024-03-01")!)).toBe(3);
  });
  it("two months side by side go over the turn of the year", () => {
    expect(monthsTo("2027-01", 2)).toEqual(["2026-12", "2027-01"]);
    expect(monthsTo("2027-01", 1)).toEqual(["2027-01"]);
    expect([addMonths("2026-12", 1), addMonths("2026-01", -1), addMonths("2026-05", -17)]).toEqual(["2027-01", "2025-12", "2024-12"]);
  });
});

describe("a pick", () => {
  it("the first press is an end and asks for nothing, the second is the period", () => {
    expect(press("2026-12-26", null, TODAY)).toEqual({ start: "2026-12-26", period: null });
    expect(press("2027-01-01", "2026-12-26", TODAY)).toEqual({ start: null, period: { from: "2026-12-26", to: "2027-01-01" } });
    expect(daysIn(pick("2026-12-26", "2027-01-01")!)).toBe(7);
  });
  it("the same day twice is one day, the other way round is put in order", () => {
    expect(pick("2026-12-27", "2026-12-27")).toEqual({ from: "2026-12-27", to: "2026-12-27" });
    expect(pick("2027-01-01", "2026-12-26")).toEqual(between("2026-12-26", "2027-01-01"));
  });
  it("today can be taken, tomorrow cannot, as first or as last", () => {
    expect([barred(TODAY, null, TODAY), barred("2027-01-02", null, TODAY), barred("2027-01-02", "2026-12-30", TODAY)]).toEqual([null, "future", "future"]);
    expect(press("2027-01-02", null, TODAY)).toEqual({ start: null, period: null });
    expect(press("2027-01-02", "2026-12-30", TODAY)).toEqual({ start: "2026-12-30", period: null });
  });
  it("400 days and not one more, in both directions; the first end stays", () => {
    const start = "2025-11-27", last = addDays(start, 399);
    expect([barred(last, start, TODAY), barred(addDays(last, 1), start, "2028-01-01"), barred(start, last, TODAY), barred(addDays(start, -1), last, TODAY)]).toEqual([null, "length", null, "length"]);
    expect(press(addDays(start, -1), last, TODAY)).toEqual({ start: last, period: null });
    expect(validPeriod(pick(start, last)!)).toBe(true);
    // Before the first press nothing is too far.
    expect(barred("2020-01-01", null, TODAY)).toBe(null);
  });
});

describe("the keyboard", () => {
  it("days, weeks, months and the week's ends", () => {
    const from = "2026-12-16";
    expect(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].map((k) => dayAfter(k, from, "2027-06-01")))
      .toEqual(["2026-12-15", "2026-12-17", "2026-12-09", "2026-12-23", "2026-12-14", "2026-12-20", "2026-11-16", "2027-01-16"]);
    expect(dayAfter("Enter", from, TODAY)).toBe(null);
  });
  it("over the turn of the year, never beyond today; a month that is shorter gives its last day", () => {
    expect(dayAfter("ArrowRight", "2026-12-31", TODAY)).toBe("2027-01-01");
    expect(["ArrowRight", "ArrowDown", "PageDown", "End"].map((k) => dayAfter(k, TODAY, TODAY))).toEqual([TODAY, TODAY, TODAY, TODAY]);
    expect(dayAfter("PageUp", "2024-03-31", TODAY)).toBe("2024-02-29");
  });
});

describe("no zone moves a day", () => {
  const home = process.env.TZ;
  afterEach(() => { if (home === undefined) delete process.env.TZ; else process.env.TZ = home; });
  // No midnight on the day the clocks change; an hour less and more; a day that was never there; far from Greenwich on either side.
  const ZONES = ["America/Sao_Paulo", "Europe/Berlin", "Pacific/Apia", "America/Los_Angeles", "Pacific/Kiritimati", "UTC"];
  it.each(ZONES)("%s", (zone) => {
    process.env.TZ = zone;
    expect(Intl.DateTimeFormat().resolvedOptions().timeZone).toBe(zone);
    for (const [day, next] of [["2018-11-03", "2018-11-04"], ["2018-11-04", "2018-11-05"], ["2026-03-28", "2026-03-29"], ["2026-03-29", "2026-03-30"], ["2026-10-25", "2026-10-26"], ["2011-12-29", "2011-12-30"], ["2011-12-30", "2011-12-31"]])
      expect([addDays(day, 1), addDays(next, -1)]).toEqual([next, day]);
    expect([weekdayOf("2018-11-04"), weekdayOf("2026-03-29"), weekdayOf("2026-12-28")]).toEqual([6, 6, 0]);
    for (const m of ["2018-11", "2026-03", "2026-10"]) expect(weeksOf(m).flat().filter(Boolean)).toHaveLength(m === "2018-11" ? 30 : 31);
    // What is asked for and what is written on the button: the days that were pressed.
    for (const [a, b, n] of [["2026-03-27", "2026-03-31", 5], ["2018-11-02", "2018-11-06", 5], ["2026-10-24", "2026-10-26", 3], ["2026-12-26", "2027-01-01", 7]] as const) {
      const p = pick(b, a)!, e = edgesOf(p);
      expect([p, daysIn(p), e.length - 1]).toEqual([{ from: a, to: b }, n, n]);
      expect([dayOf(new Date(e[0])), dayOf(new Date(e[n] - 1))]).toEqual([a, b]);
    }
    expect(periodLabel({ from: "2026-12-26", to: "2027-01-01" })).toBe("26 DEC 2026 – 1 JAN 2027");
  });
});
