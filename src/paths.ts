/** `\\?\C:\…` and `\\?\UNC\server\…`; a node that has already taken `\\?\` off a share's path leaves `UNC/server/…`. */
const LONG = /^[\\/]{2}\?[\\/]/;
const LONG_SHARE = /^(?:[\\/]{2}\?[\\/])?UNC[\\/]+/i;
const DRIVE = /^[a-z]:(?:[\\/]|$)/i;
/** `\\server\share`, also as `//server/share`; with one or three slashes in front it is a path of any other system. */
const SHARE = /^[\\/]{2}[^\\/]+[\\/]+[^\\/]/;

/**
 * The one spelling by which two paths of a machine are told to be the same folder. Whose rules hold is seen from the path
 * itself, never from the computer Deck runs on: Windows' letter case and separators say nothing; anywhere else (macOS too,
 * which does not tell) the case counts and `\` is a character of a name.
 */
export function pathKey(path: string): string {
  const bare = path.replace(LONG_SHARE, "\\\\").replace(LONG, "");
  const share = SHARE.test(bare);
  if (!share && !DRIVE.test(bare)) return bare.replace(/\/+/g, "/").replace(/(.)\/$/, "$1");
  return (share ? "/" : "") + bare.replace(/[\\/]+/g, "/").replace(/\/$/, "").toLowerCase();
}

/** The folders a machine knows, each with whether one of the `checkouts` open there is that folder. */
export function withOpen(folders: readonly { name: string; root: string }[], checkouts: readonly string[]): { name: string; root: string; open: boolean }[] {
  const open = new Set(checkouts.map(pathKey));
  return folders.map(({ name, root }) => ({ name, root, open: open.has(pathKey(root)) }));
}

/** Every long path in a text with its middle left out: where it starts and its last name stay (`/home/…/build.mjs`). Addresses stay whole. */
export const shortPaths = (text: string): string =>
  text.replace(/(^|[\s"'`=(])((?:~|\.{1,2}|[A-Za-z]:)?[\\/])([^\s"'`\\/]+)(?:[\\/][^\s"'`\\/]+){2,}([\\/])([^\s"'`\\/]+)/g,
    (all, before: string, root: string, first: string, sep: string, last: string) => (all.length > 28 ? `${before}${root}${first}${sep}…${sep}${last}` : all));
