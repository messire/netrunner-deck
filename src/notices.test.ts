import { describe, expect, it } from "vitest";
import { MOST, STAY, aged, createNoticeBoard, raised, readError, type RaisedNotice, type NoticeEvent, placeOf } from "./notices";

const ev = (o: Partial<NoticeEvent> = {}): NoticeEvent => ({ tone: "danger", source: "pull", text: "no such remote", ...o });
const all = (...events: NoticeEvent[]) => events.reduce<RaisedNotice[]>((l, e, i) => raised(l, e, i + 1), []);

describe("raised", () => {
  it("equal events of one source are one card with a count, and its time starts again", () => {
    const l = raised(aged(all(ev(), ev()), 5000), ev(), 9);
    expect(l.map((c) => [c.id, c.count, c.left])).toEqual([[1, 3, STAY.danger]]);
  });
  it("different sources, texts or kinds never merge", () => {
    expect(all(ev(), ev({ source: "tab.create" }), ev({ text: "link down" })).map((c) => c.count)).toEqual([1, 1, 1]);
    const done = { tone: "success", text: "finished its turn" } as const;
    expect(all(ev({ ...done, source: "tests", key: "done|a" }), ev({ ...done, source: "tests", key: "done|b" }))).toHaveLength(2);
  });
  it("two long errors with the same beginning are two", () => {
    expect(all(ev({ detail: "no such remote: a" }), ev({ detail: "no such remote: b" }))).toHaveLength(2);
  });
  it("the next step takes the card's place without a count, as a card of its own (it is read out again)", () => {
    const l = all(ev({ tone: "info", key: "pull|x", text: "pulling" }), ev({ tone: "success", key: "pull|x", text: "3 commits", next: true }));
    expect(l.map((c) => [c.id, c.text, c.count, c.tone])).toEqual([[2, "3 commits", 1, "success"]]);
  });
  it("at most three: the least important goes, the oldest of them first; the new one always stands", () => {
    const l = all(ev({ text: "a" }), ev({ text: "b", tone: "success" }), ev({ text: "c" }), ev({ text: "d" }), ev({ text: "e", tone: "info" }));
    expect(l.map((c) => c.text)).toEqual(["c", "d", "e"]);
    expect(l).toHaveLength(MOST);
  });
  it("the one that is being read stays", () => {
    const l = all(ev({ text: "a" }), ev({ text: "b" }), ev({ text: "c" })).map((c) => (c.text === "a" ? { ...c, open: true } : c));
    expect(raised(l, ev({ text: "d" }), 9).map((c) => c.text)).toEqual(["a", "c", "d"]);
  });
});

describe("readError", () => {
  const of = (m: string) => readError(m, "DECK");
  it("who said it stands apart from the cause", () => {
    expect(of("worktree.create: Error: branch exists")).toEqual({ source: "worktree.create", text: "branch exists", detail: undefined });
    expect(of("remove identity: no answer")).toMatchObject({ source: "remove identity", text: "no answer" });
    expect(of("Error: link down")).toMatchObject({ source: "DECK", text: "link down" });
  });
  it("a path, an address or a sentence is not a source", () => {
    for (const m of ["C:\\Work is not a checkout", "https://git.example.com: refused", "this space is not a git repository: nothing to move", "a transfer is already running"])
      expect(of(m)).toMatchObject({ source: "DECK", text: m });
  });
  it("a long or many-lined one shows its beginning and keeps all of it", () => {
    const git = of("pull: fatal: refusing to merge\nhint: try again\nhint: with --rebase");
    expect(git).toEqual({ source: "pull", text: "fatal: refusing to merge", detail: "fatal: refusing to merge\nhint: try again\nhint: with --rebase" });
    const long = of(`pull: ${"слово ".repeat(60).trim()}`);
    expect(long.text.length).toBeLessThanOrEqual(151);
    expect(long.text).toMatch(/слово…$/);
    expect(long.detail).toHaveLength(359);
  });
});

