// CYBERWARE › PREVIEW: what the bot would make of a message. The same path a
// message takes on its way out, without Slack at its end.
import { GROUP, ask, contextOf, memoryOf, server, stdin } from "./slack.mjs";
import { settingsOf } from "./context.mjs";
import { markdown, restyle } from "./persona.mjs";

const { text, message, scene } = JSON.parse(await stdin());

/** What CYBERWARE offers to try: a direct chat or a channel, and what is known of the message. */
const SCENES = {
  owner: { channel: "D0", isOwnerRecipient: true },
  colleague: { channel: "D0", isOwnerRecipient: false },
  first: { channel: "C0", thread: "0", first: true, isOwnerRecipient: false },
  reply: { channel: "C0", thread: "0", first: false, isOwnerRecipient: false },
  automatic: { channel: "C0", automatic: true, delegated: false, isOwnerRecipient: null },
  delegated: { channel: "D0", automatic: false, delegated: true, isOwnerRecipient: false },
};
const { isOwnerRecipient, ...facts } = SCENES[scene] ?? SCENES.owner;
const persona = await server("deck.persona.get", { group: GROUP });
const { owner, names } = settingsOf(persona.config_dirs ?? []);
// Real names where they are known: a persona shows here what it will have.
const to = isOwnerRecipient === null ? null : isOwnerRecipient ? owner : Object.keys(names).find((id) => id !== owner) ?? null;
const context = { ...await contextOf(persona, memoryOf(persona), { ...facts, to }), isOwnerRecipient };
// Slower than a message may be: the user then sees how it would sound, and
// that it takes too long.
const PATIENT_MS = 20_000;
const from = Date.now();
const done = await restyle(markdown(message), text, (q) => ask(q, PATIENT_MS), { context });
console.log(JSON.stringify({ ...done, context, ms: Date.now() - from }));
