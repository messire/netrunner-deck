import { describe, expect, it } from "vitest";
import { draftOf, dropGone, setDraft, unsavedOn } from "./persona";

describe("an edited persona", () => {
  it("is unsaved until it is saved or is the saved one again", () => {
    setDraft("a", "bot", "calm!", "calm");
    expect(draftOf("a", "bot")).toBe("calm!");
    expect([unsavedOn(["a", "b"]), unsavedOn(["b"])]).toEqual([true, false]);
    setDraft("a", "bot", "calm", "calm");
    expect(unsavedOn(["a"])).toBe(false);
  });
  it("of a bot that is gone holds nothing up", () => {
    setDraft("a", "bot", "x", "");
    setDraft("b", "bot", "y", "");
    dropGone("a", ["other"]);
    expect([unsavedOn(["a"]), draftOf("b", "bot")]).toEqual([false, "y"]);
    dropGone("b", ["bot"]);
    expect(draftOf("b", "bot")).toBe("y");
    dropGone("b", []);
  });
});
