import { entities, empty, verbs } from "./terms";

const { run, node, link, archive } = entities;

/** Deck's own native-side errors, as they are written there, and how they are shown. */
const KNOWN: [RegExp, string][] = [
  [/\bno server is connected\b/, empty.activeLinks],
  [/\bserver (\S+) is not connected\b/, `no ${link.word} to ${node.word} $1`],
  [/\bunknown server (\S+)/, `unknown ${node.word} $1`],
  [/\bsession (\S+) is not in the archive any more\b/, `${run.word} $1 is not in the ${archive.words} any more`],
  [/\bthe headless agent did not start\b/, `the ${run.word} did not start`],
  [/\bthe agent did not show its prompt within\b/, `the ${run.word} did not show its prompt within`],
  [/\bonly a server on this machine can be stopped\b/, `only a ${node.word} on this machine can be ${verbs.terminate.toLowerCase()}d`],
  [/\bno server is checked\b/, `no ${node.word} is checked`],
];

/**
 * Pure. An error from Deck's native side in the lexicon's words. The native
 * text stays the contract; anything not listed (git, ssh, a server's own
 * diagnostics) is shown exactly as it came.
 */
export const nativeError = (message: string): string => KNOWN.reduce((m, [from, to]) => m.replace(from, to), message);
