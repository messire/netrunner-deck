// What an agent runs to write in Slack as the bot, while this plugin is on.
import { args, channels, say, slack, stdin, switchedOn } from "../slack-common/slack.mjs";

try {
  const a = args(process.argv.slice(2), ["channel", "thread", "react", "ts", "rules", "to", "why"], ["file"], ["verbatim"]);
  if (!a.channel || a._.length) throw new Error("usage: send.mjs --channel ID [--thread TS] [--file PATH]... with the text on standard input, or --channel ID --react NAME --ts TS");
  // An agent may remember this command from before the switch was turned.
  if (!(await switchedOn("deck.slack-send"))) {
    throw new Error("nothing was sent: writing as the bot is switched off now; use your own Slack tools, which write from the user's account");
  }
  const only = await channels();
  if (only && !only.includes(a.channel)) {
    throw new Error(`nothing was sent: the user lets the bot write in ${only.join(", ") || "no channel"} only; elsewhere use your own Slack tools, which write from the user's account`);
  }
  if (a.react) {
    if (!a.ts) throw new Error("--react needs --ts, the message's");
    await slack("reactions.add", { channel: a.channel, timestamp: a.ts, name: a.react.replaceAll(":", "") });
    console.log("done, as the bot");
  } else {
    if (a.why && !["delegated", "automatic"].includes(a.why)) throw new Error("--why is delegated or automatic");
    if (a.to && !/^[UW]\w+$/.test(a.to)) throw new Error("--to is a person's Slack id (U...)");
    const text = await stdin();
    if (!text && !a.file) throw new Error("nothing to send: the text goes on standard input");
    const { ts, note } = await say({ channel: a.channel, thread: a.thread, text, files: a.file, rules: a.rules, verbatim: a.verbatim, to: a.to,
      ...(a.why && { automatic: a.why === "automatic", delegated: a.why === "delegated" }) });
    console.log(`sent as the bot${ts ? ` (ts ${ts})` : ""}${note ? `; ${note}` : ""}`);
  }
} catch (e) {
  console.error(e.message);
  process.exitCode = 1;
}
