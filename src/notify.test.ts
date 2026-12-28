import { describe, expect, it } from "vitest";
import type { AgentStatus } from "./api";
import { NOTIFY_DEFAULTS, alertsOf, isTheirs, notifyText, shouldNotify, transitions } from "./notify";

const m = (o: Record<string, AgentStatus>) => new Map(Object.entries(o));

describe("notifications", () => {
  it("turns status changes into done and request", () => {
    const got = transitions(m({ a: "working", b: "working", c: "idle", d: "blocked" }), m({ a: "idle", b: "blocked", c: "idle", d: "working", e: "blocked" }));
    expect(got).toEqual([{ pane: "a", kind: "done" }, { pane: "b", kind: "request" }]);
  });

  it("stays quiet for the session in view of a focused Deck", () => {
    const view = { focused: true, selected: "a", deckView: true };
    expect(shouldNotify(NOTIFY_DEFAULTS, "done", "a", view)).toBe(false);
    expect(shouldNotify(NOTIFY_DEFAULTS, "done", "b", view)).toBe(true);
    expect(shouldNotify(NOTIFY_DEFAULTS, "done", "a", { ...view, focused: false })).toBe(true);
    expect(shouldNotify(NOTIFY_DEFAULTS, "done", "a", { ...view, deckView: false })).toBe(true);
    expect(shouldNotify({ ...NOTIFY_DEFAULTS, request: false }, "request", "b", view)).toBe(false);
  });

  it("of the news only what is the user's to know", () => {
    const lead = (p: string) => (p === "worker" ? "main" : p);
    const news = [{ pane: "worker", kind: "done" as const }, { pane: "worker", kind: "request" as const }, { pane: "main", kind: "done" as const }];
    expect(news.filter((a) => isTheirs(a, lead))).toEqual([{ pane: "worker", kind: "request" }, { pane: "main", kind: "done" }]);
  });

  it("one of each kind of a session, with the most answers any of them knows of", () => {
    const done = { pane: "a", kind: "done" as const };
    expect(alertsOf([done, { pane: "a", kind: "request" }, { ...done, answers: 3 }, done])).toEqual([{ ...done, answers: 3 }, { pane: "a", kind: "request" }]);
    expect(alertsOf([done])).toEqual([done]);
  });

  it("names the session", () => {
    expect(notifyText({ pane: "a", kind: "request" }, "atlas · main").body).toContain("atlas · main");
  });
});
