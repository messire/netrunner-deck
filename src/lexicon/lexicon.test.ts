import { describe, expect, it } from "vitest";
import { commands } from "../actions";
import { switchNotice } from "../accountPrefs";
import { notifyText } from "../notify";
import { CANONICAL, LEGACY, shownText } from "./audit";
import { wording } from "./copy";
import { count, daemonState, lexicon, noun, plural, runState } from "./index";
import { nativeError } from "./native";

describe("canonical names", () => {
  it("entities in both numbers", () => {
    expect(Object.values(lexicon.entities).map((e) => `${e.one}/${e.many}`)).toEqual([
      "RUN/RUNS", "IDENTITY/IDENTITIES", "NODE/NODES", "DAEMON/DAEMONS", "LOADOUT/LOADOUTS", "LINK/LINKS", "QUICKHACK/QUICKHACKS",
      "ARCHIVE/ARCHIVES", "ALERT/ALERTS", "MESSAGE/MESSAGES", "REQUEST/REQUESTS", "QUOTA/QUOTAS", "ATTACHMENT/ATTACHMENTS",
    ]);
  });

  it("sections, exactly as approved", () => {
    expect(lexicon.sections).toEqual({
      app: "NETRUNNER DECK", runs: "RUNS", activityMatrix: "ACTIVITY MATRIX", identities: "IDENTITIES", nodes: "NODES",
      loadout: "LOADOUT", loadoutSync: "LOADOUT SYNC", loadoutCatalogue: "LOADOUT CATALOGUE", archives: "ARCHIVES", quickhacks: "QUICKHACKS",
      uplink: "UPLINK", daemons: "DAEMONS", deckConfig: "DECK CONFIG", commandInterface: "COMMAND INTERFACE", keyVault: "KEY VAULT",
      comms: "COMMS", connections: "CONNECTIONS", alerts: "ALERTS", rigControl: "RIG CONTROL", updates: "UPDATES",
      ice: "ICE", cyberware: "CYBERWARE",
    });
    expect(Object.values(lexicon.sections).join("|")).not.toMatch(/RUN (MAP|MATRIX)/);
  });

  it("one-off wording the owner approved", () => {
    expect(lexicon.flavor).toEqual({ later: "LATER, CHOOM", memoryDefrag: "MEMORY DEFRAG", afterlife: "AFTERLIFE" });
    expect(lexicon.states.flatlined).toBe("FLATLINED");
    expect(lexicon.messages.loadout.mismatch).toBe("LOADOUT MISMATCH");
  });
});

describe("derived labels", () => {
  it("action + entity", () => {
    expect(lexicon.actions.run.resume).toBe("RESUME RUN");
    expect(lexicon.actions.identity.switch).toBe("SWITCH IDENTITY");
    expect(lexicon.actions.link.establish).toBe("ESTABLISH LINK");
    expect(lexicon.actions.nodes.rescan).toBe("RESCAN NODES");
    expect(lexicon.actions.quickhack.unslot).toBe("UNSLOT QUICKHACK");
    expect(lexicon.actions.request).toEqual({ allow: "ALLOW", alwaysAllow: "ALWAYS ALLOW", deny: "DENY" });
  });

  it("messages and empty states", () => {
    expect(lexicon.messages.run.complete).toBe("RUN COMPLETE");
    expect(lexicon.messages.identity.switchFailed).toBe("IDENTITY SWITCH FAILED");
    expect(lexicon.messages.quota.depleted).toBe("QUOTA DEPLETED");
    expect(Object.values(lexicon.empty)).toEqual([
      "NO RUNS", "NO ACTIVE RUNS", "NO ARCHIVED RUNS", "NO IDENTITIES", "NO ACTIVE IDENTITY", "NO NODES DETECTED", "NO ACTIVE LINKS",
      "NO DAEMONS", "NO QUICKHACKS SLOTTED", "NO MESSAGES", "NO PENDING REQUESTS", "NO ALERTS", "NO DATA",
    ]);
  });

  it("counts", () => {
    expect([count(1, "run"), count(2, "run"), count(0, "identity"), count(1, "identity")]).toEqual(["1 run", "2 runs", "0 identities", "1 identity"]);
    expect([noun(1, "node"), noun(3, "node")]).toEqual(["node", "nodes"]);
    expect([plural(1, "branch", "branches"), plural(2, "branch", "branches")]).toEqual(["1 branch", "2 branches"]);
  });

  it("parameters land in the text", () => {
    expect(wording.title.links(3, 3)).toBe("3/3 NODES · LINK ACTIVE");
    expect(wording.title.links(2, 3)).toBe("2/3 NODES ONLINE");
    expect(wording.keys.input(0)).toBe("INPUT REQUIRED");
    expect(wording.keys.input(2)).toBe("INPUT REQUIRED · 2");
    expect(wording.addNode.found(1)).toBe("1 NODE DETECTED");
    expect(wording.archives.summary(2, 9, 1)).toBe("archived runs · 2 of 9 in 1 repo");
    expect(wording.rig.reboot(1)).toBe("REBOOT NODE");
    expect(wording.rig.reboot(2)).toBe("REBOOT NODES");
    expect(wording.transfer.done({ move: true, name: "atlas", from: "a", to: "b", path: "~/atlas", branches: 1, runs: 2 }))
      .toBe("Moved atlas to b (~/atlas): 1 branch, 2 runs, opened there; removed from a.");
  });
});

