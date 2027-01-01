/**
 * Which checks a change needs. Pure: changed files in, a list of checks out (scripts/check.mjs runs them).
 * The import graph of the TypeScript is vitest's own (`vitest related`); written down here is only what no import shows.
 * When in doubt a rule takes more, never less.
 */
import { readdirSync } from "node:fs";

export const MODES = ["fast", "standard", "full", "visual"];

const isTest = (f) => /\.test\.(ts|mjs)$/.test(f);
/** The samples of the server's contract are imported by src as well. */
export const SAMPLES = /^server\/fixtures\/orch\/.*\.json$/;
const isCode = (f) => /^(src|plugins)\/.*\.(tsx?|mjs|json)$/.test(f) || SAMPLES.test(f);

/** Tests that read files as text or start them, so no import leads to them. `slow`: not in fast, unless their own script changed. */
export const READERS = [
  { files: /^src\/.*\.(tsx?|css)$/, tests: ["src/lexicon/lexicon.test.ts", "src/theme/acceptance.test.ts", "src/theme/hardcoded.test.ts", "src/theme/icons.test.ts", "src/theme/theme.test.ts", "src/ui/ui.test.ts"] },
  { files: /^src\/(styles\/motion|ui\/ui)\.css$/, tests: ["src/ui/quota.test.ts"] },
  { files: /^src\/(constructs|constructStore)\.ts$|^src\/components\/(Bot|Construct)[^/]*\.tsx$|^src-tauri\/src\/machine\.rs$|^server\/crates\/deck-constructs\/src\/relay\.rs$/, tests: ["src/constructStore.test.ts"] },
  { files: /^src\/App\.tsx$/, tests: ["src/nav.test.ts", "src/once.test.ts", "src/constructs.test.ts"] },
  { files: /^docs\/constructs\.md$|^server\/crates\/deck-agent\/src\/orchestra\.rs$/, tests: ["src/constructs.test.ts"] },
  { files: /^docs\/theming-inventory\.md$/, tests: ["src/theme/acceptance.test.ts"] },
  { files: /^src-tauri\/tauri\.conf\.json$/, tests: ["src/theme/acceptance.test.ts", "src/theme/boot.test.ts", "src/theme/terminal.test.ts"] },
  { files: /^src\/.*\.svg$/, tests: ["src/theme/quickhackIcons.test.ts"] },
  { files: /^src\/__fixtures__\/pane-read\//, tests: ["src/dialogue.test.ts"] },
  { files: /^server\/crates\/deck-agent\/fixtures\/ask-then-write\.jsonl$/, tests: ["src/agent.test.ts"] },
  { files: /^server\/crates\/deck-constructs\/src\/(spec|release)\.rs$|^scripts\/(bot-contract|older-version)\.mjs$/, tests: ["src/updates.test.ts"] },
  { files: /^plugins\/slack-tasks\/(bridge|reply)\.mjs$/, tests: ["plugins/slack-tasks/bridge.test.mjs"] },
  { files: /^scripts\/visual\/(scenarios|behaviour)\.mjs$|^\.github\/workflows\/build\.yml$|^(src|plugins)\/.*\.test\.(ts|mjs)$|^(server\/(src|crates)|src-tauri|tools)\/.*\.rs$|(^|\/)Cargo\.toml$/, tests: ["scripts/check.test.mjs"], slow: true },
  { files: /^docs\/testing\.md$/, tests: ["scripts/check.test.mjs"] },
  { files: /^plugins\/slack-/, tests: ["plugins/slack-tasks/bridge.test.mjs"], slow: true },
];
/** The tests of the choice, and of the runs. */
const OURS = ["scripts/check.test.mjs", "scripts/check.runs.test.mjs"];
/** Tests that touch only files they made themselves. A test guards that every other one is in READERS. */
export const OWN_FILES_ONLY = ["plugins/slack-common/persona.test.mjs", "plugins/slack-tasks/tasks.test.mjs", ...OURS];

/** Deck's own crates, as they lie in server/crates; build.yml takes them from there too. */
export const CRATES = (() => { try { return readdirSync(new URL("../../server/crates", import.meta.url)).filter((d) => d.startsWith("deck-")).sort(); } catch { return []; } })();
/** The folder whose `target` a check of Rust builds in. */
export const buildOf = (id) => ({ tauri: "src-tauri", bench: "tools/sync-bench/client" })[id.split(" ")[0]] ?? "server";
/**
 * What of the Rust a file reaches, first its own package. `bench` is tools/sync-bench/client, built from Deck's sources.
 * A test compares it with every include_str!, #[path] and Cargo path that crosses from one package to another.
 */
const PACKAGES = [
  [/^server\/crates\/deck-agent\/fixtures\/node-sync\.json$/, ["deck-agent", "deck-work", "tauri", "server"]],
  [/^server\/crates\/deck-agent\/src\/orchestra\.rs$/, ["deck-agent", "deck-constructs", "deck-work", "server"]],
  [/^server\/crates\/deck-accounts\//, ["deck-accounts", "deck-work", "tauri", "server", "bench"]],
  [/^server\/crates\/deck-agent\//, ["deck-agent", "deck-work", "server"]],
  [/^server\/crates\/deck-constructs\//, ["deck-constructs", "deck-accounts", "deck-work", "tauri", "server", "bench"]],
  [/^server\/crates\/deck-catalog\//, ["deck-catalog", "deck-work", "server"]],
  [/^server\/crates\/deck-work\//, ["deck-work", "server"]],
  [/^server\/crates\/deck-usage\//, ["deck-usage", "deck-work", "server"]],
  [/^server\/crates\/deck-health\//, ["deck-health", "deck-work", "tauri", "server", "bench"]],
  [/^server\/fixtures\/orch\//, ["deck-work", "deck-accounts", "deck-agent", "deck-constructs", "server"]],
  [/^server\/src\/deck_server\/(bridge|flow)\.rs$/, ["server", "tauri", "bench"]],
  [/^server\//, ["server"]],
  [/^src-tauri\/src\/((bridge|data_file|endpoint|health|herdr|lanes|runtime)\.rs|(node|health)\/)/, ["tauri", "bench"]],
  [/^src-tauri\//, ["tauri"]],
  [/^tools\/sync-bench\/client\//, ["bench"]],
  [/^docs\/constructs\.md$/, ["deck-constructs", "server"]],
  [/^src\/fixtures\/constructs-rpc\.json$/, ["deck-constructs"]],
  [/^src\/fixtures\/usage-(rpc|task)\.json$/, ["deck-usage"]],
  [/^src\/fixtures\/health-view\.json$/, ["deck-health"]],
  [/^src\/fixtures\/health-view-deck\.json$/, ["tauri"]],
  [/^tools\/bots-acceptance\/bots\.json$/, ["deck-constructs"]],
];
export const packagesOf = (f) => PACKAGES.find(([re]) => re.test(f))?.[1].filter((p) => !p.startsWith("deck-") || CRATES.includes(p)) ?? [];

/** ADR 0017: what a node and Deck say to each other. A change of one side is checked on both. */
const WIRE = /^server\/crates\/deck-agent\/(fixtures\/node-sync\.json|src\/(node|pages|ops)(\.rs|\/))|^src-tauri\/src\/(node\/(fold|chat|ops|run)|lanes|endpoint|bridge)\b|^server\/src\/deck_server\/(bridge|flow)\.rs$|^server\/src\/api\/(node|transcript)/;
const WIRE_TESTS = ["node", "nodeStore", "pages", "pending", "newsTeller", "liveTree"].map((n) => `src/${n}.test.ts`);
/** What only the bench shows: the wire, and what survives a cut or a restart. */
const BENCH = /^server\/crates\/deck-agent\/src\/(echoes|courier|owed|hosts|handover)\.rs$|^server\/src\/deck_server\/agent_host\.rs$|^tools\/sync-bench\//;

/** What server/tests/tasks.rs goes through: a task's chat, its host and its program, and System Health, on a real deck-server. */
const TASKS = /^server\/tests\/tasks(\.rs$|\/)|^server\/src\/(deck_server\/agent_host\.rs|api\/(agent|task|policy|providers|health|health_calls)(\.rs|\/))|^server\/crates\/(deck-work\/src\/|deck-agent\/(src\/provider\/|examples\/))/;

/** What the tests inside server/src are built from, or read. The other crates have tests of their own for what the server takes from them. */
const UNIT = /^server\/(src|vendor|tests\/fixtures|crates\/(ghostty-vt|deck-agent))\//;
/** Code of Deck's own in server/src without a test of its own; docs/testing.md names the same, and a test looks whether it is still so. */
export const NO_TEST = /^server\/src\/(api\/(node(\.rs|\/.*)|agent\/(runs|watch)\.rs|transcript\/pages\.rs)|deck_server\/(construct|task|work|role|harness)\.rs)$/;
/** The first update of an older server: only two real binaries show it. */
const FIRST_UPDATE = /^server\/(crates\/deck-accounts\/src\/update_guard|src\/deck_server\/self_update|src\/api\/agent\/leave)\.rs$|^src-tauri\/windows\/installer\.nsi$/;

/** Files every check rests on. */
const EVERYTHING = /^(package(-lock)?\.json|tsconfig[^/]*\.json|vite\.config\.ts|index\.html|rust-toolchain\.toml|\.github\/.*|scripts\/check(\.mjs|\/.*)|(server|src-tauri)\/(Cargo\.(toml|lock)|build\.rs|clippy\.toml|rust-toolchain\.toml)|server\/crates\/[^/]+\/(Cargo\.toml|build\.rs))$/;
const DOCS = /^(docs\/.*|[^/]*\.md|LICENSE|\.gitignore|server\/(LICENSE|NOTICE)|scripts\/visual\/README\.md|tools\/.*\.md)$/;
/** Checked by no command: looked at or tried by hand. */
const BY_HAND = /^(scripts\/(visual|zen-art)\/.*|scripts\/(fake-herdr|sync-version|bot-contract|older-version)\.mjs|scripts\/(try-deck-server\.ps1|tauri\.try\.conf\.json)|tools\/sync-bench\/[^/]*|tools\/(bot-context|bots-acceptance|usage-scenarios|orch-check|health-bench)\/.*|plugins\/[^/]+\/herdr-plugin\.toml)$/;

const UI = /^src\/(components|ui|theme|lexicon|assets|fonts|styles)\/|^src\/(App|index|rows)\.tsx$|^src\/styles\.css$|^src\/(tauri|standin-[a-z]+)\.ts$|^index\.html$/;
/** Behaviour tests (scripts/visual/behaviour.mjs) and scenarios (capture.mjs) by component; a component without a row takes all. */
const SCREENS = [
  [/^(ChatView|AskCard|RunReport|Think|SignInCard|LeftOut)\b/, ["held-newline", "appearance-settings-chat", "switch-cycles-chat", "markdown-chat", "late-choice", "late-cli-paste", "late-cli-send", "late-headless", "late-stop"], /^deck-chat-/],
  [/^(Bot|Construct|Personas)/, ["decision-keyboard", "decision-double", "decision-changed", "decision-words", "decision-lost", "bot-menu"], /^sidebar-/],
  [/^(Prefs|Appearance|Connections|Cyberware|Ice|RigControl|Secrets|Updates|AddHostDialog|GitHubSignInCard)\b/, ["add-node", "add-identity", "appearance-settings", "appearance-invalid", "effects-switch", "vault-save", "vault-copy", "github-sign-in", "accounts-of-node"], /^(prefs-|dialog-add-|update-offer)/],
  [/^(Sidebar|SideDock|AgentsPanel|Bookmarks|Orchestrators|ServerSections|ServerMenu|ContextMenu)\b/, ["rename", "armed-confirm", "lexicon-switch-menu", "bot-menu", "accounts-of-node", "uplink-of-node", "dock-draft"], /^(sidebar-|menu-)/],
  [/^(ArchiveView|HarnessView|HarnessSync|HarnessTransferDialog)\b/, ["armed-confirm", "loadout-failures", "markdown-loadout-ordinary", "markdown-loadout-hostile"], /^(archives|loadout|dialog-harness)/],
  [/^TerminalView\b/, ["terminal-pane-switch", "terminal-theme-switch"], /^deck-terminal/],
  [/^QuickHacks\b/, ["quickhack-steps"], /^quickhacks-/],
  [/^(TitleBar|KeyBar)\b/, ["title-sections"], /^(titlebar-|hover-vtab|focus-visible-|menu-server)/],
  [/^TabBar\b/, ["new-tab", "tab-strip", "tab-names"], /^(tabbar|deck-terminal|hover-vtab)/],
];
/** What decides for a component without drawing: its screens show whether it still does. */
const BEHIND = { "src/delivery.ts": "ChatView", "src/vault.ts": "Secrets", "src/accountStore.ts": "Sidebar" };
/** The looks shared parts are shown in; the first one is the default and is compared in all scenarios, the others in LOOK_SAMPLE. */
export const LOOKS = [null, { theme: "classic", mode: "light" }, { theme: "classic", mode: "dark" }, { theme: "zen", mode: "light" }, { theme: "zen", mode: "dark" }];
export const LOOK_SAMPLE = ["deck-terminal-claude", "deck-chat-ask", "deck-chat-permission", "sidebar-wide", "sidebar-identities", "menu-workspace-confirm", "dialog-new-tab", "quickhacks-execute", "loadout-catalogue", "archives-expanded", "prefs-nodes", "prefs-ice"];

/** Null when nothing the eye sees changed. `all`: a shared part, every scenario and every look. */
export function screensOf(paths) {
  const ui = paths.filter((f) => (UI.test(f) || f in BEHIND) && !isTest(f) || /^scripts\/visual\/.*\.mjs$/.test(f));
  if (!ui.length) return null;
  const rows = ui.map((f) => { const part = BEHIND[f] ?? /^src\/components\/(.*)/.exec(f)?.[1]; return part && SCREENS.find(([re]) => re.test(part)); });
  if (rows.includes(undefined)) return { all: true, behaviour: null, scenarios: null, why: ui };
  return { all: false, behaviour: [...new Set(rows.flatMap((r) => r[1]))], scenarios: (name) => rows.some((r) => r[2].test(name)), why: ui };
}

/** The tests next to a changed source: its own, else those of the nearest folder that has some. Null: only the import graph knows. */
function nearest(file, tests) {
  const own = file.replace(/\.(tsx?|mjs)$/, "");
  const beside = tests.filter((t) => t === `${own}.test.ts` || t === `${own}.test.mjs`);
  if (beside.length) return beside;
  for (let dir = file; (dir = dir.slice(0, Math.max(0, dir.lastIndexOf("/")))) && dir !== "src" && dir !== "plugins";) {
    const inside = tests.filter((t) => t.startsWith(`${dir}/`));
    if (inside.length) return inside;
  }
  return null;
}

/** `cargo test` filter of a source file (the filter is a substring, so the module's name ends with ::); null: the whole package. */
export function moduleOf(file) {
  const m = /\/src\/(.+)\.rs$/.exec(file);
  if (!m) return null;
  const parts = m[1].split("/");
  while (parts.length && /^(mod|tests|lib|main)$/.test(parts.at(-1))) parts.pop();
  return parts.length ? `${parts.join("::").replace(/_tests$/, "")}::` : null;
}

/**
 * changes: [{ path, deleted? }] (a rename is a deletion and a new file). tests: every test file of the tree.
 * alone: Rust files proven to be tests of their own package (rust.mjs); any other counts as code of the product.
 * → { checks: [{ id, why: [reason], …what it runs }], open: [text], left: [text], note? }
 */
export function select(mode, changes, tests, alone = new Set()) {
  const checks = new Map(), open = new Set(), left = new Set();
  const add = (id, why, more = {}) => {
    const c = checks.get(id) ?? { id, why: [] };
    if (!c.why.includes(why)) c.why.push(why);
    for (const [k, v] of Object.entries(more)) c[k] = Array.isArray(v) ? [...new Set([...(c[k] ?? []), ...v])] : v;
    checks.set(id, c);
    return c;
  };
  const paths = changes.map((c) => c.path);
  const full = (why) => {
    for (const id of ["version", "neutral test", "typecheck"]) add(id, why);
    add("ui", why, { all: true });
    for (const p of ["tauri", ...CRATES]) for (const step of ["fmt", "clippy", "test"]) add(`${p} ${step}`, why, step === "test" ? { all: true } : {});
    add("server check", why);
    add("server test", why);
    add("server unit", why);
    add("bench check", why);
  };
  const cargo = (p, why) => {
    if (p === "server" || p === "bench") return void add(`${p} check`, why);
    add(`${p} fmt`, why); add(`${p} clippy`, why); add(`${p} test`, why, { all: true });
  };

  const seen = screensOf(paths);
  if (mode === "visual") {
    if (seen) add("visual", seen.why.join(", "), seen);
    return { checks: [...checks.values()], open: [], left: ["tests and static checks: standard"] };
  }
  const docsOnly = paths.length > 0 && paths.every((f) => DOCS.test(f));
  if (paths.length && (mode !== "fast" || docsOnly)) add("neutral", "every change");
  else if (paths.length) left.add("neutral: standard");
  if (mode === "full") full("full: everything CI demands");

  for (const { path: f, deleted } of changes) {
    const lone = !deleted && alone.has(f);
    if (!lone && (WIRE.test(f) || BENCH.test(f))) open.add(`tools/sync-bench: ${f} changed; the bench is started by hand (Linux and root, or WSL; ip, sshd): tools/sync-bench/README.md`);
    if (NO_TEST.test(f) && !deleted) open.add(`${f} has no test of its own: what shows it in part is in docs/testing.md`);
    if (FIRST_UPDATE.test(f)) open.add(`tools/sync-bench/first_update.py: ${f} changed; the first update of an older server is tried by hand, with two real binaries (Linux)`);
    if (/^server\/crates\/ghostty-vt\//.test(f)) open.add("the tests of server/crates/ghostty-vt are run by nobody, only those inside server/src which use it; they need Zig (docs/testing.md)");
    if (/^server\/src\/integration\/assets\/.*\.test\.ts$/.test(f)) open.add(`${f} is run by nobody`);
    if (/\.(png|webp|jpe?g|ico|gif)$/.test(f)) open.add(`look at the picture ${f}`);
    if (mode === "full") continue;

    const fast = mode === "fast";
    let known = false;
    const ui = (list, why) => { known = true; add("ui", why, { tests: list }); };
    if (EVERYTHING.test(f)) {
      if (!fast) { full(`${f}: every check rests on it`); continue; }
      known = true;
      left.add(`${f} asks for full`);
      add("typecheck", f);
      const near = /^scripts\/check/.test(f) ? OURS : /^\.github\//.test(f) ? ["src/updates.test.ts", "scripts/check.test.mjs"] : ["src/theme/boot.test.ts"];
      ui(near, f);
      if (/^package/.test(f)) add("version", f);
    }
    for (const r of READERS) {
      if (!r.files.test(f)) continue;
      known = true;
      const has = r.tests.filter((t) => tests.includes(t));
      if (!fast) ui(has, `${f}: read as text`);
      else if (r.slow) left.add(`${has.join(", ")}: standard`);
      // In fast the readers of all of src are for what has no test of its own.
      else if (r !== READERS[0] || (/\.(css|tsx)$/.test(f) && !nearest(f, tests))) ui(has, `${f}: read as text`);
    }
    if (OURS.includes(f)) ui([f], f);
    if (/^scripts\/neutral(\.test)?\.mjs$/.test(f)) { known = true; add("neutral", f); add("neutral test", f); }
    if (isCode(f)) {
      known = true;
      if (/\.(tsx?|json)$/.test(f)) { if (fast) left.add("typecheck: standard"); else add("typecheck", f); }
      if (deleted) { add("ui", `${f}: gone, nothing leads to the tests that used it`, { all: true }); add("typecheck", `${f}: gone`); }
      else if (isTest(f)) ui([f], f);
      else if (!fast) add("ui", `${f}: whatever imports it`, { related: [f] });
      else {
        const near = nearest(f, tests);
        if (near) ui(near, `${f}: nearest tests`);
        else if (!f.startsWith("src/components/")) add("ui", `${f}: whatever imports it`, { related: [f] });
      }
    }
    if (WIRE.test(f) && !lone) {
      if (fast) left.add("the other side of the node protocol: standard");
      else { ui(WIRE_TESTS.filter((t) => tests.includes(t)), `${f}: node protocol`); for (const p of ["deck-agent", "tauri", "server", "bench"]) cargo(p, `${f}: node protocol`); }
    }
    if (TASKS.test(f) && !lone) {
      if (fast) left.add("server test: standard");
      else add("server test", `${f}: tasks change hands through it`);
    }
    if (UNIT.test(f) && !(lone && f.startsWith("server/crates/"))) {
      if (fast) left.add("server unit: standard");
      else add("server unit", `${f}: the tests inside server/src are built with it or read it`);
    }
    const reached = packagesOf(f), packages = lone ? reached.slice(0, 1) : reached;
    if (packages.length) {
      known = true;
      if (lone && reached.length > 1) left.add(`${reached.slice(1).join(", ")}: ${f} is a test module of ${reached[0]}, they are built without it`);
      if (!fast) for (const p of packages) cargo(p, p !== packages[0] ? `${f}: ${p} is built with it` : `${f}: ${lone ? "a test module of this package" : "its own package"}`);
      else {
        const [own, ...more] = packages;
        if (own === "server" || own === "bench") add(`${own} check`, f);
        else { const m = deleted ? null : moduleOf(f); add(`${own} test`, f, m ? { filter: [m] } : { all: true }); left.add(`${own} fmt, clippy: standard`); }
        if (more.length) left.add(`${more.join(", ")}: standard`);
      }
    }
    if (DOCS.test(f)) known = true;
    if (BY_HAND.test(f)) { known = true; open.add(`${f} has no test: try it`); if (/sync-version/.test(f)) add("version", f); }
    if (/^plugins\/.*\.toml$/.test(f)) ui(["plugins/slack-tasks/bridge.test.mjs"], f);
    if (!known) {
      if (/^(src|plugins)\//.test(f)) { add("ui", `${f}: unknown path`, { all: true }); add("typecheck", `${f}: unknown path`); }
      else full(`${f}: unknown path`);
    }
  }
  if (seen) open.add("the interface changed: node scripts/check.mjs run visual");
  if (mode === "full") for (const x of ["tauri build (windows): CI", "tests on the other system: CI"]) open.add(x);
  return { checks: [...checks.values()], open: [...open], left: [...left], note: docsOnly && checks.size <= 1 ? "documentation only, no tests" : undefined };
}
