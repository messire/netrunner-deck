import { Show, createSignal, onCleanup } from "solid-js";
import { api } from "../api";
import { plain } from "../constructs";
import { sleep } from "../jobs";
import { lexicon } from "../lexicon";
import { wording } from "../lexicon/copy";
import { untilText } from "../orch";
import { orch } from "../orchPart";
import type { SignIn } from "../providers";
import { followSignIn } from "../signIn";
import { ActionCard, Button, CardActions, Notice, StateIcon } from "../ui";

/**
 * Sign in to a provider on a node (`deck.providers.signin.*`): the provider's own program does it there, Deck shows the
 * page and the code. Deck never sees a password or a token. Closing the card takes back a sign-in that is still open.
 */
export default function ProviderSignIn(p: { node: string; where: string; provider: string; title: string; /** Signed in before, and to be again. */ account?: string; onDone: () => void; onCancel: () => void }) {
  const w = () => wording.providers.signIn;
  const [at, setAt] = createSignal<SignIn | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [lost, setLost] = createSignal<string | null>(null);
  let alive = true;
  const open = () => { const s = at()?.state; return s === "starting" || s === "open"; };
  onCleanup(() => { alive = false; if (open()) orch(p.node, "providers.signin.cancel", { job: at()!.job }).catch(() => { /* it runs out by itself */ }); });
  const link = () => { const u = at()?.url; return u && /^https?:\/\//.test(u) ? u : null; };
  const start = async () => {
    if (busy()) return;
    setBusy(true); setError(null); setLost(null);
    try {
      const s = await orch<SignIn>(p.node, "providers.signin.start", { provider: p.provider, account: p.account ?? null });
      if (!alive) { orch(p.node, "providers.signin.cancel", { job: s.job }).catch(() => {}); return; }
      let shown = false;
      const end = await followSignIn(s, {
        status: () => orch<SignIn>(p.node, "providers.signin.status", { job: s.job }), alive: () => alive, wait: () => sleep(1500),
        onAt: (x) => { setAt(x); if (link() && !shown) { shown = true; api.openExternal(link()!).catch(() => { /* the link is shown */ }); } },
        onLost: (e) => setLost(e === null ? null : plain(e)), ended: (x) => x.why ?? (x.state === "expired" ? w().expired : w().failed),
      });
      if (end === "done") p.onDone();
    } catch (e) { if (alive) { setError(plain(e)); setAt(null); } } finally { if (alive) setBusy(false); }
  };
  const copy = () => { const c = at()?.code ?? link(); if (c) api.clipboardWriteText(c).catch(() => {}); };
  return (
    <ActionCard kind="signin" width="fill" heading={<><StateIcon state="input" />{w().title(p.title)} · {p.where.toUpperCase()}</>}>
      <Show when={open() && at()} fallback={<>
        <div class="ask-head">{w().intro(p.title)}</div>
        <Show when={error()}>{(e) => <Notice tone="danger"><span role="alert">{e()}</span></Notice>}</Show>
        <CardActions>
          <Button variant="primary" disabled={busy()} onClick={() => void start()}>{busy() ? w().starting : w().go}</Button>
          <Button onClick={() => p.onCancel()}>{lexicon.verbs.cancel}</Button>
        </CardActions>
      </>}>{(s) => (<>
        <div class="ask-head">{s().url ? (s().code ? w().code : w().page) : w().starting}</div>
        <Show when={s().code}>{(c) => <button type="button" class="gh-code pv-code" title={w().copyCode} onClick={copy}>{c()}</button>}</Show>
        <Show when={link()}>{(u) => <div class="signin-link"><a href={u()}>{u()}</a></div>}</Show>
        <Show when={lost()}>{(e) => <Notice tone="warning"><span role="alert">{w().lost(e())}</span></Notice>}</Show>
        <CardActions note={<span class="micro" role="status">{w().waiting}<Show when={s().until_ms}>{(t) => <> · {untilText(t(), Date.now())}</>}</Show></span>}>
          <Show when={s().url}><Button onClick={copy}>{s().code ? w().copyCode : w().copyLink}</Button></Show>
          <Button onClick={() => p.onCancel()}>{lexicon.verbs.cancel}</Button>
        </CardActions>
      </>)}</Show>
    </ActionCard>
  );
}
