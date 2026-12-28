/**
 * What a page of a transcript leaves out (docs/adr/0017-node-sync.md): in
 * place of a long string stands `{"deck_elided": {offset, bytes, kind}}`,
 * and its text is asked for when it is looked at. Everything that reads a
 * transcript expects a string there, so the object becomes a mark inside a
 * string at once (`withMarks`): it goes through every parser like any other
 * text, and only what draws or copies a text takes the marks out. Pure.
 */
export interface Elided {
  /** Where the string (or line) stands in the transcript, and how long it is there. */
  offset: number;
  bytes: number;
  kind: "image" | "text" | "line";
  /** How the text begins, when the server said it: what kind of a message it is stands there. */
  head?: string;
  /** So many characters before `head` were read already and are not shown. */
  skip?: number;
}

/** Two characters of the private use area, which no text has. */
const FROM = "\uE0D0", TO = "\uE0D1";
const ONE = /\uE0D0(image|text|line):(\d+):(\d+)(?::(\d+):([^\uE0D0\uE0D1]*))?\uE0D1/;
const MARK = new RegExp(ONE, "g");
/** Half of a character: it has no encoding. */
const HALF = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g;

/** (The beginning is encoded: a text is split into lines without cutting a mark.) */
export const markOf = (e: Elided): string =>
  `${FROM}${e.kind}:${e.offset}:${e.bytes}${e.head || e.skip ? `:${e.skip ?? 0}:${encodeURIComponent((e.head ?? "").replace(HALF, "\uFFFD"))}` : ""}${TO}`;
const readMark = (m: RegExpMatchArray): Elided => ({
  kind: m[1] as Elided["kind"], offset: Number(m[2]), bytes: Number(m[3]), ...(m[5] ? { head: decodeURIComponent(m[5]) } : {}), ...(Number(m[4] ?? 0) ? { skip: Number(m[4]) } : {}),
});

/** `{"deck_elided": …}`, or null for anything else. */
export function elidedOf(v: unknown): Elided | null {
  if (typeof v !== "object" || v === null) return null;
  const e = (v as { deck_elided?: Partial<Elided> }).deck_elided;
  if (typeof e !== "object" || e === null || !Number.isSafeInteger(e.offset) || !Number.isSafeInteger(e.bytes)) return null;
  const kind = e.kind === "image" || e.kind === "line" ? e.kind : "text";
  return { offset: e.offset!, bytes: e.bytes!, kind, ...(kind === "text" && typeof e.head === "string" && e.head ? { head: e.head } : {}) };
}

/** `v` with a mark for everything left out of it, at any depth. The same object when nothing was. */
export function withMarks(v: unknown): unknown {
  if (typeof v !== "object" || v === null) return v;
  const e = elidedOf(v);
  if (e) return markOf(e);
  if (Array.isArray(v)) return v.map(withMarks);
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, withMarks(x)]));
}

/** (A text may have one such character of its own.) */
export const hasMarks = (text: string): boolean => text.includes(FROM) && ONE.test(text);

/** How a text begins: itself, or what is known of the part left out at its start. */
export const headOf = (text: string): string => {
  const m = text.startsWith(FROM) ? ONE.exec(text) : null;
  return m && m.index === 0 ? readMark(m).head ?? "" : text;
};
/** A text without its first `n` characters, left out or not: `n` is counted in `headOf`. */
export function dropHead(text: string, n: number): string {
  const m = text.startsWith(FROM) ? ONE.exec(text) : null;
  if (!m || m.index !== 0) return text.slice(n);
  const e = readMark(m);
  return markOf({ ...e, head: e.head?.slice(n), skip: (e.skip ?? 0) + n }) + text.slice(m[0].length);
}

/** A text in its order: words, and what was left out between them. */
export function piecesOf(text: string): (string | Elided)[] {
  if (!hasMarks(text)) return text ? [text] : [];
  const out: (string | Elided)[] = [];
  let at = 0;
  for (const m of text.matchAll(MARK)) {
    if (m.index > at) out.push(text.slice(at, m.index));
    out.push(readMark(m));
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push(text.slice(at));
  return out;
}

/** For words (a label, a summary): how it begins and `…` in place of what was left out. */
export const withoutMarks = (text: string): string => (hasMarks(text) ? text.replace(MARK, (...m) => `${readMark(m as unknown as RegExpMatchArray).head ?? ""}…`) : text);
/** The first line of it that says something. */
export const firstLineOf = (text: string): string => withoutMarks(text).split("\n").find((l) => l.trim())?.trim() ?? "";

/** The whole text, with what was left out asked for. */
export async function wholeText(text: string, part: (e: Elided) => Promise<string>): Promise<string> {
  if (!hasMarks(text)) return text;
  return (await Promise.all(piecesOf(text).map((x) => (typeof x === "string" ? x : part(x).then((t) => t.slice(x.skip ?? 0)))))).join("");
}

/** How many bytes a text takes as a JSON string, its quotes included: what `bytes` counts. */
const bytesOf = (text: string): number => new TextEncoder().encode(JSON.stringify(text)).length;

/**
 * Whether a text with marks can be `whole`: its words are there in their
 * order, and what was left out is as long as what is missing. (Other writers
 * of JSON escape a little differently.)
 */
export function canBe(text: string, whole: string): boolean {
  if (!hasMarks(text)) return text === whole;
  let left = 0;
  let at = 0;
  for (const x of piecesOf(text)) {
    if (typeof x !== "string") left += x.bytes - (x.skip ?? 0);
    const words = (typeof x === "string" ? x : x.head ?? "").trim();
    const i = whole.indexOf(words, at);
    if (i < 0) return false;
    at = i + words.length;
  }
  const missing = bytesOf(whole) - bytesOf(piecesOf(text).filter((x) => typeof x === "string").join(""));
  return Math.abs(missing - left) <= 64 + left * 0.02;
}

/** The type of a picture by how its base64 begins; null: not a picture. */
export function pictureType(data: string): string | null {
  const known: [string, string][] = [["iVBORw0KGgo", "image/png"], ["/9j/", "image/jpeg"], ["R0lGOD", "image/gif"], ["UklGR", "image/webp"]];
  return known.find(([start]) => data.startsWith(start))?.[1] ?? null;
}
