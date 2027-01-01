import { describe, expect, it } from "vitest";
import { hideInFile, hideInLine, hideSecrets } from "./harness-mask";

describe("hideSecrets (#240)", () => {
  it("values of env, headers and secret names; the rest as it is", () => {
    const shown = hideSecrets(JSON.stringify({ model: "m", env: { A: "one", N: 7, E: "" }, apiKeyHelper: "two", mcpServers: { x: { command: "npx", args: ["x", "--token", "three", "--api-key=four", "https://me:five@example.com/?key=six&a=b"], headers: { X: "seven" } } } }));
    expect(shown).not.toMatch(/one|two|three|four|five|six|seven|7/);
    expect(JSON.parse(shown)).toMatchObject({ model: "m", env: { E: "" }, mcpServers: { x: { command: "npx" } } });
    expect(shown).toContain("a=b");
  });
  it("a file without secrets keeps its text; one that is no JSON is searched too", () => {
    const plain = '{ "model":  "m",\n  "permissions": { "allow": ["Bash(ls)"] } }';
    expect(hideSecrets(plain)).toBe(plain);
    const broken = '{ // note\n "env": { "SOME_VAR": "one", "x": "two" }, "token": "thr\\"ee" , "password": "four';
    expect(hideSecrets(broken)).not.toMatch(/one|thr|four/);
  });
  const SAFE: [string, string][] = [
    ["a header argument", "Authorization: Bearer hush-1"], ["a header flag", "--header=Authorization: Bearer hush-1"], ["a quoted one", `--header="X-Api-Key: hush-1 hush-2"`],
    ["a variable of docker", "-e NAME_TOKEN=hush-1"], ["in a flag", "--env=NAME_TOKEN=hush-1"], ["a permission", "Bash(API_TOKEN=hush-1 curl https://example.com)"],
    ["a header in a command", `curl -H "Authorization: Basic hush-1=="  -H 'Cookie: a="hush-2"; b=hush-3' https://example.com`], ["a nested shell", `bash -c "curl -H \"PRIVATE-TOKEN: hush-1\" x"`],
    ["a flag", "run --verbose --token hush-1 --fast"], ["a flag, quoted", `run --pat "hush-1 hush-2"`], ["a login", "curl -u me:hush-1 https://example.com"],
    ["a key", "DEPLOY_KEY=hush-1 run"], ["a flag with =", "run --api-key=hush-1"], ["a quoted value", `PASSWORD='hush-1 hush-2' run`], ["a password in a URL", "git clone https://me:hush-1@example.com/a.git"],
    ["a key in a URL", "https://example.com/?a=b&api_key=hush-1"], ["a bearer alone", "send Bearer hush-1"],
  ];
  const LISTS = [["--header", "Authorization: Bearer hush-1"], ["run", "-e", "NAME_TOKEN=hush-1"], ["--pat", "hush-1"], ["-y", "--client-secret", "hush-1"], ["-u", "me:hush-1"]];
  const around = (v: unknown) => JSON.stringify({ hooks: { Stop: [{ hooks: [{ type: "command", command: v, timeout: 5 }] }] }, permissions: { allow: [v, "Bash(ls)"] } }, null, 1);
  it.each(SAFE)("hides the secret inside a string: %s", (_, text) => {
    for (const shown of [hideSecrets(around(text)), hideSecrets(`// a note\n${around(text)}`), hideSecrets(around(text).slice(0, -12)), hideSecrets(`{ // ${text}\n}`)]) expect(shown).not.toContain("hush");
    expect(hideSecrets(`// a note\n${around(text)}`)).toContain("Bash(ls)");
  });
  it.each(LISTS.map((l) => [l]))("hides the argument after its flag: %s", (args) => {
    const json = JSON.stringify({ mcpServers: { x: { command: "npx", args } } });
    for (const shown of [hideSecrets(json), hideSecrets(`/* a note */ ${json}`), hideSecrets(json.slice(0, -3))]) { expect(shown).not.toContain("hush"); expect(shown).toContain(args[0]); }
  });
  it("with comments: whole env and headers, lower-case names too; names and the rest stay", () => {
    const shown = hideSecrets('{ // a note\n "env": { "region": "hush-1", N: 77, /* "old": "hush-2" */ "B": ["hush-3"] },\n "headers": { "x": "hush-4" }, "model": "m", "url": "https://me:hush-5@example.com",\n "deployKey": "hush-6", "on": true, }');
    expect(shown).not.toMatch(/hush|77/);
    for (const t of ["// a note", '"region"', '"B"', '"model": "m"', '"on": true', "example.com"]) expect(shown).toContain(t);
  });
  it("what only looks like a flag, an assignment or a header stays as it is", () => {
    for (const plain of ["Bash(git commit:*)", "NODE_ENV=test npm run build --workspace web", "mcp__tracker__get", "WebFetch(domain:example.com)", "echo 'done: 3 files' && ls -la"]) expect(hideSecrets(around(plain))).toBe(around(plain));
  });
});

