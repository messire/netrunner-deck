import { describe, expect, it } from "vitest";
import { createVault, type CopyPlan, type EnvFile } from "./vault";

/** A machine with one `.env` (null: none), and what it was asked to write. `old`: it knows neither versions nor `replace`. */
function machine(text: string | null, old = false) {
  const m = { text, old, asked: [] as string[], down: false };
  const version = () => (m.text === null ? "absent" : `v ${m.text}`);
  const vault = createVault((async (_server: string, method: string, p: Record<string, unknown> = {}) => {
    m.asked.push(method);
    if (m.down) throw new Error("no answer within 20s");
    if (method === "deck.secrets.read") return { path: "/home/me/.claude/.env", exists: m.text !== null, text: m.text ?? "", ...(m.old ? {} : { version: version() }) };
    if (method !== "deck.secrets.replace" || m.old) throw new Error(`the server refused ${method}: unknown method ${method}`);
    if (p.was !== version()) return { replaced: false };
    m.text = String(p.text);
    return { replaced: true };
  }) as Parameters<typeof createVault>[0]);
  return { m, vault };
}

describe("SAVE", () => {
  it("writes over the file that was read, and makes one where there was none", async () => {
    for (const there of ["A=1\n", null]) {
      const { m, vault } = machine(there);
      expect(await vault.save("n", await vault.read("n"), "A=2\n")).toBeNull();
      expect(m.text).toBe("A=2\n");
    }
  });

  it("writes nothing over a file that was changed, deleted or made meanwhile", async () => {
    for (const [there, now] of [["A=1\n", "B=1\n"], ["A=1\n", null], [null, "B=1\n"], [null, ""]] as const) {
      const { m, vault } = machine(there);
      const file = await vault.read("n");
      m.text = now;
      expect(await vault.save("n", file, "A=2\n")).toBe("changed");
      expect(m.text).toBe(now);
    }
  });

  it("does not write on a node that cannot compare, whether the read or the write shows it", async () => {
    const { m, vault } = machine("A=1\n", true);
    const file = await vault.read("n");
    expect(await vault.save("n", file, "A=2\n")).toBe("old");
    // The deck-server there was put back to an older one after the read.
    expect(await vault.save("n", { ...file, version: "v A=1\n" } satisfies EnvFile, "A=2\n")).toBe("old");
    expect(m.text).toBe("A=1\n");
    expect(m.asked).not.toContain("deck.secrets.write");
  });

  it("a call without an answer is an error, no refusal", async () => {
    const { m, vault } = machine("A=1\n");
    const file = await vault.read("n");
    m.down = true;
    await expect(vault.save("n", file, "A=2\n")).rejects.toThrow("no answer");
  });
});

describe("COPY TO", () => {
  const SOURCE = "SHARED=new\nFRESH=1\n";

  it("writes what the preview counted, without reading again", async () => {
    const { m, vault } = machine("SHARED=old\nKEEP=1\n");
    const plan = await vault.preview("n", SOURCE) as CopyPlan;
    expect([plan.added, plan.replaced]).toEqual([1, 1]);
    expect(await vault.copy("n", plan)).toBeNull();
    expect(m.text).toBe("SHARED=new\nKEEP=1\nFRESH=1\n");
    expect(m.asked).toEqual(["deck.secrets.read", "deck.secrets.replace"]);
  });

  it("writes nothing when the target changed after the preview; a new preview shows the other merge", async () => {
    const { m, vault } = machine("SHARED=old\n");
    const plan = await vault.preview("n", SOURCE) as CopyPlan;
    m.text = "SHARED=old\nFRESH=there\n";
    expect(await vault.copy("n", plan)).toBe("changed");
    expect(m.text).toBe("SHARED=old\nFRESH=there\n");
    const again = await vault.preview("n", SOURCE) as CopyPlan;
    expect([again.added, again.replaced]).toEqual([0, 2]);
    expect(await vault.copy("n", again)).toBeNull();
  });

  it("has no preview on a node that could not keep to it", async () => {
    const { m, vault } = machine("SHARED=old\n", true);
    expect(await vault.preview("n", SOURCE)).toBe("old");
    expect(m.asked).toEqual(["deck.secrets.read"]);
  });
});
