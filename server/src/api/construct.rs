//! `deck.construct.*`: the bots of this node (ADR 0013, docs/constructs.md).
//! The engine is `deck_constructs`; this gives it what only the server has:
//! Claude on the machine's subscription, the workers' limit, KEY VAULT and
//! the GitHub sign-in. The bots live next to the server's socket in
//! `constructs/`, outside every pane and chat.
//!
//! Beside the engine's methods, the way to other nodes (`relay`):
//! * `deck.construct.list {relay: true}` from Deck also gives `relays`: what
//!   agents here want of other nodes;
//! * `deck.construct.relay.take {relay_id, deck}`, `.relay.answer {relay_id,
//!   result | error}`: Deck did it;
//! * `deck.construct.relay.ask {node, method, params, wait_s, pane, run}`: an
//!   agent asks; `create` for a bot goes on with `by_bot: true`;
//! * `list` also gives `chats`: chats of this server that wake themselves
//!   (`/loop`), `{pane_id, session_id, status, connected, failed, jobs, last_ms}`
//!   (`deck_agent::loops`); Deck shows them among the bots;
//! * `deck.construct.nodes {nodes?}`: Deck tells, an agent reads, which nodes
//!   there are and what each can run.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use deck_agent::loops::Loops;
use deck_constructs::{migrate, AskError, Child, Engine, Host, Ice, Relay, RunRef, Session, Whole};
use serde_json::{json, Value};

const PREFIX: &str = "deck.construct.";
/// Claude has this long for one event.
const ANSWER_WITHIN: Duration = Duration::from_secs(600);

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
/// Why there is no engine (yet).
static WHY_NOT: Mutex<String> = Mutex::new(String::new());
static ASKING: AtomicUsize = AtomicUsize::new(0);
static STOPPING: AtomicBool = AtomicBool::new(false);

/// So long `nodes` waits for the bots of the others: Deck looks for requests
/// every 2.5 s.
const BOTS_WITHIN: Duration = Duration::from_secs(8);

fn relay() -> &'static Relay {
    static RELAY: OnceLock<Relay> = OnceLock::new();
    RELAY.get_or_init(Relay::default)
}

pub(crate) fn engine() -> Option<&'static Arc<Engine>> {
    ENGINE.get()
}

/// The run a token (`DECK_CONSTRUCT_RUN`) belongs to, while it goes on.
pub(crate) fn run_of(token: &str) -> Option<RunRef> {
    ENGINE.get()?.run_of(token)
}

/// Is it a bot of before, that runs on as it always did? Without `version`:
/// the one that runs now.
pub(crate) fn as_before(bot: &str, version: Option<u32>) -> bool {
    deck_constructs::store::as_before(&root().join(bot), version)
}

/// Whose calls ICE keeps for the user: as [`run_behind`], until the user
/// writes there. From then on it is the user's chat, and so are those it opens.
pub(crate) fn asks_for(pane: &str) -> Option<RunRef> {
    crate::api::orchestra::store().asks_for(pane).map(run_ref)
}

/// The bot's run a pane works for: `work start` in that run opened it, or a
/// session that was opened so did.
pub(crate) fn run_behind(pane: &str) -> Option<RunRef> {
    crate::api::orchestra::store().bot_of(pane).map(run_ref)
}

pub(crate) fn run_ref(by: deck_agent::orchestra::BotRun) -> RunRef {
    RunRef {
        bot: by.bot,
        version: by.version,
        task: by.task,
        run: by.run,
        token: String::new(),
    }
}

/// Why no more workers should start on this node now. Asks the system, takes
/// no lock that anybody holds over a call of ours.
pub(crate) fn overload() -> Option<String> {
    ENGINE.get()?.overload()
}

