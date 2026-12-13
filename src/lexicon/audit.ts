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
