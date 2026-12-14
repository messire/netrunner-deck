import { describe, expect, it } from "vitest";
import type { RigInfo } from "./rig";
import { checkError, needsChannel, nodeBuild, nodeNote, nodeOffer, type NodeUpdate } from "./updates";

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
