import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { RigInfo } from "./rig";
import { botsNote, checkError, needsChannel, nodeBuild, nodeNote, nodeOffer, offerNote, postponedLines, type NodeUpdate } from "./updates";

const info = (u?: Partial<NodeUpdate>, x: Partial<RigInfo> = {}): RigInfo =>
  ({ version: "0.10.0", commit: "1ab211e0aaaa", updates: true, ...(u ? { update: { channel: "stable", checked_ms: 1, ...u } } : {}), ...x });
const available = { version: "0.20.0", commit: "b", older: false };

describe("updates", () => {
  it("offers only what the server can install", () => {
    expect(nodeOffer(info({ available }))).toEqual(available);
    expect(nodeOffer(info({ available, off: "disabled in update.json" }))).toBeNull();
    expect(nodeOffer(info({}))).toBeNull();
    expect(nodeOffer(info())).toBeNull();
    expect(nodeOffer(undefined)).toBeNull();
  });

  it("names the running build", () => {
    expect(nodeBuild(info({ release: "0.19.0" }))).toBe("v0.19.0 · 1ab211e");
    expect(nodeBuild(info({}))).toBe("1ab211e");
    expect(nodeBuild(undefined)).toBe("");
  });

  it("names the bots a release cannot read, before and after", () => {
    expect(offerNote(info({ available: { ...available, stopped: ["Atlas", "Borea"] } }))).toMatch(/: Atlas, Borea$/);
    expect(offerNote(info({ available: { ...available, stopped: [] } }))).toBeNull();
    expect(offerNote(info({ available }))).toBeNull();
    expect(offerNote(info({ off: "disabled in update.json", available: { ...available, stopped: ["Atlas"] } }))).toBeNull();
    expect(botsNote({ stopped: [], error: "migration.json is damaged" })).toContain("migration.json is damaged");
    expect(botsNote(null)).toBeNull();
  });

  it("says why an update was postponed, what is open and what to do", () => {
    const name = (pane: string) => (pane === "w1:p1" ? "atlas" : pane);
    const none = { turns: [], holds: [], away: [] };
    const stops = postponedLines({ why: "stops", turns: ["w1:p1", "w1:p2"], holds: ["w1:p3"], away: [], error: null }, name);
    expect(stops[0]).toContain("Nothing was stopped.");
    expect(stops.slice(1, 3)).toEqual(["turns that run: atlas, w1:p2", "open requests: w1:p3"]);
    expect(stops.slice(3).map((l) => l.slice(0, 3))).toEqual(["1. ", "2. ", "3. "]);
    expect(stops.at(-1)).toContain("deck-server stop, deck-server update, deck-server start");
    expect(stops.at(-1)).toContain("%LOCALAPPDATA%\\deck-server\\bin");
    // Nothing is open: why and the steps stay, since a message may still come.
    expect(postponedLines({ why: "stops", ...none }, name)).toHaveLength(4);
    expect(postponedLines({ why: "older", ...none, turns: ["w1:p1"] }, name).at(-1)).toBe("2. Try the update again.");
    const unknown = postponedLines({ why: "unknown", ...none, error: "ping: no answer" }, name);
    expect(unknown.slice(1)).toEqual(["ping: no answer", "1. Try the update again."]);
    expect(postponedLines({ why: "unknown", ...none, away: ["w1:p1"] }, name)[1]).toBe("no link to: atlas");
  });

  it("the workflows write what a deck-server asks of a release", () => {
    const run = execFileSync(process.execPath, ["scripts/bot-contract.mjs"], { encoding: "utf8" });
    const spec = readFileSync("server/crates/deck-constructs/src/spec.rs", "utf8");
    expect(spec).toContain(`pub const NEWEST: u32 = ${run.trim()};`);
    for (const f of ["deck-server.yml", "release.yml"]) {
      const text = readFileSync(`.github/workflows/${f}`, "utf8");
      expect(text).toContain("bot_contract:");
      expect(text).toContain("node scripts/bot-contract.mjs");
    }
    expect(readFileSync("server/crates/deck-constructs/src/release.rs", "utf8")).toContain('rename = "bot_contract"');
  });

  it("says why there is nothing to install", () => {
    expect(nodeNote(false, info({}))).toBe("NODE OFFLINE");
    expect(nodeNote(true, undefined)).toBe("READING NODE…");
    expect(nodeNote(true, info())).toContain("UPDATES ITSELF");
    expect(nodeNote(true, info(undefined, { updates: false }))).toContain("LOCAL BUILD");
    expect(nodeNote(true, info({ off: "local build (no HERDR_BUILD_COMMIT)" }))).toContain("LOCAL BUILD");
    expect(nodeNote(true, info({ off: "disabled in update.json" }))).toBe("UPDATES OFF");
    expect(nodeNote(true, info({ checked_ms: null }))).toBe("CHECKING…");
    expect(nodeNote(true, info({}))).toBe("UP TO DATE");
    expect(nodeNote(true, info({ error: "curl: (22) The requested URL returned error: 404" }))).toBe("NO RELEASE IN THIS CHANNEL YET");
    expect(checkError("curl: (6) Could not resolve host")).toBe("CHECK FAILED");
  });

  it("tells a server the channel only when it follows another one", () => {
    expect(needsChannel(info({ channel: "preview" }), "stable")).toBe(true);
    expect(needsChannel(info({}), "stable")).toBe(false);
    expect(needsChannel(info({ installing: true }), "preview")).toBe(false);
    expect(needsChannel(info(), "preview")).toBe(false);
  });
});
