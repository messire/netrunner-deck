/**
 * LOADOUT of the stand-in with much in it (#240). Parts of `?loadout=`, joined with commas: `many`: a full PERSONAL and two dozen
 * repositories; `full`: with it, PERSONAL of 120 files, 85 of them skills with long names that begin alike, and more than 35 tags (#260); `long`: names and descriptions far too long; `secrets`: configuration files with keys in them; `empty`: PERSONAL and a
 * repository without a file; `none`: no area at all; `down`: the second node cannot be read.
 */
type Obj = Record<string, any>;
const HOUR = 3_600_000;
const SKILLS = ["api-review:check an endpoint against the house rules:review", "changelog:write the changes since the last tag:release,docs", "code-tour:walk through a module for a newcomer:docs", "db-migration:plan a migration and its way back:ops,database", "deploy:ship it:ops", "dependency-audit:find packages that are old or not used:security", "error-triage:group the errors of a day by their cause:ops", "figma-to-css:turn a frame into tokens and styles:design", "flaky-tests:find out why a test fails now and then:tests", "git-bisect:find the commit that broke it:tests", "i18n-sweep:find text that is not translated:docs", "load-profile:read a profile and name the three worst:performance", "postmortem:write down what happened, when and why:ops,docs", "pr-summary:say in five lines what a pull request does:review", "query-plan:explain why a query is slow:database,performance", "refactor-step:one safe step at a time:review", "release-check:everything before a tag:release", "schema-diff:compare two schemas:database", "security-pass:look for the usual holes:security", "story-split:cut a task into parts that stand alone:planning", "test-plan:what to check and how:tests", "typescript-strict:turn on a rule and fix what falls:review"];
/** 85 skills: 17 subjects by five verbs, so the names are long and alike, and every subject has two tags of its own. */
const SUBJECTS = ["customer-portal-accessibility:accessibility,ux", "payment-gateway-integration:payments,api", "observability-dashboard:observability,metrics", "typescript-configuration:typescript,build", "kubernetes-deployment:kubernetes,infrastructure", "identity-provider-session:auth,security", "event-bus-subscription:events,messaging", "mobile-client-navigation:mobile,react-native", "database-migration-rollback:database,migrations", "documentation-translation:docs,i18n", "performance-regression:performance,profiling", "design-token-generation:design,tokens", "release-notes-compilation:release,changelog", "incident-postmortem:ops,incidents", "feature-flag-rollout:feature-flags,rollout", "data-pipeline-validation:data,quality", "проверка-договоров-поставщиков:документы,договоры"];
const VERBS = ["analyze:reads what is there, names the three weakest places and says what each of them costs the user, with a link to the line:review", "generate:writes the first version from the house templates and leaves a list of the questions that only a person can answer", "migrate:moves everything to the new form one step at a time, each step with a way back; остановится и спросит, если шаг нельзя отменить:refactoring", "verify:checks the result against the written rules and stops at the first thing that does not hold:tests", "summarize:five lines for the team channel:planning"];
const MANY_SKILLS = VERBS.flatMap((v) => { const [verb, about, tag] = v.split(":"); return SUBJECTS.map((s) => { const [name, tags] = s.split(":"); return `${name}-${verb}:${about}:${tags}${tag ? `,${tag}` : ""}`; }); });
const MANY_RULES = ["commits", "comments", "russian", "branches", "errors-are-told-in-their-place", "errors-are-never-swallowed", "names-of-tests", "no-secrets-in-logs", "one-reason-to-change", "public-contracts", "reviews", "tokens-not-colours"].map((x, i) => `${x}:${["one change, one commit", "say why, not what", "answer in the language of the question"][i % 3]}${i % 4 ? "" : ":review"}`);
const MANY_AGENTS = ["reviewer-of-accessibility", "reviewer-of-contracts", "reviewer-of-migrations", "reviewer-of-security", "tester", "architect", "scribe", "release-manager"].map((x, i) => `${x}:reads a diff against the task and the rules of the house:${i % 2 ? "planning" : "review"}`);
const MANY_COMMANDS = ["commit", "fix-issue", "fix-issue-with-regression-test", "fix-issue-without-a-test", "review", "review-branch-against-stage", "standup", "week-report", "release-candidate", "release-candidate-rollback", "sync-translations", "open-incident"].map((x, i) => `${x}:takes it from the first line to a pull request:${["release", "review", "planning"][i % 3]}`);
const REPOS = ["atlas", "billing-service", "customer-portal", "data-pipeline", "design-tokens", "docs-site", "edge-proxy", "event-bus", "feature-flags", "identity-provider", "infra-modules", "inventory", "mobile-client", "notification-hub", "observability", "payment-gateway", "release-tools", "reporting", "search-index", "status-page", "storefront", "support-desk", "telemetry-agent", "web-console"];
const LONG = "a description that its author never cut short, with every case, every exception and every wish in one sentence — и ещё немного по-русски, чтобы строка точно не поместилась ";

export const loadoutGroups = [
  { id: "gt", name: "Tools", repos: ["atlas", "design-tokens", "infra-modules", "release-tools", "observability"], hidden: false },
  { id: "gs", name: "Services", repos: ["billing-service", "payment-gateway", "identity-provider", "event-bus", "edge-proxy", "notification-hub"], hidden: false },
];

