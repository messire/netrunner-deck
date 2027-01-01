/**
 * App-owned sentences, hints and composed labels that use the lexicon's
 * words, grouped by the surface that shows them. Components take the
 * complete text from `wording`, which follows the active lexicon set; a
 * sentence with no canonical word may stay next to its markup. Rules:
 * docs/lexicon.md.
 *
 * Every set gets the same sentences, built here from its own words, with the
 * same symbols and the same letter case per slot: case and symbols belong to
 * the surface, not to a set.
 */
import type { LexiconId } from "../appearance";
import { LEXICON_SETS, activeLexicon, cached, live, lexiconFor } from "./index";
import { countIn, plural, type EntityKey, type Terms } from "./terms";

/** `x` after a separator, or nothing. */
const tail = (x: string | null | undefined | false, sep = " · ") => (x ? `${sep}${x}` : "");
const path = (...names: string[]) => names.join(" › ");
const WAITS = "waiting for an answer", FINISHED = "finished its turn";
/** `Runs` at the start of a sentence. */
const cap = (s: string) => s.replace(/^./, (c) => c.toUpperCase());

/** Pure. The sentences of one set. */
export function buildWording(t: Terms) {
  const { actions, empty, entities, flavor, linkStates, messages, sections, states, verbs, phrases } = t;
  const count = (n: number, key: EntityKey) => countIn(t, n, key);
  const { word: run, words: runs } = entities.run;
  const { word: identity, words: identities } = entities.identity;
  const { word: node, words: nodes } = entities.node;
  const { word: agent, words: agents } = entities.agent;
  const { word: daemon, words: daemons } = entities.daemon;
  const { word: loadout } = entities.loadout;
  const { word: task, words: tasks } = entities.task;
  const { word: link } = entities.link;
  const { word: quota } = entities.quota;
  const { word: attachment } = entities.attachment;
  /** Lower-case words for prose. */
  const executing = states.executing.toLowerCase();
  const reboot = verbs.reboot.toLowerCase();
  const onStandby = phrases.onStandby;

  return {
    common: {
      /** The gear and other ways into a subsection: `DECK CONFIG › NODES`. */
      configPath: (section: string) => path(sections.deckConfig, section),
      noLinks: empty.activeLinks,
      thisNode: `this ${node}`,
      connecting: `${linkStates.establishing.toLowerCase()}…`,
      scanning: `${phrases.scanning}…`,
      nothingMatches: "NOTHING MATCHES",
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
      telemetry: `what the model calls of your ${nodes} cost`,
      updates: `${messages.update.available} (${sections.updates})`,
      /** The menu of the sections the bar has no room for, and the window's buttons (accessible names). */
      more: "more sections",
      minimize: "minimize", maximize: "maximize", close: "close",
      config: `${sections.deckConfig} (Ctrl+,)`,
      configState: (down: boolean, found: boolean, rebootWaits: boolean, update: boolean) =>
        `${sections.deckConfig}${down ? ` — a ${node} is offline` : ""}${found ? ` — new ${node} ${phrases.detected.toLowerCase()}` : ""}${rebootWaits ? ` — a ${node} waits for a ${reboot}` : ""}${update ? ` — ${messages.update.available.toLowerCase()}` : ""}`,
      rebootPending: `${loadout} ${states.synced.toLowerCase()}: a ${node} waits for a ${reboot} (${sections.rigControl})`,
      allOffline: (many: boolean) => `${many ? entities.node.many : entities.node.one} ${states.offline}`,
      pulse: `${agents}: ${executing} / total`,
      afterlife: (sign: string) => (sign ? `▞ ${sign} ▚` : ""),
    },

    keys: {
      identity: entities.identity.one,
      input: (waiting: number) => `${states.inputRequired}${waiting ? ` · ${waiting}` : ""}`,
      menu: `SPACE · TAB · ${entities.agent.one}`,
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
      found: `${phrases.detected}, NO ${entities.link.one}`,
      noAccess: "no access",
      establish: `+ ${actions.link.establish}`,
      manage: `${sections.nodes}…`,
    },

    sidebar: {
      modeHint: {
        closed: `collapsed · click: active ${runs} only`,
        active: `active ${runs} only · click: show everything`,
        all: "everything · click: collapse",
      },
      none: empty.activeRuns,
      /** Orchestrators: MAIN is the server's name for the flag, the same in every set. */
      mainHint: `MAIN ${run}`,
      /** RUNS has two views (#50): MAIN chats and their workers, or the repository tree. */
      views: {
        label: `${sections.runs} view`,
        orchestrators: "ORCHESTRATORS",
        repositories: "REPOSITORIES",
        orchestratorsShort: "ORCH",
        repositoriesShort: "REPOS",
        orchestratorsHint: `MAIN ${runs} and ${runs} nobody started`,
        repositoriesHint: `repositories › worktrees › ${runs} and terminals`,
      },
      orchestra: {
        header: (mains: number) => `MAIN ${runs} on this ${node}: ${mains} · click to fold / unfold`,
        attention: (n: number) => `${n} ${n === 1 ? run : runs} ${states.inputRequired.toLowerCase()} or ${states.failed.toLowerCase()} · click: list`,
        progress: (busy: number, total: number) => `${busy} of ${total} ${runs} under it ${states.executing.toLowerCase()}`,
        expand: `show the ${sections.activityMatrix}`,
        collapse: `hide the ${sections.activityMatrix}`,
        gridFold: `fold / unfold the grid (the list below stays)`,
        orphans: "NO OWNER",
        orphansHint: `${runs} whose owner is gone`,
        empty: `no ${runs} started by it yet`,
        noMains: `no MAIN ${run} on this ${node}`,
        noMainsHint: `+ NEW MAIN starts one, or right-click a ${run} › MAKE MAIN`,
        newMain: `+ ${verbs.new} MAIN`,
        newMainHint: `new ${run} that hands work to the ${runs} it starts (pick a folder)`,
        newRunHint: `new ${run} in a folder of this ${node}`,
        standalone: `STANDALONE ${entities.run.many}`,
        standaloneHint: `${runs} nobody started and not MAIN`,
        more: (n: number) => `+ ${n} MORE`,
        less: "SHOW LESS",
        find: `find a ${run} by name or path`,
        legendHint: "click: only these · again: all",
        mainFailed: (name: string, e: string) => `MAIN not set on ${name}: ${e}`,
        retryMain: "SET MAIN AGAIN",
        toMain: "MAIN",
        toMainHint: (name: string, where: string) => `back to MAIN ${name}${where ? ` · ${where}` : ""}`,
        toMainGone: `the MAIN of this ${run} is closed or out of reach: there is nothing to go back to. It stays under NO OWNER`,
        unknown: states.unknown,
      },
      newRun: `+ ${actions.run.new}`,
      newRunHint: `new ${run} in this worktree (tab.create)`,
      waiting: (n: number) => `${states.inputRequired} · ${n}`,
      waitingWord: states.inputRequired.toLowerCase(),
      runWord: run,
      connecting: `${linkStates.establishing.toLowerCase()}…`,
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
      relogin: "SIGN-IN LOST · SIGN IN AGAIN",
      reloginHint: `the stored sign-in of this ${identity} no longer works: sign in again, the name stays`,
      quotaReset: `${quota} resets in`,
    },

    /** Moving between sessions (src/nav.ts). */
    nav: {
      back: "BACK",
      backHint: (name: string) => `back to ${name}`,
      bookmarks: "BOOKMARKS",
      mark: "BOOKMARK",
      unmark: "REMOVE BOOKMARK",
      markHint: `keep this ${run} at the top of the sidebar`,
      closedHint: (until: string) => `kept until ${until}, back when the ${run} is restored`,
      offerHint: (name: string) => `${verbs.open.toLowerCase()} ${name}`,
      dropOffer: "dismiss",
      tabs: "tabs of this space",
      tabHint: "right-click: tab actions",
      newTab: "new tab",
      newTabHint: "new tab in this space (tab.create)",
      latest: "LATEST",
      latestHint: "go to the last message",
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
      makeMain: "MAKE MAIN",
      unsetMain: "UNSET MAIN",
      mainHint: `hands work to the ${runs} it starts`,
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
      noLinks: `${empty.activeLinks} — ${path(sections.deckConfig, sections.nodes)}`,
      autoSwitch: (e: unknown) => `auto-switch: ${String(e)}`,
      removeIdentity: (e: unknown) => `remove ${identity}: ${String(e)}`,
      groupHasWorktrees: "space has linked worktrees — right-click again and confirm to close the group",
      archiveHasWorktrees: `space has linked worktrees — use ${verbs.close} · ${verbs.archive} + WORKTREES to close the group`,
      pulled: (n: number, repo: string, branch: string) => `pulled ${plural(n, "commit")} into ${repo} · ${branch} — see ${sections.uplink}`,
      noConversation: `this ${run} has no conversation yet — nothing to transfer`,
      noInput: `no ${agent} requires input`,
      noSavedPath: `the ${node} did not say where the file was saved`,
      noReason: "no reason given",
      olderNode: "deck-server on that machine is older than this Deck: update it to see this here",
    },

    transfer: {
      hackMoved: (hack: string, move: boolean, to: string, missing: boolean) =>
        `/${hack} ${move ? "moved" : "copied"} to ${to}${missing ? ` — not in its ${loadout} yet: copy the skill there too (${path(sections.loadout, "PERSONAL", "COPY TO")})` : ""}`,
      running: "a transfer is already running",
      /** The start button after a failed run. */
      again: (move: boolean) => `${move ? verbs.move : verbs.copy} AGAIN`,
      done: (o: { move: boolean; name: string; from: string; to: string; path: string; branches: number; runs: number; left?: string }) =>
        `${o.move && !o.left ? "Moved" : "Copied"} ${o.name} to ${o.to} (${o.path}): ${plural(o.branches, "branch", "branches")}, ${count(o.runs, "run")}, opened there${o.left ? `. ${o.from} was not emptied: ${o.left}` : `${o.move ? `; removed from ${o.from}` : ""}.`}`,
      olderSource: "deck-server there is older than this Deck and cannot tell whether something changed since",
      onlyJoined: "the repository was already on the other side, and only the branches with a worktree joined it",
      ignoredGo: "Ignored files (.env, local databases) do not travel and are deleted too.",
      doneTitle: `TRANSFER ${states.complete}`,
      phase: { complete: "Complete" },
      stopped: `${states.failed.toLowerCase()}`,
      finished: `${states.complete.toLowerCase()}`,
      noConversation: "no conversation yet — nothing to transfer",
      noRuns: `${empty.runs} in this branch — only the branch goes`,
      runFallback: run,
      plan: (branches: number, n: number) =>
        `${plural(branches, "branch", "branches")} · ${count(n, "run")} · full history, uncommitted and untracked changes (not ignored build output)`,
      busy: (names: string, n: number) =>
        `${names} ${n > 1 ? "are" : "is"} busy — wait until ${n > 1 ? "they are" : "it is"} ${onStandby} (or ${verbs.abort.toLowerCase()} ${n > 1 ? "them" : "it"}) and try again`,
      removesRepo: (name: string, after: string) => `This removes the repository ${name}, all its worktrees and ${runs} ${after}.`,
      runs: (n: number) => count(n, "run"),
    },

    loadout: {
      personalTitle: "PERSONAL",
      staysHint: "settings, MCP and hooks do not travel",
      running: `a ${loadout} transfer is already running`,
      noLink: `no ${link} to that ${node}`,
      /** `skipped`, `partly`, `rest`: the items by name; a COPY removes nothing and names only what is incomplete. */
      transferred: (o: { move: boolean; left?: string; from: string; to: string; gone: number; copied: number; renamed: number; skipped: string[]; partly: string[]; rest: string[] }) => {
        const head = !o.move || o.left ? `Copied to ${o.to}` : o.gone ? `Moved to ${o.to}` : `Nothing moved to ${o.to}`;
        const said = `${head}: ${o.copied} copied${o.renamed ? ` (${o.renamed} kept as -2)` : ""}${o.skipped.length ? `, ${o.skipped.length} skipped` : ""}.`;
        const symlinks = "a symlink inside did not travel";
        if (o.left) return `${said} ${o.from} was not emptied: ${o.left}`;
        if (!o.move) return `${said}${o.partly.length ? ` Not whole there: ${o.partly.join(", ")} (${symlinks}).` : ""}`;
        const stays = [
          o.skipped.length ? `${o.skipped.join(", ")} (skipped)` : "",
          o.partly.length ? `${o.partly.join(", ")} (${symlinks})` : "",
          o.rest.length ? `${o.rest.join(", ")} (not sent)` : "",
        ].filter(Boolean);
        return `${said}${stays.length ? ` Still on ${o.from}: ${stays.join("; ")}.` : ""}`;
      },
      transferDone: `${entities.loadout.one} TRANSFER ${states.complete}`,
      transferError: (m: string) => `${loadout} transfer: ${m}`,
      personalCrumb: `› personal ${loadout} (~/.claude)`,
      neverTravel: `settings, credentials, ${identities} and transcripts never travel`,
      catalogueHint: "what is on each machine",
      syncHint: `compare and sync the personal ${loadout} of two machines`,
      sync: sections.loadoutSync,
      scan: actions.loadout.scan,
      about: `CLAUDE.md · settings · skills · ${agents} · commands · rules · MCP, per repository`,
      classifyHint: (n: number) => `shadow claude -p (haiku) tags the ${n} untagged skills/${agents}/commands/rules and writes tags: into their frontmatter`,
      groupHint: `a group of repositories (shared with ${sections.archives})`,
      /** The filter of tags and what opens of a file (#260). */
      tags: "TAGS", tagsHint: "show only the files with one of the chosen tags", findTag: "find a tag…", chosenTags: "ONLY WITH",
      resetTags: phrases.reset, dropTag: (tag: string) => `#${tag} · click to take it off`,
      closeFile: "close the file (Esc)",
      kinds: {
        instructions: "INSTRUCTIONS", settings: "SETTINGS", skills: "SKILLS", daemons: entities.agent.many, commands: "COMMANDS", rules: "RULES", mcp: "MCP", hooks: "HOOKS", prompts: "PROMPTS",
      },
    },

    loadoutSync: {
      sameMachine: `both ${nodes} are on the same machine: pick another one`,
      older: "deck-server on one of these machines is older than this Deck: update it to sync here",
      applied: (changes: number, extra: string) => `${messages.loadout.synced} · ${changes} applied${extra}`,
      failed: (e: unknown) => `${messages.loadout.syncFailed}: ${String(e)}`,
      needTwo: `${verbs.establish.toLowerCase()} a ${link} to a ${node} on another machine to sync with it`,
      clientsHint: `make the Codex, Copilot and Gemini files again from the Claude ${loadout}, on both machines`,
      apply: (changes: number) => `${actions.loadout.sync} · ${changes}`,
      applying: `${messages.loadout.syncing}…`,
      inSync: states.synced,
      none: `no ${loadout} in this repository on either machine`,
      cloneHint: `Clone a repository to the other machine (same name) and its ${loadout} shows up here.`,
      neverIdentities: `${identities} & credentials`,
      title: (changes: number) => `${actions.loadout.sync} · ${changes}`,
      neverTravel: `settings.local.json, CLAUDE.local.md, env, credentials, ${identities} and transcripts never travel · Codex, Copilot and Gemini files are made again afterwards`,
    },

    archives: {
      summary: (shown: number, total: number | null, repos: number) => `${states.archived.toLowerCase()} ${runs} · ${shown}${total === null ? "" : ` of ${total}`} in ${plural(repos, "repo")}`,
      unnamed: phrases.unnamed,
      restored: (workspace: string | null | undefined) => `${phrases.restored}${tail(workspace)}`,
      archived: states.archived,
      deleteRunHint: "forget it and delete the transcript(s) under ~/.claude/projects",
      deleteWorktreeHint: (n: number, at: string) => `all ${count(n, "run")} + git worktree remove --force ${at}`,
      deleteRunsHint: (n: number) => `all ${count(n, "run")}; the checkout stays`,
      deleteShownHint: (n: number, hidden: number) => `${count(n, "run")} that the filter shows; ${count(hidden, "run")} it hides and every checkout stay`,
      deleteRepoHint: (name: string) => `every worktree and ${run} under ${name}; the repository's own checkout stays`,
      columnRuns: entities.run.many,
      none: empty.archivedRuns,
    },

    /** The usage report (#153). The names of its groups by the keys a node gives them. */
    telemetry: {
      metric: "what is counted",
      metrics: { tokens: "TOKENS", usd: "USD", calls: "CALLS", time: "TIME" },
      totals: { tokens: "TOTAL TOKENS", usd: "TOTAL ESTIMATE", calls: "TOTAL CALLS", time: "TOTAL TIME" },
      /** What the figure is, where its name does not say it. */
      notes: { usd: "estimate at API prices", time: "sum of all calls, parallel ones too" } as Partial<Record<string, string>>,
      groupBy: "GROUP BY",
      slices: { nodes: entities.node.many, identities: entities.identity.many, providers: "PROVIDERS", models: "MODELS", consumers: "CONSUMERS", sources: "SOURCES" },
      group: { nodes: entities.node.one, identities: entities.identity.one, providers: "PROVIDER", models: "MODEL", consumers: "CONSUMER", sources: "SOURCE" },
      heads: {
        in: "INPUT", out: "OUTPUT", cr: "CACHE READ", cw: "CACHE WRITE", total: "TOTAL", share: "SHARE", charged: "CHARGED", estimate: "ESTIMATE",
        calls: "CALLS", perCall: "TOKENS PER CALL", time: "TIME", average: "AVERAGE",
      },
      consumer: { main: "MAIN", worker: "WORKER", session: entities.run.one, construct: entities.construct.one, component: "SERVICE" } as Record<string, string>,
      source: { desktop: "DESKTOP", slack: "SLACK", api: "API", schedule: "SCHEDULE", internal: "INTERNAL" } as Record<string, string>,
      stage: {
        execution: "EXECUTION", coordination: "COORDINATION", review: "REVIEW", recheck: "RECHECK", monitoring: "MONITORING", messages: "MESSAGES", styling: "STYLING", service: "SERVICE",
      } as Record<string, string>,
      mark: { retry: "RETRY", resume: verbs.resume, compact: flavor.memoryDefrag, switch: verbs.switch } as Record<string, string>,
      unknown: states.unknown,
      other: "OTHER",
      demo: "DEMO DATA",
      /** Before the short id of a task without a title; a session, a node and an identity have their own words. */
      task: "TASK",
      /** A bot's rounds that belong to none of its tasks. */
      rounds: "ROUNDS",
      /** The calls of a conversation that no helper of it made. */
      itself: "THE CONVERSATION ITSELF",
      copyId: (name: string) => `copy the id of ${name}`,
      copied: "copied",
      /** What a bot's spend was for (#219). */
      bot: {
        heads: { runs: "TIMES IT RAN", looks: "CHECKS WITHOUT A MODEL", idle: "NOTHING NEW", results: "CONFIRMED RESULTS", perResult: "COST OF A RESULT" },
        why: { time: "ON SCHEDULE", event: "ON AN EVENT", answer: "ON YOUR ANSWER", service: "SERVICE" } as Record<string, string>,
        noWhy: `CAUSE ${states.unknown}`,
        out: {
          confirmed: "CONFIRMED", said: "REPORTED BY ITSELF", nothing: "NOTHING NEW", waits: "WAITS", failed: states.failed, stopped: "STOPPED", refused: "HELD BY A LIMIT", running: states.executing, unknown: `OUTCOME ${states.unknown}`,
        } as Record<string, string>,
        untied: "NOT TIED TO A RUN",
        parts: { cause: "BY CAUSE AND OUTCOME", task: `THE SAME BY ${entities.task.one}` },
        runs: (n: number) => plural(n, "run"),
        asked: (n: number) => `${n} asked the model`,
        lost: (n: number) => `outcome of ${n} unknown`,
        idleOf: (n: string, of: string) => `${n} of ${of} finished runs`,
        formula: (spent: string, results: string, period: string) => `= ${spent} / ${results} confirmed, ${period}, with checks and retries`,
        cacheOf: (share: string) => `of all tokens · ${share} of what was read in`,
        lateSince: (when: string) => `outcomes are noted only since ${when}`,
        notNoted: "outcomes are not noted yet",
        notAll: `not every ${node} said what its runs were for`,
        noResult: "no confirmed result",
        onlySaid: "it only reports its results itself, nothing confirms them",
        noPrice: "no price is known",
        price: "USD: estimate at API prices, not what a subscription is charged",
        tooOld: (names: string) => `${names}: its deck-server is too old to say what the runs were for`,
        /** What a program looked for of what the bot reported itself (#223); the keys are the server's. */
        proof: {
          there: (n: number) => `${n} found afterwards`,
          waiting: (n: number) => `${n} still being checked`,
          missing: (n: number) => `${n} reported but not there`,
          foreign: (n: number) => `${n} with someone else's record`,
          timeout: (n: number) => `${n} not checked in time`,
          denied: (n: number) => `${n} without access to check`,
          source: (n: number) => `${n} where the source did not answer`,
          unclear: (n: number) => `${n} with an unclear answer`,
          none: (n: number) => `${plural(n, "run")} that nothing checks`,
        } as Record<string, (n: number) => string>,
        proofOther: (n: number, code: string) => `${n} with the answer ${code}`,
        notCovered: (reasons: string) => `not every result is confirmed: ${reasons}`,
      },
      /** Bots that may spend for nothing (#225). Proposed (docs/lexicon.md). */
      waste: {
        title: "WORTH A LOOK",
        about: "Counted: runs that ended and asked the model. A hint where to look, not proof of waste, and nothing is changed.",
        price: "USD: estimate at API prices for the runs behind the sign. Not what a subscription is charged, nor what could be saved.",
        signs: {
          idle: (n: string, of: string, share: string, perDay: string) => `${n} of ${of} runs (${share}) found nothing new, ${perDay} a day`,
          again: (n: string, of: string, share: string) => `${n} of ${of} runs (${share}) repeated work that had failed or was cut`,
          failed: (n: string, of: string, share: string) => `${n} of ${of} runs (${share}) failed`,
        },
        spent: "spent on these runs",
        did: (n: number) => `${n} did something`,
        waits: (n: number) => `${n} waited`,
        looks: (n: number) => plural(n, "check without a model", "checks without a model"),
        covered: (days: string, of: number) => `covers ${days} of ${plural(of, "day")}`,
        last: (when: string) => `last seen ${when}`,
        few: (n: number) => (n ? `only ${plural(n, "finished run")}` : "no finished run"),
        late: (when: string) => `runs are noted only since ${when}`,
        unnoted: "no run noted yet",
        untied: (share: string | null) => `${share ?? "an unknown number"} of its calls belong to no known run`,
        clear: (n: number) => `no signs in ${count(n, "construct")}`,
        little: (n: number) => `too little data to tell for ${count(n, "construct")}`,
        others: (n: number) => `and ${n} more`,
        cut: (n: number) => `${count(n, "construct")} that spent less ${n === 1 ? "is" : "are"} not checked`,
        nobody: `no ${entities.construct.word} ran in this period`,
        tooOld: (names: string) => `${names}: its deck-server is too old to tell`,
        open: (name: string) => `${name}: show what its runs were for`,
      },
      refresh: verbs.refresh,
      retry: "RETRY",
      more: "MORE",
      extent: (days: number, groups: string) => `${plural(days, "DAY", "DAYS")} · ${groups}`,
      period: "PERIOD",
      earlier: "earlier", later: "later",
      /** The calendar of the period (#263): what the next press is, and which days it does not take. */
      pickFirst: "pick the first day, then the last", pickLast: "pick the last day; the same one again is one day",
      longest: (most: number) => `${most} days at most`, noFuture: "none after today",
      chart: "spend over time",
      calls: (n: number | null, shown: string) => `${shown} ${n === 1 ? "CALL" : "CALLS"}`,
      overhead: "OVERHEAD",
      unlisted: "not listed by call",
      noData: phrases.noData.toLowerCase(),
      since: (day: string) => `data since ${day}`,
      none: "no usage in this period",
      months: ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"],
      weekdays: ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"],
      /** What the nodes say they lack. */
      cover: {
        importing: (names: string) => `old conversations are still being read: ${names}`,
        behind: (n: number) => `${plural(n, "file")} not read to the end yet`,
        badLines: (n: number) => `${plural(n, "line")} could not be read`,
        noTotal: (n: number) => `${plural(n, "process", "processes")} ended without a total`,
        unlisted: (n: number) => `${plural(n, "request")} not counted as calls`,
        undecided: (n: number) => `${plural(n, "conversation")} that may not be Deck's, not counted`,
        historyGap: (amount: string) => `not in the total: ${amount} of old conversations`,
        unsettled: (amount: string) => `not in the total: ${amount} not proven`,
        attributed: (consumer: string, task: string, stage: string) => `known, by calls / tokens: consumer ${consumer}, task ${task}, stage ${stage}`,
        unknown: (parts: string) => `unknown: ${parts}`,
        amount: (n: number, tokens: string) => (n ? `${plural(n, "call")} (${tokens} tokens)` : `${tokens} tokens`),
        why: {
          before: "from before notes were kept", unseen: "without a note of who ran them", message: "begun by no message from Deck", chain: "by messages whose task nobody can tell", agent: "by helpers of an unknown kind",
          service: "of no task, made by deck-server itself", rest: "not listed by call",
        } as Record<"before" | "unseen" | "message" | "chain" | "agent" | "service" | "rest", string>,
      },
      notIncluded: (names: string) => `not included: ${names}`,
      waiting: (names: string) => `… ${names}`,
      reasons: { old: "too old", offline: states.offline.toLowerCase(), failed: "no answer" },
      noNodes: empty.activeLinks,
      cut: (n: number) => `the first ${n} rows`,
    },

    /** System Health (#169), inside TELEMETRY. Columns by the names of `wire.rs`; `about` is what a pointer that rests on one gets. */
    health: {
      views: { usage: "USAGE", health: sections.health },
      viewsLabel: "what is shown",
      pickNode: `${node} to look at`,
      range: "how far back",
      ranges: { "15m": "15 MIN", "1h": "1 H", "24h": "24 H", "7d": "7 D" } as Record<string, string>,
      detail: "DETAIL",
      detailOn: (until: string) => `DETAIL UNTIL ${until}`,
      detailHint: "measure every second for 5 minutes; it ends by itself, also when you leave this screen",
      detailOff: "measuring every second; press to end it now",
      detailFailed: (why: string) => `Detail did not start: ${why}`,

      side: { node, desk: "this computer", link } as Record<"node" | "desk" | "link", string>,
      /** A name that begins with the word already needs it no second time. */
      sideOf: { node: `the ${node}`, desk: "this computer", link: `the ${link}` } as Record<"node" | "desk" | "link", string>,
      who: { node: (name: string) => (`${name}`.toLowerCase().startsWith(node) ? name : `${cap(node)} ${name}`), desk: () => "This computer", link: () => cap(link) } as Record<"node" | "desk" | "link", (name: string) => string>,
      place: { desk: "THIS COMPUTER", transport: entities.link.one, queues: "QUEUES", server: entities.node.one, window: "WINDOW" } as Record<string, string>,
      placeHint: {
        desk: "the computer Deck runs on: CPU, memory, disk",
        transport: `the way between this computer and the ${node}: network and SSH`,
        queues: `what is held back before it can go out, here and on the ${node}`,
        server: `the machine of the ${node}: CPU, memory, disk, and how fast it handles requests`,
        window: "Deck's own window: does it draw and react in time",
      } as Record<string, string>,
      chain: "the way of a request, from here to there and back",
      state: { ok: "OK", slow: "SLOW", bad: "CRITICAL", unknown: states.unknown } as Record<string, string>,

      clear: flavor.healthClear,
      clearNote: "everything was measured, nothing was over its limit",
      partly: "NOTHING FOUND SO FAR",
      unknown: "NOT KNOWN",
      unclear: "SLOW, CAUSE NOT CLEAR",
      missing: (what: string) => `not known: ${what}`,
      problems: (n: number) => `${n} ${n === 1 ? "PROBLEM" : "PROBLEMS"} NOW`,
      lastSeen: "AS LAST SEEN",
      problemsSeen: (n: number) => `${n} ${n === 1 ? "PROBLEM" : "PROBLEMS"} WHEN LAST SEEN`,
      earlier: "EARLIER IN THIS PERIOD",
      showMore: (n: number) => `${n} MORE`,
      showLess: "FEWER",
      why: {
        lost: `no contact with the ${node}`, late: "no fresh answer from Deck itself", early: "only the short report has come, details follow",
        noData: (who: string) => `no data of ${who}`, stale: (who: string) => `only old data of ${who}`, loading: (who: string) => `data of ${who} still on their way`,
      },

      /** A finding as the start of a sentence, after `Node atlas:`. */
      found: {
        cpu: `CPU ${flavor.overloaded}`, memory: "too little memory", disk_slow: "the disk is slow", disk_full: "the disk is almost full", queue: "events pile up", handler: "requests are handled slowly",
        net: "network errors", ui: "Deck's window stutters", transport: "slow or full", link_lost: "no answer", started: "began to measure", agents: `${agents} were started`, reconnected: "contact is back",
      } as Record<string, string>,
      net: {
        here: "on this computer's side", there: `on the side of the ${node}`, both: "on both sides", unknown: "on which side is not known",
      } as Record<string, string>,
      /** What else it could be. */
      other: {
        cpu: "a busy CPU", memory: "too little memory", disk_slow: "a slow disk", disk_full: "a full disk", queue: "events held back", handler: "slow handling of requests",
        net: "a faulty network", ui: "Deck's window itself", transport: `a slow ${link}`, link_lost: `a lost ${link}`, started: "a fresh start", agents: `${agents} that just started`, reconnected: "a reconnect",
      } as Record<string, string>,
      leads: (who: string) => `${who} leads`,
      lasts: (figure: string, time: string) => `${figure} for ${time}`,
      lasted: (figure: string, time: string) => `${figure}, lasted ${time}`,
      since: (at: string) => `since ${at}`,
      shownBy: "shown by",
      limit: (x: string) => `limit ${x}`,
      couldBe: (x: string) => `could also be ${x}`,
      or: " or ",
      sure: { likely: "LIKELY", possible: "POSSIBLE", early: "EARLY" } as Record<string, string>,
      sureHint: {
        likely: "its own figures show it, and they are fresh", possible: "it fits, and so does what is named beside it", early: "only from the short report: it may change when the details come",
      } as Record<string, string>,

      cols: {
        cpu_pm: "CPU", iowait_pm: "CPU held up by the disk", load_c: "load", mem_avail_mib: "memory free", mem_used_pm: "memory in use", swap_used_mib: "swap in use",
        swap_in_bs: "read back from swap", swap_out_bs: "written to swap", swap_bs: "swap traffic",
        psi_mem_pm: "held up by memory", psi_io_pm: "held up by the disk", psi_cpu_pm: "held up by the CPU",
        disk_free_mib: "disk space left", disk_lat_us: "disk answers in", disk_queue_c: "disk jobs in line", disk_busy_pm: "disk busy", disk_rd_bs: "disk reads", disk_wr_bs: "disk writes",
        net_rx_bs: "network in", net_tx_bs: "network out", net_err: "network errors", net_drop: "packets dropped",
        own_cpu_pm: "CPU of Deck's own process", own_rss_kib: "memory of Deck's own process", own_threads: "threads of Deck's own process", own_wr_bs: "written by Deck's own process",
        q_events: "events held back", q_bytes: "held back", q_oldest_ms: "oldest held back", q_in: "events in", q_out: "events out", q_merged: "events replaced by newer ones", q_lost: "events lost",
        write_blocked_ms: "could not send for", calls_open: "open requests", calls_oldest_ms: "oldest open request", streams: "streams", conns: "clients",
        agents_active: `active ${agents}`, agents_waiting: `${agents} that need an answer`, agents_stalled: `silent ${agents}`,
        ui_lag_ms: "window late by", ui_paint_ms: "time to draw",
        talk_up: `first ${link}`, feed_up: `second ${link}`, connects: "reconnects", rtt_us: "round trip", jitter_us: "round trip varies by", beats_missed: "missed heartbeats",
        out_bytes: "not sent yet", out_flying: "sent, not confirmed", out_oldest_ms: "oldest unsent", out_blocked_ms: "could not send for", there_bytes: `not sent yet by the ${node}`, there_oldest_ms: `oldest unsent by the ${node}`,
        rx_bs: "coming in", tx_bs: "going out",
        b_age_ms: "short report's age", b_cpu_pm: "CPU", b_mem_avail_pm: "memory free", b_psi_mem_pm: "held up by memory", b_q_bytes: "held back", b_q_oldest_ms: "oldest held back", b_net_err: "network errors", b_net_drop: "packets dropped",
        run_us: "handled in", wait_us: "in line for", write_us: "answer written in", calls_way_us: "requests on the way for", gap_ms: "not measured for",
      } as Record<string, string>,
      /** A column of one group of requests. */
      colOf: (group: string, col: string) => `${group}: ${col}`,
      about: {
        cpu_pm: "of all cores together", load_c: "programs that run or want to; more than the number of cores is too much", iowait_pm: "time the CPU had nothing to do but wait for the disk",
        mem_avail_mib: "what programs can still get", mem_used_pm: "of all memory; caches count as free", swap_used_mib: "memory moved to the disk for want of room",
        swap_in_bs: "memory fetched back from the disk: every fetch is a delay", swap_out_bs: "memory moved to the disk for want of room", swap_bs: "memory moved to the disk and back: every fetch is a delay",
        psi_mem_pm: "share of the time in which some program stood still for want of memory", psi_io_pm: "share of the time in which some program stood still for the disk", psi_cpu_pm: "share of the time in which some program stood still for the CPU",
        disk_lat_us: "mean time of one operation on the busiest disk", disk_queue_c: "operations that stand in line at the busiest disk", disk_busy_pm: "share of the time in which the busiest disk had something to do",
        disk_free_mib: "on the disk with Deck's own files", net_err: "on the network card this way goes through", net_drop: "on the network card this way goes through",
        q_oldest_ms: "how long the oldest event has stood there for a client that takes nothing", q_events: "events for clients that take nothing now", q_lost: "dropped for want of room; the client asks for them again",
        write_blocked_ms: "time in which a client took nothing", calls_oldest_ms: "how long the oldest request has had no answer", agents_stalled: "in the middle of a turn, and nothing came for 3 minutes",
        ui_lag_ms: "how late a timer of Deck's window was at worst: that long it did not react", ui_paint_ms: "from asking for a picture until it was drawn",
        rtt_us: `a short question to the ${node} and back, without its work on it`, jitter_us: "difference between two round trips in a row", beats_missed: `short questions the ${node} did not answer; no count of lost packets`,
        out_bytes: `what Deck has not handed to the ${link} yet`, out_oldest_ms: `how long the oldest piece has stood in Deck before it could go out`, out_flying: "on its way, the other side has not said it came",
        run_us: `how long the ${node} worked on a request; 95 of 100 were faster`, wait_us: `how long a request stood in line on the ${node}; 95 of 100 were faster`,
        calls_way_us: `mean time of a request on the way, without the work on it here and on the ${node}`, gap_ms: "it ended because the figures did: nobody knows whether it was over",
        out_blocked_ms: "there was something to send and the other side had not confirmed enough", there_oldest_ms: `how long the oldest piece has stood on the ${node} before it could go out`,
      } as Record<string, string>,
      rtt: "both ways",
      /** A figure nobody has: why. */
      no: {
        unsupported: "this system does not tell it", denied: "Deck is not allowed to read it", failed: "reading it went wrong", none: "not measured yet", gap: "nothing was measured then", hidden: "not measured while the window is hidden",
      },

      cover: "how fresh the data are",
      age: (time: string) => `${time} old`,
      every: (time: string) => `every ${time}`,
      noneYet: phrases.noData.toLowerCase(),
      old: "OLD",
      loading: "coming in",
      gaps: (n: number, time: string) => `${plural(n, "gap")}, ${time} missing`,
      slowed: "measured less often, the machine is busy",

      charts: { cpu: "CPU", memory: "MEMORY IN USE", swap: "SWAP TRAFFIC", disk: "DISK DELAY", trip: "ROUND TRIP", queue: "HELD BACK", window: "WINDOW DELAY" } as Record<string, string>,
      chartHint: {
        cpu: "of all cores together", memory: "caches count as free", swap: "memory moved to the disk and back", disk: "time of one operation on the busiest disk", trip: `a short question to the ${node} and back`,
        queue: "how long the oldest piece has stood before it could go out", window: "how long Deck's window did not react",
      } as Record<string, string>,
      timeline: "OVER TIME",
      cursor: "point in time, arrows move it",
      latest: "latest",
      legend: { peak: "pale: the peak", limit: "dashed: the limit", gap: "hatched: no data" },
      events: "EVENTS",
      noEvents: "nothing happened in this period",
      event: {
        started: "began to measure", agents: `${agents} started`, reconnected: "contact back",
      } as Record<string, string>,
      eventOf: (who: string, what: string) => `${who}: ${what}`,
      times: (n: number) => `${n} times`,
      many: (n: number) => plural(n, "event"),
      goesOn: "goes on",

      top: "TOP",
      topWhere: "whose programs",
      topBy: "sorted by",
      by: { cpu: "CPU", rss: "RAM", io: "DISK" } as Record<string, string>,
      topWho: "PROGRAM",
      topNote: { cpu: "100% is one core", rss: "shared memory counts in each", io: "read and written, not the network" } as Record<string, string>,
      own: { node: "deck-server", desk: "Deck", link: "Deck" } as Record<"node" | "desk" | "link", string>,
      agent: agent.toUpperCase(),
      unnamed: `unnamed ${agent}`,
      procs: (n: number) => plural(n, "process", "processes"),
      seen: (n: number, hidden: number) => `${plural(n, "process", "processes")}${hidden ? `, ${hidden} not readable` : ""}`,
      noTop: "no list of programs yet",

      calls: "REQUESTS",
      callsNote: "where the time of a request goes",
      group: {
        pulse: "HEARTBEAT", act: "SEND AND ANSWER", open: `${verbs.open} ${sections.comms}`, history: "OLDER PARTS", state: "LISTS AND STATES", files: "FILES", bots: entities.construct.many, tasks: entities.task.many,
        accounts: entities.identity.many, archive: sections.archives, git: "GIT", usage: "USAGE", health: sections.health, other: "OTHER",
      } as Record<string, string>,
      heads: { group: "WHAT FOR", n: "COUNT", p95: "95% WITHIN", bad: "FAILED" },
      p95Hint: "95 of 100 were faster than this",
      part: { slot: "IN LINE", dial: "CONNECT", send: "SEND", serve: `AT THE ${entities.node.one}`, out: "HELD THERE", transport: "ON THE WAY", parse: "READ" } as Record<string, string>,
      partHint: {
        slot: "stood in line in Deck, behind other requests", dial: `until the ${link} was up`, send: "until the last byte had left Deck", serve: `the ${node} worked on it`, out: `the answer was held back on the ${node}, behind others`,
        transport: "there and back; which way took longer cannot be told", parse: "Deck read the answer",
      } as Record<string, string>,
      ofIt: (wait: string, run: string, write: string) => `of it, 95% within: in line ${wait}, handled ${run}, written ${write}`,
      tooFew: "too few to say",
      whole: "an older bridge there: only the whole time is known",
      failed: { timeouts: "no answer", cancelled: "given up", errors: "refused" },
      noCalls: "no requests in this period",
      outbox: `Not sent to the ${node} yet`,
      prio: ["stop and answer", "what you started", "what you look at", "older parts and files", "git and archives"],
      outboxOf: (what: string, size: string, time: string) => `${what}: ${size}, for ${time}`,
      outboxNone: "nothing",

      tooOldTitle: `This ${node} is too old for ${cap(sections.health.toLowerCase())}`,
      tooOld: `Its deck-server does not measure itself yet. Update it to see why it is slow. The usage report still has its figures.`,
      away: `No contact with this ${node}, and nothing is kept of it on this computer.`,
      failedView: (why: string) => `Deck could not put the picture together: ${why}`,
      retry: "RETRY",
      loadingView: "reading…",
      empty: "nothing was measured in this period",
      emptyHint: "The first figures come within a few seconds.",
      noNodes: empty.activeLinks,
      demo: "DEMO DATA",
    },

    /** Whom work can run on (#142): the providers of a node and their sign-ins. */
    providers: {
      title: "PROVIDERS",
      about: `on whose models this ${node} can work`,
      ready: "READY", off: "OFF", notInstalled: "NOT INSTALLED", notUsable: "NOT USABLE", signedOut: "SIGNED OUT",
      installHint: (version: string | null) => `Install its program on the machine of this ${node}${version ? `, version ${version} or newer` : ""}.`,
      use: (title: string, name: string) => `use ${title} on ${name}`,
      pays: "PAID BY", models: "MODELS", cannot: "CANNOT", notKnown: "NOT KNOWN IF IT CAN",
      billing: { confirmed: "SUBSCRIPTION", local: "COSTS NOTHING", unknown: "NOT KNOWN", refused: "MAY COST EXTRA" } as Record<"confirmed" | "local" | "unknown" | "refused", string>,
      billingHint: {
        confirmed: "work may start by itself", local: "work may start by itself",
        unknown: "nobody knows who pays: work starts only when you start it", refused: "a key, or credits beyond the plan: work starts only when you start it",
      } as Record<"confirmed" | "local" | "unknown" | "refused", string>,
      abilities: {
        approvals: "ask before a call", interrupt: "be interrupted", steer: "take words in mid-turn", resume: "go on after a break", rewind: "go back in a talk", model: "change its model",
        mode: "change its mode", images: "read pictures", usage: "tell its usage", limits: "tell its limits", bound: "be held to a data class", kit: "take a chosen kit",
      } as Record<string, string>,
      noModels: "none named yet", usual: "the usual one", context: (n: string) => `${n} tokens`, noImages: "no pictures",
      hasRoom: "has room", usedUp: "used up", limitUnknown: "how much is left is not known",
      until: (when: string, left: string) => `until ${when} (${left})`,
      resets: "until it starts anew",
      signOut: "SIGN OUT", sure: "SURE?",
      stale: (why: string) => `Not up to date: ${why}`,
      signIn: {
        title: (name: string) => `SIGN IN TO ${name.toUpperCase()}`,
        intro: (name: string) => `The program of ${name} signs in on that machine and keeps it there. Deck sees no password.`,
        go: "SIGN IN", starting: "ONE MOMENT…", page: "The page opened in your browser. Sign in there; Deck goes on by itself.", code: "The page opened in your browser. Enter this code there; Deck goes on by itself.",
        copyCode: "COPY CODE", copyLink: "COPY ADDRESS", waiting: "open until you finish there", lost: (why: string) => `No contact. The sign-in goes on there, Deck asks again: ${why}`, expired: "The time for this ran out. Start again.", failed: "The sign-in did not finish.",
      },
    },

    uplink: {
      summary: (n: number) => `what each PULL brought into a checkout · ${plural(n, "pull")} logged`,
      fold: "FOLD ALL", unfold: "UNFOLD ALL",
      foldHint: "only the heading of every pull shown", unfoldHint: "the commits of every pull shown",
      none: `NO PULLS YET — right-click a worktree in ${sections.runs} → PULL · UPDATE`,
    },

    rig: {
      attention: "needs attention",
      mismatch: messages.loadout.mismatch,
      rebooting: `${messages.node.rebooting}…`,
      restored: linkStates.restored,
      flatlined: (e: string) => `${states.flatlined} · ${e}`,
      rebootLabel: (name: string) => `${reboot} ${node} ${name}`,
      pendingHint: `its ${runs} still use the old ${loadout}`,
      confirm: `${actions.node.reboot}?`,
      syncedLabel: `${messages.loadout.synced}: ${reboot} the ${node}`,
      synced: messages.loadout.synced,
      syncedText: (n: number) => `The new ${loadout} is uploaded. Active ${runs} still use the old one: ${reboot} the ${n > 1 ? nodes : node} to apply it.`,
      leaveRunning: `closing this leaves the ${reboot} running`,
      anytime: `${reboot} anytime: ${path(sections.deckConfig, sections.rigControl)}`,
      reboot: (n: number) => (n > 1 ? actions.nodes.reboot : actions.node.reboot),
      about: `your ${nodes} · ${reboot} anytime`,
      explain: `A ${run} reads its ${loadout} once, when it starts. After a ${sections.loadoutSync} writes to a machine, its ${node} is marked until the next ${reboot}.`,
      waits: `a ${node} waits for a ${reboot}`,
      blockHerdr: `HERDR ${entities.node.one} · NO REMOTE ${verbs.reboot}`,
      blockOffline: messages.node.offline,
      blockReading: `READING ${entities.node.one}…`,
      blockOld: "UPDATE DECK-SERVER FIRST",
      noteWindows: `${cap(executing)} ${runs} are ${states.aborted.toLowerCase()}, then every ${run} resumes where it left off.`,
      note: `${cap(runs)} ${onStandby} reload at once, ${executing} ones after their turn. Every ${run} resumes where it left off.`,
      noAnswer: `the ${node} did not answer after the ${reboot}`,
    },

    ice: {
      about: `each ${node} checks every command of its ${runs} before it executes`,
      explain: `deck-server checks each command a ${run} gives, in every PERMISSION MODE, BYPASS included. DENY refuses it and locks the ${run}: only reading tools work until you write in it. ASK waits for your ${verbs.allow} in the ${run}. Own rules go in the file shown for each ${node}.`,
      toggle: (name: string) => `${sections.ice} on ${name}`,
      rule: (id: string, on: boolean) => `rule ${id} ${on ? "on" : "off"}`,
      deny: verbs.deny,
      ask: "ASK",
      locked: `LOCKED ${entities.run.many}`,
      unlock: "UNLOCK",
      unsupported: `no ${sections.ice} on this ${node} · update deck-server`,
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
      state: { running: states.executing, failed: states.failed },
      unsupported: `no plugins on this ${node}`,
      unreachable: (e: string) => `${messages.node.offline} · ${e}`,
    },

    persona: {
      about: "how the bot's messages sound, nothing else",
      explain: `Applied to every message its plugins send as the bot, right before it goes out, on this machine's subscription. ${cap(runs)}, their instructions and what you read in Deck never change. It gets the circumstances of the message as facts (whose bot it is, who it writes to, whether it is its first message in a thread); what to make of them is up to its text. Code, numbers, URLs, quotes, tables, lists and headings stay as they are; what gets no answer in 5 seconds goes out plain. What ${sections.constructs} send does not have it yet.`,
      toggle: (name: string) => `persona of ${name}`,
      text: "persona instructions, Markdown",
      placeholder: "Who the bot is and how it speaks: character, manner, words it likes, how it greets and signs off.",
      empty: "On, but without a text: messages go out plain.",
      off: "OFF: this text is saved, but messages go out plain. The switch above turns it on.",
      expand: "EXPAND",
      revert: "REVERT",
      save: "SAVE",
      close: "CLOSE",
      unsavedHint: "unsaved changes · SAVE or REVERT",
      unsaved: "Unsaved persona: SAVE or REVERT first.",
      failure: (at: string, why: string) => `${at} · a message went out without the persona: ${why}`,
      preview: "PREVIEW",
      previewing: "…",
      previewAbout: "with the text above, saved or not; nothing is sent",
      message: "a message to try it on",
      scene: "circumstances of the message",
      scenes: {
        owner: "DIRECT, TO THE OWNER", colleague: "DIRECT, TO A COLLEAGUE", first: "FIRST IN A THREAD",
        reply: "LATER IN A THREAD", automatic: "AUTOMATIC NOTICE", delegated: "ASKED FOR BY THE OWNER",
      },
      facts: "The persona was told:",
      sample: "The build failed: 3 of 240 tests did not pass. The new library version is probably the cause, but this is not confirmed yet.\nI put the old version back and started the check again, see `npm test`.",
      original: "ORIGINAL",
      styled: "AS THE BOT",
      tooSlow: "This took longer than 5 seconds: in a real message the parts that come later stay plain.",
      allPlain: (why: string) => `Stays plain: ${why}`,
      partPlain: (part: string, why: string) => `This part stays plain, ${why}: ${part}`,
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
      botsStop: (names: string) => `It cannot read these bots; they stand still until a newer release is back: ${names}`,
      botsClosed: (why: string) => `The bots could not be made ready for it; those it cannot read stand still until a newer release is back: ${why}`,
      /** Deck did not begin the update of a deck-server (#160): why, what is open there, what to do. */
      postponed: {
        label: "UPDATE POSTPONED",
        stops: "Nothing was stopped. This deck-server is an older one that stops for its update: messages that wait, open requests and running turns would be lost, and so would a message that comes meanwhile.",
        older: "Nothing was stopped. The older release does not take over messages that wait, open requests and running turns.",
        unknown: `Nothing was stopped. The ${node} does not say for every ${run} what is unfinished.`,
        turns: (names: string) => `turns that run: ${names}`,
        holds: (names: string) => `open requests: ${names}`,
        away: (names: string) => `no ${link} to: ${names}`,
        letEnd: "Let the turns end and answer the open requests.",
        quiet: `Let nobody write there until it is done: close every other Deck, pause the ${entities.construct.words}.`,
        byHand: "On that machine, each after the one before said that it is done: deck-server stop, deck-server update, deck-server start (Windows: %LOCALAPPDATA%\\deck-server\\bin).",
        again: "Try the update again.",
        closeAway: `Close a ${run} that stays without a ${link}.`,
      },
    },

    daemons: {
      executing: states.executing, complete: states.complete, failed: states.failed,
      none: `${empty.daemons} in this ${run} yet`,
      noneExecuting: `no ${daemon} is ${executing} now`,
      noneComplete: "none complete yet",
      noneFailed: `none failed or ${states.terminated.toLowerCase()}`,
      initializing: `${messages.daemon.initializing}…`,
    },

    comms: {
      uploadFailed: `a file could not be uploaded: remove it (×) and attach it again`,
      deckOnly: `${entities.attachment.words} need a ${run} on a deck-server ${node}`,
      tooOld: `this ${node}'s deck-server is too old to take files; it gets them after its next update`,
      toolsMicro: (n: number) => `${plural(n, "tool")} ${executing}`,
      executing: `${states.executing}…`,
      modeHint: `permission mode of this ${run}`,
      modelHint: `model of this ${run}`,
      pending: { sending: "TRANSMITTING…", queued: "QUEUED · waits for the turn", taken: "RECEIVED", failed: "NOT DELIVERED", unsure: "NOT CONFIRMED" } as Record<"sending" | "queued" | "taken" | "failed" | "unsure", string>,
      /** The link broke before the answer: nobody knows whether it arrived. */
      unsureHint: `the ${link} broke before the answer: look above whether it arrived, then send it again or drop it`,
      unsure: `not confirmed: the ${link} broke before the answer`,
      pendingDrop: "DROP",
      /** A message without words: its pictures. */
      images: (n: number) => `${n} × image`,
      /** Why a question cannot be answered now. */
      askHeld: {
        offline: `the ${node} does not answer; this can be answered once it is back`,
        stale: `as last seen; this can be answered once the ${node} has confirmed it`,
        away: "Claude is not connected yet; this can be answered once it is",
      } as Record<"offline" | "stale" | "away", string>,
      askLoading: "loading the question…",
      pendingRetry: "RESEND",
      /** What a page of the history leaves out until it is looked at. */
      leftOut: {
        text: (size: string) => `LONG TEXT · ${size}`, line: (size: string) => `LONG ENTRY · ${size}`, picture: (size: string) => `PICTURE ${size}`,
        hint: "load it", notPicture: "this is no picture", loading: "loading…", failed: (e: string) => `could not be loaded: ${e}`,
      },
      /** The send button beside the input (#38): its key cap and its action. */
      sendKey: "ENTER",
      send: "SEND",
      pendingEdit: "EDIT",
      editing: "EDITING A SENT MESSAGE · Enter sends it in its place, what followed it is dropped",
      editCancel: "cancel (Esc)",
      editStuck: `the ${run} did not stop; try again`,
      editHint: "change this message and send it again in its place; the replies after it are dropped",
      abort: actions.run.abort,
      abortHint: `${verbs.abort.toLowerCase()} the turn (Esc)`,
      abortKey: verbs.abort.toLowerCase(),
      daemons: (executing: number, total: number) => `${sections.daemons} ${executing ? `${executing}/${total}` : total}`,
      daemonsHint: `${daemons} of this ${run}: show or hide the panel`,
      noModels: `the ${run} has not listed its models yet`,
      none: `· ${empty.messages} · new ${run} ·`,
      noneHint: `: ask it anything there. To work in a repository, open it with + next to ${sections.runs}.`,
      turnComplete: states.complete.toLowerCase(),
      exited: (detail: string) => `· Claude exited (${detail}) · resuming the ${run} ·`,
      linkLost: (e: string) => `· ${linkStates.lost}: ${e} · restoring the ${link} ·`,
      connecting: `· ${linkStates.establishing} ·`,
      terminalInput: `${states.inputRequired} — a prompt or a question is on the terminal · click to open TERM`,
      asks: states.inputRequired,
      askFrom: (name: string) => `${states.inputRequired} · ${name}`,
      askFromHint: `asked by a ${run} this one started; your answer goes to that ${run}`,
      /** Reports of the runs a MAIN started, and the user's answer to one (ADR 0012). */
      reply: "REPLY",
      replyHint: (title: string) => `answer here; it goes to ${title}`,
      replyTo: "REPLY TO",
      dropReply: "stop replying, keep the text",
      /** An answer to a message of the chat itself (#145), where answers to other runs stand beside it. */
      replyMain: "REPLY TO MAIN",
      replyHere: `REPLY TO THIS ${entities.run.one}`,
      replyMoved: `not sent: this tab shows another ${run} now`,
      replyNotRead: (e: string) => `not sent: the quoted message could not be loaded: ${e}`,
      replyBusy: "a sent message is being changed in the input: send it or cancel first",
      replyHeld: "the input answers or changes another message now",
      replyClosed: (title: string) => `not sent: ${title} is ${phrases.closed.toLowerCase()}`,
      openRun: `${verbs.open} ${entities.run.one}`,
      openRunHint: `go to this ${run}'s tab`,
      closeRun: actions.run.close,
      closeRunHint: `${verbs.close.toLowerCase()} only this ${run}; its worktree stays`,
      restoreRun: actions.run.restore,
      restoreRunHint: `bring this ${run} back with its conversation`,
      restoreGone: `the conversation of this ${run} is not on that machine any more`,
      runClosed: phrases.closed,
      runBusy: { closing: `${verbs.close}…`, restoring: `${verbs.restore}…` } as Record<"closing" | "restoring", string>,
      stopTitle: actions.run.close,
      stopText: (title: string) => `${title} is still working. Closing it stops the work.`,
      stopConfirm: `${verbs.abort} · ${verbs.close}`,
      report: {
        completed: "finished, with nothing to say", failed: "the turn ended on an error", blocked: "waits for your answer", closed: `the ${run} was closed`, handed: "the task was handed on",
      } as Record<"completed" | "failed" | "blocked" | "closed" | "handed", string>,
      reportMore: "DETAILS",
      reportLess: "HIDE DETAILS",
      attach: `${verbs.add.toLowerCase()} ${attachment} (or drop files here, or paste a copied file)`,
      failed: states.failed,
      back: `back to ${sections.comms}`,
      allowAlwaysHint: `allow, and don't ask again for this in this ${run}`,
    },

    /** The strip and the panels at the window's right (#74). */
    dock: {
      strip: "side panels",
      pin: "pin the panel",
      pinHint: "keep it open when you click elsewhere",
      unpinHint: "let it close when you click elsewhere",
      close: "close the panel",
      pinDaemonsHint: (pinned: boolean) => (pinned ? `let it give way to ${sections.constructs}` : `keep it beside ${sections.constructs}`),
    },

    /** The bots' cards (#76). */
    constructs: {
      /** The wish was sent to that MAIN, and the link broke before the answer. */
      unsure: (main: string) => `Not confirmed: the ${link} broke before the answer. Look in ${main} whether it arrived.`,
      unsureOpen: `${verbs.open} MAIN`, unsureThere: "IT IS THERE", unsureAgain: "NOT THERE: SEND IT AGAIN",
      groups: { active: states.active, paused: "PAUSED", failed: states.failed, unknown: "UNKNOWN", stopped: "STOPPED" } as Record<"active" | "paused" | "failed" | "unknown" | "stopped", string>,
      nFailed: (n: number) => `${n} failed`,
      nAsking: (n: number) => `${n} ${n === 1 ? "waits" : "wait"} for you`,
      every: (period: string) => `Every ${period}`,
      live: "Live",
      onEvent: "On an event",
      neverSeen: `no contact with its ${node} yet`,
      lastContact: (ago: string) => `Last contact ${ago} ago`,
      leaving: (to: string) => `Moving to ${to}`,
      arriving: "Moving here",
      failed: "It failed",
      onTrial: "On trial",
      asksFor: (what: string) => `Asks you to allow: ${what}`,
      held: (n: number) => (n === 1 ? "One question waits for you" : `${n} questions wait for you`),
      endedAs: (how: string, ago: string) => `${how} · ${ago} ago`,
      ending: "Its work is done: it winds up",
      outcomes: { succeeded: states.succeeded, cancelled: states.calledOff, expired: states.expired, replaced: states.replaced } as Record<string, string>,
      lifeOnce: "Runs once",
      lifeUntil: (what: string) => `Until: ${what}`,
      lifeBy: (when: string) => `ends ${when}`,
      looked: (what: string, ago: string) => `Last look: ${what} · ${ago}`, upNext: (what: string) => `Next: ${what}`,
      slots: (busy: number, max: number) => `${busy} of ${max} busy`,
      queued: (n: number) => `${n} queued`,
      heldTasks: (n: number) => `${n} on your word`,
      waitingTasks: (n: number) => `${n} on others`,
      unsettled: (n: number) => (n === 1 ? "One event needs your look" : `${n} events need your look`),
      runningNow: "Running now",
      listening: "Listening",
      connecting: "Connecting",
      chatUntil: (left: string) => `ends in ${left}`,
      chatAsks: "Waits for your answer",
      chatAway: `No contact with its ${run}`,
      notYet: "Not run yet",
      untested: "Not tried yet",
      lastRun: (ago: string) => `Last run ${ago} ago`,
      lastFailed: (ago: string, why: string) => `Failed ${ago} ago${tail(why)}`,
      acts: { pause: "PAUSE", start: verbs.resume, retry: "RETRY", details: "DETAILS", open: `${verbs.open} ${entities.run.one}` } as Record<"pause" | "start" | "retry" | "details" | "open", string>,
      menu: { details: "DETAILS", stop: "STOP", period: "CHANGE PERIOD", moveTo: "MOVE TO", carryOn: "CONTINUE THE MOVE", delete: actions.construct.delete },
      more: (name: string) => `what can be done with ${name}`,
      noneHint: `+ ${actions.construct.new}: say what to watch, what to do and how often`,
      oldNodes: (names: string) => `${names}: its deck-server is too old for ${entities.construct.words}`,
      lostNodes: (names: string) => `no contact: ${names}`,
      broken: (name: string) => `${name}: ${entities.construct.words} that could not be loaded`,
      brokenStale: `Out of date: no contact with this ${node}, it said this last.`,
      periodTitle: "CHANGE PERIOD",
      periodHint: "5 min · 2 h · 1 d · or a cron line: 0 9 * * 1-5 Europe/Berlin",
      periodBad: "Not a period: 5 min, 2 h, or five cron fields (10 s at least).",
      deleteText: (runs: number, events: number, data: string) => `Its programs, its history (${count(runs, "run")}), ${events} waiting ${events === 1 ? "event" : "events"} and its data (${data}) are deleted. What it wrote elsewhere stays.`,
      deleteUnknown: (n: number) => `${n} of these events may or may not have been written: nobody will look after that.`,
      moveText: (name: string, from: string, to: string) => `${name} is tried on ${to} first, then stops on ${from} and goes on there where it stopped. Keys are not copied: ${to} must have its own.`,
      moveAsked: `Your ${agent} asks for this.`,
      moving: "MOVING…",
      busyLine: "one moment…",
      // Details.
      when: "WHEN", where: "WHERE", next: "NEXT RUN", lastGood: "LAST GOOD CHECK", calls: "AI CALLS", version: "VERSION", rights: "MAY", limits: "LIMITS", secrets: "KEYS",
      callsOf: (today: number, max: number, total: number) => `${today} of ${max} today · ${total} in all`,
      wholeIn: (dir: string) => `Claude Code with every tool and connector, in ${dir}`,
      noRights: "nothing outside its own folder",
      network: "network", reads: (p: string) => `read ${p}`, writes: (kind: string, target: string) => `${kind} in ${target}`,
      limitsOf: (seconds: number, processes: number, memory: number, output: number) => `${seconds} s · ${processes} processes · ${memory} MB · ${output} KB of output`,
      asleep: "A computer that sleeps or is off checks nothing; it looks once when it is back.",
      allowTitle: (v: number) => `Version ${v} wants more than you allowed`,
      allow: verbs.allow,
      settle: "NEEDS YOUR LOOK",
      settleHint: "It is not known whether this was written. Look at the target, then say what you found. It is not written again before that.",
      settleFailed: "This could not be written, and nothing was.",
      written: "IT IS THERE", notWritten: "NOT THERE: WRITE IT", again: "TRY AGAIN", lookAgain: "LET IT LOOK AGAIN", dropIt: "GIVE IT UP",
      history: "HISTORY", noHistory: "no runs yet", log: "log", times: (n: number) => `${n} times nothing new`,
      kinds: { check: "check", live: "listener", work: "work" } as Record<string, string>,
      events: (n: number) => (n === 1 ? "1 event" : `${n} events`),
      useVersion: (v: number) => `USE VERSION ${v}`, runsNow: "runs", untestedVersion: "not tried",
      diff: "DIFF", diffWith: (v: number) => `WITH VERSION ${v}`, diffOf: (from: number, to: number) => `VERSION ${from} → ${to}`, diffNone: "no differences",
      diffKinds: { added: "added", removed: "removed", changed: "changed" } as Record<"added" | "removed" | "changed", string>,
      // A new one.
      newHint: `a MAIN hands the work to a ${run} that builds it`,
      wish: "What to watch, what to do then, how often",
      wishExample: "Watch the pull requests of acme/app every minute. Review each new commit and leave your remarks.",
      whichMain: "WHICH MAIN BUILDS IT",
      noMain: "There is no MAIN yet. Start one; your text is kept until then.",
      startMain: `${verbs.new} MAIN`,
      send: "HAND IT OVER",
      /** The panel's views (#121). */
      views: { label: "what is shown", list: "LIST", decisions: (n: number) => `${sections.decisions}${n ? ` ${n}` : ""}`, archive: sections.archives },
      /** What the user saw is not what is there: nothing was sent. */
      strayed: {
        gone: (name: string) => `${name} is not there any more. Nothing was done.`,
        lost: (name: string) => `No contact with the ${node} of ${name}. Nothing was done.`,
        changed: (name: string) => `${name} changed since you opened this. Nothing was done: look at it again.`,
      },
      dismiss: "dismiss",
      // Its life, in the details.
      parts: { label: "what is shown of it", about: "ABOUT", tasks: (n: number) => `${entities.task.many}${n ? ` ${n}` : ""}`, ledger: sections.ledger, runs: "HISTORY" },
      goal: "GOAL", accept: "DONE WHEN", life: "LIFE", lastLook: "LAST LOOK", proof: "PROOF", nextStep: "NEXT STEP", effects: "ACTS ON", authors: "HEARS ONLY", madeBy: "MADE BY", nowRuns: "AT WORK",
      lifeForever: "no end: it stays on duty",
      ends: { stop: "then it stops and stays listed", archive: `then it goes to ${sections.archives}`, dispose: "then its files are put away" } as Record<string, string>,
      looks: { done: "done", open: "still open", cancelled: "called off", unknown: "could not tell" } as Record<string, string>,
      noLook: "not looked yet",
      effectsHint: "in its own words: not checked",
      madeByBot: (id: string) => `${entities.construct.word} ${id}`,
      runSince: (what: string, ago: string) => `${what} · ${ago}`,
      question: "WAITS FOR YOU",
      postmortem: "WRITE A POSTMORTEM", postmortemHint: `reads what it noted and says what went wrong; it runs when the ${node} is quiet`, postmortemNothing: "There is nothing new since the last one.", postmortemAsked: "Asked for. It is written when nothing else needs doing.",
      restore: `${verbs.restore} ${entities.construct.one}`,
      restoreHint: "It comes back stopped. Its rights and its trial are checked again.",
    },

    /** What sets a bot to work and what a quiet day costs (#222), in its details. */
    wakes: {
      why: "SET TO WORK BY", idle: "WHILE NOTHING CHANGES", trial: "SEEN IN ITS TRIAL",
      calls: (n: number) => (n ? `up to ${n} AI ${n === 1 ? "call" : "calls"} a day` : "no AI calls"),
      unsure: "not certain: see what its trial saw",
      same: "a second look found nothing new",
      again: (n: number, keys: string) => `a second look found ${n} to work on again: ${keys}`,
      notCompared: (why: string) => `the second look could not be compared${tail(why)}`,
      version: (v: number) => `version ${v}`,
    },

    /** What could make a bot cheaper, its comparison and the way back (#229); with what it works (#226, #227). */
    advice: {
      title: "MAKE IT CHEAPER", reads: "reading what it used…",
      is: {
        draft: "Its rounds used less than they have at hand. This draft takes the rest away. Nothing changes until you apply it.",
        words: "Something could be saved, but not by a change Deck can make.",
        gaps: "Not enough is known about it yet.",
        nothing: "Nothing to save was found.",
      } as Record<"draft" | "words" | "gaps" | "nothing", string>,
      changes: "WHAT CHANGES", byHand: "BY HAND", basis: "SEEN SO FAR", risks: "RISKS", gaps: "NOT KNOWN",
      declined: "You said no to this advice. Another one is shown again.", showAgain: "SHOW IT",
      comparison: "COMPARISON", notCompared: "Not compared: nobody knows yet whether the draft does the same work.",
      compare: "COMPARE", compareAgain: "COMPARE AGAIN", compareHint: "First only the plan: what it costs and what it takes.",
      plan: "THE PLAN", costs: "TAKES", today: "TODAY", safe: "TOUCHES",
      callsOf: (calls: number, n: number) => `up to ${calls} AI calls: both versions, ${n} ${n === 1 ? "example" : "examples"}.`,
      wholeCalls: "In each, Claude Code answers several times.",
      dayOf: (used: number, of: number, keeps: number) => `${used} of ${of} AI calls used; ${keeps} stay the bot's own.`,
      safeAsk: "nothing: no event is used up and nothing is written.",
      safeWhole: "nothing: it can only read, its connectors are stand-ins, no event is used up.",
      unjudged: (n: number) => `${n} ${n === 1 ? "example does" : "examples do"} not say what is expected. There you see only whether both did the same.`,
      examples: (n: number) => `EXAMPLES ${n}`, examplesLabel: "Examples as JSON", readExamples: "USE THESE",
      examplesHint: "A list of { event, expect, answers }. expect: words that must come out, or [skip].",
      answersFor: (names: string) => `answers has to speak for: ${names}.`,
      badExamples: "The examples are no JSON list of objects.",
      cannot: "CANNOT BE COMPARED", cannotHint: "You can apply the draft all the same. It then counts as not compared.",
      start: "START",
      states: { running: "RUNNING", done: "DONE", worse: "WORSE", failed: "BROKEN OFF" } as Record<"running" | "done" | "worse" | "failed", string>,
      running: (n: number, of: number) => `${n} of ${of} examples compared`,
      brokeOff: (why: string) => `It says nothing about the draft${tail(why)}`,
      worse: (n: number, of: number) => `The draft failed ${n} of ${of} examples. What it saved there is no saving.`,
      differs: (n: number, of: number) => `${n} of ${of} answers differ, and nothing says which is right. Read them.`,
      alike: (n: number, open: number) => `The draft did no worse in ${n === 1 ? "the example" : `the ${n} examples`}, but ${open} of them ${open === 1 ? "does" : "do"} not say what is expected.`,
      saves: (n: number, percent: number) => `The draft did what is expected in ${n === 1 ? "the example" : `all ${n} examples`}, with ${percent}% fewer tokens.`,
      savesNothing: (n: number) => `The draft did what is expected in ${n === 1 ? "the example" : `all ${n} examples`}, but with no fewer tokens.`,
      verdicts: { same: "SAME", better: "BETTER", other: "DIFFERS", worse: "WORSE", neither: "BOTH FAILED" } as Record<"same" | "better" | "other" | "worse" | "neither", string>,
      notJudged: "NOT JUDGED", missed: "The draft saw nothing to do where the bot found work.",
      asItIs: "THE BOT", draft: "THE DRAFT", inAll: (who: string) => `${who}, IN ALL`,
      broke: (why: string) => `failed: ${why}`, skipped: "nothing to do", wouldWrite: (to: string) => `would write to ${to}`,
      lacks: (what: string) => `missing: ${what}`, double: (n: number) => `asked ${n} ${n === 1 ? "thing" : "things"} twice`,
      took: (calls: number, tokens: string, usd: string, time: string) => `${calls} ${calls === 1 ? "answer" : "answers"} · ${tokens} tokens · $${usd} by list price · ${time}`,
      yours: "YOUR CHOICE", apply: "APPLY", decline: "NO THANKS",
      applyHint: (v: number) => `The draft becomes a new version. It runs once its trial passes. Version ${v} is kept, and you can go back to it.`,
      mayNot: "It did worse in the comparison, so it cannot be applied from here.",
      changed: "The bot or the advice changed meanwhile. Read it again.",
      trialFailed: (v: number) => `The draft failed its trial. Version ${v} goes on.`,
      applied: (now: number, before: number) => `Version ${now} runs now. Version ${before} is kept.`,
      limitedIn: (dir: string) => `Claude Code with its own ${entities.loadout.word}, in ${dir}`,
      mode: "WORKS WITH", needs: (names: string) => `It cannot do without: ${names}.`,
      harness: {
        title: `ITS ${entities.loadout.one}`, allTools: "every tool", noTools: "no tools", notSeen: "not seen at a start yet",
        changed: (names: string) => `changed since its trial: ${names}`,
        own: (names: string) => `Claude Code brings besides: ${names}`,
        unverified: (names: string) => `cannot be checked: ${names}`,
      },
    },

    /** Decisions over every node (#121). */
    decide: {
      kinds: { call: "WANTS TO RUN", question: "ASKS YOU", limit: "TAKES LONG", rights: "WANTS MORE RIGHTS", writes: "NEEDS YOUR LOOK", chat: "ASKS YOU" } as Record<"call" | "question" | "limit" | "rights" | "writes" | "chat", string>,
      quietHint: `What your ${entities.construct.words} may not do on their own comes here.`,
      waits: (ago: string) => `for ${ago}`,
      due: (left: string) => `DUE IN ${String(left).toUpperCase()}`,
      overdue: "OVERDUE",
      putOff: (n: number) => `PUT OFF ${n}`,
      lost: (n: number) => `NO CONTACT ${n}`,
      lostHint: `Their ${node} does not answer. They may be settled by now and cannot be answered here.`,
      settled: "JUST SETTLED",
      others: (n: number) => `WAITS FOR OTHERS ${n}`,
      othersHint: "Someone else's turn. Nothing to answer.",
      states: { open: "open", later: "put off", allowed: "allowed once", spent: "allowed once, and it ran", maybe_ran: "allowed once; it may have run", declined: "declined", replied: "answered", withdrawn: "taken back", stale: "out of date" } as Record<string, string>,
      byYou: (how: string | null) => (how ? `You: ${how}` : "Settled by you"),
      elsewhere: (how: string | null) => `Settled elsewhere${tail(how)}`,
      // One of them, opened.
      why: "WHY IT ASKS", theQuestion: "THE QUESTION", exact: "EXACTLY THIS", folder: "FOLDER", tool: "TOOL", rule: "RULE", taskOf: entities.task.one, asked: "ASKED", askedBefore: "BEFORE", putOffTo: "PUT OFF TO", by: "BY", thread: "THREAD", dueAt: "DUE",
      ownWords: `THE ${entities.agent.one}'S OWN WORDS`, ownWordsHint: "Not checked by anyone.",
      advice: "ADVICE", consequence: "IF NOT",
      scope: "WHAT YOUR YES COVERS", scopeAnswer: "WHAT YOUR ANSWER DOES",
      scopes: {
        call: `This call once, letter for letter, in this folder and for this ${task}. Any other asks again. A file it names may change before it runs.`,
        question: "Your answer is handed over as words. It allows nothing.",
        limit: "It goes on meanwhile and keeps its place. Your answer is handed over as words.",
      } as Record<"call" | "question" | "limit", string>,
      oldVersion: (then: number, now: number) => `Asked by version ${then}; version ${now} runs now. The ${node} checks again whether it still holds.`,
      words: "YOUR WORDS",
      wordsCall: "What to do instead, or an answer (optional when you decline)",
      wordsQuestion: "Your answer",
      allowOnce: `${verbs.allow} ONCE`, decline: "DECLINE", answer: "ANSWER", later: flavor.later,
      allowHasWords: "You wrote something: send it with ANSWER or DECLINE, or clear it.",
      needsWords: "Write your answer first.",
      laterTitle: "ASK ME AGAIN",
      laterIn: { hour: "IN 1 HOUR", morning: "TOMORROW 9:00", monday: "MONDAY 9:00", open: "NO TIME SET" },
      again: "READ IT AGAIN",
      blocks: {
        lost: `No contact with its ${node}: this may be out of date. It can be answered when the ${node} is back.`,
        changed: "This changed since you opened it. Read it again before you answer.",
        gone: "This is settled or taken back. There is nothing to answer any more.",
      } as Record<"lost" | "changed" | "gone", string>,
      openTask: `${verbs.open} ${entities.task.one}`, openBot: `${verbs.open} ${entities.construct.one}`, openRun: `${verbs.open} ${entities.run.one}`, openThread: `${verbs.open} THREAD`,
    },

    /** Tasks that outlive a session (#142): the panel, one of them, its questions. */
    work: {
      groups: { you: sections.decisions, running: states.executing, waiting: "NOT YET", lost: "NO CONTACT", over: "OVER" } as Record<"you" | "running" | "waiting" | "lost" | "over", string>,
      none: `no ${tasks} here`, noneHint: `A ${task} appears when a ${run} takes one on. It goes on by itself when that ${run} ends.`,
      nAsking: (n: number) => `${plural(n, "answer", "answers")} needed`,
      here: `this ${run}`, parts: (n: number) => plural(n, "part", "parts"), more: (n: number) => `${n} MORE`,
      since: (ago: string) => `for ${ago}`,
      /** Why it does not go on, when its node says no more. */
      on: {
        account: `its ${quota} is used up`, user: "your answer", room: `room on the ${node}`, steps: "the parts before it", review: "a review", tree: "the one before to let go of the files",
        effect: "nobody knows whether something was done", limit: "a limit of its own is reached", outside: "something outside",
      } as Record<string, string>,
      someAccount: `an ${identity} without a name`,
      stale: (why: string) => `No contact, this may be out of date: ${why}`,
      noAnswer: (why: string) => `No answer, so nothing is known: ${why}`,
      notHere: `That ${task} is not in the list any more.`,
      tabs: { label: "what to show", now: "NOW", work: "WORK", means: "MEANS" },
      // What the user is needed for.
      needed: sections.decisions, answer: "ANSWER", putOff: (when: string | null) => (when ? `put off until ${when}` : "put off"),
      stuck: `It stands still until you say how to go on: change who does it under MEANS, or call it off.`,
      settleHint: "It began, and nobody saw how it ended. Look there, then say what you found.", settleProof: "What you saw, and where",
      there: "IT IS THERE", notThere: "IT IS NOT THERE",
      // How it comes back after a break.
      recovery: "HOW IT GOES ON", stopped: (who: string, why: string) => `${who} stopped${why && `: ${why}`}`,
      whys: { limit: `${quota} used up`, network: "no network", overloaded: "too busy", auth: "signed out", denied: "not allowed any more" } as Record<string, string>,
      choosing: "Someone else is chosen", chosen: (who: string) => `Chosen: ${who}`, taking: "It takes over the work", going: "It goes on",
      goal: "GOAL", result: "RESULT", next: "NEXT", accept: "DONE WHEN", inParts: "PARTS",
      role: "ROLE", roleVersion: (id: string, n: number) => `${id}, version ${n}`, by: "DONE BY", node: entities.node.one, folder: "FOLDER", files: "ITS FILES", attempt: "ATTEMPT", limits: "MAY TAKE",
      limitsOf: (minutes: number | null, attempts: number | null, workers: number | null, tokens: number | null) =>
        [minutes !== null && plural(minutes, "minute", "minutes"), attempts !== null && plural(attempts, "attempt", "attempts"), workers !== null && `${workers} at once`, tokens !== null && plural(tokens, "token", "tokens")].filter(Boolean).join(" · "),
      // The work itself.
      plan: "PLAN", after: (steps: string) => `after ${steps}`, writes: "changes files", reviews: (of: string) => `reviews ${of}`, noWork: "Nothing planned, checked or sent out yet.",
      review: "REVIEWS", verdicts: { passed: "PASSED", changes: "NEEDS CHANGES", unable: "COULD NOT JUDGE" } as Record<string, string>, blocks: "MUST BE FIXED", aside: "BY THE WAY", clean: "nothing found",
      effects: "SENT OUTSIDE", effectKinds: { push: "PUSH", pr: "PULL REQUEST", merge: "MERGE", publish: "PUBLISH", deploy: "DEPLOY", tool: "OTHER TOOL" } as Record<string, string>,
      effectStates: { begun: "BEGAN", refused: "REFUSED", done: "DONE", unknown: "END NOT KNOWN", not_done: "NOT DONE" } as Record<string, string>,
      switches: "WHO DID IT BEFORE", switched: (from: string, to: string) => `${from} → ${to}`,
      // What it is done with.
      route: "WHO WOULD DO IT NOW", ways: { pick: "NOW", wait: "NOT YET", never: "NOBODY" } as Record<"pick" | "wait" | "never", string>, notThem: "WHY NOT THE OTHERS",
      hand: "HAND IT OVER", handHint: "The one at work is stopped, the next one goes on from what is noted.", why: "why", whyDefault: "by hand", handTo: (who: string) => `TO ${who}`, handAny: "LET IT CHOOSE",
      allowed: "THE FOLDER ALLOWS", prefers: "THE ROLE PREFERS", prefersHint: "In this order, among what is allowed.", prefersNone: "nothing in particular", noRole: "It has no role.",
      levels: { node: `THIS ${entities.node.one}`, project: "FOLDER", task: `THIS ${entities.task.one}` } as Record<"node" | "project" | "task", string>,
      notLimited: "Not limited: there are no rules.", notLimitedHere: "The rules say nothing about this folder.", brokenRules: (why: string) => `The rules cannot be read, so all they may limit is refused: ${why}`,
      parentRules: `The rules of the ${task} it is a part of hold too.`,
      byWorkspace: "There are rules by workspace too; they may narrow it further.",
      notCovered: "Not covered: a command that hides what it does in a script, an encoded path, a person who copies.",
      rules: {
        none: "none", providers: "PROVIDERS", accounts: entities.identity.many, models: "MODELS", nodes: entities.node.many, tools: "TOOLS", push: "PUSH FREELY TO", network: "NETWORK", data: "DATA CLASS",
        effects: { push: "PUSH", pr: "PULL REQUEST", merge: "MERGE", publish: "PUBLISH", deploy: "DEPLOY", tool: "OTHER TOOLS" } as Record<string, string>,
        words: { allow: "yes", ask: "asks you", deny: "no" } as Record<"allow" | "ask" | "deny", string>,
      },
      kit: "WHAT IT WAS GIVEN", kitNone: "nothing yet", insteadOf: (id: string) => `instead of ${id}`, kitMissing: "WHAT IT COULD NOT GET",
      cancel: "CALL IT OFF", sure: "SURE?", openRun: `${verbs.open} ${entities.run.one}`,
      alert: (where: string, what: string) => ({ title: states.inputRequired, body: `${where}: ${what}` }), alerts: (n: number) => ({ title: states.inputRequired, body: plural(n, `${task} needs you`, `${tasks} need you`) }),
    },

    /** Roles, what was learned and the index, beside the files of the harness (#142). */
    catalog: {
      modes: { roles: "ROLES", learned: "LEARNED", index: "SEARCH" } as Record<"roles" | "learned" | "index", string>,
      modeHints: { roles: `who does what in a ${task}`, learned: `what earlier ${tasks} taught`, index: `what a ${task} can be given` } as Record<"roles" | "learned" | "index", string>,
      search: { roles: "name, purpose…", learned: "sign, name, folder…", index: "what is it for?" } as Record<"roles" | "learned" | "index", string>,
      none: { roles: "no roles yet", learned: "nothing learned yet" } as Record<"roles" | "learned", string>, typeWords: "say what it should do", pick: "PICK ONE",
      origin: "made by", anyOrigin: "made by anyone", origins: { user: "you", builtin: "Deck", agent: `a ${task}`, import: "brought in", curator: "the curator" } as Record<"user" | "builtin" | "agent" | "import" | "curator", string>, itsTask: `that ${task}`,
      showAway: "also put away", states: { draft: "DRAFT", validated: "TRIED", active: "IN USE", deprecated: "REPLACED", archived: "PUT AWAY" } as Record<"draft" | "validated" | "active" | "deprecated" | "archived", string>,
      stateWhy: (state: string, why: string) => `${state}: ${why}`, pinned: "HELD FAST", pinHint: "the curator may not change it", unseenScript: "SCRIPT NOT READ", noneCounts: "NO VERSION IN USE", fromParent: (id: string) => `from ${id}`,
      // What the user does to one.
      newRole: "NEW ROLE", import: "BRING IN", edit: "CHANGE", clone: "COPY", export: "HAND OUT", exportHint: "copies it as text, to bring in elsewhere", copied: "Copied as text.", pin: "HOLD FAST", unpin: "LET GO",
      putAway: "PUT AWAY", takeBack: "TAKE BACK", sure: "SURE?", editOld: "Only the version in use can be changed.", copyOld: "Only the version in use can be copied or handed out.",
      movedOn: "It changed since you opened it. This is what you read, not what it is now.", readAgain: "READ IT AGAIN", firstOnes: (n: number) => `the first ${n}; more words find less`,
      conflict: "It changed meanwhile, so nothing was done. This is how it is now.", conflictForm: "It changed since you opened it. What you wrote stays here: copy it, close this and open it again.", taken: "That short name is taken.",
      // One role.
      versions: "VERSIONS", version: (n: number) => `version ${n}`, counts: "in use", countsNot: "not in use", because: (why: string) => `Why: ${why}`, useVersion: (n: number) => `USE VERSION ${n}`,
      diffOf: (from: number, to: number) => `from version ${from} to version ${to}, the one in use`, sameText: "They say the same.",
      fields: { purpose: "purpose", instructions: "instructions", result: "result", accept: "done when", needs: "needs", prefer: "prefers", limits: "may take", may_delegate: "may hand on", parent: "takes from", scope: "where" } as Record<string, string>,
      purpose: "PURPOSE", instructions: "INSTRUCTIONS", result: "RESULT", accept: "DONE WHEN", depends: "WHAT IT RESTS ON", parent: "TAKES FROM", noParent: "nothing", children: "GIVES TO", needs: "NEEDS", prefers: "PREFERS", mayTake: "MAY TAKE",
      scope: "WHERE", everywhere: "everywhere", delegate: "MAY HAND PARTS ON", yes: "yes", no: "no",
      uses: "WHERE IT WAS USED", notUsed: "nowhere yet", stat: (n: number, ok: number, used: number) => `version ${n}: ${ok} of ${used} went well`, wentWell: "WELL", wentWrong: "NOT WELL",
      // The form of a role.
      editTitle: (name: string) => `CHANGE ${name}`, name: "NAME", id: "SHORT NAME", idHint: "small letters, digits and dashes; it cannot be changed later", asId: "SHORT NAME HERE", asHint: "empty: as it is in the text",
      note: "WHY", noteHint: "stands beside the version", parentHint: "What you leave empty comes from there.", onePerLine: "one on each line", needsHint: "one on each line: skill/review", prefersHint: "one on each line, the best first: provider or provider/model",
      limits: { minutes: "MINUTES", attempts: "ATTEMPTS", workers: "AT ONCE", tokens: "TOKENS" } as Record<"minutes" | "attempts" | "workers" | "tokens", string>, scopeHint: "a folder; empty: everywhere",
      badLimit: (which: string) => `${which}: a whole number above 0, or nothing`, needsTitle: "It needs a name.", badId: "The short name takes small letters, digits and dashes.", nothingChanged: "Nothing changed yet.",
      create: "CREATE", saveVersion: (n: number) => `SAVE AS VERSION ${n}`,
      importTitle: "BRING IN A ROLE", importText: "THE TEXT", importHint: "It is not used until you choose its version.", notARole: "This is not a role that was handed out.",
      // One learned thing.
      signs: "KNOWN BY", steps: "WHAT HELPED", check: "HOW TO SEE THAT IT HELPED", facts: "FACTS", guesses: "GUESSES", guessesHint: "Nobody has shown these.", forVersions: "FOR VERSIONS",
      seenDone: "seen to work", notSeen: "not seen to work", quoted: (source: string) => `someone else's words: ${source}`, from: (source: string) => `from ${source}`,
      script: "ITS SCRIPT", scriptHint: "Read it before you say yes. It may run by itself later.", approve: "USE IT", approveScript: "I READ THE SCRIPT, USE IT", approveHint: `${tasks} may get it from now on`, forgetHint: "it will not be learned again",
      tried: "TRIED ON", triedNone: "nothing yet", cases: { fits: "a case that fits", looks_alike: "one that only looks like it", wrong_version: "another version" } as Record<"fits" | "looks_alike" | "wrong_version", string>,
      needsSign: "It needs a sign to be known by.", stepsHint: "A command you change, or the words of a step without one, was never seen to work, and is marked so.", stepText: "what to do", stepCommand: "command", removeStep: (n: number) => `remove step ${n}`, addStep: "STEP", removeFact: (n: number) => `remove fact ${n}`,
      learnPath: "folder or file with notes", learnHint: "one question to a model", learn: "LEARN FROM IT", learning: "READING…", learnt: "Something was learned from it.", learntNothing: (why: string) => `Nothing was learned${tail(why)}`,
      // The index.
      works: { yes: "works here", no: (why: string) => `does not work here: ${why}`, notTried: "not tried here" }, worksHere: "HERE", files: "FILES",
    },

    /** What betters the roles by itself (#142). */
    curator: {
      mode: "CURATOR", modeHint: "what betters the roles by itself, and what it changed",
      about: "It changes a role, compares the two versions by what came of them, and keeps the better one.",
      on: "LET IT CHANGE ROLES", onHint: "What you hold fast it leaves alone. Every change stands here, with a way back.",
      questionsDay: "QUESTIONS A DAY", tokensDay: "TOKENS A DAY", save: "SAVE", badNumber: "A whole number, 0 for none.",
      today: (n: number) => `today: ${plural(n, "question", "questions")}`, tokensToday: (n: number) => plural(n, "token", "tokens"), tokensUnknown: "tokens not known",
      changes: "WHAT IT CHANGED", none: "nothing yet", versions: (from: number, to: number) => `version ${from} → ${to}`,
      outcomes: { running: "BEING TRIED", taken: "KEPT", rejected: "TAKEN BACK", too_few: "TOO LITTLE SEEN" } as Record<"running" | "taken" | "rejected" | "too_few", string>,
      why: "WHY", noWhy: "it did not say", withVersion: (n: number) => `WITH VERSION ${n}`, verdict: "SO FAR",
      seenNone: "not used yet", seenDone: (done: number, all: number) => `${done} of ${all} done`, seenRounds: (n: number) => `${plural(n, "round", "rounds")} a ${task}`, seenTokens: (n: string) => `${n} tokens a ${task}`,
      back: (n: number) => `BACK TO VERSION ${n}`, notInUse: "not in use now", inPart: `used in part of the ${tasks}`,
    },

    /** The queue of a bot (#121). */
    tasks: {
      none: `no ${tasks} now`,
      states: { queued: "QUEUED", starting: states.initializing, running: states.executing, held: "ON YOUR WORD", waiting: "ON OTHERS", paused: "PAUSED", interrupted: "CUT OFF", done: states.complete, failed: states.failed, cancelled: states.calledOff } as Record<string, string>,
      waits: (what: string, until: string | null) => `for ${what}${tail(until && `until ${until}`)}`,
      since: (ago: string) => `for ${ago}`, sign: (ago: string) => `last sign of work ${ago} ago`,
      due: (when: string) => `due ${when}`, after: (keys: string) => `after ${keys}`, tries: (n: number) => `${plural(n, "way", "ways")} led nowhere`, something: "someone else",
      priority: (n: number) => `PRIORITY ${n}`, sooner: "sooner", laterThan: "after the others",
      pause: "PAUSE", resume: verbs.resume, cancel: verbs.cancel,
      over: (n: number) => `OVER ${n}`,
    },

    /** What the bots noted (#121). */
    ledger: {
      search: "search what was done and why",
      kinds: { run: "ROUND", task: entities.task.one, fact: "FACT", hypothesis: "GUESS", attempt: "ATTEMPT", decision: "DECISION", result: "RESULT", next: "NEXT", hold: "QUESTION", end: "END", postmortem: "POSTMORTEM", migration: "MIGRATION" } as Record<string, string>,
      none: "nothing noted", nothing: "nothing matches",
      more: "OLDER", version: (n: number) => `version ${n}`,
      way: (way: string, conditions: string) => `${way}${tail(conditions)}`,
    },

    /** Bots whose life ended (#121). */
    botArchive: {
      search: "name, goal or reason",
      none: "NOTHING ENDED YET", nothing: "nothing matches", more: "OLDER",
      noneHint: `${cap(entities.construct.words)} whose work is done come here with their result.`,
      unseen: (names: string) => `no contact, so not shown: ${names}`,
      tooOld: (names: string) => `${names}: its deck-server keeps no archive of them yet`,
      ended: "ENDED", reason: "WHY", result: "RESULT",
      noReason: "not said",
    },

    /** The report of the one-time rewrite after an update (#120, #121). */
    migration: {
      title: "UPDATE REPORT",
      line: (name: string, done: number, total: number) => `${name}: ${done} of ${total} brought up to date`,
      open: "REPORT",
      intro: `After an update the ${node} brings its ${entities.construct.words} up to date by itself. None is deleted and none gets more rights.`,
      steps: { "": "finished", backup: "making a backup", inventory: "looking what there is", sort: "sorting", prepare: "preparing", try: "trying the new versions", switch: "switching", report: "writing the report" } as Record<string, string>,
      classes: { active: states.active, waiting: "WAITS", finished: "FINISHED", permanent: "ON DUTY", duplicate: "DUPLICATE", overlap: "OVERLAPS", unclear: "UNCLEAR" } as Record<string, string>,
      before: "BEFORE", after: "AFTER", reason: "WHY", evidence: "SEEN", stillOpen: "STILL OPEN",
      asBefore: "as it was", endedOne: `ended, and kept in ${sections.archives}`,
      side: (version: number, period: string, life: string) => `version ${version} · ${period} · ${life}`,
      undo: "UNDO", undoHint: "Its version and period of before come back. What it did since stays.", undone: "UNDONE",
      unreadable: "COULD NOT BE READ", unreadableHint: "Nothing is said about these: they are not empty.",
      others: "NOT TOUCHED", othersHint: "Only you can close these.",
      none: `no ${entities.construct.words} to bring up to date`,
    },

    quickhacks: {
      add: actions.quickhack.slot,
      addButton: verbs.slot,
      addHint: `${verbs.slot.toLowerCase()} a skill or command`,
      stepNode: node,
      stepDaemon: agent,
      loadoutReady: `its ${loadout}`,
      loadoutUnread: `${loadout} not read yet`,
      execute: (name: string) => `${actions.quickhack.execute} /${name}`,
      stages: {
        workspace: "space open",
        shell: messages.run.initializing.toLowerCase(),
        agent: `${run} ${onStandby}`,
        prompt: messages.quickhack.executing.toLowerCase(),
      },
      failed: (name: string, e: unknown) => `${messages.quickhack.failed}: ${name}: ${String(e)}`,
      none: empty.quickhacks,
      noneHint: `+ ${verbs.slot} picks a skill or command from the ${loadout}`,
      missingHint: `— not in this ${node}'s ${loadout}`,
      missing: `NOT IN THIS ${entities.loadout.one}`,
      unslotHint: actions.quickhack.unslot.toLowerCase(),
      moveUp: `${verbs.move} UP`,
      moveDown: `${verbs.move} DOWN`,
      copyPath: `${verbs.copy} PATH`,
      changeIcon: "CHANGE ICON",
      changeIconHint: "how it looks in this panel",
      resetIcon: "RESET",
      iconNames: {
        "quickhack.report": "report", "quickhack.feedback": "feedback", "quickhack.analysis": "analysis", "quickhack.kill": "kill", "quickhack.broadcast": "broadcast",
        "quickhack.monitor": "monitor", "quickhack.debug": "debug", "quickhack.launch": "launch", "quickhack.security": "security", "quickhack.hunt": "hunt",
        "quickhack.unlock": "unlock", "quickhack.processor": "processor", "quickhack.database": "database", "quickhack.scan": "scan", "quickhack.tools": "tools",
        "quickhack.branch": "branch", "quickhack.shock": "shock", "quickhack.raven": "raven", "quickhack.fire": "fire", "quickhack.target": "target",
      } as Record<string, string>,
      /** How the panel shows its slots (#61). */
      view: `${sections.quickhacks} view`,
      views: { icons: "icons", compact: "icons and names", text: "names" } as Record<"icons" | "compact" | "text", string>,
      params: "PARAMETERS",
      /** A slot's accessible name; `where` only tells two slots of one name apart. */
      slotName: (name: string, where: string | null, missing: boolean) => `/${name}${tail(where)}${missing ? ` · not in this ${node}'s ${loadout}` : ""}`,
      argsHint: "arguments (optional) · Enter executes · Shift+Enter newline",
      argsNote: (where: string) => `a new ${where} ${run} starts with this prompt`,
      executeButton: verbs.execute,
    },

    signIn: {
      noIdentity: `This machine has no Claude ${identity} for the ${run}. Sign in once; the ${identity} stays on this machine.`,
      another: `Sign in to add another Claude ${identity} on this machine. It is kept next to the others; switch to it in ${sections.identities}.`,
      againTitle: "SIGN IN AGAIN",
      again: (email: string) => `Sign in again as ${email}. Its stored sign-in no longer works; the new one replaces it, and the name and place in ${sections.identities} stay.`,
    },

    vault: {
      none: `${empty.activeLinks}. The ${sections.keyVault} lives on a ${node}'s machine.`,
      unsaved: `Unsaved ${sections.keyVault} changes: SAVE or RELOAD first.`,
      noTarget: `no ${link} to another machine`,
      changed: "The file on the machine is not the one that was read here: nothing was saved. RELOAD reads it again and drops what you typed.",
      changedThere: (name: string) => `The file on ${name} is not the one of the preview: nothing was copied. COPY TO reads it again and shows what would change.`,
      tooOld: `this ${node}'s deck-server is too old to say whether the file changed meanwhile: nothing was written. Update deck-server.`,
    },
    connections: {
      none: `${empty.activeLinks}. ${sections.connections} live on a ${node}'s machine.`,
    },

    newTab: {
      claude: `claude — a new ${run}`,
    },
    openRepo: {
      asking: `ASKING THE ${entities.node.one} FOR ITS FOLDERS…`,
      abortClone: `${verbs.abort} CLONE`,
    },

    addNode: {
      title: actions.node.add,
      about: "› a machine over your SSH setup, through deck-server bridge there",
      busy: `Signing in over SSH, ${phrases.scanningFor.toLowerCase()} ${nodes}, pinging each through the bridge…`,
      found: (n: number) => `${n} ${n === 1 ? entities.node.one : entities.node.many} ${phrases.detected}`,
      pick: (name: string) => `${verbs.establish.toLowerCase()} ${link} to ${name}`,
      linked: `${link} ${states.active.toLowerCase()}`,
      adding: `${linkStates.establishing}…`,
      ok: `${verbs.add} · ${actions.link.establish}`,
    },

    config: {
      none: empty.activeLinks,
      removeMachineHint: (m: string) => `remove ${m} and all its ${nodes}`,
      removeMachineConfirm: (m: string) => `close the ${link} and forget every ${node} on ${m}`,
      toggleLink: (name: string) => `${link} to ${name}`,
      /** Head of the column of link switches. */
      linkColumn: entities.link.one,
      nodeName: `${node} name`,
      terminateHint: `shut this ${node} down: its ${runs} and terminals end`,
      terminateConfirmHint: `shut the ${node} down now — every ${run} and terminal in it ends`,
      terminateConfirm: `${actions.node.terminate}?`,
      identitiesAbout: `auto-switch: when the active ${identity} reaches its 5h or 7d ${quota}, switch to the next one; with an order set, go back to the first ${identity} in it that has room · one you pick by hand is kept for two minutes`,
      unmanaged: `${identities} are not managed on this ${node}`,
      autoSwitchLabel: (name: string) => `switch ${identities} on ${name} automatically at the ${quota}`,
      autoSwitchNode: `the ${node} switches by itself, also while Deck is closed`,
      autoSwitchDeck: `kept in Deck; the ${node} will take this over after it updates`,
      noIdentities: (name: string) => `${empty.identities} on ${name}`,
      order: `ORDER · top first · the switch takes an ${identity} out of auto-switching`,
      autoSwitchTo: `auto-switch to this ${identity}`,
      names: `Names: right-click one in the ${sections.identities} panel → ${actions.identity.rename}. Names are kept on this computer; order and auto-switch on each deck-server (in Deck until an older one updates).`,
      alertsAbout: `${runs} on every ${phrases.linked} ${node} · only for a ${run} you are not looking at`,
      alertInput: states.inputRequired,
      alertInputLabel: `${phrases.alertVerb} when a ${run} requires input`,
      alertInputHint: "a question or a permission prompt is waiting",
      alertDone: messages.run.complete,
      alertDoneLabel: `${phrases.alertVerb} when a ${run} finishes its turn`,
      alertDoneHint: `a ${run} finished its turn`,
      alertSound: `play a sound with ${entities.alert.words}`,
      alertsNote: `Windows shows the ${entities.alert.word}; clicking it brings Deck to the front on that ${run}. Herdr's own sounds, same as in its TUI.`,
      commsAbout: `what every new ${run} starts with · CLI DEFAULT leaves it to Claude Code`,
      commsNote: `Applied once, when a new ${run} opens on a deck-server. A ${run} already open keeps what it has; its header pickers still change it.`,
      nodesSummary: (linked: number, online: number, found: number, scanning: boolean) =>
        `${count(linked, "link")} · ${online} online${found ? ` · ${found} ${phrases.detected.toLowerCase()}` : ""}${scanning ? ` · ${phrases.scanning.toLowerCase()}…` : ""}`,
      rescan: actions.nodes.rescan,
      noNodes: `${empty.nodes}. Start Herdr or deck-server here, or + ${actions.node.add}.`,
      scanning: `${messages.node.scanning}…`,
      detected: `${phrases.detected}, NO ${entities.link.one}`,
      addNode: actions.node.add,
    },

    /** DECK CONFIG › the appearance section: theme, colour mode and lexicon (src/components/Appearance.tsx). */
    appearance: {
      about: "three separate choices, kept on this computer only",
      explain: `Applied at once: nothing restarts, open ${runs} and terminals stay as they are. Changing one choice never changes another; a choice this Deck cannot show is kept for when it can.`,
      /** Marks the test fixture among the themes (development builds only). */
      fixture: "TEST FIXTURE",
      fixtureHint: "a test fixture: development builds only, never offered in a release",
      /** Why a mode cannot be picked for this family. */
      modeMissing: (family: string, mode: string) => `${family} has no ${mode} variant`,
      systemNeedsBoth: (family: string) => `${t.appearance.system} follows the OS and needs ${t.appearance.dark} and ${t.appearance.light}; ${family} has only one`,
      /** The asked mode is not shown: the stored choice stays. */
      modeFallback: (asked: string, family: string, shown: string) => `${asked} is not available for ${family} — showing ${shown}; your choice is kept`,
      /** System: what the OS asks for now. */
      systemNow: (shown: string) => `follows the OS · ${shown} now`,
      /** The asked family is not shown: unknown here, or incomplete. */
      familyFallback: (family: string, shown: string) => `${family} is not available in this Deck — showing ${shown}; your choice is kept`,
      reset: `${phrases.reset} ${sections.appearance}`,
      resetHint: (defaults: string) => `back to ${defaults}; nothing outside ${sections.appearance} changes`,
    },

    alerts: {
      /** New ones of the bots: one alert for all that came at once. */
      decision: (where: string, kind: string, ask: string) => ({ title: states.inputRequired, body: `${where} — ${kind.toLowerCase()}: ${ask}` }),
      decisions: (n: number) => ({ title: states.inputRequired, body: `${entities.construct.words}: ${n} questions wait for you` }),
      /** Several at once, or all that happened while Deck was away. */
      several: (asking: number, done: number) => ({
        title: asking ? states.inputRequired : messages.run.complete,
        body: [asking && `${asking} waiting for an answer`, done && `${done} finished a turn`].filter(Boolean).join(" · ") || "nothing new",
      }),
      input: (where: string) => ({ title: states.inputRequired, body: `${where} — ${WAITS}` }),
      complete: (where: string) => ({ title: messages.run.complete, body: `${where} — ${FINISHED}` }),
      /** It answered more than once since the user was told of it. */
      answers: (where: string, n: number) => ({ title: messages.run.complete, body: `${where} — ${plural(n, "answer")}` }),
      /** The same in Deck's own notice, whose heading says where. */
      waits: WAITS, finished: FINISHED, answered: (n: number) => plural(n, "answer"),
      lost: (why: string) => `no contact: ${why}`,
      upToDate: "already up to date",
      details: "DETAILS",
      quotaSwitched: (where: string, from: string, to: string, continued = 0) =>
        `${where}: ${from} reached its ${quota} → ${to}${continued ? ` · ${count(continued, "run")} will resume` : ""}`,
      /** AUTO-SWITCH went back up the order: no quota was reached. */
      quotaRestored: (where: string, from: string, to: string) => `${where}: ${to} has room again · switched back from ${from}`,
      quotaDepleted: (where: string, from: string, until: string | null) => `${where}: ${from} reached its ${quota} and no other ${identity} has room${tail(until && `until ${until}`)}`,
    },

    /** How far what is shown of a node can be trusted: the mark beside its name, and what it means. */
    nodeState: {
      mark: { old: "LAST SEEN", syncing: "SYNCING", older: "OLD VERSION", lane: "ONE LINE" } as Record<"old" | "syncing" | "older" | "lane", string>,
      old: (at: string | null) => (at ? `as last seen, ${at}` : "as last seen"),
      syncing: `catching up with the ${node}`,
      older: (missing: string) => `an older deck-server: ${missing || "some things"} only for the ${run} on screen. Update it.`,
      parts: { auth: "sign-in requests", notes: "errors", models: "models", commands: "commands", news: "what happened while Deck was away" },
      lane: (why: string) => `no second connection to this machine, everything goes through one: ${why}`,
    },

    nodeErrors: {
      noBridge: `deck-server is not installed on that machine (or is too old to have a bridge). Every ${node} there is reached through it.`,
      elevated: `The ${node} runs as administrator. Start it with --allow-unelevated-clients or set [server] allow_unelevated_clients.`,
      noAnswer: `Nothing answers at this address. Start the ${node}, or check the path.`,
      timeout: `The ${node} did not answer in time. It may be busy or hung.`,
    },

    fault: (e: string) => `DECK ${states.flatlined} — ${e}`,
  } as const;
}

export type Wording = ReturnType<typeof buildWording>;

/** Pure. `w` with whole sentences replaced by a set's exceptions, by their path (`rig.note`). */
export function withExceptions<W extends object>(w: W, copy: Readonly<Record<string, string>> = {}): W {
  const out = { ...w } as Record<string, unknown>;
  for (const [at, text] of Object.entries(copy)) {
    const keys = at.split(".");
    let o = out;
    keys.slice(0, -1).forEach((k) => { o[k] = { ...(o[k] as object) }; o = o[k] as Record<string, unknown>; });
    const last = keys[keys.length - 1];
    if (typeof o[last] !== "string") throw new Error(`lexicon: no sentence at ${at}`);
    o[last] = text;
  }
  return out as W;
}

/** The sentences of one set (pure: does not follow the choice). */
export const wordingFor = cached((id: LexiconId) => withExceptions(buildWording(lexiconFor(id)), LEXICON_SETS[id]?.copy));

/** The active set's sentences: `wording.title.links(2, 3)`. */
export const wording: Wording = live(() => wordingFor(activeLexicon()));
