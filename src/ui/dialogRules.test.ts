import { describe, expect, it } from "vitest";
import { backdropCloses, dialogKey, dialogKeyHandler, focusInitial, joinedHeading, listenWindowKeys, type DialogKeyRules, type KeyLike } from "./dialogRules";

/** A key event that records what the rules did to it. */
const key = (k: string, extra: Partial<KeyLike> = {}) => {
  const e = { key: k, prevented: 0, stopped: 0, preventDefault() { e.prevented++; }, stopPropagation() { e.stopped++; }, ...extra };
  return e;
};
const rules = (over: Partial<DialogKeyRules> = {}) => {
  const calls = { close: 0, enter: 0, other: 0 };
  const r: DialogKeyRules = { close: () => { calls.close++; }, stop: "handled", ...over };
  return { r, calls };
};

describe("dialog keys", () => {
  it("Esc closes once, prevents its default and stops it", () => {
    const { r, calls } = rules();
    const e = key("Escape");
    expect(dialogKey(e, r)).toBe(true);
    expect([calls.close, e.prevented, e.stopped]).toEqual([1, 1, 1]);
  });
  it("a busy dialog does not close on Esc (and the key is not swallowed unless it owns the keyboard)", () => {
    const { r, calls } = rules({ busy: () => true });
    const e = key("Escape");
    expect(dialogKey(e, r)).toBe(false);
    expect([calls.close, e.prevented, e.stopped]).toEqual([0, 0, 0]);
    const all = key("Escape");
    dialogKey(all, { ...r, stop: "all" });
    expect([calls.close, all.stopped]).toEqual([0, 1]);
  });
  it("Enter runs the action once and does not close", () => {
    let n = 0;
    const { r, calls } = rules({ enter: () => { n++; } });
    const e = key("Enter");
    expect(dialogKey(e, r)).toBe(true);
    expect([n, calls.close, e.prevented, e.stopped]).toEqual([1, 0, 1, 1]);
  });
  it("a declined Enter keeps its default (a newline, a button press) and passes on", () => {
    const { r } = rules({ enter: (e) => (e.shiftKey ? false : undefined) });
    const e = key("Enter", { shiftKey: true });
    expect(dialogKey(e, r)).toBe(false);
    expect([e.prevented, e.stopped]).toEqual([0, 0]);
    const own = key("Enter", { shiftKey: true });
    dialogKey(own, { ...r, stop: "all" });
    expect([own.prevented, own.stopped]).toEqual([0, 1]);
  });
  it("the repeats of a held Enter are swallowed: no action, no press of the focused button", () => {
    let n = 0;
    const enter = () => { n++; }, ctrlEnter = () => { n++; return true; };
    const area = { tagName: "TEXTAREA" } as unknown as EventTarget, button = { tagName: "BUTTON" } as unknown as EventTarget;
    const held: [KeyLike & { prevented: number; stopped: number }, Partial<DialogKeyRules>][] = [
      [key("Enter", { repeat: true }), { enter }],
      [key("Enter", { repeat: true, target: area }), { enter }],
      [key("Enter", { repeat: true, target: button }), {}],
      [key("Enter", { repeat: true, target: area, ctrlKey: true }), { other: ctrlEnter }],
    ];
    for (const [e, over] of held) {
      dialogKey(e, rules(over).r);
      expect([n, e.prevented, e.stopped]).toEqual([0, 1, 1]);
    }
    dialogKey(key("Enter", { repeat: false }), rules({ enter }).r);
    expect(n).toBe(1);
  });
  it("a held Enter that writes newlines in a text area goes on repeating", () => {
    const target = { tagName: "TEXTAREA" } as unknown as EventTarget;
    const plain = key("Enter", { repeat: true, target }), shift = key("Enter", { repeat: true, shiftKey: true, target });
    expect(dialogKey(plain, rules().r)).toBe(false);
    expect(dialogKey(shift, rules({ enter: (e) => (e.shiftKey ? false : undefined) }).r)).toBe(false);
    expect([plain.prevented, shift.prevented]).toEqual([0, 0]);
  });
  it("Enter on a button or a link presses it, and does not confirm the dialog (#238)", () => {
    let n = 0;
    const { r } = rules({ enter: () => { n++; }, stop: "all" });
    for (const tagName of ["BUTTON", "A", "SUMMARY"]) {
      const e = key("Enter", { target: { tagName } as unknown as EventTarget });
      expect(dialogKey(e, r)).toBe(false);
      expect([e.prevented, e.stopped]).toEqual([0, 1]);
    }
    expect(n).toBe(0);
    dialogKey(key("Enter", { target: { tagName: "INPUT" } as unknown as EventTarget }), r);
    expect(n).toBe(1);
  });
  it("without an Enter action, Enter is not acted on", () => {
    const { r } = rules();
    const e = key("Enter");
    expect(dialogKey(e, r)).toBe(false);
    expect(e.prevented).toBe(0);
  });
  it("other keys: acted on only when the dialog says so", () => {
    const seen: string[] = [];
    const { r } = rules({ other: (e) => { seen.push(e.key); return e.key === "ArrowDown"; } });
    const down = key("ArrowDown"), a = key("a");
    expect(dialogKey(down, r)).toBe(true);
    expect(dialogKey(a, r)).toBe(false);
    expect(seen).toEqual(["ArrowDown", "a"]);
    expect([down.prevented, down.stopped, a.prevented, a.stopped]).toEqual([1, 1, 0, 0]);
  });
  it("`all` stops every key at the dialog, `handled` only the ones it acted on", () => {
    const typed = key("x");
    dialogKey(typed, rules({ stop: "all" }).r);
    expect([typed.prevented, typed.stopped]).toEqual([0, 1]);
    const passing = key("x");
    dialogKey(passing, rules().r);
    expect(passing.stopped).toBe(0);
  });
  it("Esc wins over the dialog's own keys: one press, one action", () => {
    let other = 0;
    const { r, calls } = rules({ other: () => { other++; return true; }, enter: () => { other++; } });
    dialogKey(key("Escape"), r);
    expect([calls.close, other]).toEqual([1, 0]);
  });
  it("the handler reads the rules on every press: new props apply without a remount", () => {
    let busy = true;
    let closes: string[] = [];
    let target = "first";
    const h = dialogKeyHandler(() => ({ close: () => { closes.push(target); }, busy: () => busy, stop: "handled" }));
    h(key("Escape"));
    expect(closes).toEqual([]);
    busy = false; target = "second";
    h(key("Escape"));
    expect(closes).toEqual(["second"]);
    closes = [];
  });
});

