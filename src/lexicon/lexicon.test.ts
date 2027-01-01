import { afterEach, describe, expect, it } from "vitest";
import { createEffect, createMemo, createRoot } from "solid-js";
import { commands } from "../actions";
import { switchNotice } from "../accountPrefs";
import { appearance, resetAppearance, setLexiconPreference, setModePreference, setThemePreference, type LexiconId } from "../appearance";
import { notifyText } from "../notify";
import fixture from "./__fixtures__/netrunner-v1.json";
import { CANONICAL, LEGACY, STANDARD, shownText, staticReads } from "./audit";
import { buildWording, withExceptions, wording, wordingFor } from "./copy";
import { LEXICON_IDS, LEXICON_SETS, activeLexicon, chatState, count, daemonState, lexicon, lexiconFor, noun, plural, runState } from "./index";
import { nativeError, nativeErrorFor } from "./native";
import { countIn, daemonStateIn, nounIn, runStateIn } from "./terms";

afterEach(() => setLexiconPreference("netrunner"));

/** Sample arguments every builder is called with. */
const ARGS: unknown[][] = [[2, 3, 1, 0], [1, 1, 1, 1], ["x", "y", "z", "w"], [true, true, true, true], [false, false, false, false], [0, 0, 0, 0]];
const FOREIGN = [
  "no server is connected", "archive: server me@box/x is not connected", "unknown server a/b", "session s1 is not in the archive any more",
  "the headless agent did not start", "the agent did not show its prompt within 30s", "only a server on this machine can be stopped",
  "no server is checked", "fatal: could not read from remote session server",
];

/** Every word and sentence one set shows, by path; builders with each of ARGS. */
function snapshot(id: LexiconId, typed = false): Record<string, string> {
  const out: Record<string, string> = {};
  const walk = (v: unknown, p: string) => {
    if (typeof v === "string") out[p] = v;
    else if (typeof v === "function") ARGS.forEach((a, i) => {
      // `typed`: only arguments of the parameter's type (afterlife takes a string).
      if (typed && p.endsWith("afterlife") && typeof a[0] !== "string") return;
      try { const r = (v as (...x: unknown[]) => unknown)(...a); if (typeof r === "string") out[`${p}#${i}`] = r; else walk(r, `${p}#${i}`); } catch { /* wrong argument kind */ }
    });
    else if (v && typeof v === "object") for (const [k, x] of Object.entries(v)) walk(x, p ? `${p}.${k}` : k);
  };
  const t = lexiconFor(id);
  walk(t, "lexicon"); walk(wordingFor(id), "wording");
  for (const k of Object.keys(t.entities)) for (const n of [0, 1, 2]) { out[`count.${k}.${n}`] = countIn(t, n, k as never); out[`noun.${k}.${n}`] = nounIn(t, n, k as never); }
  for (const s of ["working", "blocked", "idle", "done", "unknown", "compacting"]) out[`runState.${s}`] = runStateIn(t, s);
  for (const s of ["running", "done", "failed", "stopped", "weird"]) out[`daemonState.${s}`] = daemonStateIn(t, s);
  for (const m of FOREIGN) out[`nativeError.${m}`] = nativeErrorFor(id)(m);
  return out;
}
/** What the user can read: no hidden aliases, no protected list, no prose-only participles. */
const shown = (id: LexiconId) => Object.entries(snapshot(id, true)).filter(([k]) => !/^lexicon\.(searchAliases|protectedTerms|phrases)\.|^nativeError\./.test(k));
/** Key structure, with the kind of each leaf. */
const shape = (v: unknown): unknown =>
  typeof v === "function" ? "function" : Array.isArray(v) ? "array" : v && typeof v === "object" ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, shape(x)])) : typeof v;

