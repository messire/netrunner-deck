import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DOUBLE_MS, createOnce } from "./once";

/** A server that answers when told to. */
const server = () => {
  const asked: { ok: (id: string) => void; no: (e: Error) => void }[] = [];
  return { asked, create: () => new Promise<string>((ok, no) => asked.push({ ok, no })) };
};

describe("+ makes one session at a time (#114)", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("a double click makes one, however fast the answer comes; another space is not held up", async () => {
    const once = createOnce(), s = server();
    const first = once("w1", s.create);
    expect(await once("w1", s.create)).toBeUndefined();
    const other = once("w2", s.create);
    expect(s.asked).toHaveLength(2);
    s.asked[0].ok("p1"); s.asked[1].ok("p2");
    expect(await Promise.all([first, other])).toEqual(["p1", "p2"]);
    expect(await once("w1", s.create)).toBeUndefined();
    vi.advanceTimersByTime(DOUBLE_MS);
    void once("w1", s.create);
    expect(s.asked).toHaveLength(3);
  });

  it("after an error it can be tried again at once", async () => {
    const once = createOnce(), s = server();
    const first = once("w1", s.create);
    void once("w1", s.create);
    s.asked[0].no(new Error("no link"));
    await expect(first).rejects.toThrow("no link");
    const again = once("w1", s.create);
    expect(s.asked).toHaveLength(2);
    s.asked[1].ok("p1");
    expect(await again).toBe("p1");
  });

  it("App creates its tabs through it", () => {
    const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
    expect(app.match(/api\.action\("tab\.create"/g)).toHaveLength(1);
    // The new session is shown at once: a slow server's tree is not waited for.
    expect(app).not.toMatch(/\.finally\(refetchTree\)/);
    expect(app).toMatch(/createTab\(target\.workspaceId, \(\) => api\.action\("tab\.create"/);
  });
});