export function loadoutScene(kinds: string[]) {
  const on = (k: string) => kinds.includes(k) || (k === "many" && kinds.includes("full")), now = Date.now();
  const item = (root: string, kind: string, name: string, file: string, i: number, o: Obj = {}) => ({ kind, name, path: `${root}/${file}`, size: 240 + ((i * 977) % 9000), mtime_ms: now - i * 7 * HOUR, local: false, tags: [], ...o });
  const named = (root: string, kind: string, dir: string, list: string[]) => list.map((x, i) => { const [name, description, tags] = x.split(":"); return item(root, kind, name, kind === "skill" ? `${dir}/${name}/SKILL.md` : `${dir}/${name}.md`, i + 1, { description, tags: tags?.split(",") ?? [] }); });
  const personal = () => {
    const root = "C:/Users/me/.claude";
    if (on("empty")) return [];
    const base = [item(root, "claude_md", "CLAUDE.md", "CLAUDE.md", 1), item(root, "settings", "settings.json", "settings.json", 2), item(root, "settings", "settings.local.json", "settings.local.json", 3, { local: true })];
    if (on("long")) return [...base, item(root, "skill", "a-skill-whose-name-says-everything-about-what-it-does-and-then-some", "skills/long/SKILL.md", 4, { description: LONG.repeat(3), tags: ["documentation", "очень-длинная-метка", "release"] }), item(root, "agent", "проверяющий-с-очень-длинным-именем-на-русском-языке", "agents/long.md", 5, { description: LONG })];
    if (on("full")) return [...base, ...named(root, "rule", "rules", MANY_RULES), ...named(root, "skill", "skills", MANY_SKILLS), ...named(root, "agent", "agents", MANY_AGENTS), ...named(root, "command", "commands", MANY_COMMANDS)];
    return [...base, ...named(root, "rule", "rules", ["commits:one change, one commit", "comments:say why, not what", "russian:answer in the language of the question"]), ...named(root, "skill", "skills", SKILLS),
      ...named(root, "agent", "agents", ["reviewer:reads a diff against the task:review", "tester:writes the test that fails first:tests", "architect:draws the parts and their borders:planning", "scribe:keeps the documents true:docs"]),
      ...named(root, "command", "commands", ["commit:commit what is staged:release", "fix-issue:take an issue to a pull request:review", "review:review the branch:review", "standup:what was done since yesterday:planning", "week-report:a week in ten lines:docs"])];
  };
  const repo = (name: string, i: number) => {
    const root = `C:/Workspace/${name}`, empty = on("empty") || i % 7 === 6;
    return { key: name, name, root, personal: false, exists: i % 11 !== 9, items: empty || i % 11 === 9 ? [] : [item(root, "claude_md", "CLAUDE.md", "CLAUDE.md", i + 1), item(root, "settings", "settings.json", ".claude/settings.json", i + 2),
      ...(i % 3 ? [] : [item(root, "mcp", ".mcp.json", ".mcp.json", i + 3)]), ...named(root, "rule", ".claude/rules", ["tests:how this repository is tested:tests", "style:names, order, comments"].slice(0, 1 + (i % 2))),
      ...named(root, "skill", ".claude/skills", ["deploy:ship this service:ops", "seed-data:fill a local database:database"].slice(i % 3 ? 0 : 1)), ...named(root, "command", ".claude/commands", ["review:review with the rules of this repository:review"])] };
  };
  const SECRETS = JSON.stringify({ model: "opus", env: { DEMO_TOKEN: "demo-value-one", REGION: "demo-value-two" }, mcpServers: { tracker: { command: "npx", args: ["tracker", "--api-key", "demo-value-three"], headers: { Authorization: "Bearer demo-value-four" } } } }, null, 2);
  // The same secrets in text (#251): front matter, prose, a code block, a script.
  const TEXT = "---\nname: deploy\ndescription: ship it\nhooks:\n  env:\n    REGION: demo-value-five\n---\n# Deploy\n\nRun the release pipeline with `API_TOKEN=demo-value-six ./release.sh`.\n\n- Password: demo-value-seven\n- see [the board](https://me:demo-value-eight@example.com/b?token=demo-value-nine)\n\n```toml\nmodel = \"m\"\n[mcp_servers.tracker.env]\nREGION = \"demo-value-ten\"\n```\n";
  const SCRIPT = (n: string) => `#!/bin/sh\nset -eu\nexport API_TOKEN=demo-value-${n}\ncurl -H "Authorization: Bearer demo-value-${n}" https://example.com/release\n`;
  /** `full`: a file says of itself what the list says of it. */
  const told = (path: string) => { const x = personal().find((i) => i.path === path) as Obj | undefined; return x?.description ? `---\nname: ${x.name}\ndescription: ${x.description}\ntags: [${x.tags.join(", ")}]\n---\n# ${x.name}\n\n${LONG}\n\n## Steps\n\n1. Read what is there.\n2. Name what is missing.\n3. Stop and ask where a person decides.\n\n\`\`\`sh\nnpm run check -- --only changed\n\`\`\`\n\n${LONG}\n` : null; };
  return {
    /** What SYNC compares of an object: two sides that differ in a secret alone. */
    parts: (server: string) => (on("secrets") ? { files: { "SKILL.md": btoa(TEXT), "release.sh": btoa(SCRIPT(/try/.test(server) ? "here" : "there")) } } : null),
    scan: (server: string) => {
      if (on("down") && /try/.test(server)) throw new Error("the node did not answer in 20 seconds: connect ETIMEDOUT");
      if (on("none")) return [];
      return [{ key: "personal", name: "Personal", root: "C:/Users/me/.claude", personal: true, exists: true, items: on("secrets") ? personal().map((x) => (x.name === "deploy" ? { ...x, description: "ship it with API_TOKEN=demo-value-zero" } : x)) : personal() }, ...(on("many") ? REPOS : REPOS.slice(0, 1)).map(repo)];
    },
    read: (path: string) => (/\.json$/.test(path) ? SECRETS : on("secrets") ? TEXT : on("full") ? told(path) : null),
  };
}
