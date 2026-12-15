/**
 * App-owned sentences, hints and composed labels that use the lexicon's
 * words, grouped by the surface that shows them. Components take the
 * complete text from here; a sentence with no canonical word may stay next
 * to its markup. Rules: docs/lexicon.md.
 */
import { actions, empty, entities, linkStates, messages, sections, states, verbs } from "./terms";
import { count, plural } from "./index";

const { word: run, words: runs } = entities.run;
const { word: identity, words: identities } = entities.identity;
const { word: node, words: nodes } = entities.node;
const { word: daemon, words: daemons } = entities.daemon;
const { word: loadout } = entities.loadout;
const { word: link } = entities.link;
const { word: quickhack } = entities.quickhack;
const { word: quota } = entities.quota;
const { word: attachment } = entities.attachment;

/** `x` after a separator, or nothing. */
const tail = (x: string | null | undefined | false, sep = " · ") => (x ? `${sep}${x}` : "");
const path = (...names: string[]) => names.join(" › ");

export const wording = {
  common: {
    /** The gear and other ways into a subsection: `DECK CONFIG › NODES`. */
    configPath: (section: string) => path(sections.deckConfig, section),
    noLinks: empty.activeLinks,
    thisNode: `this ${node}`,
    connecting: `establishing ${link}…`,
    scanning: `▞ ${verbs.scan}NING…`,
    nothingMatches: "▞ NOTHING MATCHES",
  },

  title: {
    scope: `${nodes} shown here (click)`,
    all: (up: number, total: number) => `ALL ${up}/${total}`,
    offlineScope: (name: string) => `${name} · ${states.offline}`,
    /** The one node's link, next to the tabs. */
    link: (kind: string, down: boolean) => `${kind} · ${down ? states.offline : linkStates.active}`,
    /** Several nodes: the link is whole only when every node answers. */
    links: (up: number, total: number) =>
      up === total ? `${up}/${total} ${entities.node.many} · ${linkStates.active}` : `${up}/${total} ${entities.node.many} ${states.online}`,
    loadout: "Claude Code configuration per repository",
    uplink: "what git pull brought in",
    archives: `${states.archived.toLowerCase()} ${runs} kept for restore`,
    updates: `${messages.update.available} (${sections.updates})`,
    config: `${sections.deckConfig} (Ctrl+,)`,
    configState: (down: boolean, found: boolean, reboot: boolean, update: boolean) =>
      `${sections.deckConfig}${down ? ` — a ${node} is offline` : ""}${found ? ` — new ${node} detected` : ""}${reboot ? ` — a ${node} waits for a reboot` : ""}${update ? " — update available" : ""}`,
    rebootPending: `${loadout} synced: a ${node} waits for a reboot (${sections.rigControl})`,
    allOffline: (many: boolean) => `${many ? entities.node.many : entities.node.one} ${states.offline}`,
    pulse: `${daemons}: executing / total`,
    afterlife: (sign: string) => `▞ ${sign} ▚`,
  },

  keys: {
    identity: entities.identity.one,
    input: (waiting: number) => `${states.inputRequired}${waiting ? ` · ${waiting}` : ""}`,
    menu: `SPACE · TAB · ${entities.daemon.one}`,
  },

  firstRun: {
    title: linkStates.establishing,
    none: `${empty.nodes}. Start Herdr or deck-server.`,
    looking: `${messages.node.scanning}…`,
    noPane: "NO PANE SELECTED · open a space in Herdr",
  },

  nodeMenu: {
    show: `SHOW ${entities.run.many} OF`,
    all: `ALL ${entities.node.many}`,
    summary: (online: number, total: number, panes: number) => `${online} of ${total} online · ${panes} panes`,
    found: "DETECTED, NO LINK",
    noAccess: "no access",
    establish: `+ ${actions.link.establish}`,
    manage: `⚙ ${sections.nodes}…`,
  },

  sidebar: {
    modeHint: {
      closed: `collapsed · click: active ${runs} only`,
      active: `active ${runs} only · click: show everything`,
      all: "everything · click: collapse",
    },
    none: empty.activeRuns,
    newRun: `+ ${actions.run.new}`,
    newRunHint: `new ${run} in this worktree (tab.create)`,
    waiting: (n: number) => `${states.inputRequired} · ${n}`,
    waitingWord: states.inputRequired.toLowerCase(),
    runWord: run,
    connecting: `establishing ${link}…`,
    identitiesHint: (where: string | null | undefined) => `Claude ${identities} of ${where || `this ${node}`} · click to fold / unfold`,
    identitiesWhere: `the machine of the selected ${run}`,
    identitiesError: (e: string) => `${identities} unavailable: ${e}`,
    unmanaged: `${identities} are not managed on this ${node}`,
    unmanagedHint: `a stock Herdr server keeps no ${identities}; deck-server does`,
    signIn: `${empty.identities} on this machine · + SIGN IN`,
    identitiesLoading: `${identities}…`,
    switchHint: (email: string) => `${email} — double-click to switch`,
    switching: `${messages.identity.switching}…`,
    switchFailed: (e: string) => `${messages.identity.switchFailed}: ${e}`,
    addIdentity: `+ ${actions.identity.add}`,
    addIdentityHint: `add ${identity}: sign in to Claude on this machine`,
    quotaReset: `${quota} resets in`,
    map: {
      executing: states.executing.toLowerCase(), input: states.inputRequired.toLowerCase(), active: states.active.toLowerCase(), standby: states.standby.toLowerCase(),
    },
  },

  menu: {
    pullHint: `git pull --ff-only · log in ${sections.uplink}`,
    closeArchive: `${verbs.close} · ${verbs.archive}`,
    closeArchiveWorktrees: `${verbs.close} · ${verbs.archive} + WORKTREES`,
    keepForRestore: "keep for restore",
    thisMachine: (name: string | null | undefined) => `this machine: ${name ?? ""}`,
    renameIdentityHint: "the name Deck shows for it",
    addIdentityHint: "sign in on this machine",
    refreshIdentitiesHint: `${identities} and ${quota}`,
    removeIdentityHint: (active: boolean) => (active ? `switch to another ${identity} first` : "forget it on this machine"),
    quota: (active: boolean, five: number | null, week: number | null) => `${active ? `${states.active} · ` : ""}5h ${five ?? "--"}% · 7d ${week ?? "--"}%`,
    noTarget: `no ${link} to another ${node}`,
  },

  commands: {
    loadoutHint: "Claude Code config per repository",
    uplinkHint: "what git pull brought in",
    archivesHint: `${states.archived.toLowerCase()} ${runs} · restore / delete`,
    identitiesHint: `${identities} of the ${node}`,
    switchHint: `switch the ${node}'s ${identity}`,
    identity: (name: string) => `${entities.identity.one} ${name}`,
    help: (digits: boolean) => `↑↓ ${verbs.move} · ENTER ${verbs.execute} · ESC ${verbs.close}${digits ? " · 1-9 PICK" : ""}`,
  },

  errors: {
    noLinks: `${empty.activeLinks} — ⚙ ${path(sections.deckConfig, sections.nodes)}`,
    autoSwitch: (e: unknown) => `auto-switch: ${String(e)}`,
    removeIdentity: (e: unknown) => `remove ${identity}: ${String(e)}`,
    groupHasWorktrees: "space has linked worktrees — right-click again and confirm to close the group",
    archiveHasWorktrees: `space has linked worktrees — use ${verbs.close} · ${verbs.archive} + WORKTREES to close the group`,
    archive: (m: string) => `archive: ${m}`,
    pulled: (n: number, repo: string, branch: string) => `pulled ${plural(n, "commit")} into ${repo} · ${branch} — see ${sections.uplink}`,
    noConversation: `this ${run} has no conversation yet — nothing to transfer`,
    noInput: `no ${daemon} requires input`,
    noSavedPath: `the ${node} did not say where the file was saved`,
    noReason: "no reason given",
    olderNode: "deck-server on that machine is older than this Deck: update it to see this here",
  },

  transfer: {
    hackMoved: (hack: string, move: boolean, to: string, missing: boolean) =>
      `/${hack} ${move ? "moved" : "copied"} to ${to}${missing ? ` — not in its ${loadout} yet: copy the skill there too (${path(sections.loadout, "PERSONAL", "COPY TO")})` : ""}`,
    running: "a transfer is already running",
    done: (o: { move: boolean; name: string; from: string; to: string; path: string; branches: number; runs: number }) =>
      `${o.move ? "Moved" : "Copied"} ${o.name} to ${o.to} (${o.path}): ${plural(o.branches, "branch", "branches")}, ${count(o.runs, "run")}, opened there${o.move ? `; removed from ${o.from}` : ""}.`,
    doneTitle: `TRANSFER ${states.complete}`,
    phase: { complete: "Complete" },
    stopped: `✕ ${states.failed.toLowerCase()}`,
    finished: `✓ ${states.complete.toLowerCase()}`,
    noConversation: "no conversation yet — nothing to transfer",
    noRuns: `${empty.runs} in this branch — only the branch goes`,
    runFallback: run,
    plan: (branches: number, n: number) =>
      `${plural(branches, "branch", "branches")} · ${count(n, "run")} · full history, uncommitted and untracked changes (not ignored build output)`,
    busy: (names: string, n: number) =>
      `${names} ${n > 1 ? "are" : "is"} busy — wait until ${n > 1 ? "they are" : "it is"} on standby (or abort ${n > 1 ? "them" : "it"}) and try again`,
    removesRepo: (name: string, after: string) => `This removes the repository ${name}, all its worktrees and ${runs} ${after}.`,
    runs: (n: number) => count(n, "run"),
  },

  loadout: {
    personalTitle: "PERSONAL",
    staysHint: "settings, MCP and hooks do not travel",
    running: `a ${loadout} transfer is already running`,
    noLink: `no ${link} to that ${node}`,
    transferDone: `${entities.loadout.one} TRANSFER ${states.complete}`,
    transferError: (m: string) => `${loadout} transfer: ${m}`,
    personalCrumb: `› personal ${loadout} (~/.claude)`,
    neverTravel: `settings, credentials, ${identities} and transcripts never travel`,
    catalogueHint: "what is on each machine",
    syncHint: `compare and sync the personal ${loadout} of two machines`,
    sync: `⇄ ${sections.loadoutSync}`,
    scan: actions.loadout.scan,
    about: `CLAUDE.md · settings · skills · ${daemons} · commands · rules · MCP, per repository`,
    classifyHint: (n: number) => `shadow claude -p (haiku) tags the ${n} untagged skills/${daemons}/commands/rules and writes tags: into their frontmatter`,
    groupHint: `a group of repositories (shared with ${sections.archives})`,
    kinds: {
      instructions: "INSTRUCTIONS", settings: "SETTINGS", skills: "SKILLS", daemons: entities.daemon.many, commands: "COMMANDS", rules: "RULES", mcp: "MCP", hooks: "HOOKS", prompts: "PROMPTS",
    },
  },

  loadoutSync: {
    sameMachine: `both ${nodes} are on the same machine: pick another one`,
    older: "deck-server on one of these machines is older than this Deck: update it to sync here",
    applied: (changes: number, extra: string) => `✓ ${messages.loadout.synced} · ${changes} applied${extra}`,
    failed: (e: unknown) => `✕ ${messages.loadout.syncFailed}: ${String(e)}`,
    needTwo: `establish a ${link} to a ${node} on another machine to sync with it`,
    clientsHint: `make the Codex, Copilot and Gemini files again from the Claude ${loadout}, on both machines`,
    apply: (changes: number) => `${actions.loadout.sync} · ${changes}`,
    applying: `${messages.loadout.syncing}…`,
    inSync: states.synced,
    none: `no ${loadout} in this repository on either machine`,
    cloneHint: `Clone a repository to the other machine (same name) and its ${loadout} shows up here.`,
    neverIdentities: `${identities} & credentials`,
    title: (changes: number) => `▞ ${actions.loadout.sync} · ${changes}`,
    neverTravel: `settings.local.json, CLAUDE.local.md, env, credentials, ${identities} and transcripts never travel · Codex, Copilot and Gemini files are made again afterwards`,
  },

  archives: {
    summary: (shown: number, total: number | null, repos: number) => `${states.archived.toLowerCase()} ${runs} · ${shown}${total === null ? "" : ` of ${total}`} in ${plural(repos, "repo")}`,
    unnamed: "UNIDENTIFIED",
    restored: (workspace: string | null | undefined) => `RESTORED${tail(workspace)}`,
    archived: states.archived,
    deleteRunHint: "forget it and delete the transcript(s) under ~/.claude/projects",
    deleteWorktreeHint: (n: number, at: string) => `all ${count(n, "run")} + git worktree remove --force ${at}`,
    deleteRunsHint: (n: number) => `all ${count(n, "run")}; the checkout stays`,
    deleteRepoHint: (name: string) => `every worktree and ${run} under ${name}; the repository's own checkout stays`,
    columnRuns: entities.run.many,
    none: `▞ ${empty.archivedRuns}`,
  },

  uplink: {
    summary: (n: number) => `what each PULL brought into a checkout · ${plural(n, "pull")} logged`,
    none: `▞ NO PULLS YET — right-click a worktree in ${sections.runs} → PULL · UPDATE`,
  },

  rig: {
    attention: "needs attention",
    mismatch: messages.loadout.mismatch,
    rebooting: `${messages.node.rebooting}…`,
    restored: linkStates.restored,
    flatlined: (e: string) => `${states.flatlined} · ${e}`,
    rebootLabel: (name: string) => `reboot ${node} ${name}`,
    pendingHint: `its ${runs} still use the old ${loadout}`,
    confirm: `${actions.node.reboot}?`,
    syncedLabel: `${messages.loadout.synced}: reboot the ${node}`,
    synced: messages.loadout.synced,
    syncedText: (n: number) => `The new ${loadout} is uploaded. Active ${runs} still use the old one: reboot the ${n > 1 ? nodes : node} to apply it.`,
    leaveRunning: "closing this leaves the reboot running",
    anytime: `reboot anytime: ${path(sections.deckConfig, sections.rigControl)}`,
    reboot: (n: number) => (n > 1 ? actions.nodes.reboot : actions.node.reboot),
    about: `your ${nodes} · reboot anytime`,
    explain: `A ${run} reads its ${loadout} once, when it starts. After a ${sections.loadoutSync} writes to a machine, its ${node} is marked until the next reboot.`,
    waits: `a ${node} waits for a reboot`,
    blockHerdr: `HERDR ${entities.node.one} · NO REMOTE REBOOT`,
    blockOffline: messages.node.offline,
    blockReading: `READING ${entities.node.one}…`,
    blockOld: "UPDATE DECK-SERVER FIRST",
    noteWindows: `Executing ${runs} are aborted, then every ${run} resumes where it left off.`,
    note: `${runs.replace(/^./, (c) => c.toUpperCase())} on standby reload at once, executing ones after their turn. Every ${run} resumes where it left off.`,
    noAnswer: `the ${node} did not answer after the reboot`,
  },

  ice: {
    about: `each ${node} checks every command of its ${runs} before it executes`,
    explain: `deck-server checks each command a ${run} gives, in every PERMISSION MODE, BYPASS included. DENY refuses it and locks the ${run}: only reading tools work until you write in it. ASK waits for your ${verbs.allow} in the ${run}. Own rules go in the file shown for each ${node}.`,
    toggle: (name: string) => `ICE on ${name}`,
    rule: (id: string, on: boolean) => `rule ${id} ${on ? "on" : "off"}`,
    deny: verbs.deny,
    ask: "ASK",
    locked: `LOCKED ${entities.run.many}`,
    unlock: "UNLOCK",
    unsupported: `no ICE on this ${node} · update deck-server`,
    unreachable: (e: string) => `${messages.node.offline} · ${e}`,
    file: (f: string) => `own rules: ${f}`,
  },

  cyberware: {
    about: `plugins of each ${node}, executed by it`,
    explain: `A plugin is a folder on that machine with herdr-plugin.toml (Herdr's plugin format): commands at start, on events of ${runs} and tabs, and its own actions. It reaches the ${node} through HERDR_SOCKET_PATH, the same API Deck uses. How to write one: docs/plugins.md.`,
    toggle: (name: string) => `plugin ${name}`,
    none: "NO PLUGINS",
    path: "folder of the plugin on that machine",
    install: "INSTALL",
    remove: verbs.remove,
    log: "LOG",
    unsupported: `no plugins on this ${node}`,
    unreachable: (e: string) => `${messages.node.offline} · ${e}`,
  },

  updates: {
    about: `this Deck and each ${node}`,
    channel: "CHANNEL",
    stable: "STABLE — field-tested releases",
    preview: "PREVIEW — early builds, straight off the bench",
    explain: `Deck and each deck-server check their channel every few minutes. Nothing installs until you say so. Back on STABLE, a newer PREVIEW build can be rolled back to the last stable release.`,
    local: "DECK · THIS COMPUTER",
    noNodes: `no ${link} to a deck-server`,
    check: "CHECK NOW",
    checking: "CHECKING…",
    current: "UP TO DATE",
    offer: (version: string, older: boolean) => `${older ? "STABLE RELEASE" : messages.update.available}${version ? ` · v${version}` : ""}`,
    rollBack: "ROLL BACK",
    failed: (e: unknown) => `${messages.update.failed} · ${String(e)}`,
    checkFailed: "CHECK FAILED",
    noRelease: "NO RELEASE IN THIS CHANNEL YET",
    localBuild: "LOCAL BUILD · NO UPDATES",
    devBuild: "DEV BUILD · INSTALLS NOTHING",
    off: "UPDATES OFF",
    oldNode: "OLDER BUILD · UPDATES ITSELF, THEN JOINS THE CHANNEL",
    deckEffect: "Deck closes, installs and starts again",
    nodeEffect: `${runs} keep going`,
  },

  daemons: {
    executing: states.executing, complete: states.complete, failed: states.failed,
    none: `${empty.daemons} in this ${run} yet`,
    noneExecuting: `no ${daemon} is executing now`,
    noneComplete: "none complete yet",
    noneFailed: "none failed or terminated",
    initializing: `${messages.daemon.initializing}…`,
  },

  comms: {
    uploadFailed: `a file could not be uploaded: remove it (×) and attach it again`,
    deckOnly: `${entities.attachment.words} need a ${run} on a deck-server ${node}`,
    tooOld: `this ${node}'s deck-server is too old to take files; it gets them after its next update`,
    tools: (n: number) => `${n} TOOL${n > 1 ? "S" : ""} ${states.executing}`,
    toolsMicro: (n: number) => `${plural(n, "tool")} executing`,
    executing: `${states.executing}…`,
    modeHint: `permission mode of this ${run}`,
    modelHint: `model of this ${run}`,
    abort: `■ ${actions.run.abort}`,
    abortHint: "abort the turn (Esc)",
    abortKey: verbs.abort.toLowerCase(),
    daemons: (executing: number, total: number) => `◇ ${sections.daemons} ${executing ? `${executing}/${total}` : total}`,
    daemonsHint: `${daemons} of this ${run}: show or hide the panel`,
    noModels: `the ${run} has not listed its models yet`,
    none: `· ${empty.messages} · new ${run} ·`,
    noneHint: `: ask it anything there. To work in a repository, open it with + next to ${sections.runs}.`,
    turnComplete: states.complete.toLowerCase(),
    exited: (detail: string) => `· Claude exited (${detail}) · resuming the ${run} ·`,
    linkLost: (e: string) => `· ${linkStates.lost}: ${e} · restoring the ${link} ·`,
    connecting: `· ${linkStates.establishing} ·`,
    terminalInput: `▲ ${states.inputRequired} — a prompt or a question is on the terminal · click to open TERM`,
    asks: states.inputRequired,
    attach: `${verbs.add.toLowerCase()} ${attachment} (or drop files here, or paste a copied file)`,
    failed: states.failed,
    back: `back to ${sections.comms}`,
    allowAlwaysHint: `allow, and don't ask again for this in this ${run}`,
  },

  quickhacks: {
    add: actions.quickhack.slot,
    addButton: verbs.slot,
    addHint: "slot a skill or command",
    stepNode: node,
    stepDaemon: daemon,
    loadoutReady: `its ${loadout}`,
    loadoutUnread: `${loadout} not read yet`,
    execute: (name: string) => `${actions.quickhack.execute} /${name}`,
    stages: {
      workspace: "space open",
      shell: messages.run.initializing.toLowerCase(),
      agent: `${run} on standby`,
      prompt: messages.quickhack.executing.toLowerCase(),
    },
    failed: (name: string, e: unknown) => `${messages.quickhack.failed}: ${name}: ${String(e)}`,
    show: `show ${sections.quickhacks}`,
    rail: sections.quickhacks.split("").join(" "),
    none: `▞ ${empty.quickhacks}`,
    noneHint: `+ ${verbs.slot} picks a skill or command from the ${loadout}`,
    missingHint: `— not in this ${node}'s ${loadout}`,
    missing: `NOT IN THIS ${entities.loadout.one}`,
    unslotHint: actions.quickhack.unslot.toLowerCase(),
    argsHint: "arguments (optional) · Enter executes · Shift+Enter newline",
    argsNote: (where: string) => `a new ${where} ${run} starts with this prompt`,
    executeButton: verbs.execute,
  },

  signIn: {
    noIdentity: `This machine has no Claude ${identity} for the ${run}. Sign in once; the ${identity} stays on this machine.`,
    another: `Sign in to add another Claude ${identity} on this machine. It is kept next to the others; switch to it in ${sections.identities}.`,
  },

  vault: {
    none: `${empty.activeLinks}. The ${sections.keyVault} lives on a ${node}'s machine.`,
    unsaved: `Unsaved ${sections.keyVault} changes: SAVE or RELOAD first.`,
    noTarget: `no ${link} to another machine`,
  },
  connections: {
    none: `${empty.activeLinks}. ${sections.connections} live on a ${node}'s machine.`,
  },

  newTab: {
    claude: `claude — a new ${run}`,
  },
  openRepo: {
    asking: `▞ ASKING THE ${entities.node.one} FOR ITS FOLDERS…`,
    abortClone: `${verbs.abort} CLONE`,
  },

  addNode: {
    title: actions.node.add,
    about: "› a machine over your SSH setup, through deck-server bridge there",
    busy: `Signing in over SSH, scanning for ${nodes}, pinging each through the bridge…`,
    found: (n: number) => `${n} ${n === 1 ? entities.node.one : entities.node.many} DETECTED`,
    pick: (name: string) => `establish ${link} to ${name}`,
    linked: `${link} active`,
    adding: `${linkStates.establishing}…`,
    ok: `${verbs.add} · ${actions.link.establish}`,
  },

  config: {
    none: empty.activeLinks,
    removeMachineHint: (m: string) => `remove ${m} and all its ${nodes}`,
    removeMachineConfirm: (m: string) => `close the ${link} and forget every ${node} on ${m}`,
    toggleLink: (name: string) => `${link} to ${name}`,
    nodeName: `${node} name`,
    terminateHint: `shut this ${node} down: its ${runs} and terminals end`,
    terminateConfirmHint: `shut the ${node} down now — every ${run} and terminal in it ends`,
    terminateConfirm: `${actions.node.terminate}?`,
    identitiesAbout: `auto-switch: when the active ${identity} reaches its 5h or 7d ${quota}, switch to the next one`,
    unmanaged: `${identities} are not managed on this ${node}`,
    autoSwitchLabel: (name: string) => `switch ${identities} on ${name} automatically at the ${quota}`,
    autoSwitchNode: `the ${node} switches by itself, also while Deck is closed`,
    autoSwitchDeck: `kept in Deck; the ${node} will take this over after it updates`,
    noIdentities: (name: string) => `${empty.identities} on ${name}`,
    order: `ORDER · top first · the switch takes an ${identity} out of auto-switching`,
    autoSwitchTo: `auto-switch to this ${identity}`,
    names: `Names: right-click one in the ${sections.identities} panel → ${actions.identity.rename}. Names are kept on this computer; order and auto-switch on each deck-server (in Deck until an older one updates).`,
    alertsAbout: `${runs} on every linked ${node} · only for a ${run} you are not looking at`,
    alertInput: states.inputRequired,
    alertInputLabel: `alert when a ${run} requires input`,
    alertInputHint: "a question or a permission prompt is waiting",
    alertDone: messages.run.complete,
    alertDoneLabel: `alert when a ${run} finishes its turn`,
    alertDoneHint: `a ${run} finished its turn`,
    alertSound: `play a sound with ${entities.alert.words}`,
    alertsNote: `Windows shows the ${entities.alert.word}; clicking it brings Deck to the front on that ${run}. Herdr's own sounds, same as in its TUI.`,
    commsAbout: `what every new ${run} starts with · CLI DEFAULT leaves it to Claude Code`,
    commsNote: `Applied once, when a new ${run} opens on a deck-server. A ${run} already open keeps what it has; its header pickers still change it.`,
    nodesSummary: (linked: number, online: number, found: number, scanning: boolean) =>
      `${count(linked, "link")} · ${online} online${found ? ` · ${found} detected` : ""}${scanning ? " · scanning…" : ""}`,
    rescan: actions.nodes.rescan,
    noNodes: `${empty.nodes}. Start Herdr or deck-server here, or + ${actions.node.add}.`,
    scanning: `${messages.node.scanning}…`,
    detected: "DETECTED, NO LINK",
    addNode: actions.node.add,
  },

  alerts: {
    input: (where: string) => ({ title: states.inputRequired, body: `${where} — waiting for an answer` }),
    complete: (where: string) => ({ title: messages.run.complete, body: `${where} — finished its turn` }),
    quotaSwitched: (where: string, from: string, to: string, continued = 0) =>
      `${where}: ${from} reached its ${quota} → ${to}${continued ? ` · ${count(continued, "run")} will resume` : ""}`,
    quotaDepleted: (where: string, from: string, until: string | null) => `${where}: ${from} reached its ${quota} and no other ${identity} has room${tail(until && `until ${until}`)}`,
  },

  nodeErrors: {
    noBridge: `deck-server is not installed on that machine (or is too old to have a bridge). Every ${node} there is reached through it.`,
    elevated: `The ${node} runs as administrator. Start it with --allow-unelevated-clients or set [server] allow_unelevated_clients.`,
    noAnswer: `Nothing answers at this address. Start the ${node}, or check the path.`,
    timeout: `The ${node} did not answer in time. It may be busy or hung.`,
  },

  fault: (e: string) => `◇ DECK ${states.flatlined} — ${e}`,
} as const;
