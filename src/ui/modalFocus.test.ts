import { describe, expect, it } from "vitest";
import { modalStack, tabTo, type Holder } from "./modalFocus";

describe("Tab in a modal surface (#36)", () => {
  it("goes round at both ends and leaves the steps between to the browser", () => {
    expect([tabTo(3, 0, false), tabTo(3, 1, false), tabTo(3, 2, false)]).toEqual([null, null, 0]);
    expect([tabTo(3, 2, true), tabTo(3, 1, true), tabTo(3, 0, true)]).toEqual([null, null, 2]);
    expect([tabTo(1, 0, false), tabTo(1, 0, true)]).toEqual([0, 0]);
  });
  it("comes in from the page behind, and stays put when there is nothing to stop at", () => {
    expect([tabTo(3, -1, false), tabTo(3, -1, true), tabTo(0, -1, false)]).toEqual([0, 2, -1]);
  });
});

describe("the focus after a modal surface", () => {
  const page = () => {
    let now: Holder | null = null;
    const due: (() => void)[] = [];
    const el = () => { const h = { isConnected: true, focus: () => { now = h; } }; return h; };
    return {
      el, now: () => now, lose: () => { now = null; }, tick: () => { for (const f of due.splice(0)) f(); },
      stack: modalStack<Holder>(() => now, (f) => { due.push(f); return () => {}; }),
    };
  };

  it("returns to what opened it", () => {
    const p = page(), chat = p.el(), field = p.el();
    chat.focus();
    const m = p.stack.enter();
    field.focus(); m.leave(); p.lose(); p.tick();
    expect(p.now()).toBe(chat);
  });
  it("stays where the chosen command put it, and does not go to what has left the page", () => {
    const p = page(), chat = p.el(), other = p.el();
    chat.focus();
    let m = p.stack.enter();
    m.leave(); other.focus(); p.tick();
    expect(p.now()).toBe(other);
    m = p.stack.enter();
    other.isConnected = false; m.leave(); p.lose(); p.tick();
    expect(p.now()).toBeNull();
  });
  it("a box opened from the palette returns it to where the palette was opened", () => {
    const p = page(), chat = p.el(), input = p.el(), field = p.el();
    chat.focus();
    const palette = p.stack.enter();
    input.focus(); palette.leave(); p.lose();
    const box = p.stack.enter();
    p.tick();
    expect(p.now()).toBeNull(); // not behind the open box
    field.focus(); box.leave(); p.lose(); p.tick();
    expect(p.now()).toBe(chat);
  });
  it("nested: only the top one holds Tab, and each returns to its own opener", () => {
    const p = page(), chat = p.el(), add = p.el(), field = p.el();
    chat.focus();
    const config = p.stack.enter();
    add.focus();
    const form = p.stack.enter();
    expect([config.onTop(), form.onTop()]).toEqual([false, true]);
    field.focus(); form.leave(); p.lose(); p.tick();
    expect(p.now()).toBe(add);
    expect(config.onTop()).toBe(true);
    config.leave(); p.lose(); p.tick();
    expect(p.now()).toBe(chat);
  });
});