describe("dialog window listener", () => {
  it("adds one capture listener and the returned function removes that same one", () => {
    const added: unknown[][] = [], removed: unknown[][] = [];
    const target = { addEventListener: (...a: unknown[]) => { added.push(a); }, removeEventListener: (...a: unknown[]) => { removed.push(a); } };
    const h = () => {};
    const off = listenWindowKeys(target as never, h);
    expect(added).toEqual([["keydown", h, true]]);
    expect(removed).toEqual([]);
    off();
    expect(removed).toEqual(added);
  });
  it("opening and closing many dialogs leaves no listener behind", () => {
    const live = new Set<unknown>();
    const target = { addEventListener: (_: string, h: unknown) => { live.add(h); }, removeEventListener: (_: string, h: unknown) => { live.delete(h); } };
    const offs = Array.from({ length: 5 }, () => listenWindowKeys(target as never, () => {}));
    expect(live.size).toBe(5);
    offs.forEach((off) => off());
    expect(live.size).toBe(0);
  });
});

describe("dialog backdrop", () => {
  const veil = {}, box = {};
  it("`click`: a click on the veil closes; nothing closes while busy", () => {
    expect(backdropCloses("click", { type: "click", target: veil, currentTarget: veil }, false)).toBe(true);
    expect(backdropCloses("click", { type: "click", target: veil, currentTarget: veil }, true)).toBe(false);
  });
  it("`press`: only a press that starts on the veil itself (a selection dragged out of a field does not close)", () => {
    expect(backdropCloses("press", { type: "mousedown", target: veil, currentTarget: veil }, false)).toBe(true);
    expect((["click", "press"] as const).map((how) => backdropCloses(how, { type: how === "click" ? "click" : "mousedown", target: veil, currentTarget: veil, detail: 2 }, false))).toEqual([false, false]);
    expect(backdropCloses("press", { type: "mousedown", target: box, currentTarget: veil }, false)).toBe(false);
    expect(backdropCloses("press", { type: "click", target: veil, currentTarget: veil }, false)).toBe(false);
    expect(backdropCloses("press", { type: "mousedown", target: veil, currentTarget: veil }, true)).toBe(false);
  });
});

