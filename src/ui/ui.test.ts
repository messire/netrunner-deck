import { readdirSync, readFileSync } from "node:fs";
import type * as Web from "solid-js/web";
import { createServer, type ViteDevServer } from "vite";
import solid from "vite-plugin-solid";
import { afterAll, beforeAll, describe, expect, it } from "vitest";

// The tests run without a DOM, so the components are compiled to strings here.
type Name = "Button" | "IconButton" | "Tag" | "Badge";
let vite: ViteDevServer;
let web: typeof Web;
let ui: Record<Name, (p: never) => never>;
beforeAll(async () => {
  vite = await createServer({ configFile: false, mode: "production", logLevel: "error", appType: "custom", cacheDir: "node_modules/.vite-ui-test", optimizeDeps: { noDiscovery: true }, server: { middlewareMode: true, ws: false, watch: null }, ssr: { noExternal: ["solid-js"], resolve: { conditions: ["node"], externalConditions: ["node"] } }, plugins: [solid({ dev: false, ssr: true, solid: { generate: "ssr", hydratable: false } })] });
  web = await vite.ssrLoadModule("solid-js/web") as typeof Web;
  ui = await vite.ssrLoadModule("/src/ui/index.ts") as typeof ui;
}, 30_000);
afterAll(() => vite?.close());

const html = (c: Name, p: Record<string, unknown>) => web.renderToString(() => web.createComponent(ui[c], p as never)).replace(/<!--.*?-->/g, "");
const open = (s: string) => s.slice(0, s.indexOf(">") + 1);

describe("Button", () => {
  it("is a native button that does not submit, and passes its attributes through", () => {
    const b = open(html("Button", { children: "REFRESH", title: "again", disabled: true, "aria-pressed": true }));
    expect(b).toMatch(/^<button/);
    expect(b).toContain('type="button"');
    expect(b).toContain('title="again"');
    expect(b).toContain('aria-pressed="true"');
    expect(b).toContain("disabled");
    expect(b).toContain("v-secondary");
  });
  it("keeps the type a form needs", () => expect(open(html("Button", { type: "submit", children: "OK" }))).toContain('type="submit"'));
  it("holds both labels while asking to confirm, so the width cannot change", () => {
    const rest = html("Button", { variant: "danger", confirm: "CONFIRM", children: "DELETE" });
    const armed = html("Button", { variant: "danger", confirm: "CONFIRM", armed: true, children: "DELETE" });
    for (const s of [rest, armed]) { expect(s).toContain("DELETE"); expect(s).toContain("CONFIRM"); }
    expect(rest).toMatch(/is-off[^>]*>CONFIRM/);
    expect(armed).toMatch(/is-off[^>]*>DELETE/);
    expect(open(armed)).toContain("is-armed");
  });
  it("an icon button has a name, and its glyph is not read out", () => {
    const s = html("IconButton", { label: "Close", variant: "quiet", children: "✕" });
    expect(open(s)).toContain('aria-label="Close"');
    expect(s).toContain('aria-hidden="true"');
  });
});

describe("Tag and Badge", () => {
  it("a tag without an action is plain text", () => {
    const s = html("Tag", { children: "#Docs", count: 0 });
    expect(s).toMatch(/^<span/);
    expect(s).not.toContain("<button");
    expect(s).not.toContain("aria-pressed");
    expect(s).toContain("#Docs");
    expect(s).toMatch(/ui-n[^>]*>0</);
  });
  it("a filter tag is a native button that says whether it is on", () => {
    const tag = (selected: boolean) => open(html("Tag", { children: "#docs", selected, onClick: () => {} }));
    expect(tag(true)).toMatch(/^<button.*aria-pressed="true"/);
    expect(tag(false)).toMatch(/^<button.*aria-pressed="false"/);
  });
  it("a badge is passive, and a domain colour wins over the tone", () => {
    expect(html("Badge", { children: "LOCAL", tone: "warning" })).toMatch(/^<span class="[^"]*tone-warning/);
    const s = open(html("Badge", { children: "NEW", tone: "warning", color: "var(--yel)" }));
    expect(s).toContain("is-state");
    expect(s).not.toContain("tone-");
    expect(s).toContain("--ui-state:var(--yel)");
  });
});

describe("one implementation", () => {
  const src = new URL("../", import.meta.url);
  const screens = readFileSync(new URL("styles.css", src), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  it("screens only place the shared controls", () => {
    const look = /(^|;)\s*(color|background[\w-]*|border[\w-]*|clip-path|box-shadow|text-shadow|filter|font[\w-]*|letter-spacing|--ui-[\w-]*)\s*:/;
    const bad = [...screens.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(([, sel, body]) => /\.ui-/.test(sel) && look.test(body)).map(([rule]) => rule.trim());
    expect(bad).toEqual([]);
  });
  it("the replaced families are gone from the styles and the screens", () => {
    expect(screens).not.toMatch(/\.(abtn|hs-pill|btn|chip)(?![\w-])/);
    const files = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".tsx"));
    const old = files.filter((f) => /class="(?:[^"]* )?(abtn|hs-pill|btn|chip)[ "]/.test(readFileSync(new URL(f.replace(/\\/g, "/"), src), "utf8")));
    expect(old).toEqual([]);
  });
});
