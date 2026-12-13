import type { AgentStatus } from "../api";
import { actions, empty, entities, flavor, linkStates, messages, protectedTerms, searchAliases, sections, states, verbs, type EntityKey } from "./terms";

export type { EntityKey, VerbKey } from "./terms";

export const lexicon = { entities, sections, verbs, actions, states, linkStates, messages, empty, flavor, searchAliases, protectedTerms } as const;

/** Pure. `3 runs`, `1 identity`: a counted entity inside a sentence. */
export const count = (n: number, key: EntityKey) => `${n} ${n === 1 ? entities[key].word : entities[key].words}`;

/** Pure. The entity's word for that many, without the number. */
export const noun = (n: number, key: EntityKey) => (n === 1 ? entities[key].word : entities[key].words);

/** Pure. `3 branches`: a counted word that is not an entity. */
export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

const RUN_STATES: Record<AgentStatus, string> = {
  working: states.executing, blocked: states.inputRequired, idle: states.standby, done: states.complete, unknown: states.unknown,
};
/** Pure. How a run's reported status is shown. A status Deck does not know keeps its own name. */
export const runState = (status: string): string => RUN_STATES[status as AgentStatus] ?? status.toUpperCase();

const DAEMON_STATES: Record<string, string> = {
  running: states.executing, done: states.complete, failed: states.failed, stopped: states.terminated,
};
/** Pure. How a daemon's state is shown. */
export const daemonState = (state: string): string => DAEMON_STATES[state] ?? state.toUpperCase();
