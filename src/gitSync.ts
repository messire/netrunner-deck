import type { GitSync } from "./api";
import { pathKey } from "./paths";

/** Behind / ahead of the open checkouts: server → path (`pathKey`) → counts. The same path on two machines is two checkouts. */
export type SyncTable = ReadonlyMap<string, ReadonlyMap<string, GitSync>>;

/** After one round: an answer takes the place of all its server had, a server that failed (`null`) keeps what it had, one that was not asked is gone. */
export const syncAfter = (was: SyncTable, answers: ReadonlyMap<string, Record<string, GitSync> | null>): SyncTable =>
  new Map([...answers].flatMap(([server, now]) => {
    const part = now ? new Map(Object.entries(now).map(([path, s]) => [pathKey(path), s])) : was.get(server);
    return part ? [[server, part] as const] : [];
  }));

export const syncAt = (table: SyncTable | undefined, server: string, path: string): GitSync | undefined => table?.get(server)?.get(pathKey(path));
