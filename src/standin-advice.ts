import type { Advice, Comparison, Compared, Example, Plan, Side, Sum } from "./botAdvice";

/**
 * Advice for bots and its comparisons in the browser stand-in (`?constructs=advice`, #229), one bot for each way it can
 * go: `bot-20` a draft to compare and apply, `bot-21` one that cannot be compared, `bot-22` one that did worse, `bot-23` a
 * draft that is good, `bot-24` too little known, with a harness of its own, `bot-25` a program that somebody has to write.
 * `__deckAdvice(node, bot, change)`: the bot changes while its card is open.
 */
type Bot = Record<string, any>;
type Make = (id: string, name: string, trigger: object, o?: Bot) => Bot;

const side = (o: Partial<Side> = {}): Side => ({ text: "Two questions of last night are answered, one waits for the owner.", skipped: false, double: 0, calls: 6, tokens: 61_000, usd: 0.21, ms: 48_000, ...o });
const line = (key: string, o: Partial<Compared> = {}): Compared => ({ key, verdict: "same", judged: true, missed: false, from: side(), to: side({ calls: 5, tokens: 22_400, usd: 0.08, ms: 39_000 }), ...o });
const summed = (of: Side[]): Sum => of.reduce((s, x) => ({ calls: s.calls + x.calls, tokens: s.tokens + x.tokens, usd: s.usd + x.usd, ms: s.ms + x.ms, double: s.double + x.double, failed: s.failed + (x.error ? 1 : 0) }), { calls: 0, tokens: 0, usd: 0, ms: 0, double: 0, failed: 0 });
const report = (draft: string, version: number, lines: Compared[], o: Partial<Comparison> = {}): Comparison => {
  const n = (v: string) => lines.filter((l) => l.verdict === v).length;
  return { draft, version, state: "done", at_ms: Date.now(), of: lines.length, lines, same: n("same"), better: n("better"), other: n("other"), worse: n("worse"), neither: n("neither"), missed: lines.filter((l) => l.missed).length, unjudged: lines.filter((l) => !l.judged).length,
    from: summed(lines.map((l) => l.from)), to: summed(lines.map((l) => l.to)), may_apply: !n("worse") && !n("neither"), ...o };
};