describe("the board's clock", () => {
  const board = () => {
    let at = 0, due: { at: number; work: () => void } | null = null, list: RaisedNotice[] = [];
    const b = createNoticeBoard({ show: (l) => { list = l; }, now: () => at, later: (work, ms) => { const mine = (due = { at: at + ms, work }); return () => { if (due === mine) due = null; }; } });
    const go = (ms: number) => { const end = at + ms; while (due && due.at <= end) { at = due.at; const { work } = due; due = null; work(); } at = end; };
    return { ...b, go, list: () => list.map((c) => c.text), clock: () => due !== null };
  };
  it("each goes when its time is over, and then no timer is left", () => {
    const b = board();
    b.raise(ev({ text: "a", tone: "success" })); b.go(3000); b.raise(ev({ text: "b" }));
    b.go(STAY.success - 3000); expect(b.list()).toEqual(["b"]);
    b.go(STAY.danger); expect(b.list()).toEqual([]);
    expect(b.clock()).toBe(false);
  });
  it("the pointer, the focus and a hidden window stop it; it goes on with what was left once all let go", () => {
    const b = board();
    b.raise(ev({ text: "a" })); b.go(10_000);
    b.hold("pointer", true); b.hold("hidden", true); b.go(60_000);
    expect(b.list()).toEqual(["a"]); expect(b.clock()).toBe(false);
    b.hold("pointer", false); b.go(60_000); expect(b.list()).toEqual(["a"]);
    b.hold("hidden", false); b.go(1999); expect(b.list()).toEqual(["a"]);
    b.go(1); expect(b.list()).toEqual([]);
  });
  it("one that comes while the window is hidden has its whole time afterwards", () => {
    const b = board();
    b.hold("hidden", true); b.raise(ev({ text: "a" })); b.go(60_000); b.hold("hidden", false);
    b.go(STAY.danger - 1); expect(b.list()).toEqual(["a"]);
  });
  it("an unfolded card stays, the others age", () => {
    const b = board();
    b.raise(ev({ text: "a" })); b.raise(ev({ text: "b" })); b.unfold(1, true); b.go(60_000);
    expect(b.list()).toEqual(["a"]);
    b.close(1); expect(b.list()).toEqual([]);
  });
  it("one there is no room for does not age, and has its whole time once it is seen", () => {
    const b = board();
    b.raise(ev({ text: "a" })); b.raise(ev({ text: "b" })); b.away([1]); b.go(STAY.danger);
    expect(b.list()).toEqual(["a"]); expect(b.clock()).toBe(false);
    b.away([]); b.go(STAY.danger - 1); expect(b.list()).toEqual(["a"]);
    b.go(1); expect(b.list()).toEqual([]);
  });
  it("those about a place go when the user is there", () => {
    const b = board();
    b.raise(ev({ text: "a", of: "p1" })); b.raise(ev({ text: "b", of: "p2" })); b.about("p1");
    expect(b.list()).toEqual(["b"]);
  });
});

describe("where the cards stand", () => {
  const page = { left: 0, right: 750, top: 40, bottom: 670 }, free = { left: 310, right: 740, top: 150, bottom: 590 }, side = { left: 0, right: 310, top: 40, bottom: 670 };
  const col = (right: number, n: number) => right - 12 - 346 * n;
  const at = (o: Partial<Parameters<typeof placeOf>[0]>) => placeOf({ page, free, asks: [], side, ...o });
  it("on a page without a pane at the lower right", () => expect(at({ free: null })).toEqual({ ...page, left: col(750, 2), low: true }));
  it("under the pane's head, down to its state line or to the first question", () => {
    expect(at({})).toEqual({ ...free, left: col(740, 1), low: false });
    expect(at({ asks: [500, 330] })).toEqual({ ...free, left: col(740, 1), bottom: 330, low: false });
  });
  it("never under a dock that lies over the pane", () => expect(at({ page: { ...page, right: 700 } }).right).toBe(700));
  it("a question that leaves no room sends them to the list of runs", () => {
    for (const top of [290, -80]) expect(at({ asks: [top] })).toEqual({ ...side, low: true });
    expect(at({ asks: [290], side: null }).bottom).toBe(290);
  });
});