// Invented values only: every secret is called "hush", so one look for it finds any part that is left.
describe("hideInFile (#251)", () => {
  const PEM = "-----BEGIN PRIVATE KEY-----\nhushAAAA\nhushBBBB\n-----END PRIVATE KEY-----";
  const YAML = ["token: hush-1", "client_secret: 'hush 1 # 2'", "password: hush and more", "db:\n  password: \"hush\" # note", "- api_key: hush", "env:\n  REGION: hush-1\n  LIST:\n    - hush-2\n  TEXT: |\n    hush-3\n    hush-4", "env:\n- NAME=hush", "headers: { X: hush-1, \"Y\": \"hush-2\" }",
    "env: {\n  A: hush-1,\n  B: \"hush-2\"\n}", "private_key: |\n  hush-1\n\n  hush-2", "credentials:\n  user: hush", "args:\n  - --token\n  - hush", "args: [\"--token\", \"hush\"]", "command: run --pat hush", "url: https://me:hush@example.com/x", "# token: hush", "x: { token: hush }", "env.A: hush", "x: token: hush"];
  const TOML = ["token = \"hush\"", "[mcp_servers.x.env]\nA = \"hush-1\"\n\"B\" = 'hush-2'\nC = 77\n# D = \"hush-3\"", "env = { A = \"hush-1\", \"B\" = \"hush-2\" }", "[mcp_servers.x]\nargs = [\"run\", \"--api-key\", \"hush\"]", "http_headers = { \"X\" = \"hush\" }", "args = [\n  \"--token\",\n  \"hush\",\n]", "secret = \"\"\"\nhush-1\nhush-2\n\"\"\"", "mcp.env.A = \"hush\""];
  const SHELL = ["export API_TOKEN=hush", "API_TOKEN='hush 1' run", "curl -H \"Authorization: Bearer hush\" x", "curl -H 'X-Api-Key: hush' x", "curl -u me:hush https://example.com", "run --token \\\n  hush", "git push https://me:hush@example.com/a.git", "run --password=\"hush 1\"", "echo \"PASSWORD=hush\"", "# TOKEN=hush"];
  const CODE = ["const token = \"hush\";", "os.environ[\"API_KEY\"] = 'hush'", "token: str = \"hush\"", "h.set(\"Authorization\", \"hush\")", "{ apiKey: \"hush\" }", "headers: { X: \"hush\" }", "fetch(`https://example.com/?api_key=hush`)"];
  const ALL = [PEM, "sk-hushhushhushhush", "see https://example.com/?access_token=hush&a=b", "Authorization: Basic hushhush=="];
  const PROSE = ["Token: hush-1", "**Password:** hush", "- api_key: `hush 1`.", "run `API_TOKEN=hush cmd` first", "run `cmd --token hush`", "[x](https://example.com/?token=hush) and on", "a header `Authorization: Bearer hush`"];
  const fence = (lang: string, body: string) => `# T\n\n\`\`\`${lang}\n${body}\n\`\`\`\n\nsafe text\n`;
  const cases: [string, string][] = [
    ...[...YAML, ...ALL].flatMap((t): [string, string][] => [["a.yaml", t], ["a.yml", t], ["SKILL.md", `---\nname: safe\n${t}\n---\n# T`], ["CLAUDE.md", fence("yaml", t)], ["CLAUDE.md", fence("", t)]]),
    ...[...TOML, ...ALL].flatMap((t): [string, string][] => [["config.toml", t], ["CLAUDE.md", fence("toml", t)]]),
    ...[...SHELL, ...ALL].flatMap((t): [string, string][] => [["run.sh", t], ["hook", `#!/bin/sh\n${t}`], ["CLAUDE.md", fence("bash", t)], ["CLAUDE.md", fence("", t)], ["CLAUDE.md", `1. do\n   ${fence("sh", t)}`]]),
    ...[...CODE, ...ALL].flatMap((t): [string, string][] => [["a.py", t], ["a.ts", t], ["CLAUDE.md", fence("ts", t)]]),
    ...[...PROSE, ...ALL].map((t): [string, string] => ["CLAUDE.md", `# T\n\n${t}\n`]),
    ...["A=hush 1", "export B='hush'", "# C=hush", "D: hush"].flatMap((t): [string, string][] => [[".env", t], [".env.local", t], ["a.env", t], ["CLAUDE.md", fence("env", t)]]),
    ...['{ "env": { "A": "hush" }, "x": 1 }', '{ "env": { "A": "hu\\u0073h", "B": "hush', '{ // c\n "args": ["--token", "hush"] }', '{ "headers": {\n /* hush\n hush */ "X": "hush" }, }'].flatMap((t): [string, string][] => [["settings.json", t], [".mcp.json", t], ["CLAUDE.md", fence("json", t)], ["CLAUDE.md", fence("", t)], ["CLAUDE.md", fence("jsonc", t).slice(0, -18)]]),
  ];
  it.each(cases)("%s: %s", (file, text) => {
    for (const lines of [false, true]) expect(hideInFile(file, text, lines)).not.toMatch(/hu(sh|\\u)|77/);
    expect(hideInFile(file, text, true).split("\n")).toHaveLength(text.split("\n").length);
    expect(hideInFile(file, text.replace(/\n/g, "\r\n"))).not.toMatch(/hu(sh|\\u)|77/);
  });
  it.each([
    ["a.yaml", "name: ci\non: [push]\njobs:\n  build:\n    steps:\n      - uses: a/b@v4\n        with: { node: 20 }\nmax_tokens: 4096\nauth: true\ntoken: ${API_TOKEN}"],
    ["config.toml", "model = \"m\"\n[mcp_servers.x]\ncommand = \"npx\"\nargs = [\"-y\", \"tracker\"]\n[mcp_servers.x.env]\nA = \"${A}\"\n[other]\nb = 1"],
    ["run.sh", "#!/bin/sh\nset -eu\nif [ -z \"$API_TOKEN\" ]; then exit 1; fi\ncurl -H \"Authorization: Bearer $API_TOKEN\" https://example.com/?a=b\nNODE_ENV=test npm run build"],
    ["a.ts", "function f(token: string, key = 1) { const secret = read(); return token.length; }\nconst a = { key: \"id\", monkey: \"x\" };"],
    ["CLAUDE.md", "---\nname: deploy\ndescription: Ship it: with care\ntags:\n  - ops\n---\n# Key: what matters\n\nToken: the number of parts that a model reads.\n\n- Use `--token` only in CI, never `API_TOKEN` in a file.\n- a | b = c, `npm run x -- --fast`\n\n```ts\nlet token: string;\n```\n\n```\nsrc/\n  a.ts   the start\n```"],
  ])("%s without a secret stays as it is", (file, text) => expect(hideInFile(file, text)).toBe(text));
  it("a safe neighbour of a secret stays", () => {
    expect(hideInFile("a.yaml", "a: 1\nenv:\n  REGION: hush\nb: two\nurl: https://me:hush@example.com/x")).toBe("a: 1\nenv:\n  REGION: ••••••\nb: two\nurl: https://••••••@example.com/x");
    expect(hideInFile("config.toml", "[x.env]\nA = \"hush\" # why\n[y]\nc = \"see\"")).toBe("[x.env]\nA = ••••••\n[y]\nc = \"see\"");
    expect(hideInFile("CLAUDE.md", "Use `TOKEN=hush run` and [this](https://example.com/?token=hush).\n")).toBe("Use `TOKEN=•••••• run` and [this](https://example.com/?token=••••••).\n");
    expect(hideInLine("posts with API_TOKEN=hush to the board")).toBe("posts with API_TOKEN=•••••• to the board");
  });
  it("PowerShell's environment and a template string", () => {
    expect(hideInFile("hook.ps1", '$env:API_TOKEN = "hush"\n$env:REGION = "see"')).toBe('$env:API_TOKEN = "••••••"\n$env:REGION = "see"');
    expect(hideInFile("hook.js", "process.env.API_TOKEN = `hush`; const name = `see`;")).toBe("process.env.API_TOKEN = `••••••`; const name = `see`;");
  });
  it("a large or an odd file is read in no time", () => {
    for (const bit of ["a-", "- ", "\"", "`", "--a ", "a: ", "{env: {", "\\", " \n", "token=", "[x](", "x.y=\"", "sk-", "eyJaaaaaaaaa-", "token: ", "{ ", "a '"]) for (const f of ["a.md", "a.yaml", "a.sh", "a.json"]) {
      const t = performance.now(); hideInFile(f, bit.repeat(Math.floor(60_000 / bit.length))); expect(performance.now() - t, `${f} ${bit}`).toBeLessThan(700);
    }
  });
});
