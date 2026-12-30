import { unknownMethod } from "./ice";
import { mergeEnv } from "./secrets";

/**
 * The `.env` files of the machines as KEY VAULT reads and writes them: the
 * whole file at once, and only over the version the new text was made from.
 * The machine compares the two (`deck.secrets.replace`), so whatever came
 * there in between is a refusal and not lost. No DOM: the calls come from outside.
 */

/** `version` stands for the text and for whether there is a file at all; a deck-server from before `replace` gives none. */
export interface EnvFile { path: string; exists: boolean; text: string; version?: string }

/** Why nothing was written. `changed`: the file is another one by now. `old`: the deck-server there cannot compare, and without that Deck does not write. */
export type Refusal = "changed" | "old";

/** What COPY TO would write, and over which version: what the preview counted, nothing newer. */
export interface CopyPlan { added: number; replaced: number; text: string; version: string }

type Ask = <T>(server: string, method: string, params?: Record<string, unknown>) => Promise<T>;

export function createVault(ask: Ask) {
  const read = (server: string) => ask<EnvFile>(server, "deck.secrets.read");
  const replace = async (server: string, was: string, text: string): Promise<Refusal | null> => {
    try {
      return (await ask<{ replaced: boolean }>(server, "deck.secrets.replace", { text, was })).replaced ? null : "changed";
    } catch (e) {
      if (unknownMethod(String(e))) return "old";
      throw e;
    }
  };
  return {
    read,
    /** `text` in the place of `file`, as it was read. `null`: written. */
    save: async (server: string, file: EnvFile, text: string) => (file.version ? replace(server, file.version, text) : "old"),
    /** What merging `source` into the file on `server` would do. */
    preview: async (server: string, source: string): Promise<CopyPlan | "old"> => {
      const { text, version } = await read(server);
      return version ? { ...mergeEnv(text, source), version } : "old";
    },
    copy: (server: string, plan: CopyPlan) => replace(server, plan.version, plan.text),
  };
}
