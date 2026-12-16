import { activeLexicon, cached, lexiconFor } from "./index";
import type { Terms } from "./terms";

/** Deck's own native-side errors, as they are written there, and how a set shows them. */
const rules = (t: Terms): [RegExp, string][] => {
  const { entities, empty, sections, states } = t;
  const { run, node, link } = entities;
  return [
    [/\bno server is connected\b/, empty.activeLinks],
    [/\bserver (\S+) is not connected\b/, `no ${link.word} to ${node.word} $1`],
    [/\bunknown server (\S+)/, `unknown ${node.word} $1`],
    [/\bsession (\S+) is not in the archive any more\b/, `${run.word} $1 is not in the ${sections.archives.toLowerCase()} any more`],
    [/\bthe headless agent did not start\b/, `the ${run.word} did not start`],
    [/\bthe agent did not show its prompt within\b/, `the ${run.word} did not show its prompt within`],
    [/\bonly a server on this machine can be stopped\b/, `only a ${node.word} on this machine can be ${states.terminated.toLowerCase()}`],
    [/\bno server is checked\b/, `no ${node.word} is checked`],
  ];
};

/** Pure. One set's native-error formatter. */
export const nativeErrorFor = cached((id) => {
  const known = rules(lexiconFor(id));
  return (message: string): string => known.reduce((m, [from, to]) => m.replace(from, to), message);
});

/**
 * An error from Deck's native side in the active set's words. The native
 * text stays the contract; anything not listed (git, ssh, a server's own
 * diagnostics) is shown exactly as it came.
 */
export const nativeError = (message: string): string => nativeErrorFor(activeLexicon())(message);
