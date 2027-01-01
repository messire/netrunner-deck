/**
 * Acceptance checks of the theming architecture (TH-07 #23, docs/theming-acceptance.md).
 * Each check reads the tree as text and is first proved on planted samples: a check that
 * cannot fire is no check.
 *
 * - no screen asks which theme, mode or lexicon is shown (theme ids, `data-theme`,
 *   `prefers-color-scheme` stay in src/theme and the appearance modules);
 * - no screen restyles a shared control (a rule outside ui.css that gives a `.ui-*` element
 *   its own colour, border, font, shape…; a `style` on a shared component);
 * - the native boundary: tauri.conf.json's window background is the default variant's
 *   `surface-app`;
 * - the #18 inventory is closed: every token name in docs/theming-inventory.md is a token of
 *   the contract, or a renamed / removed one whose replacement is a token;
 * - removed duplicates and dead rules do not come back.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { TOKEN_NAMES, type ThemeVariant } from "./contract";
import { resolveToken } from "./engine";
import { registry } from "./registry";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";

const SRC = fileURLToPath(new URL("../", import.meta.url));
const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const walk = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(join(dir, e.name)) : [join(dir, e.name)]));
const files = (re: RegExp) => Object.fromEntries(walk(SRC).filter((f) => re.test(f)).map((f) => [relative(SRC, f).split(sep).join("/"), readFileSync(f, "utf8")]));
const stripComments = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`\\])\/\/[^\n]*/g, "$1");

// ---- 1. No theme, mode or lexicon branch outside the theme layer ------------------------------

/**
 * Ids a screen could compare with: every registered family, both modes, every lexicon set.
 * (`system` is left out: it is also a chat message's role; asking the OS is caught as
 * `prefers-color-scheme`.)
 */
const FAMILY_IDS = [netrunner.id, plain.id, ...registry.offered(true).map((f) => f.id)];
const IDS = [...new Set([...FAMILY_IDS, "dark", "light", "standard"])];
/**
 * Where asking is the job: the theme layer itself, the stored preference and its pure view
 * (DECK CONFIG › OPTICS lists the families from the registry), the lexicon provider (it picks the
 * set by id). Tests are not read.
 */
const MAY_ASK = /^(?:theme\/|lexicon\/|appearance\.ts$|appearanceView\.ts$)|\.test\.tsx?$|\.d\.ts$/;