/// A session a bot's run opened ended with its result. On a thread of its
/// own: who tells holds the registry, which the engine's lock comes before.
pub(crate) fn worker_ended(end: deck_constructs::WorkerEnd) {
    let tell = |end: deck_constructs::WorkerEnd| {
        // After a restart the hosts may be back before the bots are.
        for _ in 0..300 {
            if let Some(engine) = ENGINE.get() {
                return engine.worker_ended(&end);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    let spawned = crate::thread_spawn::spawn_named_with("deck-worker-ended", end, tell);
    if let Err((end, err)) = spawned {
        tracing::warn!(%err, "a worker's end is told to its bot a little later");
        ends_to_tell().push(end);
    }
}

/// Ends that no thread could be had for: the bots' own thread tells them.
fn ends_to_tell() -> std::sync::MutexGuard<'static, Vec<deck_constructs::WorkerEnd>> {
    static ENDS: Mutex<Vec<deck_constructs::WorkerEnd>> = Mutex::new(Vec::new());
    ENDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Bots' calls of Claude that run now.
pub(crate) fn asking() -> usize {
    ASKING.load(Ordering::Relaxed)
}

struct Server;

struct Counted;
impl Counted {
    fn new() -> Counted {
        ASKING.fetch_add(1, Ordering::Relaxed);
        Counted
    }
}
impl Drop for Counted {
    fn drop(&mut self) {
        ASKING.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A call of Claude on the machine's account. Refused at the plan's limit it
/// asks AUTO-SWITCH, as a session does, and waits for the reset of that
/// account only if the machine stays on it.
fn on_account<T>(call: impl FnOnce() -> Result<T, AskError>) -> Result<T, AskError> {
    use crate::api::ask::{AT_LIMIT, AT_OTHER_LIMIT};
    let account = crate::api::accounts::login_email();
    let mut answer = call();
    if let Err(AskError::Later { reason, until_ms }) = &mut answer {
        if reason == AT_LIMIT || reason == AT_OTHER_LIMIT {
            let account_reset = until_ms.filter(|_| reason == AT_LIMIT);
            *until_ms = crate::api::accounts::call_refused(account, account_reset, *until_ms);
        }
    }
    answer
}

/// A debug build's clock can be put ahead for the bots, by the number in the
/// file `DECK_TEST_AHEAD` names: a test of what takes hours waits for none.
#[cfg(debug_assertions)]
fn ahead_ms() -> u64 {
    static FILE: OnceLock<Option<std::ffi::OsString>> = OnceLock::new();
    let file = FILE.get_or_init(|| std::env::var_os("DECK_TEST_AHEAD"));
    let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    text.and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

#[cfg(not(debug_assertions))]
fn ahead_ms() -> u64 {
    0
}

fn answers(
    who: deck_usage::record::Who,
    system: &str,
    prompt: &str,
    model: Option<&str>,
    stop: &AtomicBool,
) -> Result<(String, Value), AskError> {
    let _slot = Counted::new();
    on_account(|| crate::api::ask::claude_answers(who, system, prompt, model, ANSWER_WITHIN, stop))
}

impl Host for Server {
    fn now_ms(&self) -> u64 {
        deck_accounts::now_ms() + ahead_ms()
    }

    fn secret(&self, from: &str) -> Result<String, String> {
        match from.strip_prefix("vault:") {
            Some(name) => deck_accounts::secrets::value(name),
            None => deck_accounts::machine::github().token(),
        }
    }

    fn may_ask(&self) -> Result<(), AskError> {
        if crate::api::ask::claude().is_none() {
            return Err(AskError::Failed("Claude Code is not on this node".into()));
        }
        crate::api::agent::worker_slot(0).map_err(|_| AskError::Later {
            reason: "every worker slot of this server is taken".into(),
            until_ms: None,
        })
    }

    fn may_ask_beside(&self, starting: usize) -> Result<(), AskError> {
        self.may_ask()?;
        crate::api::agent::worker_slot(starting).map_err(|_| AskError::Later {
            reason: "every worker slot of this server is taken".into(),
            until_ms: None,
        })
    }

    fn place(&self, starting: usize) -> Result<(), u32> {
        crate::api::agent::worker_slot(starting)
            .map_err(|_| crate::api::orchestra::store().limits().workers.unwrap_or(0))
    }

    fn ask(
        &self,
        system: &str,
        prompt: &str,
        model: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<String, AskError> {
        self.ask_cost(system, prompt, model, stop)
            .map(|(text, _)| text)
    }

    fn ask_cost(
        &self,
        system: &str,
        prompt: &str,
        model: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<(String, Value), AskError> {
        let who = crate::api::ask::of_component("constructs", None, "service");
        answers(who, system, prompt, model, stop)
    }

    fn ask_for(
        &self,
        asker: &deck_constructs::Asker,
        system: &str,
        prompt: &str,
        model: Option<&str>,
        stop: &AtomicBool,
    ) -> Result<(String, Value), AskError> {
        let who = crate::api::ask::of_asker(asker);
        answers(who, system, prompt, model, stop)
    }

    fn may_have(&self, folder: &str, model: Option<&str>) -> Result<(), AskError> {
        crate::api::ask::may_have(folder, model)
    }

    fn work_in(&self, whole: &Whole, stop: &AtomicBool) -> Result<String, AskError> {
        self.may_ask()?;
        let _slot = Counted::new();
        let said = on_account(|| crate::api::ask::claude_works(whole, stop));
        crate::api::guard::round_over(&whole.run.token);
        said
    }

    fn look_in(&self, whole: &Whole, stop: &AtomicBool) -> Result<String, AskError> {
        on_account(|| crate::api::ask::claude_looks(whole, stop))
    }

    fn compare(
        &self,
        side: &deck_constructs::compare::Side,
        stop: &AtomicBool,
    ) -> Result<deck_constructs::compare::Did, AskError> {
        if side.look {
            return crate::api::compare::looks(side);
        }
        self.may_ask()?;
        let _slot = Counted::new();
        let did = on_account(|| crate::api::compare::claude_tries(side, stop));
        crate::api::guard::round_over(&side.whole.run.token);
        did
    }

    fn harness_lacks(&self, spec: &deck_constructs::spec::Spec) -> Vec<String> {
        crate::api::harness::lacks(spec)
    }

    fn guards(&self, spec: &deck_constructs::spec::Spec) -> bool {
        crate::api::harness::guards(spec)
    }

    fn ran(&self, ran: deck_constructs::Ran) {
        crate::api::usage::ran(ran);
    }

    fn proved(&self, proof: deck_constructs::Proof) {
        crate::api::usage::proved(proof);
    }

    fn ice(&self, old: bool, tool: &str, input: &Value) -> Ice {
        crate::api::guard::of_a_bot(old, tool, input)
    }

    fn children(&self, bot: &str) -> Vec<Child> {
        crate::api::agent::children_of(bot)
    }

    fn open_tasks(&self) -> Option<std::collections::HashSet<String>> {
        crate::api::task::open_ids()
    }

    fn sessions(&self, bot: &str) -> Vec<Session> {
        let open = crate::api::agent::sessions_of_bot(bot);
        if open.is_empty() {
            return open;
        }
        let panes = ask_self("pane.list", json!({})).unwrap_or_default();
        let panes = panes["panes"].as_array().cloned().unwrap_or_default();
        open.into_iter()
            .map(|mut s| {
                if let (None, Some(id)) = (&s.result, &s.session) {
                    // A host that started again has seen no turn end yet.
                    s.result = crate::api::transcript::last_reply(id);
                }
                let pane = panes.iter().find(|p| p["pane_id"] == s.pane.as_str());
                s.cwd = pane.and_then(|p| p["cwd"].as_str()).map(str::to_string);
                if let Some(cwd) = &s.cwd {
                    s.branch = git(cwd, &["branch", "--show-current"]).filter(|b| !b.is_empty());
                    s.uncommitted =
                        git(cwd, &["status", "--porcelain"]).map(|out| out.lines().count());
                }
                s
            })
            .collect()
    }

    fn close(&self, bot: &str, pane: &str) -> Result<(), String> {
        // Pane ids come back: only one that is this bot's right now.
        let its = crate::api::agent::sessions_of_bot(bot);
        if !its.iter().any(|s| s.pane == pane) {
            return Ok(());
        }
        match ask_self("pane.close", json!({ "pane_id": pane })) {
            Err(e) if !e.contains("not_found") => Err(e),
            _ => Ok(()),
        }
    }

    #[cfg(debug_assertions)]
    fn migration(&self) -> u32 {
        // A debug build can be told that there is something to migrate.
        let set = std::env::var("DECK_TEST_MIGRATION").ok();
        set.and_then(|n| n.parse().ok())
            .unwrap_or(migrate::MIGRATION)
    }

    fn sort(&self, look: &migrate::Look, stop: &AtomicBool) -> Result<migrate::Found, AskError> {
        let _slot = Counted::new();
        on_account(|| crate::api::ask::claude_sorts(look, stop))
    }

    fn others(&self) -> migrate::Others {
        others()
    }

    fn nodes(&self) -> Vec<Value> {
        let nodes = relay().nodes().ok();
        nodes
            .and_then(|n| n.as_array().cloned())
            .unwrap_or_default()
    }

    fn ask_node(&self, node: &str, method: &str, params: Value) -> Result<Value, String> {
        let answer = relay().ask(node, method, params, Duration::from_secs(30));
        answer.map_err(|(_, why)| why)
    }

    fn settings(&self) -> Option<std::path::PathBuf> {
        Some(settings_file())
    }

    fn version(&self) -> String {
        crate::build_info::version().to_string()
    }
}

/// A request to this server's own socket, as `work close` makes it: panes are
/// the main loop's.
pub(crate) fn ask_self(method: &str, params: Value) -> Result<Value, String> {
    let line = json!({ "id": "deck-construct", "method": method, "params": params }).to_string();
    let reply = crate::send_line(&line).ok_or("the server does not answer")?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    match reply.get("error") {
        Some(e) => Err(format!(
            "{}: {}",
            e["code"].as_str().unwrap_or("error"),
            e["message"].as_str().unwrap_or("refused")
        )),
        None => Ok(reply["result"].clone()),
    }
}

/// What git says about `dir`; `None`: it is no repository, or there is no git.
fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = crate::noninteractive_process::command("git")
        // A look must not write into the user's repository.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-C", dir])
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

/// What the user set for all bots of this node (`deck_constructs::settings`).
pub(crate) fn settings_file() -> std::path::PathBuf {
    crate::config::config_dir().join("constructs.json")
}

pub(crate) fn root() -> std::path::PathBuf {
    crate::api::socket_path().with_file_name("constructs")
}

pub(crate) fn owner() -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| {
            deck_accounts::home_dir()
                .and_then(|h| Some(h.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or_else(|| "user".into())
        })
}

/// What the chats' transcripts say about what repeats there, by session.
static LOOPS: Mutex<BTreeMap<String, Loops>> = Mutex::new(BTreeMap::new());
const LOOPS_EVERY: Duration = Duration::from_secs(3);

/// Follows the transcripts of the open chats. On a thread of its own: the
/// first read of a long one takes its time, and no request waits for it.
fn follow_loops() {
    while !STOPPING.load(Ordering::Relaxed) {
        let open = crate::api::agent::sessions();
        for session in &open {
            let had = LOOPS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(session)
                .cloned();
            let mut loops = had.unwrap_or_default();
            if crate::api::transcript::follow(session, &mut loops).is_ok() {
                LOOPS
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(session.clone(), loops);
            }
        }
        LOOPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|id, _| open.contains(id));
        std::thread::sleep(LOOPS_EVERY);
    }
}

/// The open chats that wake themselves.
fn chats() -> Vec<Value> {
    let now = deck_accounts::now_ms();
    let live: BTreeMap<String, Value> = LOOPS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(|(id, l)| Some((id.clone(), l.to_json(now)?)))
        .collect();
    if live.is_empty() {
        return Vec::new();
    }
    crate::api::agent::looping(&live)
}

/// What works here beside the bots. It is told to the user once the bots are
/// brought up to date, and never changed.
fn others() -> migrate::Others {
    let mut out = migrate::Others::default();
    let mut unread = |what: String, why: String| {
        out.unreadable.push(migrate::Unread { what, why });
    };
    for (pane, session) in crate::api::agent::chats_of_people() {
        let mut loops = Loops::default();
        let read = match &session {
            Some(id) => crate::api::transcript::follow(id, &mut loops).map_err(|e| e.to_string()),
            None => Ok(()),
        };
        if let Err(why) = read {
            // One that has said nothing yet has no transcript either.
            unread(format!("chat {pane}"), why);
            continue;
        }
        let jobs = loops.to_json(deck_accounts::now_ms());
        let jobs = jobs.and_then(|j| j["jobs"].as_array().cloned());
        for job in jobs.iter().flatten() {
            let prompt = job["prompt"].as_str().unwrap_or("");
            let name: String = prompt.chars().take(80).collect();
            out.seen.push(migrate::Other {
                kind: "loop".into(),
                name: format!("{name} ({pane})"),
                advice: "It ends with its chat, and by itself after seven days. What has to go on for longer can be a bot.".into(),
            });
        }
        if jobs.is_none() {
            out.seen.push(migrate::Other {
                kind: "session".into(),
                name: format!("chat {pane}"),
                advice: "An open chat; it repeats nothing by itself. It stays as it is.".into(),
            });
        }
    }
    match crontab() {
        Ok(lines) => out.seen.extend(lines.into_iter().map(|name| migrate::Other {
            kind: "schedule".into(),
            name,
            advice: "The system starts it, not Deck. A bot could do the same and be seen here; then take this line out.".into(),
        })),
        Err(why) => unread("the system's schedules".into(), why),
    }
    #[cfg(unix)]
    unread(
        "systemd's timers and launchd".into(),
        "they are not looked at".into(),
    );
    out
}

/// The user's lines in crontab that start Claude Code or a deck-server; only
/// which program and when, because a line may hold a secret.
#[cfg(unix)]
fn crontab() -> Result<Vec<String>, String> {
    if !deck_constructs::run::has_program("crontab", std::path::Path::new("")) {
        return Ok(Vec::new());
    }
    let out = crate::noninteractive_process::command("crontab")
        .arg("-l")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("crontab: {e}"))?;
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() && !said.contains("no crontab") {
        let last = said.lines().last().unwrap_or("it failed");
        return Err(format!("crontab: {last}"));
    }
    Ok(scheduled(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(windows)]
fn crontab() -> Result<Vec<String>, String> {
    Err("the tasks of Windows' Task Scheduler are not looked at".into())
}

#[cfg_attr(windows, allow(dead_code))]
fn scheduled(table: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in table.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = if line.starts_with('@') { 1 } else { 5 };
        let words: Vec<&str> = line.split_whitespace().collect();
        let (when, what) = words.split_at(fields.min(words.len()));
        let ours = |w: &&str| {
            let name = w.rsplit('/').next().unwrap_or(w);
            matches!(name, "claude" | "deck-server")
        };
        if let Some(w) = what.iter().find(|w| ours(w)) {
            let name = w.rsplit('/').next().unwrap_or(w);
            out.push(format!("{name}, {}", when.join(" ")));
        }
    }
    out
}

/// Called once when deck-server starts: the bots go on where they were.
pub(crate) fn start() {
    let root = root();
    let followed = crate::thread_spawn::spawn_named("deck-loops", follow_loops);
    if let Err(err) = followed {
        tracing::warn!(%err, "chats that wake themselves are not shown");
    }
    let spawned = crate::thread_spawn::spawn_named("deck-constructs", move || {
        // A live update starts the new server before the old one is gone:
        // the folder's lock says when it is.
        let engine = loop {
            match Engine::open(&root, &owner(), Arc::new(Server)) {
                Ok(e) => break e,
                Err(why) => {
                    tracing::warn!(%why, "constructs");
                    *WHY_NOT.lock().unwrap_or_else(PoisonError::into_inner) = why;
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        };
        // No run of a bot is alive now: what one left of its harness goes.
        deck_work::limited::sweep(&crate::api::harness::of_bots());
        let engine = ENGINE.get_or_init(|| engine);
        // A program that does not come up holds up no bot.
        let tasks = crate::thread_spawn::spawn_named("deck-tasks", move || {
            while !STOPPING.load(Ordering::Relaxed) {
                super::task::look(engine);
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        if let Err(err) = tasks {
            tracing::warn!(%err, "tasks do not run");
        }
        while !STOPPING.load(Ordering::Relaxed) {
            let ends = std::mem::take(&mut *ends_to_tell());
            ends.iter().for_each(|end| engine.worker_ended(end));
            engine.tick(Server.now_ms());
            super::learn::look();
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    if let Err(err) = spawned {
        tracing::warn!(%err, "constructs do not run");
    }
}

/// The server ends: no program of a bot stays behind.
pub(crate) fn stop() {
    STOPPING.store(true, Ordering::Relaxed);
    if let Some(engine) = ENGINE.get() {
        engine.shutdown();
    }
}

/// The bots that would stand still on `build`, by name.
pub(crate) fn stand_still(build: &deck_constructs::release::Target) -> Vec<String> {
    let engine = ENGINE.get();
    engine.map(|e| e.stand_still(build)).unwrap_or_default()
}

type Answer = Result<Value, (String, String)>;

/// `peer`: who is at the other end, for the ledger.
fn answer(method: &str, params: &Value, peer: impl FnOnce() -> Option<String>) -> Answer {
    let own = |(code, why): deck_constructs::Refusal| (code.to_string(), why);
    let id = params.get("relay_id").and_then(Value::as_u64).unwrap_or(0);
    let word = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or("");
    match method {
        "relay.ask" => {
            let wait = params.get("wait_s").and_then(Value::as_u64).unwrap_or(60);
            let mut asked = params.get("params").cloned().unwrap_or(json!({}));
            // By way of Deck, also back to this node, a bot has no more say.
            let bot = !word("run").is_empty() || run_behind(word("pane")).is_some();
            if word("method") == "create" && asked.is_object() {
                asked["by_bot"] = json!(bot);
            }
            return relay().ask(
                word("node"),
                word("method"),
                asked,
                Duration::from_secs(wait.min(600)),
            );
        }
        "relay.take" => return Ok(json!({ "taken": relay().take(id, word("deck")) })),
        "relay.answer" => {
            let result = match params.get("error").filter(|e| e.is_object()) {
                Some(e) => Err((
                    e["code"].as_str().unwrap_or("failed").to_string(),
                    e["message"]
                        .as_str()
                        .unwrap_or("it failed there")
                        .to_string(),
                )),
                None => Ok(params.get("result").cloned().unwrap_or(Value::Null)),
            };
            return Ok(json!({ "known": relay().answer(id, result) }));
        }
        "nodes" => {
            if let Some(nodes) = params.get("nodes").filter(|n| n.is_array()) {
                relay().set_nodes(nodes.clone());
                return Ok(json!({}));
            }
            // Without a Deck there is this node alone.
            let known = relay().nodes();
            let mut nodes = match (&known, ENGINE.get()) {
                (Ok(n), _) => n.clone(),
                (Err(_), Some(e)) => {
                    let node = e.call("node", &json!({})).map_err(own)?;
                    json!([{ "name": "", "here": true, "online": true, "node": node }])
                }
                (Err(e), None) => return Err(own(e.clone())),
            };
            let settings = deck_constructs::settings::Settings::load(Some(&settings_file()));
            let prefer = settings.as_ref().map_or(&[][..], |s| &s.prefer);
            let spec = match params.get("spec").filter(|s| !s.is_null()) {
                Some(s) => Some(
                    deck_constructs::spec::Spec::parse(s.clone())
                        .map_err(|e| ("invalid_params".to_string(), e))?,
                ),
                None => None,
            };
            if spec.is_some() && known.is_ok() {
                relay().bots_now(&mut nodes, BOTS_WITHIN);
                if let Some(e) = ENGINE.get() {
                    let own = e.call("node", &json!({})).map_err(own)?;
                    for n in nodes.as_array_mut().into_iter().flatten() {
                        if n["here"] == true && n["node"].is_object() {
                            n["node"]["bots"] = own["bots"].clone();
                        }
                    }
                }
            }
            let mut v = deck_constructs::place::choose(&nodes, prefer, spec.as_ref());
            let alone = |(_, why): (String, String)| match spec {
                Some(_) => format!("{why}; whether another node has such a bot is not checked"),
                None => why,
            };
            let notes: Vec<String> = (known.map_err(own).err().map(alone).into_iter())
                .chain(settings.err())
                .collect();
            if !notes.is_empty() {
                v["note"] = json!(notes.join("; "));
            }
            return Ok(v);
        }
        _ => {}
    }
    let engine = ENGINE.get().ok_or_else(|| {
        let why = WHY_NOT.lock().unwrap_or_else(PoisonError::into_inner);
        let why = if why.is_empty() {
            "the bots of this server are starting"
        } else {
            &why
        };
        ("not_ready".to_string(), why.to_string())
    })?;
    let mut params = params.clone();
    if method == "hold.answer" && params.is_object() {
        params["peer"] = json!(peer());
    }
    if matches!(
        method,
        "create" | "ledger.note" | "hold.note" | "ledger.context" | "backup.restore"
    ) && params.is_object()
    {
        // Who works for a bot is the server's to say, whatever a client says.
        let pane = params.get("pane").and_then(Value::as_str);
        let by = pane.and_then(run_behind);
        params["worker"] = json!(pane.filter(|_| by.is_some()));
        params["by"] = json!(by);
    }
    let mut result = engine.call(method, &params).map_err(own)?;
    if method == "list" {
        result["chats"] = json!(chats());
    }
    if method == "list" && params.get("relay").and_then(Value::as_bool) == Some(true) {
        result["relays"] = json!(relay().waiting());
    }
    Ok(result)
}

/// The reply line for a `deck.construct.*` request; `None` for any other line.
pub(crate) fn handle(line: &str, peer: impl FnOnce() -> Option<String>) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let params = request.get("params").cloned().unwrap_or(json!({}));
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    Some(
        match answer(method, &params, peer) {
            Ok(r) => json!({ "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::scheduled;

    #[test]
    fn a_crontab_line_tells_the_program_and_the_time_and_nothing_else() {
        let table = "# claude\nPATH=/bin\n\n*/5 * * * * KEY=abc /usr/bin/claude -p hi\n@daily deck-server construct list\n0 1 * * * backup claude-notes\n";
        assert_eq!(
            scheduled(table),
            ["claude, */5 * * * *", "deck-server, @daily"]
        );
    }
}
