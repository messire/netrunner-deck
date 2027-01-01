import { Show, createSignal } from "solid-js";
import { api, type AccountList } from "../api";
import { wording } from "../lexicon/copy";
import { ActionCard, Button, CardActions, Dialog, Notice, StateIcon } from "../ui";

/** A sign-in started per server and not finished yet: survives the card being shown again (another tab, a refresh). */
const pending = new Map<string, { id: string; url: string }>();

/**
 * Sign in to Claude on a server's machine (deck-server's
 * `deck.accounts.login.*`): the server starts Claude Code's OAuth sign-in,
 * Deck opens the link in the browser, the user pastes the code the page
 * shows, the server exchanges it and keeps the account in its own store.
 * Used in the chat (the machine has no usable account) and by ACCOUNTS'
 * "+ ADD ACCOUNT".
 */
export default function SignInCard(p: {
  server: string | null;
  /** Machine name for the title. */
  where?: string;
  /** Make the new account the machine's login even when it has one. */
  activate?: boolean;
  title?: string;
  /** What the card says before the sign-in starts. */
  intro?: string;
  onDone: (list: AccountList) => void;
  onCancel?: () => void;
  /** In the shared dialog, not as a card of the chat; `onCancel` closes it, held off while a sign-in starts or finishes. */
  dialog?: boolean;
}) {
  const key = () => p.server ?? "";
  const [login, setLoginRaw] = createSignal<{ id: string; url: string } | null>(pending.get(key()) ?? null);
  const setLogin = (l: { id: string; url: string } | null) => { if (l) pending.set(key(), l); else pending.delete(key()); setLoginRaw(l); };
  const [code, setCode] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const run = async (work: () => Promise<void>) => {
    if (busy()) return;
    setBusy(true);
    setError(null);
    try { await work(); } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };
  let field: HTMLInputElement | undefined;
  const start = () => run(async () => {
    const r = await api.accountsLoginStart(p.server);
    setLogin({ id: r.login_id, url: r.url });
    setCode("");
    await api.openExternal(r.url).catch(() => { /* the link is shown to copy */ });
  }).then(() => { if (login()) field?.focus(); });
  const finish = () => run(async () => {
    const l = login();
    if (!l || !code().trim()) return;
    const list = await api.accountsLoginFinish(p.server, l.id, code().trim(), p.activate ?? false);
    setLogin(null);
    p.onDone(list);
  });
  const copy = () => { const l = login(); if (l) api.clipboardWriteText(l.url).catch(() => {}); };
  const title = () => <><Show when={!p.dialog}><StateIcon state="input" /></Show>{p.title ?? "SIGN IN TO CLAUDE"}{p.where && !p.dialog ? ` · ${p.where.toUpperCase()}` : ""}</>;
  const Cancel = () => <Show when={p.onCancel}><Button keyName={p.dialog ? "Esc" : undefined} disabled={busy()} onClick={() => p.onCancel?.()}>CANCEL</Button></Show>;
  let box: HTMLDivElement | undefined;
  /** Where the keyboard goes as the dialog opens: the code if it waits for one, else SIGN IN. */
  const first = () => box?.closest(".dlgbox")?.querySelector<HTMLElement>("input,.v-primary") ?? undefined;
  const Go = () => (
    <Show when={login()} fallback={<Button variant="primary" disabled={busy()} onClick={start}>{busy() ? "STARTING…" : "SIGN IN"}</Button>}>
      <Button variant="primary" disabled={busy() || !code().trim()} onClick={finish}>{busy() ? "SIGNING IN…" : "FINISH"}</Button>
    </Show>
  );
  const Links = () => <Show when={login()}><Button disabled={busy()} onClick={copy}>COPY LINK</Button><Button disabled={busy()} onClick={start}>NEW LINK</Button></Show>;
  const Body = () => (
    <>
      <Show when={login()} fallback={<div class="ask-head">{p.intro ?? wording.signIn.noIdentity}</div>}>
        {(l) => (
          <>
            <div class="ask-head">The sign-in page opened in your browser. Sign in there, then paste the code it shows.</div>
            <div class="signin-link"><a href={l().url} title={l().url}>{l().url}</a></div>
            <input ref={field} class="ui-field arc-q wide" placeholder="paste the code here (Enter)" aria-label="code" value={code()} disabled={busy()} autofocus
              onInput={(e) => setCode(e.currentTarget.value)}
              onKeyDown={(e) => { e.stopPropagation(); if (e.key === "Enter") void finish(); }} />
          </>
        )}
      </Show>
      <Show when={error()}>{(e) => <div role="alert"><Notice tone="danger">{e()}</Notice></div>}</Show>
    </>
  );
  // A dialog ends in its one footer, the main action last; the chat's card keeps its actions on the left.
  return (
    <Show when={p.dialog} fallback={
      <ActionCard kind="signin" heading={title()}><Body /><CardActions><Go /><Links /><Cancel /></CardActions></ActionCard>}>
      <Dialog onClose={() => p.onCancel?.()} busy={busy()} initialFocus={first} focus="next-tick" size="wide" class="signin-box" title={title()} icon="action.add" crumb={p.where} actions={<><Cancel /><Links /><Go /></>}><div ref={box}><Body /></div></Dialog>
    </Show>
  );
}
