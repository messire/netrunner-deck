import { Show, createSignal, onCleanup } from "solid-js";
import { api } from "../api";
import { plain } from "../constructs";
import { sleep } from "../jobs";
import { wording } from "../lexicon/copy";
import { followSignIn } from "../signIn";
import { ActionCard, Button, CardActions, Notice, StateIcon } from "../ui";

interface LoginStatus { state: string; user_code?: string | null; verification_uri?: string | null; user?: string | null; message?: string | null }

/**
 * Sign in to GitHub on a server's machine (deck-server's `deck.github.*`):
 * the server runs the official GitHub CLI (`gh auth login --web`, getting
 * `gh` first if the machine has none), Deck shows the one-time code and
 * opens the link in the browser, the user approves as any GitHub user,
 * `gh` keeps the login on that machine and becomes git's credential helper
 * for github.com there. Deck never sees a token.
 */
export default function GitHubSignInCard(p: {
  server: string | null;
  /** Machine name for the title. */
  where?: string;
  /** Why the card is shown. */
  reason?: string;
  onDone: (user: string | null) => void;
  onCancel?: () => void;
}) {
  const [st, setSt] = createSignal<LoginStatus | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  /** Why the last poll got no answer; the code stays, the sign-in goes on there. */
  const [lost, setLost] = createSignal<string | null>(null);
  let alive = true;
  onCleanup(() => { alive = false; });
  const start = async () => {
    if (busy()) return;
    setBusy(true); setError(null); setLost(null);
    try {
      const { login_id } = await api.machine<{ login_id: string }>(p.server, "deck.github.login.start");
      if (!alive) return;
      const server = p.server;
      let opened = false, asked = false, user: string | null = null;
      const end = await followSignIn<LoginStatus>({ state: "installing" }, {
        status: () => api.machine<LoginStatus>(server, "deck.github.login.status", { login_id }), alive: () => alive,
        // The first time it is asked at once.
        wait: () => { if (asked) return sleep(1500); asked = true; return Promise.resolve(); },
        onAt: (s) => {
          setSt(s); user = s.user ?? null;
          if (s.user_code && s.verification_uri && !opened) { opened = true; api.openExternal(s.verification_uri).catch(() => { /* the link is shown */ }); }
        },
        onLost: (e) => setLost(e === null ? null : plain(e)), ended: (s) => s.message || "the sign-in did not finish",
      });
      if (end === "done") p.onDone(user);
    } catch (e) {
      if (alive) { setError(String(e).replace(/^Error: /, "").replace(/^the server refused deck\.github\.[\w.]+: /, "")); setSt(null); }
    } finally {
      if (alive) setBusy(false);
    }
  };
  const copy = () => { const c = st()?.user_code; if (c) api.clipboardWriteText(c).catch(() => {}); };
  const where = () => p.where || "this machine";
  const link = () => st()?.verification_uri ?? "https://github.com/login/device";
  const cancel = () => { alive = false; p.onCancel?.(); };
  return (
    <ActionCard kind="signin" width="fill" heading={<><StateIcon state="input" />SIGN IN TO GITHUB{p.where ? ` ON ${p.where.toUpperCase()}` : ""}</>}>
      <Show when={st()} fallback={
        <>
          <div class="ask-head">{p.reason ? `${p.reason} ` : ""}Sign in to GitHub once on {where()} with the GitHub CLI; git there (clones, Claude's commands) then reaches your repositories.</div>
          <Show when={error()}>{(e) => <Notice tone="danger">{e()}</Notice>}</Show>
          <CardActions>
            <Button variant="primary" disabled={busy()} onClick={() => void start()}>{busy() ? "STARTING…" : "SIGN IN TO GITHUB"}</Button>
            <Show when={p.onCancel}><Button disabled={busy()} onClick={() => p.onCancel?.()}>CANCEL</Button></Show>
          </CardActions>
        </>
      }>
        {(s) => (
          <Show when={s().user_code} fallback={
            <>
              <div class="ask-head">{s().state === "installing" ? `Getting the GitHub CLI on ${where()}…` : "Starting the GitHub CLI…"}</div>
              <CardActions note={<span class="micro">one moment</span>}><Show when={p.onCancel}><Button onClick={cancel}>CANCEL</Button></Show></CardActions>
            </>
          }>
            <div class="ask-head">GitHub opened in your browser. Enter this code there and approve; Deck goes on by itself.</div>
            <div class="gh-code" title="click to copy" onClick={copy}>{s().user_code}</div>
            <div class="signin-link"><a href={link()}>{link()}</a></div>
            <Show when={lost()}>{(e) => <Notice tone="warning"><span role="alert">{wording.providers.signIn.lost(e())}</span></Notice>}</Show>
            <CardActions note={<span class="micro">waiting for GitHub…</span>}>
              <Button onClick={copy}>COPY CODE</Button>
              <Show when={p.onCancel}><Button onClick={cancel}>CANCEL</Button></Show>
            </CardActions>
          </Show>
        )}
      </Show>
    </ActionCard>
  );
}