describe("canonical names", () => {
  it("entities in both numbers", () => {
    expect(Object.values(lexicon.entities).map((e) => `${e.one}/${e.many}`)).toEqual([
      "RUN/RUNS", "IDENTITY/IDENTITIES", "NODE/NODES", "DAEMON/DAEMONS", "DAEMON/DAEMONS", "CONSTRUCT/CONSTRUCTS", "GIG/GIGS", "LOADOUT/LOADOUTS", "LINK/LINKS", "QUICKHACK/QUICKHACKS",
      "ARCHIVE/ARCHIVES", "ALERT/ALERTS", "MESSAGE/MESSAGES", "REQUEST/REQUESTS", "QUOTA/QUOTAS", "ATTACHMENT/ATTACHMENTS",
    ]);
  });

  it("sections, exactly as approved", () => {
    expect(lexicon.sections).toEqual({
      app: "NETRUNNER DECK", runs: "RUNS", activityMatrix: "ACTIVITY MATRIX", identities: "IDENTITIES", nodes: "NODES",
      loadout: "LOADOUT", loadoutSync: "LOADOUT SYNC", loadoutCatalogue: "LOADOUT CATALOGUE", archives: "ARCHIVES", quickhacks: "QUICKHACKS", constructs: "CONSTRUCTS", tasks: "GIGS",
      uplink: "UPLINK", daemons: "DAEMONS", deckConfig: "DECK CONFIG", commandInterface: "COMMAND INTERFACE", keyVault: "KEY VAULT",
      comms: "COMMS", connections: "CONNECTIONS", alerts: "ALERTS", rigControl: "RIG CONTROL", updates: "UPDATES",
      ice: "ICE", cyberware: "CYBERWARE", persona: "PERSONA", appearance: "OPTICS", decisions: "YOUR CALL", ledger: "MEMORY", telemetry: "TELEMETRY", health: "SYSTEM HEALTH",
    });
    expect(Object.values(lexicon.sections).join("|")).not.toMatch(/RUN (MAP|MATRIX)/);
  });

  it("one-off wording the owner approved", () => {
    // Approved later than the others (docs/lexicon.md, #121).
    const { allQuiet, healthClear, overloaded, ...approved } = lexicon.flavor;
    // System Health (#169): proposed, listed in docs/lexicon.md.
    expect([healthClear, overloaded]).toEqual(["NOTHING FOUND, CHOOM", "redlined"]);
    expect(allQuiet).toBe("ALL QUIET, CHOOM");
    expect(approved).toEqual({ later: "LATER, CHOOM", memoryDefrag: "MEMORY DEFRAG", afterlife: "AFTERLIFE" });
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
      "NO DAEMONS", "NO QUICKHACKS SLOTTED", "NO CONSTRUCTS", "NO MESSAGES", "NO PENDING REQUESTS", "NO ALERTS", "NO DATA",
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
    expect(wording.transfer.done({ move: true, name: "atlas", from: "a", to: "b", path: "~/atlas", branches: 1, runs: 2, left: "it changed" }))
      .toBe("Copied atlas to b (~/atlas): 1 branch, 2 runs, opened there. a was not emptied: it changed");
  });
});

