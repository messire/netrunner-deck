// The circumstances of one message of the bot, as facts for its persona:
// who it goes to and where, never what to make of that (ADR 0015). People are
// told apart by their Slack ids; the model gets names only. What is not known
// for certain is null.
import { mkdirSync, readFileSync, readdirSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const DAY_MS = 86_400_000;
/** How long it is remembered in which threads the bot has written. */
const KEEP_MS = 90 * DAY_MS;
/** A name is worth no more than this of the message's time. */
const NAME_WITHIN_MS = 1500;

const json = (path) => { try { return JSON.parse(readFileSync(path, "utf8")); } catch { return null; } };
const file = (dir, name) => join(dir, String(name).replace(/[^\w.-]/g, "_"));

/**
 * Who the bot belongs to and what people are called, from the `config.json`
 * of its plugins: `owner` (an id; else the only one whose tasks are taken)
 * and `names` ({id: name}).
 */
export function settingsOf(configDirs) {
  const all = configDirs.map((dir) => json(join(dir, "config.json"))).filter((c) => c && typeof c === "object");
  const allow = all.find((c) => Array.isArray(c.allow))?.allow ?? [];
  return {
    owner: all.find((c) => typeof c.owner === "string")?.owner ?? (allow.length === 1 ? allow[0] : null),
    names: Object.assign({}, ...all.map((c) => c.names)),
  };
}

/** What the bot remembers of where it wrote. Every program of the bot on this machine shares it. */
export class Memory {
  constructor(dir) {
    this.dir = dir;
    this.threads = join(dir, "threads");
    this.people = join(dir, "people");
    for (const d of [this.threads, this.people]) mkdirSync(d, { recursive: true });
    try { writeFileSync(join(dir, "since"), String(Date.now()), { flag: "wx" }); } catch { /* it remembers already */ }
  }

  /**
   * The bot is about to write in this thread. `first`: whether it is its
   * first message there, true for one of several at the same moment, null for
   * a thread from before the bot remembers. `undo` takes the mark back when
   * nothing was sent.
   */
  enter(channel, thread) {
    const path = file(this.threads, `${channel}-${thread}`);
    try { writeFileSync(path, "", { flag: "wx" }); } catch { return { first: false, undo() {} }; }
    this.forget();
    const began = Number(thread) * 1000;
    const known = began >= (json(join(this.dir, "since")) ?? Infinity) && began > Date.now() - KEEP_MS;
    return { first: known ? true : null, undo() { try { unlinkSync(path); } catch { /* gone already */ } } };
  }

  forget() {
    for (const name of readdirSync(this.threads)) {
      const path = join(this.threads, name);
      try { if (Date.now() - statSync(path).mtimeMs > KEEP_MS) unlinkSync(path); } catch { /* another one did */ }
    }
  }

  /** Whose direct chat with the bot this is: Slack tells it only when one writes there. */
  meet(channel, user) {
    if (!/^D/.test(channel) || !user) return;
    writeFileSync(file(this.people, channel), user);
    writeFileSync(file(this.people, `${user}.chat`), channel);
  }
  /** The chat's own id where a person's stands in for it. */
  room(channel) { try { return readFileSync(file(this.people, `${channel}.chat`), "utf8") || channel; } catch { return channel; } }
  behind(channel) { try { return readFileSync(file(this.people, channel), "utf8") || null; } catch { return null; } }

  /**
   * What a person is called: as the settings say, else as Slack does, which
   * answers only a bot with the `users:read` scope. Either answer holds a day.
   */
  async name(user, names, slack) {
    if (!user) return null;
    if (names[user]) return clean(names[user]);
    const path = file(this.people, user);
    const kept = json(path);
    if (kept && Date.now() - kept.at < DAY_MS) return kept.name;
    let timer;
    const late = new Promise((r) => { timer = setTimeout(r, NAME_WITHIN_MS, undefined); });
    const asked = slack("users.info", { user }).then(
      ({ user: u }) => clean(u?.profile?.display_name || u?.profile?.real_name || u?.real_name),
      (e) => (e.code ? null : undefined),
    );
    const name = await Promise.race([asked, late]);
    clearTimeout(timer);
    if (name === undefined) return null;
    writeFileSync(path, JSON.stringify({ name, at: Date.now() }));
    return name;
  }
}

/** A name is written by its owner: one short line of it. */
const clean = (name) => (typeof name === "string" && name.replace(/[\s\p{C}⟦⟧<>]+/gu, " ").trim().slice(0, 80)) || null;

/**
 * The facts the persona gets. `to` is the id of the person addressed;
 * `automatic`: nobody asked for this message; `delegated`: the owner did.
 */
export function circumstances({ owner, to, ownerName, toName, channel, thread, first, automatic, delegated }) {
  return {
    ownerDisplayName: ownerName ?? null,
    recipientDisplayName: toName ?? null,
    isOwnerRecipient: owner && to ? owner === to : null,
    isDirectMessage: /^[DUW]/.test(channel),
    isFirstBotMessageInThread: thread ? first ?? null : null,
    isAutomatedMessage: automatic ?? null,
    isDelegatedMessage: delegated ?? null,
    isTopLevelMessage: !thread,
  };
}
