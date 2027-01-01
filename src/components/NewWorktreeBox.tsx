import { Button, Dialog } from "../ui";

/** "+" on a repository row: a new linked worktree (branch, optional base ref) inside that repository. */
export default function NewWorktreeBox(p: { repo: string; onCreate: (branch: string, base: string) => void; onClose: () => void }) {
  let branch!: HTMLInputElement;
  let base!: HTMLInputElement;
  const go = () => { const b = branch.value.trim(); if (!b) { branch.focus(); return; } p.onCreate(b, base.value.trim()); p.onClose(); };
  return (
    <Dialog onClose={() => p.onClose()} size="wide" keyStop="all" onEnter={go} initialFocus={() => branch}
      title="NEW WORKTREE" icon="nav.branch" crumb={<span>› {p.repo}</span>} hint="git worktree add · opens as a space in this repo"
      actions={<><Button keyName="Esc" onClick={() => p.onClose()}>CANCEL</Button><Button keyName="Enter" variant="primary" onClick={go}>CREATE</Button></>}>
      <label class="wiz-field"><span>branch</span><input ref={branch} class="ui-field arc-q wide" placeholder="feature/my-change" /><span class="set-h">an existing branch is checked out, a new one is created</span></label>
      <label class="wiz-field"><span>base</span><input ref={base} class="ui-field arc-q wide" placeholder="HEAD" /><span class="set-h">optional: the ref to branch from, e.g. origin/main</span></label>
    </Dialog>
  );
}
