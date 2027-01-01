/**
 * What the viewer of LOADOUT shows of a file (#240, #251): known places of secrets are hidden, the rest is as written.
 * Only what is drawn goes through here: files, copies and syncs keep their text. What is covered and what is not:
 * docs/ui.md, "LOADOUT: what is hidden in a file". No promise that a file is clean.
 */
const HIDDEN = "••••••";
/** As many lines as before, so that a difference can still be told line by line. */
const blot = (s: string) => HIDDEN + "\n".repeat(s.split("\n").length - 1);
/** A name whose value is a secret: a key, a variable, a header, a flag. */
const SECRET_NAME = /token|secret|passw|passphrase|pwd|credential|authorization|cookie|api[-_]?key|private[-_]?key|access[-_]?key|(^|[-_.])(pat|pass|auth|key)$/i;
const isSecret = (name: string) => SECRET_NAME.test(name) || /[a-z]Key$/.test(name);
/** Every value in these is a secret until shown otherwise: the environment and the headers of MCP servers and hooks. */
const BOX = "env|environment|headers|http_headers";
const SECRET_BOX = new RegExp(`^(${BOX})$`, "i");
/** `max_tokens: 4096` is a limit, not a token; what is only the name of a variable is no secret either. */
const isCount = (name: string, value: string) => /tokens$/i.test(name) && /^\d{1,8}$/.test(value);
const isPlain = (value: string) => /^(["'`]?)(?:(?:Bearer|Basic)\s+)?(?:\$\{\w+\}|\$\{\{[^{}]*\}\}|\$[A-Z][A-Z0-9_]{2,}|<[A-Za-z][\w .-]*>|)\1$|^(true|false|null)$/i.test(value) && !/\$[A-Z_]*[a-z]/.test(value.replace(/\$\{[^}]*\}/g, ""));
const hide = (name: string, value: string) => (isPlain(value) || isCount(name, value) ? value : blot(value));

const QUOTED = String.raw`"""[\s\S]*?(?:"""|$)|'''[\s\S]*?(?:'''|$)|"(?:\\[\s\S]|[^"\\\n])*"?|'(?:\\[\s\S]|[^'\\\n])*'?`;
/** A word as a shell reads it: quoted parts belong to it, a quote that is not closed runs to the end. */
const WORD = String.raw`(?:"(?:\\[\s\S]|[^"\\])*"?|'[^']*'?|\\[\s\S]|[^\s"'\\])+`;
// Names start where a word starts: else a long line is read again from each of its letters.
const ASSIGNED = new RegExp(String.raw`(?<![\w.-])([\w.-]+)(?:=(${WORD}))?`, "g");
const FLAG = new RegExp(String.raw`(?<![\w.-])(--?[\w.-]+)([ \t]*\\?\n[ \t]*|[ \t]+)(?!--)(${WORD})`, "g");
const isLogin = (flag: string, value: string) => /^(-u|--(proxy-)?user)$/.test(flag) && value.includes(":");

/** `--token x`, `-u name:x`: the word after the flag. */
function hideFlags(s: string): string {
  let out = "", at = 0;
  FLAG.lastIndex = 0;
  for (let m = FLAG.exec(s); m; m = FLAG.exec(s)) {
    const [, flag, gap, value] = m, hit = isSecret(flag) || isLogin(flag, value);
    if (hit) { out += s.slice(at, m.index) + flag + gap + hide(flag, value); at = m.index + m[0].length; }
    // The word after any other flag may be a flag itself.
    FLAG.lastIndex = hit ? at : m.index + flag.length;
  }
  return out + s.slice(at);
}
const hideAssigned = (s: string, bare = true, deep = 0): string => deep > 20 ? blot(s) : s.replace(ASSIGNED, (m, name: string, value?: string) => {
  if (value === undefined) return m;
  // Hidden before, as a part of a URL: what follows it there is no part of it.
  const rest = value.startsWith(HIDDEN) && !/["']/.test(value) ? value.slice(HIDDEN.length) : null;
  return `${name}=${rest !== null ? HIDDEN + hideAssigned(rest, bare, deep + 1) : isSecret(name) && (bare || name !== "key") ? hide(name, value) : hideAssigned(value, bare, deep + 1)}`;
});

const PEM = /(-----BEGIN [A-Z ]*PRIVATE KEY-----)([\s\S]*?)(-----END [A-Z ]*-----|$)/g;
const LOGIN = /(:\/\/)[^/\s"'?#]*@/g;
const LINKED = /(\]\([^)\s]{0,2000}[?&]([\w.-]+)=)([^&)\s]+)/g;
const QUERY = /([?&]([\w.-]+)=)([^&\s"']+)/g;
/** `"name": "value"`, `name = 'value'`, `name: str = "value"`, `["name"] = "value"`, `set("name", "value")`, `$env:NAME = "value"`. */
const LITERAL = new RegExp(String.raw`(["'\x60]?)(?<![\w.-])((?:env:)?[\w.-]+)(\1\]?[ \t]*(?::[ \t]*[\w.|]+[ \t]*=|[:=]?=>?|:|,)[ \t]*)(${QUOTED}|\x60(?:\\[\s\S]|[^\x60\\\n])*\x60?)`, "g");
/** `"--token", "value"` and the same as a list of lines. */
const LISTED = new RegExp(String.raw`(["']?)(?<![\w.-])(--?[\w.-]+)(\1[ \t]*(?:,\s*|\n[ \t]*-[ \t]+))(${QUOTED}|[^\s,\]"']+)`, "g");
const SHAPES = /\b(?:(?:sk|rk|pk|gh[a-z]|github_pat|glpat|xox[a-z]|npm|hf)[-_][\w-]{10,}|AKIA[0-9A-Z]{12,}|AIza[\w-]{20,}|eyJ[\w-]{8,4000}\.[\w-]{8,}\.[\w-]*)/g;

/** What is a secret wherever it stands. */
const hideKnown = (text: string): string => text
  .replace(PEM, (_, a: string, body: string, z: string) => a + blot(body) + z)
  .replace(LOGIN, `$1${HIDDEN}@`)
  .replace(LINKED, (m, head: string, k: string, v: string) => (isSecret(k) ? head + hide(k, v) : m))
  .replace(QUERY, (m, head: string, k: string, v: string) => (isSecret(k) && !v.startsWith(HIDDEN) ? head + hide(k, v) : m))
  .replace(LISTED, (m, q: string, flag: string, gap: string, v: string) => (isSecret(flag) || isLogin(flag, v) ? q + flag + gap + requote(flag, v) : m))
  .replace(LITERAL, (m, q: string, k: string, gap: string, v: string) => (isSecret(k) && k !== "key" && (q || !gap.trim().startsWith(",")) ? q + k + gap + requote(k, v) : m))
  .replace(/\b(Bearer\s+|Basic\s+(?=[\w+/=-]{8}))([^\s"'`]+)/gi, (_, a: string, v: string) => a + hide("", v))
  .replace(SHAPES, HIDDEN);
/** Hidden inside its quotes, so that what stands round it is read as before. */
function requote(name: string, value: string): string {
  const q = /^("""|'''|["'`])/.exec(value)?.[0] ?? "", end = q && value.length >= 2 * q.length && value.endsWith(q) ? q : "";
  const inner = value.slice(q.length, value.length - end.length);
  return q + (inner ? hide(name, inner) : "") + end;
}

/** The secrets inside one string, a command or an argument: rather too much hidden than a part shown. */
const hideIn = (text: string): string => {
  // A header to its closing quote, or to the end of the line.
  const s = hideAfter(hideAfter(hideKnown(text), /(["'])([\w-]+)\s*:\s*/g, (q) => (q === '"' ? /(?:\\[\s\S]|[^"\\])+/y : /(?:\\[\s\S]|[^'\\])+/y)), /(?<![\w"'-])()([\w-]+)[ \t]*:[ \t]*/g, () => /[^\n]+/y);
  return hideAssigned(hideFlags(s));
};
/** The value after every secret name that `head` finds (its quote, its name), as far as `value` reads. */
function hideAfter(s: string, head: RegExp, value: (quote: string) => RegExp): string {
  let out = "", at = 0;
  for (let m = head.exec(s); m; m = head.exec(s)) {
    if (!isSecret(m[2])) continue;
    const read = value(m[1]); read.lastIndex = head.lastIndex;
    const v = read.exec(s)?.[0];
    if (!v) continue;
    out += s.slice(at, head.lastIndex) + hide(m[2], v); at = head.lastIndex += v.length;
  }
  return out + s.slice(at);
}
/** The value after this argument of a list is a secret. */
const asksSecret = (before: unknown, value: unknown) => typeof before === "string" && /^--?[\w.-]+$/.test(before) && (isSecret(before) || (typeof value === "string" && isLogin(before, value)));

/**
 * A JSON configuration as the viewer may show it: hidden are the values of `env` and `headers`, of every key that names
 * a secret, and the secrets inside a command or an argument. A file without any is returned as it is written.
 */
export function hideSecrets(text: string): string {
  let data: unknown;
  try { data = JSON.parse(text); } catch { return hideLoose(text); }
  let hid = false;
  const mark = (v: string, to: string) => { if (v !== to) hid = true; return to; };
  const walk = (v: unknown, all: boolean, name = ""): unknown => {
    if (typeof v === "string") return mark(v, all ? hide(name, v) : hideIn(v));
    if (typeof v === "number" && all && !isCount(name, String(v))) { hid = true; return HIDDEN; }
    if (Array.isArray(v)) return v.map((x, i) => walk(x, all || asksSecret(v[i - 1], x)));
    if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [mark(k, hideIn(k)), walk(x, all || SECRET_BOX.test(k) || isSecret(k), all ? "" : k)]));
    return v;
  };
  const out = walk(data, false);
  return hid ? JSON.stringify(out, null, 2) : text;
}

/** The same for what is no strict JSON (comments, a comma too many, a file cut short), keeping its text. */
function hideLoose(text: string): string {
  const parts = text.match(/\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)|"(?:\\[\s\S]|[^"\\\n])*"?|[{}[\],:]|\s+|[^\s"{}[\],:/]+|\//g) ?? [];
  // Where we are: what encloses it is all secret; the key that waits for its value; the argument before.
  const inside: { all: boolean }[] = [{ all: false }];
  let out = "", bare = "", word = "", key: string | null = null, before: string | null = null;
  const flush = () => { out += hideIn(bare); bare = ""; };
  const all = () => inside[inside.length - 1].all || (key !== null && (isSecret(key) || SECRET_BOX.test(key)));
  const isKey = (i: number) => { do i++; while (/^\s/.test(parts[i] ?? "")); return parts[i] === ":"; };
  for (const [i, p] of parts.entries()) {
    if (p[0] === '"') {
      flush();
      let said: string;
      try { said = JSON.parse(p) as string; } catch { said = p.replace(/^"|"$/g, "").replace(/\\(["\\/])/g, "$1"); }
      const shown = said && !isKey(i) && (all() || asksSecret(before, said)) ? hide(all() && key ? key : "", said) : hideIn(said);
      out += shown === said ? p : JSON.stringify(shown);
      word = before = said;
    } else if (/^\/[/*]/.test(p) && parts[i - 1] !== ":") {
      flush();
      out += all() ? p.slice(0, 2) + blot(p) + (p.endsWith("*/") ? "*/" : "") : p.slice(0, 2) + hideLoose(hideIn(p.slice(2)));
    } else if (p === ":") { bare += p; key = word; before = null; }
    else if (p === "{" || p === "[") { bare += p; inside.push({ all: all() }); key = before = null; }
    else if (p === "}" || p === "]") { bare += p; if (inside.length > 1) inside.pop(); key = before = null; }
    else if (p === ",") { bare += p; key = null; }
    else if (/^\s/.test(p) || p[0] === "/") bare += p;
    else { word = p.replace(/^'|'$/g, ""); bare += all() && !isKey(i) && !/^(true|false|null)$/.test(p) && !isCount(key ?? "", p) ? HIDDEN : p; }
  }
  flush();
  return out;
}

/** The values of a block that is all secret, one line of it: the names stay. */
const hideValues = (line: string): string => {
  const m = /^(\s*(?:#\s*)?(?:-\s+)?(?:export\s+)?(?:"[^"]*"|'[^']*'|[\w.-]+)\s*[:=]\s*)(.*)$/.exec(line), at = m ? m[1] : /^\s*(?:-\s+)?(?:#\s*)?/.exec(line)![0], v = line.slice(at.length);
  return at + (v.trim() ? hide("", v) : v);
};
/** `env: { A: "x", B: y }` on one line or several; `quoted`: only what is written in quotes (the rest is code). */
const FLOW = new RegExp(String.raw`(\b(?:${BOX})["']?\s*[:=]\s*\{)((?:"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|[^}"'])*)`, "gi");
const hideFlow = (text: string, quoted: boolean) => text.replace(FLOW, (_, head: string, body: string) => head + body.replace(
  new RegExp(String.raw`([:=]\s*)(${QUOTED}${quoted ? "" : String.raw`|[^\s,"'][^,\n]*`})`, "g"), (_m, gap: string, v: string) => gap + requote("", v)));

const indentOf = (line: string) => /^\s*/.exec(line)![0].length;
/** YAML, TOML, INI and their like: a value runs to the end of its line, a block by its indent or to the next table. */
function hideConfig(text: string): string {
  let box: { indent: number; table: boolean } | null = null;
  return hideFlow(hideFlags(hideKnown(text)), false).replace(/([{,][ \t]*)([\w.-]+)([ \t]*[:=][ \t]*)([^\s,}"'][^,}\n]*)/g, (m, open: string, k: string, gap: string, v: string) => (isSecret(k) ? open + k + gap + hide(k, v.trimEnd()) + / *$/.exec(v)![0] : m)).split("\n").map((line) => {
    if (!line.trim()) return line;
    const table = /^\s*\[\[?([^\]]+)\]/.exec(line)?.[1];
    if (box && (box.table ? table : indentOf(line) <= box.indent && !(indentOf(line) === box.indent && /^\s*- /.test(line)))) box = null;
    if (table && !box) { const last = table.split(".").pop()!.replace(/["'\s]/g, ""); if (SECRET_BOX.test(last) || isSecret(last)) box = { indent: 0, table: true }; return line; }
    if (box) return hideValues(line);
    const m = /^(\s*(?:#\s*)?(?:-\s+)?(?:export\s+)?)(["']?)([\w.-]+)\2(\s*[:=]\s*)(.*)$/.exec(line);
    if (m) {
      const [, lead, q, name, gap, v] = m, all = isSecret(name) || name.split(".").some((x) => SECRET_BOX.test(x));
      // The value stands under it: a block, a list, a text of several lines.
      if (all && /^([|>][-+\d]*)?\s*(#.*)?$/.test(v)) { box = { indent: indentOf(line) + (/-\s+$/.exec(lead)?.[0].length ?? 0), table: false }; return line; }
      if (all && !/^[{[]/.test(v)) return lead + q + name + q + gap + requote(name, v);
    }
    return hideIn(line);
  }).join("\n");
}
/** Scripts and sources: what is written in quotes, and what a shell assigns. A type or a call is no secret. */
const hideCode = (text: string): string => hideAssigned(hideFlags(hideHeaders(hideFlow(hideKnown(text), true))), false);
/** These are headers, and everything to the end of the line (or the quote) is their value. */
const hideHeaders = (text: string) => text.replace(/\b((?:proxy-)?authorization|(?:set-)?cookie|x-[\w-]*(?:key|token|secret))(\s*:[ \t]*)(?!["'])([^\n"'`]+)/gi, (_, k: string, gap: string, v: string) => k + gap + hide(k, v));
/** `Token: x`, also with a mark round either: one word, or what stands in code marks; a sentence stays. */
const SAID = /(?<![\w.-])([\w.-]+)([*_`"']*[ \t]*[:=][*_]*[ \t]*[*_]*)(?:(`)([^`\n]+)`|([^\s`*"']+)(?=[*_]*[.,;)]?[ \t]*$))/gm;
const hideProse = (text: string): string => hideKnown(text)
  .replace(SAID, (m, k: string, gap: string, tick: string | undefined, code: string, word: string) => (!isSecret(k) || /^key$/i.test(k) ? m : tick ? `${k}${gap}\`${hide(k, code)}\`` : k + gap + hide(k, word)))
  // Code marks close where they did.
  .split(/(`+[^`]*`+)/).map((x, i) => (i % 2 ? x.replace(/^(`+)([^`]*)(`+)$/, (_, a: string, c: string, z: string) => a + hideCode(c) + z) : hideCode(x))).join("");

const JSONISH = /^(json[c5l]?|jsonl)$/i, CONFIG = /^(ya?ml|toml|ini|cfg|conf|properties|npmrc|netrc|env|dotenv)$/i;
const hideAs = (kind: string, text: string): string =>
  JSONISH.test(kind) || (!kind && /^\s*[{[]/.test(text)) ? hideLoose(text)
    : /^(env|dotenv)$/i.test(kind) ? hideKnown(text).split("\n").map(hideValues).join("\n")
      : !kind || CONFIG.test(kind) ? hideConfig(text) : hideCode(text);

/** Markdown: the front matter is YAML, a code block is what it says it is, the rest is prose. */
function hideMarkdown(text: string): string {
  const lines = text.split("\n"), out: string[] = [];
  let part: string[] = [], fence: { mark: string; kind: string } | null = null, at = 0;
  const put = (as: (s: string) => string) => { if (part.length) out.push(as(part.join("\n"))); part = []; };
  if (/^\uFEFF?---[ \t]*\r?$/.test(lines[0])) {
    const end = lines.findIndex((l, i) => i > 0 && /^---[ \t]*\r?$/.test(l));
    if (end > 0) { out.push(lines[0], hideConfig(lines.slice(1, end).join("\n")), lines[end]); if (end === 1) out.splice(1, 1); at = end + 1; }
  }
  for (const line of lines.slice(at)) {
    const m = /^[\s>]*(?:[-*+]\s+|\d+[.)]\s+)?(`{3,}|~{3,})\s*\{?\.?([\w+-]*)([^`]*)$/.exec(line);
    if (!fence && m) { put(hideProse); out.push(line); fence = { mark: m[1], kind: m[2] }; }
    else if (fence && m && !m[2] && m[1].startsWith(fence.mark)) { const k = fence.kind; put((s) => hideAs(k, s)); out.push(line); fence = null; }
    else part.push(line);
  }
  const k = fence?.kind;
  put(k === undefined ? hideProse : (s) => hideAs(k, s));
  return out.join("\n");
}

/** A file as the viewer may show it, by its name. `keepLines`: JSON keeps its own lines too, for a difference. */
export function hideInFile(path: string, text: string, keepLines = false): string {
  if (text.includes("\r\n")) return hideInFile(path, text.replace(/\r\n/g, "\n"), keepLines).replace(/\n/g, "\r\n");
  const file = path.split(/[\\/]/).pop() ?? "", ext = /\.([\w-]+)$/.exec(file)?.[1] ?? "";
  if (/^\.env(\.|$)/i.test(file)) return hideAs("env", text);
  if (/^(md|mdx|markdown)$/i.test(ext)) return hideMarkdown(text);
  if (JSONISH.test(ext)) return keepLines ? hideLoose(text) : hideSecrets(text);
  return hideAs(ext || (text.startsWith("#!") ? "sh" : ""), text);
}
/** A description or another line of prose. */
export const hideInLine = (text: string): string => hideProse(text);
