// The pure part of the bridge: which Slack events are tasks, what MAIN is
// told, and when the thread has to hear something.

/** How long everyone must be at rest before a missing answer is spoken of. */
export const QUIET_MS = 90_000;
/** A question must stand this long: MAIN may answer it itself. */
export const BLOCKED_MS = 60_000;

/** The task in a Slack event, or null. Only what a listed person wrote to the bot. */
export function taskOf(event, allow, bot) {
  const direct = event?.type === "message" && event.channel_type === "im";
  if (event?.type !== "app_mention" && !direct) return null;
  // Edits, deletions, joins and other bots are not tasks.
  if (event.bot_id || (event.subtype && event.subtype !== "file_share")) return null;
  if (!allow.includes(event.user)) return null;
  const text = plain((event.text ?? "").replaceAll(`<@${bot}>`, "")).trim();
  const files = (event.files ?? []).map((f) => f.permalink ?? f.name).filter(Boolean);
  if (!text && !files.length) return null;
  return {
    id: `${event.channel}-${event.ts}`,
    channel: event.channel,
    ts: event.ts,
    thread: event.thread_ts ?? event.ts,
    inThread: Boolean(event.thread_ts),
    user: event.user,
    text,
    files,
  };
}

/** Slack's own marks out of a text. */
export function plain(text) {
  return text
    .replace(/<(https?:[^|>]+)\|([^>]+)>/g, (_, url, label) => (label === url || url.endsWith(label) ? url : `${label} (${url})`))
    .replace(/<((?:https?|mailto):[^|>]+)(?:\|[^>]*)?>/g, "$1")
    .replace(/<#(\w+)\|([^>]*)>/g, (_, id, name) => (name ? `#${name} (${id})` : id))
    .replaceAll("&lt;", "<").replaceAll("&gt;", ">").replaceAll("&amp;", "&");
}

/** Told only while the bot has a persona: who writes stays plain, and can keep a text from it. */
const STYLED = "Write it plainly: the bot's tone is added on the way to Slack. --verbatim sends the text as it is, "
  + "[[verbatim]]...[[/verbatim]] keeps a part of it, --rules TEXT passes on what the user asked of the wording.";

/** What MAIN gets: the user's words first, then how the answer gets back. */
export function message(task, replyCommand, styled = false) {
  const lines = [task.text];
  if (task.files.length) lines.push("", `Files in Slack: ${task.files.join(" ")}`);
  lines.push("", `[from Slack: channel ${task.channel}, thread ${task.thread}${task.inThread ? "; what was said before in that thread belongs to it, read it there" : ""}]`,
    "The user waits for the answer in that Slack thread, not here. Whoever does this task sends it there as the last step, "
      + "and a question to the user too: short Markdown on standard input, --file PATH adds a file:",
    replyCommand,
    ...(styled ? [STYLED] : []),
    "Hand these lines on to the worker word for word.");
  return lines.join("\n");
}

/** The MAIN a task goes to: the configured one, else the one last active. */
export function pickMain(agents, wanted) {
  const mains = agents.filter((a) => a.main && a.connected);
  if (wanted) return mains.find((a) => a.pane_id === wanted) ?? null;
  return mains.sort((a, b) => (b.last_activity_ms ?? 0) - (a.last_activity_ms ?? 0))[0] ?? null;
}

/** MAIN and every session below it. */
export function chain(agents, main) {
  const ids = new Set([main]);
  for (let grew = true; grew;) {
    grew = false;
    for (const a of agents) if (!ids.has(a.pane_id) && ids.has(a.started_by)) { ids.add(a.pane_id); grew = true; }
  }
  return agents.filter((a) => ids.has(a.pane_id));
}

/**
 * What the thread has to be told now: "asks" (somebody waits for the user in
 * Deck), "silent" (all came to rest and nobody answered) or null. `seen`
 * keeps since when, between looks.
 */
export function due(task, agents, now, seen) {
  const all = chain(agents, task.given.main);
  const blocked = all.some((a) => a.status === "blocked");
  const rest = all.every((a) => a.status === "idle" && !a.helpers);
  seen.blocked = blocked ? seen.blocked ?? now : null;
  seen.rest = rest ? seen.rest ?? now : null;
  if (blocked && !task.asked && now - seen.blocked >= BLOCKED_MS) return "asks";
  if (rest && now - seen.rest >= QUIET_MS) return "silent";
  return null;
}

/** After a refusal that may pass, a phrase is tried again this much later; over an hour in all. */
export const RETRIES_MS = [30_000, 120_000, 600_000, 3_600_000];

/**
 * What an attempt to say a phrase leaves behind when it fails with `e`: tried
 * again only if Slack certainly did not take it.
 */
export function failed(e, attempt, now) {
  const reason = [e.message, e.cause?.code].filter(Boolean).join(": ");
  if (e.outcome === "unknown") return { mark: "-unknown", reason, sent: e.sent };
  const wait = e.outcome === "temporary" && RETRIES_MS[attempt - 1];
  if (!wait) return { mark: "-failed", reason };
  return { mark: "-retry", reason, attempt, next: now + Math.max(wait, (e.retryAfter ?? 0) * 1000) };
}

export const WORDS = {
  en: {
    noMain: "No MAIN is open in Deck. The task is kept and starts when one is.",
    asks: "An agent waits for your answer in Deck.",
    silent: "The agents are done but left no answer here. The result is in Deck, in MAIN.",
  },
  ru: {
    noMain: "В Deck сейчас нет открытого MAIN. Поручение сохранено и начнётся, когда он появится.",
    asks: "Агент ждёт вашего ответа в Deck.",
    silent: "Агенты закончили, но ответа здесь не оставили. Результат в Deck, в чате MAIN.",
  },
};