export function adviceScene(on: boolean, nodes: Record<string, Bot[]>, make: Make) {
  const of = new Map<string, { a: Advice; refused?: string[]; examples: Example[] }>();
  const add = (node: string, b: Bot, a: Partial<Advice>, more: { refused?: string[]; examples?: Example[] } = {}) => {
    nodes[node].push(b);
    of.set(b.id, { examples: [{ event: { key: "acme/app#12", data: { title: "Where is my invoice?" } }, expect: ["invoice"], answers: { docs: { search: "Invoices are under Billing." } } }, { event: { key: "acme/app#14", data: { title: "Thanks!" } }, expect: ["[skip]"], answers: { docs: { search: "" } } }, { event: { key: "acme/app#15", data: { title: "It is slow" } }, answers: { docs: { search: "Status page: all green." } } }], ...more,
      a: { id: `a-${b.id}`, is: "draft", from: { version: b.version, revision: b.revision }, draft: null, changes: [], words: [], basis: [], risks: [], gaps: [], declined: false, comparison: null, ...a } });
  };
  if (on) {
    const hourly = { kind: "interval", every_s: 3600 };
    const whole = (why: string, needs: string[] = []) => ({ mode: { is: "whole", why, needs }, workspace: "/home/me/support", ai_per_day: 48, ai_today: 9, version: 2, last_version: 2 });
    const all = "It works as a whole Claude Code with everything the user has: every Skill, server and tool goes into its context.";
    const harness = { tools: ["Read", "Grep", "Skill"], needs: ["skill/answer"], instructions: ["CLAUDE.md"] };
    const seen = ["42 sessions of version 2 in 11 days came to their end", "used, in so many of them: Read 42, Skill 42, skill/answer 42, mcp/docs 39, Grep 3", "one of its sessions reads about 58200 tokens (the middle of the last 20)"];
    const draft: Partial<Advice> = {
      draft: { contract: 2, name: "Support Reader", work: { agent: { prompt: "/answer", workspace: "/home/me/support", harness } } },
      changes: ["it gets the tools Grep, Read, Skill and no other", "of the user's Skills, agents and servers it gets skill/answer, mcp/docs", "it reads the instructions CLAUDE.md, and not the user's own"],
      risks: ["seen in fewer than one of ten sessions, and kept: Grep", "not seen, and gone in the draft: Agent, Bash, Edit, Glob, WebFetch, Write. That it was not seen does not show that it is never needed"],
      basis: seen,
    };
    add("vps", make("bot-20", "Support Reader", hourly, { about: "Answers what came in overnight", ...whole(all, ["skill/answer", "connector/docs"]) }), draft);
    add("vps", make("bot-21", "Release Notes", hourly, whole(all)), { ...draft, changes: ["it gets the tools Bash, Read, Write and no other"] }, { refused: ["it works with Bash, Write: that could change something outside, and without it the comparison would say nothing"] });
    const lost = line("acme/app#14", { verdict: "worse", missed: true, to: side({ text: "", skipped: true, lacks: ["refund"], calls: 1, tokens: 8_100, usd: 0.02, ms: 6_000 }) });
    add("local", make("bot-22", "Refund Clerk", hourly, whole(all)), { ...draft, comparison: report("a-bot-22", 2, [line("acme/app#12"), lost, line("acme/app#15", { verdict: "other", judged: false, to: side({ text: "Nothing needs an answer; the status page is green.", tokens: 21_000, usd: 0.07 }) })]) });
    add("local", make("bot-23", "Docs Watcher", hourly, whole(all)), { ...draft, comparison: report("a-bot-23", 2, [line("acme/docs#3"), line("acme/docs#5", { verdict: "better", from: side({ error: "it ended without an answer" }) })]) });
    add("local", make("bot-24", "Invoice Reader", hourly, { ...whole("It works as a Claude Code with a harness of its own.", ["skill/invoice"]), mode: { is: "limited", why: "It works as a Claude Code with a harness of its own, and nothing else of the user's.", needs: ["skill/invoice", "mcp/docs"] },
      harness: { asked: { tools: ["Read", "Skill"], needs: ["skill/invoice", "mcp/docs"], instructions: ["CLAUDE.md"] }, got: { claude: "2.1.358" }, own: ["init"], unverified: ["managed settings of the organisation"], changed: ["skill/invoice"] } }),
    { is: "gaps", gaps: ["which tools and Skills it uses: 6 of 20 sessions and 2 of 7 days of version 2 are known"], basis: ["6 sessions of version 2 in 2 days came to their end"] });
    add("local", make("bot-25", "Price Watcher", hourly, { mode: { is: "ask", why: "The model judges what the programs give it: one question, no tools, no files, nothing of the user's harness." } }), { is: "words",
      words: ["A program that looks first (`work.check`) would ask the model only when there is work; now it is asked up to 24 times a day, also when nothing changed. Somebody has to write that program, so this is no draft."], basis: ["58 of its last 60 rounds asked the model and found nothing to do"] });
    (window as any).__deckAdvice = (node: string, id: string, change: (a: Advice, b: Bot) => void) => { const b = nodes[node].find((x) => x.id === id)!; change(of.get(id)!.a, b); b.revision++; };
  }
  const plan = (x: { a: Advice; refused?: string[] }, b: Bot, examples: Example[]): Plan => ({ draft: x.a.id, version: b.version, examples, calls: 2 * examples.length, used: b.ai_today, per_day: b.ai_per_day, keeps: Math.ceil(b.ai_per_day / 5), can: !x.refused, why: x.refused ?? [], unjudged: examples.filter((e) => !e.expect?.length).length, servers: ["docs"], whole: true });
  return {
    /** `undefined`: not its method. */
    call(b: Bot | undefined, m: string, p: Record<string, any>): unknown {
      const x = b && of.get(b.id);
      if (!x || !["advise", "compare", "update", "trial", "use"].includes(m)) return undefined;
      if (m === "advise") { if (p.declined !== undefined) { if (p.draft !== x.a.id) throw new Error("conflict: the advice is another one by now: read it again"); x.a.declined = p.declined; b.revision++; } return structuredClone({ ...x.a, from: { version: b.version, revision: b.revision } }); }
      if (m === "compare") {
        if (p.draft !== x.a.id) throw new Error("conflict: the bot or the advice changed meanwhile: read it again");
        const examples: Example[] = p.examples ?? x.examples;
        if (p.confirm) {
          const lines = examples.map((e, i) => line(String((e.event as Bot)?.key ?? "trial"), e.expect?.length ? {} : { judged: false, verdict: i % 2 ? "other" : "same" }));
          const step = (n: number) => {
            const over = n >= lines.length;
            x.a.comparison = over ? report(x.a.id, b.version, lines) : { ...report(x.a.id, b.version, lines.slice(0, n)), of: lines.length, state: "running", may_apply: false };
            if (over) delete b.comparing; else { b.comparing = n; setTimeout(() => step(n + 1), 2500); }
            b.revision++;
          };
          step(0);
        }
        return structuredClone({ plan: plan(x, b, examples), comparison: x.a.comparison });
      }
      if (m === "update") { if (p.revision !== b.revision) throw new Error("the bot changed meanwhile: read it again"); b.last_version++; b.revision++; return b; }
      b.version = p.version; b.revision++;
      if (m === "trial") Object.assign(x.a, { id: `${x.a.id}+`, is: "gaps", draft: null, changes: [], risks: [], comparison: null, basis: [], gaps: [`which tools and Skills it uses: 0 of 20 sessions and 0 of 7 days of version ${b.version} are known`] });
      return b;
    },
  };
}
