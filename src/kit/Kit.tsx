/**
 * The shared controls in every state, on one page: `?kit` of the development build (src/index.tsx).
 * Not in the production build, and not for users: its words are samples, outside the lexicon.
 * States come from the controls' own rules: `data-force` is a second selector on them (ui.css).
 */
import { For, Show, createSignal, onMount, type JSX } from "solid-js";
import { Badge, Button, ChoiceGroup, Dialog, FoldIcon, Icon, IconButton, KeyButton, MenuRow, Notice, Option, QuotaBar, Region, Row, Scale, ServerSection, ShareBar, StateIcon, Switch, Tag, TaskProgress, createTip, type ButtonVariant } from "../ui";
import { ICON_KEYS } from "../theme/icons";
import "./kit.css";

const LONG_RU = "Миграция базы данных платежей на новую схему хранения без остановки обслуживания";
const LONG_EN = "Reconciliation of quarterly settlement reports across every connected environment";
const FORCED = ["hover", "focus", "active"] as const;
const VARIANTS: ButtonVariant[] = ["primary", "secondary", "quiet", "caution", "success", "danger"];

/** Draws the one control in it as if it were pointed at, focused or pressed. */
function Forced(p: { as: string; children: JSX.Element }) {
  let box!: HTMLSpanElement;
  onMount(() => box.firstElementChild?.setAttribute("data-force", p.as));
  return <span class="kit-as" ref={box}>{p.children}</span>;
}
const Line = (p: { name: string; children: JSX.Element }) => <div class="kit-line"><span class="kit-name">{p.name}</span><div class="ui-bar">{p.children}</div></div>;
/** rest, hover, focus, active, then what the control has of its own. */
const States = (p: { draw: () => JSX.Element; own?: JSX.Element }) => <>{p.draw()}<For each={FORCED}>{(f) => <Forced as={f}>{p.draw()}</Forced>}</For>{p.own}</>;

function Buttons() {
  return (
    <Region title="Buttons" meta="rest · hover · focus · active · disabled">
      <For each={VARIANTS}>{(v) => (
        <Line name={v}>
          <States draw={() => <Button variant={v}>RESTORE</Button>} own={<Button variant={v} disabled>RESTORE</Button>} />
          <States draw={() => <Button variant={v} size="compact" icon={<Icon name="action.refresh" />}>SCAN</Button>} own={<Button variant={v} size="compact" disabled>SCAN</Button>} />
        </Line>
      )}</For>
      <Line name="armed"><Button variant="danger" confirm="CONFIRM?">DELETE</Button><Button variant="danger" confirm="CONFIRM?" armed>DELETE</Button><Button aria-pressed="true">KEPT</Button><Button size="compact" aria-pressed="true">KEPT</Button><For each={["hover", "active"] as const}>{(f) => <><Button aria-pressed="true" data-force={f}>KEPT</Button><Button variant="primary" aria-pressed="true" data-force={f}>KEPT</Button></>}</For></Line>
      <Line name="icon">
        <For each={["secondary", "quiet", "danger"] as const}>{(v) => <><States draw={() => <IconButton variant={v} label="close"><Icon name="action.close" /></IconButton>} own={<IconButton variant={v} label="close" disabled><Icon name="action.close" /></IconButton>} /><IconButton variant={v} size="compact" label="close"><Icon name="action.close" /></IconButton></>}</For>
      </Line>
      <Line name="key"><States draw={() => <KeyButton keyName="ENTER" label="SEND" />} own={<KeyButton keyName="ENTER" label="SEND" disabled />} /></Line>
      <Line name="long"><Button class="kit-narrow">{LONG_RU}</Button><Button class="kit-narrow" size="compact" icon={<Icon name="action.refresh" />}>{LONG_RU}</Button><Button class="kit-narrow" variant="primary">{LONG_EN}</Button></Line>
    </Region>
  );
}

