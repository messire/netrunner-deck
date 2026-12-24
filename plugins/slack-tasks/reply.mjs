// What the agent that did a task from Slack runs to answer in its thread.
// Always the bot: it is the one that was asked.
import { args, say, stdin } from "../slack-common/slack.mjs";
import { Tasks, read } from "./store.mjs";

try {
  const a = args(process.argv.slice(2), ["rules"], ["file"], ["verbatim"]);
  if (a._.length !== 1) throw new Error("usage: reply.mjs TASK.json [--file PATH]... with the answer on standard input");
  const task = read(a._[0]);
  const text = await stdin();
  if (!text && !a.file) throw new Error("nothing to send: the answer goes on standard input");
  const { note } = await say({ channel: task.channel, thread: task.thread, text, files: a.file, rules: a.rules, verbatim: a.verbatim,
    to: task.user, automatic: false, delegated: "by-recipient" });
  Tasks.answered(a._[0]);
  console.log(`answered in Slack${note ? `; ${note}` : ""}`);
} catch (e) {
  console.error(e.message);
  process.exitCode = 1;
}
