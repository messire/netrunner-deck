/**
 * Files attached in a headless chat (any kind, not only images).
 *
 * The file goes up to the pane's server in chunks over `deck.agent.attach`,
 * the same connection every other agent call uses (local or remote). The
 * server saves it on its machine, where `claude` runs, and returns the path;
 * the message names that path in a trailer Claude reads and the chat shows
 * as file chips (see `splitAttachments`).
 */
import { wording } from "./lexicon/copy";


/** Raw bytes per `deck.agent.attach` call (base64 makes it ~1.4 MB on the wire). */
export const CHUNK = 1024 * 1024;
/** Same limit as the server's (`deck_agent::attach::MAX_FILE_BYTES`). */
export const MAX_FILE = 200 * 1024 * 1024;

const HEAD = "[Attached files]";

/** The message Claude gets: the user's text, then the saved paths. */
export function withAttachments(text: string, paths: string[]): string {
  if (!paths.length) return text;
  const list = paths.map((p) => `- ${p}`).join("\n");
  return `${text ? `${text}\n\n` : ""}${HEAD}\n${list}`;
}

/** A sent message back into the text the user wrote and the attached paths. */
export function splitAttachments(text: string): { text: string; files: string[] } {
  const at = text.lastIndexOf(HEAD);
  if (at < 0 || (at > 0 && text[at - 1] !== "\n")) return { text, files: [] };
  const lines = text.slice(at + HEAD.length).replace(/^\r?\n/, "").replace(/\s+$/, "").split(/\r?\n/);
  if (!lines.length || !lines.every((l) => l.startsWith("- ") && l.length > 2)) return { text, files: [] };
  return { text: text.slice(0, at).replace(/\s+$/, ""), files: lines.map((l) => l.slice(2)) };
}

/** The file name at the end of a path (either separator). */
export const baseName = (path: string) => path.split(/[\\/]/).pop() || path;

export const sizeLabel = (n: number) =>
  n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;

function toBase64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export const newUploadId = () =>
  `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;

/**
 * Sends `file` in chunks through `call` (`deck.agent.attach` on the pane's
 * server) and returns the path it was saved at. `progress` gets the bytes
 * sent so far; `cancelled` stops between chunks.
 */
export async function uploadFile(
  file: Blob & { name: string },
  call: (params: Record<string, unknown>) => Promise<unknown>,
  progress: (sent: number) => void = () => {},
  cancelled: () => boolean = () => false,
): Promise<string> {
  if (file.size > MAX_FILE) throw new Error(`${file.name} is larger than ${MAX_FILE / 1024 / 1024} MB`);
  const upload = newUploadId();
  let path = "";
  let offset = 0;
  do {
    if (cancelled()) throw new Error("cancelled");
    const part = new Uint8Array(await file.slice(offset, offset + CHUNK).arrayBuffer());
    const res = (await call({ upload, name: file.name, offset, data: toBase64(part) })) as { path?: unknown };
    if (typeof res?.path !== "string") throw new Error(wording.errors.noSavedPath);
    path = res.path;
    offset += part.length;
    progress(offset);
  } while (offset < file.size);
  return path;
}
