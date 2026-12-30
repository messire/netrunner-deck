import { describe, expect, it } from "vitest";
import { installOnRig, needsReboot, rebootBlock, rebootNote, rebootRig, UpdatePostponed, type RigInfo } from "./rig";

const info = (x: Partial<RigInfo> = {}): RigInfo => ({ version: "1", updates: true, can_restart: true, started_ms: 1, ...x });

describe("rig control", () => {
  it("warns only for a server that can reboot", () => {
    expect(needsReboot(info({ restart_pending: true }))).toBe(true);
    expect(needsReboot(info())).toBe(false);
    expect(needsReboot(info({ restart_pending: true, can_restart: false }))).toBe(false);
    expect(needsReboot(undefined)).toBe(false);
  });

  it("says why a server cannot be rebooted", () => {
    expect(rebootBlock("deck-server", true, info())).toBeNull();
    expect(rebootBlock("herdr", true, undefined)).toContain("HERDR");
    expect(rebootBlock("deck-server", false, info())).toBe("NODE OFFLINE");
    expect(rebootBlock("deck-server", true, { version: "0.9", updates: true })).toContain("UPDATE DECK-SERVER");
    expect(rebootNote("windows")).not.toBe(rebootNote("linux"));
  });

  it("waits through the gap until another start answers", async () => {
    const replies: (RigInfo | Error)[] = [info(), info(), new Error("link down"), info({ started_ms: 2 })];
    const asked: string[] = [];
    const call = async (m: string) => { asked.push(m); const r = replies.shift()!; if (r instanceof Error) throw r; return r; };
    expect((await rebootRig(call, async () => {})).started_ms).toBe(2);
    expect(asked).toEqual(["deck.server.restart", "deck.server.info", "deck.server.info", "deck.server.info"]);
  });

  it("an update waits the same way and ends with the update's error", async () => {
    const asked: string[] = [];
    const update = { channel: "stable" as const, error: "checksum mismatch" };
    await expect(rebootRig(async (m) => { asked.push(m); return info({ update }); }, async () => {}, 3, "deck.server.update.install")).rejects.toThrow("checksum mismatch");
    expect(asked).toEqual(["deck.server.update.install", "deck.server.info"]);
  });

  it("a postponed update waits for nothing, and the next try can go through", async () => {
    const by = { why: "stops" as const, turns: ["w1:p1"], holds: [], away: [] };
    const replies = [{ postponed: by }, info(), info({ started_ms: 2 })];
    const asked: string[] = [];
    const call = async (m: string) => { asked.push(m); return replies.shift() as RigInfo; };
    const e = await installOnRig(call, async () => {}).catch((x) => x);
    expect(e).toBeInstanceOf(UpdatePostponed);
    expect((e as UpdatePostponed).by).toEqual(by);
    expect(asked).toEqual(["deck.server.update.install"]);
    expect((await installOnRig(call, async () => {})).started_ms).toBe(2);
  });

  it("waits for a way back that takes its time, and keeps what the old server said of the bots", async () => {
    // A slow download (300 s), five looks for the bots, twice a minute for their rounds, the handover.
    let s = 0;
    const bots = { stopped: ["Atlas"] };
    const update = () => ({ channel: "stable" as const, installing: true, bots: s > 370 ? bots : null });
    const now = await installOnRig(async () => (s < 500 ? info({ update: update() }) : info({ started_ms: 2, update: { channel: "stable" } })), async (ms) => { s += ms / 1000; });
    expect([now.started_ms, now.bots]).toEqual([2, bots]);
  });

  it("ends with the server's own error, or when nothing comes back", async () => {
    await expect(rebootRig(async (m) => info(m === "deck.server.info" ? { restart_error: "handoff refused" } : {}), async () => {})).rejects.toThrow("handoff refused");
    await expect(rebootRig(async () => info(), async () => {}, 3)).rejects.toThrow("did not answer after the reboot");
  });
});