describe("states keep their meaning", () => {
  it("a run", () => {
    expect(["working", "blocked", "idle", "done", "unknown"].map(runState)).toEqual(["EXECUTING", "INPUT REQUIRED", "STANDBY", "COMPLETE", "UNKNOWN"]);
    expect(runState("compacting")).toBe("COMPACTING"); // not guessed
  });
  it("a daemon: failed and stopped are not complete", () => {
    expect(["running", "done", "failed", "stopped"].map(daemonState)).toEqual(["EXECUTING", "COMPLETE", "FAILED", "TERMINATED"]);
  });
  it("different things never share a word", () => {
    const { linkStates: l, verbs: v, states: s } = lexicon;
    expect(new Set([l.active, l.closed, l.lost, l.restored]).size).toBe(4);
    expect(new Set([v.close, v.archive, v.delete, v.remove, v.abort, v.terminate, v.scan, v.refresh]).size).toBe(8);
    expect(new Set(Object.values(s)).size).toBe(Object.values(s).length);
  });
  it("alerts say what happened", () => {
    expect(notifyText("request", "atlas / fix")).toEqual({ title: "INPUT REQUIRED", body: "atlas / fix — waiting for an answer" });
    expect(notifyText("done", "atlas / fix")).toEqual({ title: "RUN COMPLETE", body: "atlas / fix — finished its turn" });
    const s = { at_ms: 1, from: "a", to: null, reason: "", continued: 0, wait_until: null };
    expect(switchNotice("box", s, 0, (x) => x)).toBe("box: a reached its quota and no other identity has room");
  });
  it("native errors: Deck's own are reworded, foreign ones stay as they came", () => {
    expect(nativeError("no server is connected")).toBe("NO ACTIVE LINKS");
    expect(nativeError("archive: server me@box/x is not connected")).toBe("archive: no link to node me@box/x");
    const raw = "fatal: could not read from remote session server";
    expect(nativeError(raw)).toBe(raw);
  });
});

describe("search", () => {
  it("old words still find the commands, and are not shown", () => {
    const all = commands(undefined, [], null);
    const find = (w: string) => all.filter((c) => `${c.label} ${c.hint ?? ""} ${c.keys ?? ""}`.toLowerCase().includes(w));
    for (const w of ["harness", "archive", "sessions", "accounts"]) expect(find(w).length, w).toBeGreaterThan(0);
    for (const c of all) expect(`${c.label} ${c.hint ?? ""}`).not.toMatch(LEGACY);
  });
});

/** Literals that may keep a word the checks look for, and why. */
const ALLOWED: [file: RegExp, text: RegExp, why: string][] = [
  [/(^|\/)slash\.ts$/, /./, "Claude Code's own descriptions of its commands"],
  [/(^|\/)(transcript|subagents)\.ts$/, /^Agent$|^This session is being continued/, "tool name and text of Claude's transcript, matched, not shown"],
  [/./, /deck-server/, "program name"],
  [/./, /MCP servers/, "MCP's own term"],
  [/servers\.ts$/, /key or agent/, "SSH agent"],
  [/harness-sync\.ts$/, /\.agents|AGENTS\.md/, "file path"],
  [/SignInCard\.tsx$/, /^(COPY|NEW) LINK$/, "a web address, not a node link"],
  [/GitHubSignInCard\.tsx$/, /^waiting for GitHub/, "ordinary verb"],
  [/HarnessSync\.tsx$/, /NEVER SYNCED/, "a list of what is excluded, not a state"],
  [/ArchiveView\.tsx$/, /^LAST ACTIVE$/, "column: a time, not a state"],
];

describe("app-owned copy", () => {
  const files = import.meta.glob("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
  // Out of the check: the lexicon itself, tests, and the synthetic data of the browser stand-in.
  const own = Object.entries(files).filter(([f]) => f.startsWith("../") && !/\.test\.|\.d\.ts$|\/tauri\.ts$/.test(f));

  it("has no old words and no canonical word spelled outside the lexicon", () => {
    expect(own.length).toBeGreaterThan(50);
    const bad: string[] = [];
    for (const [f, source] of own) for (const t of shownText(f, source)) {
      if (!LEGACY.test(t.text) && !CANONICAL.test(t.text)) continue;
      if (!ALLOWED.some(([file, text]) => file.test(f) && text.test(t.text))) bad.push(`${f.slice(3)}:${t.line}: ${t.text}`);
    }
    expect(bad).toEqual([]);
  });

  it("the lexicon itself has no old words", () => {
    const { searchAliases: _hidden, ...shown } = lexicon;
    const texts: string[] = [];
    const walk = (v: unknown) => { if (typeof v === "string") texts.push(v); else if (v && typeof v === "object") Object.values(v).forEach(walk); };
    walk(shown); walk(wording);
    const legacy = texts.map((t) => t.replace(/deck-server|Herdr server|\[server\]/gi, "")).filter((t) => LEGACY.test(t) && !/is waiting|waiting for an answer/.test(t));
    expect(legacy).toEqual([]);
  });

  it("the check sees labels and skips code", () => {
    const seen = (s: string) => shownText("x.tsx", s).map((t) => t.text);
    expect(seen(`const a = <button class="SERVER x" title="session">ADD ACCOUNT</button>;`)).toEqual(["session", "ADD ACCOUNT"]);
    expect(seen("const a = { label: `RUN ${x}` };")).toEqual(["RUN …"]);
    expect(seen(`if (kind === "session") api.call("servers_list");`)).toEqual([]);
  });
});