describe("states keep their meaning", () => {
  it("a run", () => {
    expect(["working", "blocked", "idle", "done", "unknown"].map(runState)).toEqual(["EXECUTING", "INPUT REQUIRED", "STANDBY", "COMPLETE", "UNKNOWN"]);
    expect(runState("compacting")).toBe("COMPACTING"); // not guessed
  });
  it("a chat in the matrix, its legend and the bookmarks", () => {
    expect((["run", "input", "failed", "idle", "unknown"] as const).map(chatState)).toEqual(["EXECUTING", "INPUT REQUIRED", "FAILED", "STANDBY", "UNKNOWN"]);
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
    expect(notifyText({ pane: "p", kind: "request" }, "atlas / fix")).toEqual({ title: "INPUT REQUIRED", body: "atlas / fix — waiting for an answer" });
    expect(notifyText({ pane: "p", kind: "done" }, "atlas / fix")).toEqual({ title: "RUN COMPLETE", body: "atlas / fix — finished its turn" });
    expect(notifyText({ pane: "p", kind: "done", answers: 1 }, "atlas / fix").body).toBe("atlas / fix — finished its turn");
    expect(notifyText({ pane: "p", kind: "done", answers: 3 }, "atlas / fix")).toEqual({ title: "RUN COMPLETE", body: "atlas / fix — 3 answers" });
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

/** Words stored in a signal on purpose: delivered text (an error line, a result line) keeps the words it was written in. */
const DELIVERED: [file: RegExp, text: RegExp, why: string][] = [
  [/^App\.tsx:/, /setActionError\(nativeError\(m\)\)/, "an error line"],
  [/^App\.tsx:/, /set(Xfer|Hx)State\(\{ step: \{ phase: wording\.transfer\.phase\.complete/, "the last step of a finished transfer, with its result"],
  [/^components\/ChatView\.tsx:/, /setError\(wording\.comms\.(uploadFailed|deckOnly|replyMoved)\)/, "an error line"],
  [/^components\/HarnessSync\.tsx:/, /setNotice\(\{ (?:bad: true, )?text: wording\.loadoutSync\.(applied|failed)\(/, "the result line of a sync"],
];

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
  [/SignInCard\.tsx$/, /^STARTING…$/, "the sign-in is starting (a busy button), not a run's state; the same in every set"],
  [/HarnessSync\.tsx$/, /NEVER SYNCED/, "a list of what is excluded, not a state"],
  [/ArchiveView\.tsx$/, /^LAST ACTIVE$/, "column: a time, not a state"],
];

describe("app-owned copy", () => {
  const files = import.meta.glob("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
  // Out of the check: the lexicon itself, tests, and the synthetic data of the browser stand-in.
  const own = Object.entries(files).filter(([f]) => f.startsWith("../") && !/\.test\.|\.d\.ts$|\/(tauri|standin-\w+)\.ts$/.test(f));

  it("has no old words and no canonical word spelled outside the lexicon", () => {
    expect(own.length).toBeGreaterThan(50);
    const bad: string[] = [];
    for (const [f, source] of own) for (const t of shownText(f, source)) {
      if (!LEGACY.test(t.text) && !CANONICAL.test(t.text) && !STANDARD.test(t.text)) continue;
      if (!ALLOWED.some(([file, text]) => file.test(f) && text.test(t.text))) bad.push(`${f.slice(3)}:${t.line}: ${t.text}`);
    }
    expect(bad).toEqual([]);
  });

  it("the Netrunner set itself has no old words", () => {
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

describe("two sets, one contract", () => {
  it("every registered set is complete: same keys, same builders, no empty label", () => {
    expect([...LEXICON_IDS].sort()).toEqual(["netrunner", "standard", "zen"]);
    expect(Object.keys(LEXICON_SETS).sort()).toEqual(["netrunner", "standard", "zen"]);
    for (const id of LEXICON_IDS) {
      expect(shape(lexiconFor(id)), id).toEqual(shape(lexiconFor("netrunner")));
      expect(shape(wordingFor(id)), id).toEqual(shape(wordingFor("netrunner")));
      expect(Object.keys(snapshot(id)).sort(), id).toEqual(Object.keys(snapshot("netrunner")).sort());
      // Only a purely decorative phrase may be empty (the surface keeps its decoration, the phrase is absent).
      const blank = Object.entries(snapshot(id, true)).filter(([k, v]) => !v.trim() && k !== "lexicon.flavor.afterlife").map(([k]) => k);
      expect(blank, id).toEqual([]);
    }
  });

  it("the completeness check fires on a set with a missing word and on a word where a builder belongs", () => {
    const base = lexiconFor("standard") as unknown as Record<string, Record<string, unknown>>;
    const copy = (): Record<string, Record<string, unknown>> => Object.fromEntries(Object.entries(base).map(([k, v]) => [k, v && typeof v === "object" && !Array.isArray(v) ? { ...v } : v])) as never;
    const nr = shape(lexiconFor("netrunner"));
    const missing = copy();
    delete missing.sections[Object.keys(missing.sections)[0]];
    expect(shape(missing)).not.toEqual(nr);
    const builder = copy();
    const fn = Object.keys(builder.messages).find((k) => typeof builder.messages[k] === "function")!;
    builder.messages[fn] = "a fixed sentence";
    expect(shape(builder)).not.toEqual(nr);
  });

  it("Netrunner is Lexicon v1 word for word, and every word it has is pinned", () => {
    const now = snapshot("netrunner");
    const pinned = fixture as Record<string, string>;
    const changed = Object.entries(pinned).filter(([k, v]) => now[k] !== v).map(([k, v]) => `${k}: ${v} → ${now[k]}`);
    expect(changed).toEqual([]);
    // A new word of Netrunner goes into the fixture on purpose (after the owner's OK), never by default.
    const unpinned = Object.entries(now).filter(([k]) => !Object.hasOwn(pinned, k)).map(([k, v]) => `${k}: ${v}`);
    expect(unpinned).toEqual([]);
  });

  it("Standard speaks ordinary technical words", () => {
    const t = lexiconFor("standard");
    expect(Object.values(t.entities).map((e) => `${e.one}/${e.many}`)).toEqual([
      "SESSION/SESSIONS", "ACCOUNT/ACCOUNTS", "SERVER/SERVERS", "AGENT/AGENTS", "BACKGROUND TASK/BACKGROUND TASKS", "BOT/BOTS", "TASK/TASKS", "HARNESS/HARNESSES", "CONNECTION/CONNECTIONS", "QUICK ACTION/QUICK ACTIONS",
      "ARCHIVE/ARCHIVES", "NOTIFICATION/NOTIFICATIONS", "MESSAGE/MESSAGES", "REQUEST/REQUESTS", "USAGE LIMIT/USAGE LIMITS", "ATTACHMENT/ATTACHMENTS",
    ]);
    expect(t.sections).toEqual({
      app: "NETRUNNER DECK", runs: "SESSIONS", activityMatrix: "SESSION MAP", identities: "ACCOUNTS", nodes: "SERVERS",
      loadout: "HARNESS", loadoutSync: "HARNESS SYNC", loadoutCatalogue: "HARNESS CATALOGUE", archives: "ARCHIVE", quickhacks: "QUICK ACTIONS", constructs: "BOTS", tasks: "TASKS",
      uplink: "PULL LOG", daemons: "BACKGROUND TASKS", deckConfig: "PREFERENCES", commandInterface: "COMMAND PALETTE", keyVault: "SECRETS",
      comms: "CHAT", connections: "SIGN-INS", alerts: "NOTIFICATIONS", rigControl: "SERVER RESTARTS", updates: "UPDATES",
      ice: "GUARDS", cyberware: "PLUGINS", persona: "PERSONA", appearance: "APPEARANCE", decisions: "DECISIONS", ledger: "RECORDS", telemetry: "STATISTICS", health: "SYSTEM HEALTH",
    });
    expect(t.flavor).toEqual({ later: "LATER", memoryDefrag: "CONTEXT COMPACTION", afterlife: "", allQuiet: "NOTHING TO DECIDE", healthClear: "NOTHING FOUND", overloaded: "overloaded" });
    expect(t.appearance).toEqual({ name: "STANDARD", theme: "THEME", mode: "COLOR MODE", lexicon: "TERMINOLOGY", dark: "DARK", light: "LIGHT", system: "SYSTEM" });
    expect(wordingFor("standard").appearance.reset).toBe("RESET APPEARANCE");
    expect([t.actions.run.resume, t.actions.identity.switch, t.actions.link.establish, t.actions.nodes.rescan, t.actions.node.reboot, t.actions.quickhack.unslot])
      .toEqual(["RESUME SESSION", "SWITCH ACCOUNT", "OPEN CONNECTION", "RESCAN SERVERS", "RESTART SERVER", "UNPIN QUICK ACTION"]);
    expect([t.actions.node.terminate, t.actions.daemon.terminate, t.actions.run.abort, t.actions.archives.open, t.actions.quickhack.execute])
      .toEqual(["STOP SERVER", "STOP BACKGROUND TASK", "INTERRUPT SESSION", "SHOW ARCHIVES", "RUN QUICK ACTION"]);
    expect([t.messages.run.complete, t.messages.quota.depleted, t.messages.node.flatlined, t.messages.daemon.terminated, t.empty.nodes, t.empty.activeLinks])
      .toEqual(["SESSION COMPLETE", "USAGE LIMIT EXHAUSTED", "SERVER CRASHED", "BACKGROUND TASK STOPPED", "NO SERVERS FOUND", "NO ACTIVE CONNECTIONS"]);
    const w = wordingFor("standard");
    expect([w.common.scanning, w.config.nodesSummary(2, 1, 0, true), w.daemons.noneFailed, w.config.alertsAbout])
      .toEqual(["SCANNING…", "2 connections · 1 online · scanning…", "none failed or stopped", "sessions on every connected server · only for a session you are not looking at"]);
    expect(nativeErrorFor("standard")("only a server on this machine can be stopped")).toBe("only a server on this machine can be stopped");
    expect(nativeErrorFor("standard")("session s1 is not in the archive any more")).toBe("session s1 is not in the archive any more");
  });

  it("Standard's whole-sentence exceptions say exactly this", () => {
    // Every `copy` entry of the set, with its value: a new one is added here on purpose.
    const expected: Record<string, string> = {
      "rig.note": "Idle sessions reload at once, running ones after their turn. Every session resumes where it left off.",
      "vault.none": "NO ACTIVE CONNECTIONS. SECRETS live on a server's machine.",
      "comms.deckOnly": "attachments need a session on a deck-server",
      "comms.tooOld": "this deck-server is too old to take files; it gets them after its next update",
      "comms.abort": "INTERRUPT TURN",
      "menu.refreshIdentitiesHint": "accounts and usage limits",
      "config.linkColumn": "ON",
      "title.rebootPending": "harness synced: a server needs a restart (PREFERENCES › SERVER RESTARTS)",
    };
    expect(LEXICON_SETS.standard.copy).toEqual(expected);
    const at = (w: unknown, path: string) => path.split(".").reduce<unknown>((o, k) => (o as Record<string, unknown>)[k], w);
    for (const [path, text] of Object.entries(expected)) {
      expect(at(wordingFor("standard"), path), path).toBe(text);
      // The exception replaces a sentence the shared wording would have said differently, in Standard only.
      expect(at(withExceptions(buildWording(lexiconFor("standard"))), path), path).not.toBe(text);
      expect(at(wordingFor("netrunner"), path), path).toBe((fixture as Record<string, string>)[`wording.${path}`]);
    }
    expect(LEXICON_SETS.netrunner.copy ?? {}).toEqual({});
    expect(() => withExceptions(buildWording(lexiconFor("standard")), { "title.links": "x" })).toThrow(/no sentence at title.links/);
  });

  it("Zen speaks the approved Zen terms and Standard's words for the rest", () => {
    const t = lexiconFor("zen"), s = lexiconFor("standard");
    expect(Object.values(t.entities).map((e) => `${e.one}/${e.many}`)).toEqual([
      "PATH/PATHS", "AVATAR/AVATARS", "TEMPLE/TEMPLES", "SPIRIT/SPIRITS", "SPIRIT/SPIRITS", "SHIKIGAMI/SHIKIGAMI", "TASK/TASKS", "DISCIPLINE/DISCIPLINES", "CONNECTION/CONNECTIONS", "TALISMAN/TALISMANS",
      "ARCHIVE/ARCHIVES", "NOTIFICATION/NOTIFICATIONS", "MESSAGE/MESSAGES", "REQUEST/REQUESTS", "USAGE LIMIT/USAGE LIMITS", "ATTACHMENT/ATTACHMENTS",
    ]);
    expect(t.sections).toEqual({
      ...s.sections,
      app: "ZEN DECK", runs: "PATHS", activityMatrix: "GARDEN", identities: "AVATARS", nodes: "TEMPLES",
      loadout: "DISCIPLINE", loadoutSync: "DISCIPLINE SYNC", loadoutCatalogue: "DISCIPLINE CATALOGUE", archives: "SCROLLS", quickhacks: "TALISMANS", constructs: "SHIKIGAMI",
      uplink: "MESSENGER", daemons: "SPIRITS", deckConfig: "HARMONY", commandInterface: "RITUALS", keyVault: "SEALS", comms: "DIALOGUE", telemetry: "ABACUS", health: "PULSE",
      rigControl: "TEMPLE RESTARTS",
    });
    expect(t.appearance).toEqual({ ...s.appearance, name: "ZEN" });
    expect({ verbs: t.verbs, states: t.states, flavor: t.flavor, protectedTerms: t.protectedTerms })
      .toEqual({ verbs: s.verbs, states: s.states, flavor: { ...s.flavor, healthClear: "STILL WATER, NOTHING FOUND", overloaded: "overburdened" }, protectedTerms: s.protectedTerms });
    expect([t.actions.identity.add, t.actions.identity.switch, t.actions.identity.remove, t.actions.node.reboot, t.actions.quickhack.slot, t.actions.daemon.terminate])
      .toEqual(["ADD AVATAR", "SWITCH AVATAR", "REMOVE AVATAR", "RESTART TEMPLE", "PIN TALISMAN", "STOP SPIRIT"]);
    // No Standard noun where Zen has its own term. deck-server and Herdr's server are programs' names,
    // `[server]` a key of the node's config file: they stay.
    const STANDARD_NOUN = /\b(sessions?|accounts?|(?<!deck-)servers?|agents?|harness(es)?|quick actions?|preferences|secrets|chat|command palette|pull log|netrunner deck)\b/i;
    expect(shown("zen").filter(([, v]) => STANDARD_NOUN.test(v.replace("[server]", "").replace("Herdr server", ""))).map(([k, v]) => `${k}: ${v}`)).toEqual([]);
  });

  it("network links and sign-ins to outside services never share a word", () => {
    for (const id of LEXICON_IDS) {
      const t = lexiconFor(id);
      expect(t.sections.connections, id).not.toBe(t.entities.link.many);
      expect(t.sections.connections, id).not.toBe(t.entities.link.one);
    }
  });

  it("Standard has no Netrunner jargon, and the Netrunner exceptions stay in Netrunner", () => {
    // RUN alone is Standard's verb for EXECUTE; RUNS, the entity, is not used.
    // A linked worktree is git's term.
    const JARGON = /\b(identit(y|ies)|nodes?|daemons?|loadouts?|links?|linked(?! worktrees?)|quickhacks?|alerts?|quotas?|executing|standby|flatlined|establish(ing)?|(un)?slot(ted)?|reboot(ing)?|activity matrix|deck config|key vault|comms|command interface|uplink|rig control|ice|cyberware|choom|afterlife|memory defrag|unidentified|initializing|abort(ed)?)\b/i;
    // `[server]`: a key of the node's config file, kept as it is.
    expect(shown("standard").filter(([, v]) => JARGON.test(v.replace("[server]", "")) || /\bRUNS\b/.test(v)).map(([k, v]) => `${k}: ${v}`)).toEqual([]);
    const n = lexiconFor("netrunner");
    expect([n.flavor.later, n.flavor.memoryDefrag, n.flavor.afterlife, n.states.flatlined, n.sections.activityMatrix, n.sections.deckConfig, n.sections.keyVault, n.sections.comms])
      .toEqual(["LATER, CHOOM", "MEMORY DEFRAG", "AFTERLIFE", "FLATLINED", "ACTIVITY MATRIX", "DECK CONFIG", "KEY VAULT", "COMMS"]);
  });

  it("letter case belongs to the slot, not to the set", () => {
    const shape = (v: string) => (v === v.toUpperCase() ? "upper" : /^[A-Z][a-z]/.test(v) ? "sentence" : "lower");
    const net = Object.fromEntries(shown("netrunner"));
    const differ = shown("standard").filter(([k, v]) => /[A-Za-z]/.test(v) && /[A-Za-z]/.test(net[k]) && shape(v) !== shape(net[k]));
    expect(differ.map(([k, v]) => `${k}: ${net[k]} / ${v}`)).toEqual([]);
  });

  it("grammar holds in every set: articles, counts, no holes", () => {
    for (const id of LEXICON_IDS) {
      // transfer.done takes one object: checked with a real one below.
      // rail: one letter per line, a word gap is a wider gap.
      const bad = shown(id).filter(([k]) => !k.startsWith("wording.transfer.done#") && k !== "wording.quickhacks.rail").filter(([, v]) => /\b[Aa] [aeiouAEIOU]|\b[Aa]n [^aeiouAEIOU\W]|\bundefined\b|\bnull\b|NaN|\[object|\s{2,}|\b(\w+) \1\b/.test(v.replace(/^(▞|·) | (▚|·)$/g, "")));
      expect(bad.map(([k, v]) => `${id} ${k}: ${v}`)).toEqual([]);
    }
    const s = lexiconFor("standard");
    expect([countIn(s, 1, "run"), countIn(s, 2, "run"), countIn(s, 1, "loadout"), countIn(s, 2, "loadout"), countIn(s, 0, "quota")])
      .toEqual(["1 session", "2 sessions", "1 harness", "2 harnesses", "0 usage limits"]);
    expect(wordingFor("standard").transfer.done({ move: false, name: "atlas", from: "a", to: "b", path: "~/atlas", branches: 2, runs: 1 }))
      .toBe("Copied atlas to b (~/atlas): 2 branches, 1 session, opened there.");
    expect(wordingFor("standard").transfer.plan(1, 2)).toMatch(/^1 branch · 2 sessions · /);
    // A set's own sentences still use its own terms.
    expect(wordingFor("standard").vault.none.startsWith(s.empty.activeLinks)).toBe(true);
    expect(() => wordingFor("standard")).not.toThrow();
    expect(wordingFor("standard").rig.note).toBe("Idle sessions reload at once, running ones after their turn. Every session resumes where it left off.");
  });

  it("statuses keep their meaning in every set", () => {
    for (const id of LEXICON_IDS) {
      const t = lexiconFor(id);
      const run = ["working", "blocked", "idle", "done", "unknown"].map((x) => runStateIn(t, x));
      expect(new Set(run).size, id).toBe(5);
      expect(runStateIn(t, "compacting"), id).toBe("COMPACTING");
      const daemon = ["running", "done", "failed", "stopped"].map((x) => daemonStateIn(t, x));
      expect(new Set(daemon).size, id).toBe(4);
      expect(daemon[0], id).toBe(run[0]);
      expect(new Set(Object.values(t.states)).size, id).toBe(Object.values(t.states).length);
      const { linkStates: l, verbs: v } = t;
      expect(new Set([l.active, l.closed, l.lost, l.restored]).size, id).toBe(4);
      // Every verb is its own word: ESTABLISH a link is not OPEN a view, ABORT a turn is not TERMINATE a process.
      expect(new Set(Object.values(v)).size, id).toBe(Object.values(v).length);
      expect(new Set(Object.values(t.phrases)).size, id).toBe(Object.values(t.phrases).length);
    }
    expect(["working", "blocked", "idle", "done"].map((x) => runStateIn(lexiconFor("standard"), x))).toEqual(["RUNNING", "INPUT REQUIRED", "IDLE", "COMPLETE"]);
    expect(["running", "done", "failed", "stopped"].map((x) => daemonStateIn(lexiconFor("standard"), x))).toEqual(["RUNNING", "COMPLETE", "FAILED", "STOPPED"]);
  });

  it("protected names, raw diagnostics and user data stay as they are", () => {
    for (const id of LEXICON_IDS) {
      expect(lexiconFor(id).protectedTerms, id).toEqual(lexiconFor("netrunner").protectedTerms);
      const raw = "fatal: could not read from remote session server";
      expect(nativeErrorFor(id)(raw), id).toBe(raw);
      setLexiconPreference(id);
      const tree = { agents: [{ pane_id: "p1", workspace_id: "w1", tab_id: "t1", agent_status: "idle", name: "my session agent", agent: "claude" }], workspaces: [], tabs: [], panes: [] };
      const c = commands(tree as never, [{ number: 1, email: "me@x.io", alias: "Work account", active: false }] as never, null);
      expect(c.find((x) => x.id === "agent:p1")!.label, id).toBe("◇ my session agent");
      expect(c.find((x) => x.id === "account:1")!.label, id).toMatch(/ Work account$/);
    }
    expect(nativeErrorFor("standard")("archive: server me@box/x is not connected")).toBe("archive: no connection to server me@box/x");
    expect(nativeErrorFor("standard")("no server is connected")).toBe("NO ACTIVE CONNECTIONS");
  });

  it("every set's label of every command finds that command in every set", () => {
    const tree = {
      workspaces: [{ workspace_id: "w1", label: "atlas" }], tabs: [{ tab_id: "t1", workspace_id: "w1", label: "main" }],
      panes: [{ pane_id: "p1", workspace_id: "w1", tab_id: "t1" }],
      agents: [{ pane_id: "p1", workspace_id: "w1", tab_id: "t1", agent_status: "idle", agent: "claude" }],
    };
    const accounts = [{ number: 1, email: "me@x.io", alias: "Work", active: false }, { number: 2, email: "you@x.io", active: true }];
    const list = () => commands(tree as never, accounts as never, "p1");
    const said = Object.fromEntries(LEXICON_IDS.map((id) => { setLexiconPreference(id); return [id, list().map((c) => ({ id: c.id, label: c.label, hint: c.hint ?? "" }))]; }));
    // What Palette does: every typed word is somewhere in label, hint or keys.
    const finds = (c: { label: string; hint?: string; keys?: string }, typed: string) =>
      typed.toLowerCase().split(/\s+/).filter(Boolean).every((w) => `${c.label} ${c.hint ?? ""} ${c.keys ?? ""}`.toLowerCase().includes(w));
    for (const shown of LEXICON_IDS) {
      setLexiconPreference(shown);
      const all = list();
      for (const typedIn of LEXICON_IDS) for (const c of said[typedIn]) {
        expect(all.filter((x) => finds(x, c.label)).map((x) => x.id), `${typedIn} "${c.label}" in ${shown}`).toContain(c.id);
        if (c.hint) expect(all.filter((x) => finds(x, c.hint)).map((x) => x.id), `${typedIn} "${c.hint}" in ${shown}`).toContain(c.id);
      }
    }
    // Standard's RUN (execute) is never a command's label: "run" finds what Netrunner calls a run, nothing else.
    expect(said.standard.filter((c) => /\bRUN\b/.test(c.label))).toEqual([]);
  });

  it("a command's words follow a switch without a new command", () => {
    const c = commands(undefined, [], null).find((x) => x.id === "view.archive")!;
    expect(c.label).toBe("OPEN ARCHIVES");
    setLexiconPreference("standard");
    expect([c.label, c.hint]).toEqual(["SHOW ARCHIVES", "archived sessions · restore / delete"]);
    expect(c.keys).toBe(commands(undefined, [], null).find((x) => x.id === "view.archive")!.keys);
  });

  it("both sets' words find every command, with stable ids and no duplicates", () => {
    const ids: string[][] = [];
    for (const id of LEXICON_IDS) {
      setLexiconPreference(id);
      const all = commands(undefined, [], null);
      ids.push(all.map((c) => c.id));
      expect(new Set(all.map((c) => c.id)).size, id).toBe(all.length);
      const find = (w: string) => all.filter((c) => `${c.label} ${c.hint ?? ""} ${c.keys ?? ""}`.toLowerCase().includes(w));
      for (const w of ["harness", "loadout", "archive", "sessions", "runs", "accounts", "identities", "uplink"]) expect(find(w).length, `${id}: ${w}`).toBeGreaterThan(0);
    }
    expect(ids[1]).toEqual(ids[0]);
  });
});

describe("the provider follows the choice", () => {
  it("a switch changes what every reader gets, also through kept views and builders", () => {
    const sections = lexicon.sections;
    const links = wording.title.links;
    const title = wording.title;
    expect([activeLexicon(), sections.runs, links(3, 3), title.config, count(2, "run"), noun(1, "node"), runState("idle"), daemonState("running"), nativeError("no server is connected")])
      .toEqual(["netrunner", "RUNS", "3/3 NODES · LINK ACTIVE", "DECK CONFIG (Ctrl+,)", "2 runs", "node", "STANDBY", "EXECUTING", "NO ACTIVE LINKS"]);
    setLexiconPreference("standard");
    expect([activeLexicon(), sections.runs, links(3, 3), title.config, count(2, "run"), noun(1, "node"), runState("idle"), daemonState("running"), nativeError("no server is connected")])
      .toEqual(["standard", "SESSIONS", "3/3 SERVERS · CONNECTION ACTIVE", "PREFERENCES (Ctrl+,)", "2 sessions", "server", "IDLE", "RUNNING", "NO ACTIVE CONNECTIONS"]);
    expect(Object.keys(sections)).toEqual(Object.keys(lexiconFor("standard").sections));
    expect({ ...lexicon.flavor }).toEqual(lexiconFor("standard").flavor);
  });

  it("memos and effects that read a label run again on a switch", async () => {
    const seen: string[] = [];
    const dispose = createRoot((d) => {
      const label = createMemo(() => `${lexicon.sections.activityMatrix} · ${wording.keys.input(2)}`);
      createEffect(() => seen.push(label()));
      return d;
    });
    await Promise.resolve();
    setLexiconPreference("standard");
    await Promise.resolve();
    setLexiconPreference("netrunner");
    await Promise.resolve();
    dispose();
    expect(seen).toEqual(["ACTIVITY MATRIX · INPUT REQUIRED · 2", "SESSION MAP · INPUT REQUIRED · 2", "ACTIVITY MATRIX · INPUT REQUIRED · 2"]);
  });

  it("a theme or mode switch re-runs no reader of the words; a lexicon switch does", () => {
    let runs = 0;
    const dispose = createRoot((d) => {
      createEffect(() => { void lexicon.sections.runs; void wording.title.config; void activeLexicon(); runs++; });
      return d;
    });
    const before = runs;
    setThemePreference("netrunner");
    setModePreference("light");
    setModePreference("dark");
    expect(runs).toBe(before);
    setLexiconPreference("standard");
    expect(runs).toBe(before + 1);
    dispose();
    resetAppearance();
  });

  it("theme and mode never change the words; the words never change the theme or mode", () => {
    setLexiconPreference("standard");
    setThemePreference("netrunner");
    setModePreference("light");
    expect([appearance().lexicon, lexicon.sections.runs]).toEqual(["standard", "SESSIONS"]);
    const { theme, mode } = appearance();
    setLexiconPreference("netrunner");
    expect([appearance().theme, appearance().mode]).toEqual([theme, mode]);
    resetAppearance();
    expect(lexicon.sections.runs).toBe("RUNS");
  });

  it("no label is copied out of the lexicon at import or at a component's set-up", () => {
    const files = import.meta.glob("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    const own = Object.entries(files).filter(([f]) => f.startsWith("../") && !/\.test\.|\.d\.ts$/.test(f));
    const kept = own.flatMap(([f, source]) => staticReads(f, source).map((r) => `${f.slice(3)}:${r.line}: ${r.text}`))
      .filter((k) => !DELIVERED.some(([file, text]) => file.test(k) && text.test(k)));
    expect(kept).toEqual([]);
  });

  it("the static-read check finds each kind of kept read, and skips reads on use", () => {
    const seen = (s: string) => staticReads("x.tsx", s).map((r) => r.line);
    expect(seen(`import { wording } from "./lexicon/copy";\nconst A = wording.x.y;\nconst { kinds } = wording.loadout;`)).toEqual([2, 3]);
    expect(seen(`import { lexicon as L } from "../lexicon";\nexport function C() {\n  const t = L.sections.runs;\n  const f = () => L.sections.runs;\n  return <b title={L.sections.runs}>{t}</b>;\n}`)).toEqual([3]);
    expect(seen(`import { live } from "./lexicon";\nimport { wording } from "./lexicon/copy";\nexport const K = live(() => ({ a: wording.x }));\nexport function commands() { return [wording.y]; }`)).toEqual([]);
    // A namespace import.
    expect(seen(`import * as C from "./lexicon/copy";\nconst A = C.wording.x;\nconst f = () => C.wording.x;`)).toEqual([2]);
    // An anonymous default-export component, as a function and as an arrow.
    expect(seen(`import { wording } from "./lexicon/copy";\nexport default function (p) {\n  const t = wording.x;\n  return <b>{wording.y}</b>;\n}`)).toEqual([3]);
    expect(seen(`import { wording } from "./lexicon/copy";\nexport default (p) => {\n  const t = wording.x;\n  return <b>{t}</b>;\n};`)).toEqual([3]);
    // onMount runs once.
    expect(seen(`import { wording } from "./lexicon/copy";\nexport function C() {\n  onMount(() => { document.title = wording.x; });\n  onMount(() => { window.onfocus = () => wording.y; });\n  return null;\n}`)).toEqual([3]);
    // A top-level helper that reads the lexicon, called at import or at set-up; called on use it is fine.
    expect(seen(`import { wording } from "./lexicon/copy";\nconst labels = () => [wording.x];\nconst L = labels();\nexport function C() {\n  const l = labels();\n  const g = () => labels();\n  return <b>{labels()}</b>;\n}`)).toEqual([3, 5]);
    // Words stored in a signal, also from an event handler; a getter or a key is fine.
    expect(seen(`import { wording } from "./lexicon/copy";\nexport function C() {\n  const go = () => setTitle(wording.x);\n  const ok = () => setMenu({ get title() { return wording.x; } });\n  return null;\n}`)).toEqual([3]);
    // A re-export outside the lexicon; inside it, re-exports are how the lexicon is built.
    expect(seen(`export { wording as W } from "./lexicon/copy";\nexport { plural } from "./lexicon";`)).toEqual([1]);
    expect(staticReads("src/lexicon/x.ts", `export { wording } from "./copy";`)).toEqual([]);
  });

  it("a view serializes like its set, an array is the set's own, and no source clones a view", () => {
    setLexiconPreference("standard");
    expect(JSON.parse(JSON.stringify(lexicon))).toEqual(JSON.parse(JSON.stringify(lexiconFor("standard"))));
    expect(JSON.parse(JSON.stringify(wording.title))).toEqual(JSON.parse(JSON.stringify(wordingFor("standard").title)));
    expect(lexicon.protectedTerms).toBe(lexiconFor("standard").protectedTerms);
    expect(() => structuredClone(lexicon)).toThrow();
    expect(() => structuredClone(lexiconFor("standard"))).not.toThrow();
    const files = import.meta.glob("../**/*.{ts,tsx}", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    const cloned = Object.entries(files).filter(([f, src]) => !/\.test\./.test(f) && /structuredClone\(\s*(lexicon|wording)\b/.test(src)).map(([f]) => f);
    expect(cloned).toEqual([]);
  });

  it("the lexicon imports nothing visual", () => {
    const files = import.meta.glob("./**/*.ts", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
    for (const [f, source] of Object.entries(files)) if (!/\.test\./.test(f)) expect(source, f).not.toMatch(/from "\.\.\/(theme|ui|components)|\.css"/);
  });
});
