/**
 * Finds app-owned copy in Deck's sources that spells a canonical word by
 * hand or still uses an old one. Used by `lexicon.test.ts` only; it looks at
 * literals the user can see (markup text, labels, titles, sentences), not at
 * ids, API methods, storage keys, styles or types.
 */
import ts from "typescript";

export interface Found { line: number; text: string }

/** Attributes and properties whose text the user reads or hears, even a single lower-case word. */
const SHOWN = /^(title|label|hint|placeholder|aria-label|text|intro|where|okLabel)$/;
const HIDDEN_ATTR = /^(class|classList|style|type|id|for|name|viewBox|d|fill|stroke.*|xmlns|role|href|src|rel|key|ref|data-.*)$/;

const nameOf = (n: ts.Node | undefined): string =>
  n && ts.isJsxAttribute(n) ? n.name.getText() : n && ts.isPropertyAssignment(n) ? n.name.getText().replace(/^["']|["']$/g, "") : "";

/** Pure. Every literal of a source file that may reach the screen. */
export function shownText(fileName: string, source: string): Found[] {
  const file = ts.createSourceFile(fileName, source, ts.ScriptTarget.Latest, true, fileName.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
  const out: Found[] = [];
  const add = (n: ts.Node, text: string) => out.push({ line: file.getLineAndCharacterOfPosition(n.getStart(file)).line + 1, text });
  const visit = (n: ts.Node, shown: boolean) => {
    if (ts.isImportDeclaration(n) || ts.isExportDeclaration(n) || ts.isTypeNode(n)) return;
    if (ts.isJsxAttribute(n) && HIDDEN_ATTR.test(nameOf(n))) return;
    // Diagnostics for the console and the log are not UI copy.
    if (ts.isCallExpression(n) && /^console\.|^note$|^problems\.push$/.test(n.expression.getText(file))) return;
    if (ts.isJsxText(n)) { const t = n.text.replace(/\s+/g, " ").trim(); if (/[A-Za-z]/.test(t)) add(n, t); return; }
    const here = shown || SHOWN.test(nameOf(n));
    if (ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n)) {
      if (here || /[A-Z]{2}|\s|^[A-Z][a-z]/.test(n.text)) add(n, n.text);
      return;
    }
    if (ts.isTemplateExpression(n)) {
      // The literal parts read together, `…` where a value goes in.
      const t = [n.head.text, ...n.templateSpans.map((s) => s.literal.text)].join("…");
      if (here || /[A-Z]{2}|\s/.test(t)) add(n, t);
      n.templateSpans.forEach((s) => visit(s.expression, false));
      return;
    }
    // A comparison or a lookup inside a label is code, not its text.
    const code = ts.isBinaryExpression(n) && /^[!=<>]/.test(n.operatorToken.getText(file)) || ts.isElementAccessExpression(n) || ts.isCallExpression(n);
    ts.forEachChild(n, (c) => visit(c, here && !code));
  };
  visit(file, false);
  return out;
}

/** Words the lexicon replaced. */
export const LEGACY = /\b(sessions?|accounts?|servers?|harness(es)?|(sub-?)?agents?|palette|preferences|secrets|notifications?|chats?|hacks?|firmware|shard|rig(?! control)|working|waiting|idle|no signal|cold storage)\b/i;

/** Canonical words: anyone who needs them takes them from the lexicon. */
export const CANONICAL = /\b(RUNS?|IDENTIT(Y|IES)|NODES?|DAEMONS?|LOADOUTS?|LINKS?|QUICKHACKS?|ARCHIVES?|ALERTS?|QUOTAS?|EXECUTING|STANDBY|INPUT REQUIRED|ACTIVE|FLATLINED|TERMINATED?|ABORT(ED)?|ESTABLISH|RESCAN|ONLINE|OFFLINE|SYNCED|DECK CONFIG|KEY VAULT|COMMS|RIG CONTROL|UPLINK|CONNECTIONS|ACTIVITY MATRIX|COMMAND INTERFACE|CHOOM|AFTERLIFE|MEMORY DEFRAG)\b|\b([Ii]dentit(y|ies)|[Dd]aemons?|[Ll]oadouts?|[Qq]uickhacks?)\b/;

/** Labels only the Standard set uses, beyond the old words above. */
export const STANDARD = /\b(SESSION MAP|COMMAND PALETTE|GUARDS|PULL LOG|SERVER RESTARTS|QUICK ACTIONS?|USAGE LIMITS?|CONTEXT COMPACTION|CONNECTION|SIGN-INS|CRASHED|INTERRUPT(ED)?|(UN)?PIN(NED)?|RESTART(ING|S)?|UNNAMED|STARTING|STOPPED|EXHAUSTED|IDLE)\b|\b([Uu]sage limits?|[Qq]uick actions?|[Ss]ign-ins)\b/;

/** Names a module imports from the lexicon: reading one of them is reading a set. */
const PROVIDED = /^(lexicon|wording|count|noun|runState|chatState|daemonState|nativeError)$/;

/**
 * Pure. Reads of the lexicon kept when a module is imported or a component is
 * set up, or stored where a switch cannot reach them: they keep the words of
 * the set active then and miss a switch. A read inside a function that runs on
 * use, inside JSX, in a memo, or in a getter is fine. Found:
 *
 * - a read at module level, or in a component's body outside JSX (a component
 *   is a top-level function with a capitalised name, or a default export);
 * - a read in an `onMount` callback (it runs once, nothing tracks it);
 * - a call, at module level or in a component's body, of a top-level helper
 *   that reads the lexicon (`const labels = () => [wording.x]; labels()`);
 * - a read passed straight to a signal setter (`setX(wording.x)`, `setX({ t: wording.x })`):
 *   the signal keeps the words; pass a getter or a key instead;
 * - names imported as a namespace (`import * as L from "./lexicon"`: `L.wording.x`);
 * - a re-export of the lexicon's names outside `src/lexicon` (it would hide them from this check).
 *
 * Not seen (documented in docs/lexicon.md): a helper called through another
 * helper (one level only), a lexicon value passed through a component's
 * props and kept there, and words kept by code that receives them as plain
 * strings (an error line, an alert: delivered text keeps its words on purpose).
 */
export function staticReads(fileName: string, source: string): Found[] {
  const file = ts.createSourceFile(fileName, source, ts.ScriptTarget.Latest, true, fileName.endsWith("x") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
  const provided = new Set<string>();
  const namespaces = new Set<string>();
  const out: Found[] = [];
  const add = (n: ts.Node, text = n.parent.getText(file)) => out.push({ line: file.getLineAndCharacterOfPosition(n.getStart(file)).line + 1, text: text.slice(0, 80) });
  const fromLexicon = (spec: ts.Expression | undefined) => !!spec && ts.isStringLiteral(spec) && /lexicon/.test(spec.text);
  for (const s of file.statements) {
    if (ts.isImportDeclaration(s) && fromLexicon(s.moduleSpecifier)) {
      const named = s.importClause?.namedBindings;
      if (named && ts.isNamedImports(named)) for (const e of named.elements) if (PROVIDED.test((e.propertyName ?? e.name).text)) provided.add(e.name.text);
      if (named && ts.isNamespaceImport(named)) namespaces.add(named.name.text);
    }
    // A re-export outside the lexicon hides its names from this check where they are imported.
    if (ts.isExportDeclaration(s) && fromLexicon(s.moduleSpecifier) && !/(^|\/)lexicon\//.test(fileName.replace(/\\/g, "/"))) {
      const names = s.exportClause && ts.isNamedExports(s.exportClause) ? s.exportClause.elements.map((e) => (e.propertyName ?? e.name).text) : ["*"];
      if (names.some((x) => x === "*" || PROVIDED.test(x))) add(s, s.getText(file));
    }
  }
  /** A read of the lexicon: a provided name, or `L.wording` through a namespace import. */
  const isRead = (n: ts.Node): boolean => {
    if (!ts.isIdentifier(n)) return false;
    if (ts.isPropertyAccessExpression(n.parent) && n.parent.name === n) {
      const o = n.parent.expression;
      return ts.isIdentifier(o) && namespaces.has(o.text) && PROVIDED.test(n.text);
    }
    if (ts.isPropertyAssignment(n.parent) && n.parent.name === n) return false;
    return provided.has(n.text);
  };
  const reads = (n: ts.Node, intoFunctions: boolean): boolean => {
    let hit = false;
    const walk = (x: ts.Node) => { if (hit) return; if (isRead(x)) { hit = true; return; } if (!intoFunctions && ts.isFunctionLike(x)) return; ts.forEachChild(x, walk); };
    walk(n);
    return hit;
  };
  const named = (f: ts.Node) =>
    ts.isFunctionDeclaration(f) ? f.name?.text ?? "" : ts.isVariableDeclaration(f.parent) ? f.parent.name.getText(file) : "";
  const topLevel = (f: ts.Node) => f.parent === file || (ts.isVariableDeclaration(f.parent) && f.parent.parent.parent.parent === file);
  const defaultExport = (f: ts.Node) =>
    (ts.isFunctionDeclaration(f) && !!f.modifiers?.some((m) => m.kind === ts.SyntaxKind.DefaultKeyword)) || ts.isExportAssignment(f.parent);
  /** Top-level helpers (not components) that read the lexicon when called. */
  const helpers = new Set<string>();
  for (const s of file.statements) {
    const fns: [string, ts.Node][] = ts.isFunctionDeclaration(s) && s.name ? [[s.name.text, s]]
      : ts.isVariableStatement(s) ? s.declarationList.declarations.flatMap((d) => (d.initializer && (ts.isArrowFunction(d.initializer) || ts.isFunctionExpression(d.initializer)) ? [[d.name.getText(file), d.initializer] as [string, ts.Node]] : []))
      : [];
    for (const [name, fn] of fns) if (!/^[A-Z]/.test(name) && reads(fn, true)) helpers.add(name);
  }
  /** `at`: module (import time), component (set-up time), once (onMount) or later (runs on use). */
  const visit = (n: ts.Node, at: "module" | "component" | "once" | "later", jsx: boolean): void => {
    if (ts.isImportDeclaration(n) || ts.isExportDeclaration(n) || ts.isTypeNode(n)) return;
    if (ts.isFunctionLike(n)) {
      const next = at === "module" && (topLevel(n) || ts.isExportAssignment(n.parent)) && (/^[A-Z]/.test(named(n)) || defaultExport(n)) ? "component" : "later";
      ts.forEachChild(n, (c) => visit(c, next, false));
      return;
    }
    if (ts.isCallExpression(n)) {
      const callee = n.expression.getText(file);
      // onMount runs its callback once: what it reads there is never read again.
      if (callee === "onMount" && n.arguments[0] && ts.isFunctionLike(n.arguments[0])) {
        ts.forEachChild(n.arguments[0], (c) => visit(c, "once", false));
        return;
      }
      if (/^set[A-Z]\w*$/.test(callee) && n.arguments.some((a) => reads(a, false))) add(n, n.getText(file));
      else if (helpers.has(callee) && (at === "module" || (at === "component" && !jsx))) add(n, n.getText(file));
    }
    if (isRead(n) && at !== "later" && !(at === "component" && jsx)) add(n);
    ts.forEachChild(n, (c) => visit(c, at, jsx || ts.isJsxExpression(n) || ts.isJsxAttribute(n)));
  };
  visit(file, "module", false);
  return out;
}
