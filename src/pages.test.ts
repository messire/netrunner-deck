import { describe, expect, it } from "vitest";
import { createCatchUp, isCancelled, joinOf, readsOn } from "./pages";

const chunk = (start: number, end: number, o: { reset?: boolean; more?: boolean; stale?: boolean } = {}) => ({ start, end, ...o });

describe("what could not be read", () => {
  it("is read once the server answers, and only then", () => {
    const c = createCatchUp(false);
    c.begin("a");
    expect(c.end(false)).toBe(false);
    expect([c.link(false, "a"), c.link(true, "a"), c.up()]).toEqual([false, true, true]);
    c.begin("a"); c.end(true);
    expect([c.link(true, "a"), c.link(false, "a"), c.link(true, "a")]).toEqual([false, false, false]);
  });
  it("a read that was out when the server came back and fails is made again", () => {
    const c = createCatchUp(false);
    c.begin("a");
    expect(c.link(true, "a")).toBe(false);
    expect(c.end(false)).toBe(true);
    c.begin("a");
    expect(c.end(false)).toBe(false);
  });
  it("is not read for another chat, whose server does answer", () => {
    const c = createCatchUp(false);
    c.begin("a"); c.end(false);
    expect(c.link(true, "b")).toBe(false);
    expect([c.link(false, "a"), c.link(true, "a")]).toEqual([false, true]);
  });
});

describe("a read of the transcript", () => {
  it("follows, stands alone or brings nothing", () => {
    expect(joinOf({ start: 0, end: 0 }, chunk(400, 900))).toBe("replace");
    expect(joinOf({ start: 400, end: 900 }, chunk(900, 950))).toBe("append");
    expect(joinOf({ start: 400, end: 900 }, chunk(900, 900))).toBe("none");
  });
  it("a gap is not joined: the newest lines stand alone", () => {
    expect(joinOf({ start: 400, end: 900 }, chunk(901, 2000))).toBe("replace");
  });
  it("another file under the same id replaces, shorter or not", () => {
    expect(joinOf({ start: 0, end: 900 }, chunk(0, 100, { reset: true }))).toBe("replace");
    expect(joinOf({ start: 0, end: 900 }, chunk(0, 900, { reset: true }))).toBe("replace");
  });
  it("reads on while there is more, and never in place", () => {
    const shown = { start: 0, end: 900 };
    expect(readsOn(shown, chunk(900, 1000, { more: true }))).toBe(true);
    expect(readsOn(shown, chunk(900, 1000))).toBe(false);
    expect(readsOn(shown, chunk(900, 900, { more: true }))).toBe(false);
    expect(readsOn({ start: 0, end: 0 }, chunk(0, 900, { more: true }))).toBe(false);
  });
  it("what came from Deck's copy is followed by what is new", () => {
    expect(readsOn({ start: 0, end: 0 }, chunk(400, 900, { stale: true }))).toBe(true);
    expect(readsOn({ start: 400, end: 900 }, chunk(900, 900))).toBe(false);
  });
  it("a cancelled read is no error", () => {
    expect([isCancelled("cancelled"), isCancelled(new Error("cancelled")), isCancelled("the read was cancelled by the server")]).toEqual([true, true, false]);
  });
});
