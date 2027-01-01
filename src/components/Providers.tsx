import { For, Show, createSignal, onCleanup } from "solid-js";
import { plain, span } from "../constructs";
import { kept } from "../kept";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { limitText, shortCount, unknownAbilities } from "../orch";
import { createPart, orch } from "../orchPart";
import type { Ability, Billing, Provider, ProviderAccount, ProviderAccounts, ProviderList } from "../providers";
import { Badge, Button, Notice, QuotaBar, Switch, createArmed, type BadgeTone, Icon } from "../ui";
import ProviderSignIn from "./ProviderSignIn";
import "../orch.css";

/** Claude's own login is the list above: this part neither switches it off nor signs it in or out. */
const OWN = "claude";
const TONE: Record<Billing, BadgeTone> = { confirmed: "success", local: "success", unknown: "neutral", refused: "warning" };

/**
 * DECK CONFIG › IDENTITIES, one node (#142): who its work can run on. For each provider its program, who pays, its models
 * and what it cannot do; its identities with their quota. A node without `deck.providers.*` shows nothing of it.
 */
export default function Providers(p: { node: string; name: string }) {
  const w = () => wording.providers;
  const list = createPart(() => p.node, () => orch<ProviderList>(p.node, "providers.list"));
  const who = createPart(() => p.node, () => orch<ProviderAccounts>(p.node, "providers.accounts"));
  const providers = kept(() => list.data()?.providers ?? [], "id");
  const accounts = kept(() => who.data()?.accounts ?? [], "id");
  const [now, setNow] = createSignal(Date.now());
  const clock = setInterval(() => setNow(Date.now()), 30_000);
  onCleanup(() => clearInterval(clock));
  const [signing, setSigning] = createSignal<{ provider: string; account?: string } | null>(null);
  const [busy, setBusy] = createSignal<string | null>(null);
  const [error, setError] = createSignal<{ of: string; text: string } | null>(null);
  const arming = createArmed<string>();
  const run = async (of: string, work: () => Promise<void>) => {
    if (busy()) return;
    setBusy(of); setError(null);
    try { await work(); } catch (e) { setError({ of, text: plain(e) }); } finally { setBusy(null); }
  };
  const lost = () => { const a = list.part(), b = who.part(); return a.is === "lost" ? a.why : a.is === "here" && b.is === "lost" ? b.why : null; };

  /** One word for the state of its program; the reason stands under it. */
  const stateOf = (x: Provider): [string, BadgeTone] => (!x.installed ? [w().notInstalled, "neutral"] : x.support.is === "no" ? [w().notUsable, "warning"] : !x.enabled ? [w().off, "neutral"]
    : x.support.is === "unknown" ? [lexicon.states.unknown, "neutral"] : x.signed_in.is === "yes" ? [w().ready, "success"] : x.signed_in.is === "no" ? [w().signedOut, "warning"] : [lexicon.states.unknown, "neutral"]);
  const cannot = (x: Provider) => (Object.entries(x.can) as [Ability, NonNullable<Provider["can"][Ability]>][]).flatMap(([k, a]) => (a.is === "no" ? [`${w().abilities[k] ?? k}: ${a.why}`] : []));

  /** What nobody said of it, or it said it does not know: neither a yes nor a no. */
  const notKnown = (x: Provider) => unknownAbilities(x.can, Object.keys(w().abilities)).map((k) => w().abilities[k] ?? k);

  const Account = (q: { a: ProviderAccount }) => (
    <li class="pv-acc" data-account={q.a.id}>
      <div class="pv-h">
        <b class="pv-n" title={q.a.title}>{q.a.title}</b>
        <Show when={q.a.plan}>{(t) => <span class="micro">{t()}</span>}</Show>
        <Show when={q.a.active}><Badge size="compact" tone="info">{lexicon.states.active}</Badge></Show>
        <Show when={!q.a.signed_in}><Badge size="compact" tone="warning">{w().signedOut}</Badge></Show>
        <Badge size="compact" tone={TONE[q.a.billing]} title={w().billingHint[q.a.billing]}>{w().billing[q.a.billing]}</Badge>
        <span class="sp" />
        <Show when={q.a.provider !== OWN}>
          <Show when={q.a.signed_in} fallback={<Button size="compact" onClick={() => setSigning({ provider: q.a.provider, account: q.a.id })}>{w().signIn.go}</Button>}>
            <Button size="compact" variant="danger" disabled={busy() !== null} confirm={w().sure} armed={arming.is(q.a.id)} {...arming.confirm()}
              onClick={() => arming.press(q.a.id, () => void run(q.a.provider, async () => { who.put(await orch<ProviderAccounts>(p.node, "providers.signout", { account: q.a.id })); await list.again(); }))}>{w().signOut}</Button>
          </Show>
        </Show>
      </div>
      <Show when={q.a.billing_why}>{(t) => <p class="micro">{t()}</p>}</Show>
      <p class="pv-limit" classList={{ bad: q.a.limit.is === "used_up" }}>{limitText(q.a.limit, now())}</p>
      <Show when={q.a.windows.length}><div class="pv-bars"><For each={q.a.windows}>{(x) => (
        <QuotaBar id={`${p.node}|${q.a.id}|${x.name}`} label={x.name.toUpperCase()} pct={x.used} muted={!q.a.active} reset={x.until_ms && x.until_ms > now() ? span(x.until_ms - now()) : ""} resetTitle={w().resets} />
      )}</For></div></Show>
    </li>
  );

  return (
    <Show when={list.part().is !== "asking" && list.part().is !== "absent"}>
      <section class="pv" aria-label={`${w().title} · ${p.name}`}>
        <div class="pv-h"><span class="set-sec">{w().title}</span><span class="set-h">{w().about}</span><span class="sp" /><Button size="compact" icon={<Icon name="action.refresh" />} onClick={() => { void list.again(); void who.again(); }}>{lexicon.verbs.refresh}</Button></div>
        <Show when={lost()}>{(e) => <Notice tone="warning"><span role="alert">{w().stale(e())}</span></Notice>}</Show>
        <For each={providers()}>{(x) => (
          <article class="pv-one" data-provider={x.id} classList={{ off: !x.enabled || !x.installed }}>
            <div class="pv-h">
              <b class="pv-t">{x.title}</b>
              <Badge size="compact" tone={stateOf(x)[1]}>{stateOf(x)[0]}</Badge>
              <Show when={x.version}>{(v) => <span class="micro">{v()}</span>}</Show>
              <span class="sp" />
              <Show when={x.id !== OWN}><Switch checked={x.enabled} disabled={busy() !== null || (!x.enabled && (!x.installed || x.support.is === "no"))} label={w().use(x.title, p.name)}
                onChange={(enabled) => void run(x.id, async () => list.put(await orch<ProviderList>(p.node, "providers.set", { provider: x.id, enabled })))} /></Show>
            </div>
            <Show when={x.support.is === "no" && x.support.why}>{(t) => <p class="pv-limit bad">{t()}</p>}</Show>
            <Show when={!x.installed}><p class="micro">{w().installHint(x.min_version)}</p></Show>
            <Show when={x.installed}>
              <dl class="ct-facts">
                <dt>{w().pays}</dt><dd>{w().billing[x.billing]}<Show when={x.billing_why}>{(t) => <> · {t()}</>}</Show></dd>
                <dt>{w().models}</dt><dd><Show when={x.models.length} fallback={w().noModels}><ul class="ct-lines"><For each={x.models}>{(m) => <li>{m.title}{[m.usual && w().usual, m.context && w().context(shortCount(m.context)), !m.images && w().noImages].filter(Boolean).map((t) => ` · ${t}`).join("")}</li>}</For></ul></Show></dd>
                <Show when={cannot(x).length}><dt>{w().cannot}</dt><dd><ul class="ct-lines"><For each={cannot(x)}>{(t) => <li>{t}</li>}</For></ul></dd></Show>
                <Show when={notKnown(x).length}><dt>{w().notKnown}</dt><dd>{notKnown(x).join(", ")}</dd></Show>
              </dl>
            </Show>
            <ul class="pv-accs"><For each={accounts().filter((a) => a.provider === x.id)}>{(a) => <Account a={a} />}</For></ul>
            <Show when={error()?.of === x.id && error()}>{(e) => <Notice tone="danger"><span role="alert">{e().text}</span></Notice>}</Show>
            <Show when={signing()?.provider === x.id && signing()} keyed fallback={<Show when={x.id !== OWN && x.installed && x.support.is !== "no"}><Button size="compact" icon={<Icon name="action.add" />} onClick={() => setSigning({ provider: x.id })}>{lexicon.actions.identity.add}</Button></Show>}>
              {(s) => <ProviderSignIn node={p.node} where={p.name} provider={x.id} title={x.title} account={s.account} onCancel={() => setSigning(null)} onDone={() => { setSigning(null); void who.again(); void list.again(); }} />}
            </Show>
          </article>
        )}</For>
      </section>
    </Show>
  );
}