function Choices() {
  const items = [{ id: "a", label: "TOKENS" }, { id: "b", label: "USD" }, { id: "c", label: "CALLS", disabled: true }, { id: "d", label: "ВРЕМЯ" }];
  const [value, set] = createSignal("a");
  const [on, setOn] = createSignal(true);
  return (
    <Region title="Choices" meta="one of several, on and off">
      <Line name="group"><ChoiceGroup label="metric" items={items} value={value()} onChange={set} /><ChoiceGroup size="compact" label="metric" items={items} value={value()} onChange={set} /></Line>
      <Line name="states"><div class="ui-seg"><For each={[...FORCED]}>{(f) => <><button data-force={f}>{f.toUpperCase()}</button><button class="on" data-force={f}>ON</button></>}</For></div></Line>
      <Line name="switch"><Switch checked={on()} onChange={setOn} label="on" /><Switch checked={false} onChange={() => {}} label="off" /><Forced as="hover"><Switch checked={false} onChange={() => {}} label="off" /></Forced><Forced as="focus"><Switch checked onChange={() => {}} label="on" /></Forced><Switch checked disabled onChange={() => {}} label="on" /></Line>
      <Line name="tag"><States draw={() => <Tag count={6} onClick={() => {}}>#release</Tag>} own={<><Tag count={6} selected onClick={() => {}}>#release</Tag><Forced as="hover"><Tag count={6} selected onClick={() => {}}>#release</Tag></Forced><Tag disabled onClick={() => {}}>#release</Tag><Tag>HERDR</Tag></>} /></Line>
      <Line name="badge"><For each={["neutral", "info", "success", "warning", "danger"] as const}>{(t) => <><Badge tone={t}>{t.toUpperCase()}</Badge><Badge tone={t} size="compact">{t.toUpperCase()}</Badge></>}</For></Line>
    </Region>
  );
}

function Fields() {
  return (
    <Region title="Fields">
      <Line name="input"><input class="ui-field" placeholder="filter…" /><input class="ui-field" value="atlas" data-force="hover" /><input class="ui-field" value="atlas" data-force="focus" /><input class="ui-field invalid" aria-invalid="true" value="no such host" /><input class="ui-field" disabled value="atlas" /></Line>
      <Line name="select"><select class="ui-field"><option>node-a</option></select><select class="ui-field" data-force="focus"><option>node-a</option></select><select class="ui-field" disabled><option>node-a</option></select></Line>
      <Line name="textarea"><textarea class="ui-field kit-wide" rows={2}>{LONG_RU}</textarea></Line>
      <Line name="option"><div class="kit-stack"><Option mark="1" label="a.txt" hint="next to the README" onPick={() => {}} /><Option mark="2" label={LONG_RU} state="selected" onPick={() => {}} /><Forced as="focus"><Option mark="3" label={LONG_EN} onPick={() => {}} /></Forced><Option mark="4" label="c.txt" disabled onPick={() => {}} /></div></Line>
    </Region>
  );
}

function Rows() {
  const [open, setOpen] = createSignal(true);
  return (
    <Region title="Rows" meta="12 of 18" open={open()} onFold={() => setOpen(!open())} actions={<Button size="compact">ALL</Button>}>
      <div class="kit-rows">
        <Row mark={<StateIcon state="idle" />} name="at rest" meta="CC" />
        <Row mark={<StateIcon state="running" />} name="hover" meta="CC" data-force="hover" />
        <Row mark={<StateIcon state="running" />} name="focus" meta="CC" data-force="focus" />
        <Row mark={<StateIcon state="running" />} name="selected" meta="CC" selected />
        <Row mark={<StateIcon state="running" />} name="selected, hover" meta="CC" selected data-force="hover" />
        <Row mark={<StateIcon state="running" />} name="the run on screen" meta="CC" selected run />
        <Row mark={<StateIcon state="running" />} name="the run on screen, focus" meta="CC" selected run data-force="focus" />
        <Row mark={<StateIcon state="input" />} name="waits for an answer" meta="11:30" tone="attention" />
        <Row mark={<StateIcon state="input" />} name="waits, selected" meta="11:30" tone="attention" selected />
        <Row mark={<StateIcon state="running" />} name="goes on" meta="2 MIN" tone="success" />
        <Row mark={<StateIcon state="input" />} name="the run on screen, waits" meta="11:30" selected run />
        <Row mark={<StateIcon state="failed" />} name="the run on screen, failed" meta="EXIT 1" selected run />
        <Row mark={<StateIcon state="failed" />} name="failed" meta="EXIT 1" tone="error" />
        <Row mark={<StateIcon state="unknown" />} name="disabled" meta="AWAY" disabled />
        <Row mark={<StateIcon state="running" />} name={LONG_RU} meta="сегодня 11:30" />
        <Row mark={<StateIcon state="running" />} name={LONG_EN} meta="yesterday 23:59" selected />
      </div>
      <ServerSection variant="view" name="node-a" link="ok" down={false} folded={false} onFold={() => {}} title="" marks={<Badge size="compact">HERDR</Badge>} count="6">{null}</ServerSection>
      <ServerSection variant="view" name="node-b" link="bad" down folded onFold={() => {}} title="" count="0">{null}</ServerSection>
    </Region>
  );
}

function Table() {
  const lines = [["node-a", "3.20M", "1.20M", 50], ["node-b", "1.60M", "0.60M", 25], [LONG_EN, "1.00M", "0.42M", 15], ["node-d", "0.60M", "0.28M", 10]] as const;
  return (
    <Region title="Table" meta="7 days · 4 nodes">
      <div role="table">
        <div class="ui-tr is-head kit-cols" role="row"><span role="columnheader">SAMPLE</span><span class="is-num" role="columnheader" aria-sort="descending">INPUT <Icon name="action.down" /></span><span class="is-num" role="columnheader">OUTPUT</span><span role="columnheader">SHARE</span></div>
        <For each={lines}>{(l, i) => <div class="ui-tr kit-cols" classList={{ sel: i() === 1 }} data-force={i() === 2 ? "hover" : undefined} role="row"><span class="kit-cut" role="cell">{l[0]}</span><span class="is-num" role="cell">{l[1]}</span><span class="is-num" role="cell">{l[2]}</span><ShareBar pct={l[3]} text={`${l[3]}%`} /></div>}</For>
        <div class="ui-tr is-total kit-cols" role="row"><span role="cell">TOTAL</span><span class="is-num" role="cell">6.40M</span><span class="is-num" role="cell">2.50M</span><span /></div>
      </div>
      <div class="kit-quota"><For each={[7, 48, 76, 97]}>{(n) => <QuotaBar id={`kit-${n}`} pct={n} label="5h" compact />}</For></div>
      <TaskProgress percent={42} label="copying 42%" />
      <TaskProgress percent={null} label="counting…" />
    </Region>
  );
}

function Notices(p: { onDialog: () => void }) {
  const tip = createTip<string>();
  let at!: HTMLButtonElement;
  return (
    <Region title="Notices and popups" actions={<Button size="compact" onClick={() => p.onDialog()}>DIALOG</Button>}>
      <Notice tone="danger">{`node-b: connection refused. ${LONG_RU}`}</Notice>
      <Notice tone="warning">3 runs wait for your answer</Notice>
      <Notice tone="success">Copied to node-a</Notice>
      <div class="kit-pops">
        <div class="ui-pop kit-pop">
          <div class="ui-pop-t">ATLAS</div>
          <MenuRow list="menu" label="FOCUS" hint="workspace.focus" onPick={() => {}} />
          <MenuRow list="menu" label="RENAME" hint="F2" state="cursor" onPick={() => {}} />
          <MenuRow list="menu" label="NOT HERE" disabled onPick={() => {}} />
          <MenuRow list="menu" label="CLOSE SPACE" danger onPick={() => {}} />
          <MenuRow list="menu" label="CLOSE SPACE?" danger state="armed" onPick={() => {}} />
        </div>
        <div class="kit-stack">
          <button ref={at} class="ui-row" {...tip.handlers(LONG_RU)}>tooltip</button>
          <Region title="Folded" meta="6" open={false} onFold={() => {}} />
          <Region title="With a seal" seal="runs" open={false} onFold={() => {}} />
          <Region title={LONG_RU} open={false} onFold={() => {}} actions={<Button size="compact">ALL</Button>} />
          <Region title={LONG_EN} meta="a long title" actions={<Button size="compact">ALL</Button>}>body</Region>
        </div>
      </div>
      {tip.view("bottom", (text) => text)}
    </Region>
  );
}

/** Every key, by its sort, at the three sizes; the marks of a state in a word's place. */
function Icons() {
  return (
    <Region title="Icons" meta="16 · 20 · 24">
      <For each={["nav", "action", "choice", "state"]}>{(sort) => (
        <div class="kit-icons"><For each={ICON_KEYS.filter((k) => k.startsWith(`${sort}.`))}>{(k) => (
          <span title={k}><Show when={sort === "state"} fallback={<><Icon name={k} /><Icon name={k} size={20} /><Icon name={k} size={24} /></>}>
            <For each={[16, 20, 24] as const}>{(n) => <StateIcon state={k.slice(6) as "done"} size={n} />}</For></Show><small>{k.slice(sort.length + 1)}</small></span>
        )}</For></div>
      )}</For>
      <Line name="fold"><FoldIcon open={false} /><FoldIcon open /></Line>
    </Region>
  );
}

function Scales() {
  return (
    <Region title="Scales" meta="no data · 0 · 1 · 49 · 99 · 100">
      <div class="kit-scales"><For each={[56, 104, 168]}>{(w) => <div style={{ width: `${w}px` }}><For each={[null, 0, 1, 49, 99, 100]}>{(n) => <div class="kit-scale"><Scale pct={n} /><b>{n === null ? "--" : n}</b></div>}</For></div>}</For></div>
      <div class="kit-scales"><For each={[null, 0, 1, 49, 99, 100]}>{(n) => <div style={{ width: "74px" }}><QuotaBar id={`kit-s-${n}`} pct={n} label="5h" compact /></div>}</For></div>
      <QuotaBar id="kit-w" pct={49} label="5h" reset="2h 10m" /><QuotaBar id="kit-none" pct={null} label="7d" reset="" />
    </Region>
  );
}

export default function Kit() {
  const sheet = new URLSearchParams(location.search).get("kit") === "icons";
  const [dialog, setDialog] = createSignal(new URLSearchParams(location.search).get("kit") === "dialog");
  return (
    <main class="kit">
      <Show when={!sheet} fallback={<><div class="kit-col kit-two"><Icons /></div><div class="kit-col"><Scales /></div></>}>
      <div class="kit-col"><Buttons /><Fields /></div>
      <div class="kit-col"><Rows /><Table /></div>
      <div class="kit-col"><Choices /><Notices onDialog={() => setDialog(true)} /></div>
      </Show>
      <Show when={dialog()}>
        <Dialog label="sample" title="SAMPLE DIALOG" icon="action.add" crumb="a machine over SSH" onClose={() => setDialog(false)}
          actions={<><Button keyName="Esc" onClick={() => setDialog(false)}>CANCEL</Button><Button variant="primary">ADD</Button></>}>
          <div class="kit-stack"><input class="ui-field" placeholder="build-box.example.com" /><Notice tone="warning">{LONG_RU}</Notice></div>
        </Dialog>
      </Show>
    </main>
  );
}