/** Places in a TS/TSX source that branch on which theme, mode or lexicon is shown. */
export function themeBranches(src: string, ids = IDS): string[] {
  const code = stripComments(src);
  const id = ids.map((x) => x.replace(/[-]/g, "\\-")).join("|");
  const q = "[\"'`]";
  const patterns = [
    new RegExp(`(?:===?|!==?)\\s*${q}(?:${id})${q}`, "g"),
    new RegExp(`${q}(?:${id})${q}\\s*(?:===?|!==?)`, "g"),
    new RegExp(`\\bcase\\s+${q}(?:${id})${q}`, "g"),
    new RegExp(`\\[\\s*${q}(?:${id})${q}(?:\\s*,\\s*${q}[\\w-]+${q})*\\s*\\]\\s*\\.includes\\(`, "g"),
    /\bdataset\.(?:theme|mode)\b|getAttribute\(\s*["'`]data-(?:theme|mode)["'`]|\[data-(?:theme|mode)[=\]]/g,
    /\b(?:family|variant)\.id\b|\btheme\(\)\.(?:family|mode)\b/g,
    /prefers-color-scheme/g,
  ];
  return patterns.flatMap((re) => [...code.matchAll(re)].map((m) => m[0]));
}

/** The same for a stylesheet: a rule that only applies in one theme or mode. */
export function cssThemeBranches(css: string): string[] {
  return [...stripComments(css).matchAll(/\[data-(?:theme|mode)\b[^\]]*\]|@media[^{]*prefers-color-scheme[^{]*/g)].map((m) => m[0]);
}

describe("no screen asks which theme, mode or lexicon is shown", () => {
  it("the scan fires on planted samples and lets ordinary code through", () => {
    for (const s of [
      'if (theme === "netrunner") x()', "const glow = pref.theme !== 'plain-fixture';", 'switch (t) { case "netrunner": }',
      'if (["netrunner", "x"].includes(id)) {}', 'const dark = mode() === "dark";', 'if (lexiconId === "standard") {}',
      "document.documentElement.dataset.theme", 'el.getAttribute("data-mode")', 'el.closest("[data-theme=netrunner]")',
      "if (theme().family.id) {}", "theme().mode", 'matchMedia("(prefers-color-scheme: dark)")',
    ]) expect(themeBranches(s), s).not.toEqual([]);
    for (const s of [
      'if (p.mode === "move") {}', 'const label = "standard output";', "// theme === \"netrunner\" in a comment",
      'const fill = tokenValue("accent-primary");', 'if (page.mode === "local") {}', "const v = theme().variant.tokens;",
    ]) expect(themeBranches(s), s).toEqual([]);
    expect(cssThemeBranches(':root[data-theme="netrunner"] .x{color:var(--danger)}')).toHaveLength(1);
    expect(cssThemeBranches("@media (prefers-color-scheme: light){.x{color:var(--danger)}}")).toHaveLength(1);
    expect(cssThemeBranches(':root[data-fx-glow="off"] .x{display:none} /* [data-theme] */')).toEqual([]);
  });

  it("nothing outside the theme layer branches on a theme, a mode or a lexicon id", () => {
    const ts = Object.entries(files(/\.tsx?$/)).filter(([f]) => !MAY_ASK.test(f));
    expect(ts.length).toBeGreaterThan(80);
    expect(ts.flatMap(([f, s]) => themeBranches(s).map((m) => `${f}: ${m}`))).toEqual([]);
    expect(Object.entries(files(/\.css$/)).flatMap(([f, s]) => cssThemeBranches(s).map((m) => `${f}: ${m}`))).toEqual([]);
  });
});

// ---- 2. No screen-level override of a shared control ------------------------------------------

/** What makes a control look as it does (layout — margin, flex, width, position — is the screen's). */
const LOOK = /^(?:color|background[\w-]*|border(?!-collapse)[\w-]*|outline[\w-]*|clip-path|box-shadow|text-shadow|filter|backdrop-filter|font[\w-]*|letter-spacing|text-transform|opacity|--ui-[\w-]*|mask[\w-]*|fill|stroke)$/;
/** Classes of the shared controls: every class ui.css styles. */
const sharedClasses = (uiCss: string) => new Set([...stripComments(uiCss).matchAll(/\.(ui-[\w-]+)/g)].map((m) => m[1]));
/**
 * Rules of a stylesheet (other than ui.css) whose selector reaches a shared control's own
 * element and set its look. A descendant of a shared control that is not itself shared (the
 * screen's own content inside a slot) is the screen's.
 */
export function sharedOverrides(css: string, shared: Set<string>): string[] {
  const out: string[] = [];
  for (const [, sel, body] of stripComments(css).matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    // The last compound of each selector is the element the rule styles.
    const targets = sel.split(",").map((s) => s.trim().split(/\s*[\s>+~]\s*/).pop() ?? "");
    if (!targets.some((t) => [...t.matchAll(/\.([\w-]+)/g)].some((m) => shared.has(m[1])))) continue;
    const props = body.split(";").map((d) => d.split(":")[0].trim()).filter((p) => LOOK.test(p));
    if (props.length) out.push(`${sel.trim()}{${props.join(",")}}`);
  }
  return out;
}
/** Shared components given a `style` in a screen. */
const SHARED_TAGS = ["Button", "IconButton", "Tag", "Badge", "Dialog", "Notice", "Switch", "ChoiceGroup", "Option", "MenuRow", "QuotaBar", "TaskProgress", "ActionCard", "CardActions", "ServerSection", "NodeSection", "InlineEdit"];
export function styledShared(src: string): string[] {
  return [...src.matchAll(new RegExp(`<(?:${SHARED_TAGS.join("|")})\\b[^<>]*?\\bstyle=`, "g"))].map((m) => m[0].slice(0, 60));
}

/**
 * Rules of the motion policy (styles.css › Motion policy) may hide a shared control's
 * decorative layer when its effect is off: that is the theme's switch, not a screen's look.
 */
const POLICY = /^:root\[data-fx-[\w-]+="off"\]/;

/** Rules outside ui.css that feed the contour by hand (`--ui-*`): a row's tone, a popup, a region say it there. */
export const handFed = (css: string): string[] => [...stripComments(css).matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(([, , b]) => /(?:^|;)\s*--ui-[\w-]+\s*:/.test(b)).map(([, s]) => s.trim());

describe("no screen restyles a shared control", () => {
  const ui = readFileSync(join(SRC, "ui/ui.css"), "utf8");
  const shared = sharedClasses(ui);

  it("the scans fire on planted samples", () => {
    expect(shared.has("ui-btn") && shared.has("ui-field") && shared.has("ui-seg") && shared.has("ui-q-bar")).toBe(true);
    const s = new Set(["ui-btn", "ui-badge", "ui-field"]);
    expect(sharedOverrides(".archive .ui-btn{color:var(--danger)}", s)).toEqual([".archive .ui-btn{color}"]);
    expect(sharedOverrides(".prefs td>.ui-badge.x{border-color:var(--line-default);margin:0}", s)).toEqual([".prefs td>.ui-badge.x{border-color}"]);
    expect(sharedOverrides(".a .ui-field:focus,.b{font:12px var(--font-mono);--ui-field-line:var(--danger)}", s)).toHaveLength(1);
    expect(sharedOverrides(".a .ui-btn{margin-left:auto;flex:1}", s)).toEqual([]);
    expect(sharedOverrides(".ui-btn .mine{color:var(--danger)}", s)).toEqual([]);
    expect(styledShared('<Button variant="quiet" style={{ color: "var(--danger)" }}>x</Button>')).toHaveLength(1);
    expect(styledShared('<Badge tone="info" style="border:0">x</Badge>')).toHaveLength(1);
    expect(styledShared('<button style={{ left: "2px" }} /><Button onClick={f}>x</Button>')).toEqual([]);
  });

  it("stylesheets outside ui.css only place the shared controls (the motion policy aside)", () => {
    const css = Object.entries(files(/\.css$/)).filter(([f]) => f !== "ui/ui.css");
    expect(css.length).toBeGreaterThan(0);
    const bad = css.flatMap(([f, s]) => sharedOverrides(s, shared).filter((r) => !POLICY.test(r)).map((r) => `${f}: ${r}`));
    expect(bad).toEqual([]);
  });

  it("no stylesheet outside ui.css sets the contour's variables (#233)", () => {
    expect(handFed(".a{color:red;--ui-edge:var(--danger)}.b{border-color:var(--ui-line)}")).toEqual([".a"]);
    expect(Object.entries(files(/\.css$/)).filter(([f]) => f !== "ui/ui.css").flatMap(([f, s]) => handFed(s).map((r) => `${f}: ${r}`))).toEqual([]);
  });

  it("no screen gives a shared component a style of its own", () => {
    const tsx = Object.entries(files(/\.tsx$/)).filter(([f]) => !f.startsWith("ui/") && !/\.test\./.test(f));
    expect(tsx.flatMap(([f, s]) => styledShared(s).map((m) => `${f}: ${m}`))).toEqual([]);
  });
});

// ---- 3. Native boundary -----------------------------------------------------------------------

/** Windows of tauri.conf.json whose background is not `variant`'s app surface. */
export function nativeMismatches(conf: { app?: { windows?: { label?: string; backgroundColor?: string }[] } }, variant: ThemeVariant): string[] {
  const want = resolveToken(variant, "surface-app").toLowerCase();
  const windows = conf.app?.windows ?? [];
  if (!windows.length) return ["no window"];
  return windows.filter((w) => w.backgroundColor?.toLowerCase() !== want).map((w) => `${w.label ?? "?"}: ${w.backgroundColor} ≠ ${want}`);
}

describe("native boundary", () => {
  const conf = JSON.parse(readFileSync(join(ROOT, "src-tauri/tauri.conf.json"), "utf8"));
  it("the window's background before any script is the default variant's surface-app", () => {
    expect(nativeMismatches(conf, netrunner.variants.dark!)).toEqual([]);
  });
  it("the check fires on a changed colour, a missing one, and on another variant", () => {
    const c = JSON.parse(JSON.stringify(conf));
    c.app.windows[0].backgroundColor = "#0B060A";
    expect(nativeMismatches(c, netrunner.variants.dark!)).toHaveLength(1);
    delete c.app.windows[0].backgroundColor;
    expect(nativeMismatches(c, netrunner.variants.dark!)).toHaveLength(1);
    expect(nativeMismatches({ app: { windows: [] } }, netrunner.variants.dark!)).toEqual(["no window"]);
    expect(nativeMismatches(conf, plain.variants.light!)).toHaveLength(conf.app.windows.length);
  });
});

// ---- 4. The inventory of #18 is closed ----------------------------------------------------------

const TOKENS = new Set<string>(TOKEN_NAMES);
/** Token-shaped names in backticks. */
const names = (md: string) => [...new Set([...md.matchAll(/`([a-z][a-z0-9]*(?:-[a-z0-9]+)+)`/g)].map((m) => m[1]))];
/** Words in backticks that are not meant as tokens: CSS properties and keywords, and Netrunner's palette entries. */
const NOT_TOKENS = new Set(["clip-path", "text-shadow", "letter-spacing", "ease-out"]);
/** §12's table: was → now, every cell's backticked names. */
function renames(md: string): { was: string[]; now: string[]; row: string }[] {
  const at = md.indexOf("## 12.");
  const table = md.slice(at, md.indexOf("\n\n", md.indexOf("| Was |", at)));
  return table.split("\n").filter((l) => /^\| `/.test(l)).map((row) => {
    const [, was, now] = row.split("|");
    const pick = (c: string) => [...c.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
    return { was: pick(was), now: /^\s*removed\s*$/.test(now) ? [] : pick(now), row };
  });
}
/** Names of the inventory that are not tokens and not accounted for by §12 (or not tokens at all). */
export function openRows(md: string, tokens: Set<string>, palette: Set<string>): string[] {
  const rs = renames(md);
  const was = new Set(rs.flatMap((r) => r.was));
  const out: string[] = [];
  for (const r of rs) {
    for (const w of r.was) if (tokens.has(w)) out.push(`${w}: renamed in §12 but still a token`);
    for (const n of r.now) if (!tokens.has(n)) out.push(`${n}: §12 names it as the replacement, but it is no token`);
  }
  for (const n of names(md)) if (!tokens.has(n) && !was.has(n) && !NOT_TOKENS.has(n) && !palette.has(n)) out.push(`${n}: neither a token nor in §12`);
  return out;
}

describe("the theming inventory has no open row", () => {
  const md = readFileSync(join(ROOT, "docs/theming-inventory.md"), "utf8").replace(/\r\n/g, "\n");
  const palette = new Set(Object.keys(netrunner.variants.dark!.palette));
  it("every token name it gives is a token, or §12 says what replaced it", () => {
    expect(renames(md).length).toBeGreaterThan(15);
    expect(openRows(md, TOKENS, palette)).toEqual([]);
  });
  it("the check fires on a name nobody defines, a rename to a non-token and a renamed name that is still a token", () => {
    const planted = `${md}\n\n| 999 | \`#123456\` | 1 | \`surface-nowhere\` |\n`;
    expect(openRows(planted, TOKENS, palette)).toEqual(["surface-nowhere: neither a token nor in §12"]);
    expect(openRows(md, new Set([...TOKENS].filter((t) => t !== "text-inactive-card")), palette)).toEqual(expect.arrayContaining(["text-inactive-card: §12 names it as the replacement, but it is no token"]));
    expect(openRows(md, new Set([...TOKENS, "grip-hover"]), palette)).toEqual(["grip-hover: renamed in §12 but still a token"]);
  });
});

// ---- 5. Removed duplicates stay removed --------------------------------------------------------

/**
 * The dead rules and the parallel implementations #24 and #18 removed (docs/ui.md › Registry,
 * docs/theming-inventory.md §10): no stylesheet may define them again. The live families are
 * checked by src/ui/ui.test.ts › one implementation.
 */
const REMOVED_RULES: [RegExp, string][] = [
  [/\.seg\.(?:hot|small)\b/, "quota segments of the old bar (QuotaBar draws its own)"],
  [/\.tree \.(?:seg|pc)\b/, "the tree's old quota segments and figure"],
  [/\.st\.[wd]\b/, "old run states (the tree reads .ss-st)"],
  [/(?:^|[\s,}])\.pc(?:\.hot)?\s*[,{]/, "the old quota figure"],
  [/\.qrow\b/, "the old quota row"],
  [/\.cool\b/, "the old quota cool-down blocks"],
  [/\.repo-error \.ui-btn/, "a button inside a danger notice"],
  [/\.(?:clone|xfer)-progress\b/, "the two progress bars merged into .task-progress"],
  [/\.prefs \.add input/, "a field rule with no field"],
  [/\.(?:abtn|hs-pill|btn|chip)(?![\w-])/, "the buttons and pills Button / Tag replaced"],
  [/\.hs-act[^{]*\{[^}]*var\(--line,/, "the .hs-act fallback colour"],
];
export const removedRules = (css: string) => REMOVED_RULES.filter(([re]) => re.test(stripComments(css))).map(([, why]) => why);

describe("removed duplicates stay removed", () => {
  it("the check fires on each planted rule", () => {
    const planted = [".seg.hot{}", ".tree .seg{}", ".st.w{}", ".x,.pc.hot{}", ".qrow .lb{}", ".cool{}", ".repo-error .ui-btn{}", ".xfer-progress{}", ".prefs .add input{}", ".abtn{}", ".hs-act{border:1px solid var(--line,#5a2030)}"];
    for (const p of planted) expect(removedRules(p), p).toHaveLength(1);
    expect(removedRules(".task-progress .seg{} .ss-st.w{} .bio .pct{} .btn-row{}")).toEqual([]);
  });
  it("no stylesheet defines a removed rule again", () => {
    expect(Object.entries(files(/\.css$/)).flatMap(([f, s]) => removedRules(s).map((w) => `${f}: ${w}`))).toEqual([]);
  });
  it("the tokens the reviews removed or renamed are not in the contract", () => {
    for (const gone of ["card-rule", "card-separator", "text-on-accent", "tab-active-fill", "view-tab-active-fill", "interactive-lighten", "interactive-darken", "fx-channel-red", "fx-channel-cyan", "text-inactive-identity"])
      expect(TOKENS.has(gone), gone).toBe(false);
  });
});