describe("dialog initial focus", () => {
  const field = () => { const f = { focused: 0, selected: 0, focus() { f.focused++; }, select() { f.selected++; } }; return f; };
  it("`now` focuses at once, `select` also selects the text", () => {
    const a = field(), b = field();
    focusInitial(() => a, "now");
    focusInitial(() => b, "select");
    expect([a.focused, a.selected, b.focused, b.selected]).toEqual([1, 0, 1, 1]);
  });
  it("`next-tick` waits, and closing before the tick cancels it", () => {
    const tasks: (() => void)[] = [];
    const later = (f: () => void) => { tasks.push(f); return () => { tasks.splice(tasks.indexOf(f), 1); }; };
    const a = field();
    focusInitial(() => a, "next-tick", later);
    expect(a.focused).toBe(0);
    tasks.splice(0).forEach((t) => t());
    expect(a.focused).toBe(1);
    const b = field();
    const cancel = focusInitial(() => b, "next-tick", later);
    cancel();
    tasks.splice(0).forEach((t) => t());
    expect(b.focused).toBe(0);
  });
  it("reads the element when it focuses, not before (an element rendered late)", () => {
    let el: ReturnType<typeof field> | undefined;
    const tasks: (() => void)[] = [];
    focusInitial(() => el, "next-tick", (f) => { tasks.push(f); return () => {}; });
    el = field();
    tasks[0]();
    expect(el.focused).toBe(1);
  });
});

describe("input methods", () => {
  it("Enter and Esc of an IME that is composing are left to it: no action, no default prevented", () => {
    let entered = 0;
    const { r, calls } = rules({ enter: () => { entered++; } });
    for (const e of [key("Enter", { isComposing: true }), key("Escape", { isComposing: true }), key("Enter", { keyCode: 229 }), key("Escape", { keyCode: 229 })]) {
      expect(dialogKey(e, r)).toBe(false);
      expect([e.prevented, e.stopped]).toEqual([0, 0]);
    }
    expect([entered, calls.close]).toEqual([0, 0]);
    // The same keys once the composition is over act as usual.
    expect(dialogKey(key("Enter", { isComposing: false, keyCode: 13 }), r)).toBe(true);
    expect(entered).toBe(1);
  });
  it("a dialog that owns the keyboard still keeps the composing key from the page below", () => {
    const { r, calls } = rules({ stop: "all", other: () => true });
    const e = key("ArrowDown", { isComposing: true });
    expect(dialogKey(e, r)).toBe(false);
    expect([calls.close, e.prevented, e.stopped]).toEqual([0, 0, 1]);
  });
});

describe("heading text", () => {
  it("plain text and a crumb: one text with the space", () => expect(joinedHeading("▞ NEW WORKTREE", true)).toBe("▞ NEW WORKTREE "));
  it("no crumb, or a heading of parts: inserted as it is", () => {
    expect(joinedHeading("▞ RENAME", false)).toBeNull();
    expect(joinedHeading(["▞ SYNC 3"], true)).toBeNull();
    expect(joinedHeading(() => "▞ X", true)).toBeNull();
    expect(joinedHeading(undefined, true)).toBeNull();
  });
});
