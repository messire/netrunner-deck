// CYBERWARE › PREVIEW: what the bot would make of a message. The same path a
// message takes on its way out, without Slack at its end.
import { ask, stdin } from "./slack.mjs";
import { restyle } from "./persona.mjs";

const { text, message } = JSON.parse(await stdin());
// Slower than a message may be: the user then sees how it would sound, and
// that it takes too long.
const PATIENT_MS = 20_000;
const from = Date.now();
const done = await restyle(message, text, (q) => ask(q, PATIENT_MS));
console.log(JSON.stringify({ ...done, ms: Date.now() - from }));
