//! What Claude spent on this node (`deck_usage`, ADR 0019):
//!
//! * `deck.usage.report {edges}`: the sums between those times;
//! * `deck.usage.detail {from, to, where, by, sort?, cursor?, limit?}`;
//! * `deck.usage.calls {from, to, where, cursor?, limit?}`;
//! * `deck.usage.bot {from, to, bot}`: what a bot's spend was for;
//! * `deck.usage.bots {from, to}`: the same of every bot at once.
//!
//! Replies are `deck_usage::wire`. One is answered at a time.
//!
//! The server tells what no transcript says (`passed`, `heard`, `note`); a thread of its own writes that down, so whoever tells waits for
//! no disk. Another one reads the transcripts, a tenth of the time at most,
//! and not while a message is handed over. Both do without what the server
//! holds: no registry, no node list.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_usage::bots::{self, Counter, Note, Proof, Run, Running};
use deck_usage::facts::{Facts, Import, Line, Proc, Total};
use deck_usage::figures::Usages;
use deck_usage::reader::{History, Reader};
use deck_usage::record::Who;
use deck_usage::report::{Names, Reports};
use deck_usage::stage::{self, Passed};
use deck_usage::store::{Limits, Store};
use deck_usage::DAY_MS;
use serde_json::{json, Value};

use crate::api::machine::now_ms;
use crate::thread_spawn::spawn_named;

const PREFIX: &str = "deck.usage.";
/// The server has other things to do first.
const FIRST: Duration = Duration::from_secs(60);
const SWEEP: Duration = Duration::from_secs(600);
/// A turn that ended is read so much later: its last lines are there then.
const SETTLE: Duration = Duration::from_secs(3);
/// Before a reply, what is new is read for so long at most.
const CATCH_UP: Duration = Duration::from_millis(300);
/// So many times as long as a step took nothing is read after it.
const REST: u32 = 9;
/// What is not written down by then, the end of the server does not wait for.
const LAST_WORDS: Duration = Duration::from_secs(2);

struct Usage {
    store: Store,
    facts: Mutex<Facts>,
    reports: Mutex<Reports>,
    log: Sender<News>,
    /// Asks the reader to read now what is new.
    reader: Sender<Sender<()>>,
    /// Somebody waits for that.
    urgent: AtomicBool,
    /// Conversations that got something since they were read.
    changed: Mutex<HashSet<String>>,
}

static USAGE: OnceLock<Usage> = OnceLock::new();
/// Messages that are being handed over.
static SENDING: AtomicUsize = AtomicUsize::new(0);

/// While it is there, no transcript is read.
pub(crate) struct Sending;

impl Sending {
    pub(crate) fn new() -> Sending {
        SENDING.fetch_add(1, Ordering::Relaxed);
        Sending
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        SENDING.fetch_sub(1, Ordering::Relaxed);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---- what the server tells -------------------------------------------------------

/// A `claude` that started on a conversation.
struct Started {
    sess: String,
    /// `<host epoch>/<number of its event>`.
    start: String,
    at: u64,
    cons: String,
    /// Whose model it runs; `None`: Claude's.
    prov: Option<String>,
    /// The email of its login; another provider's account by its id.
    account: Option<String>,
    /// What its totals begin with; `None`: its host does not say.
    base: Option<Usages>,
    settled: bool,
}

enum News {
    Passed(Passed),
    Started(Started),
    /// A turn is over, and what the process has spent since it started.
    Ended {
        sess: String,
        epoch: String,
        seq: u64,
        at: u64,
        usage: Usages,
    },
    /// The conversation took that message in.
    Taken {
        sess: String,
        msg: String,
    },
    Lines(Vec<Line>),
    /// A run of a bot is over.
    Ran(Run),
    /// What was found of a result a run spoke of.
    Proved(Proof),
    /// A bot looked, at that time, and found nothing.
    Looked(String, u64),
    /// The server ends: all that is still held goes to disk.
    Last(Sender<()>),
}

fn tell(news: News) {
    if let Some(u) = USAGE.get() {
        let _ = u.log.send(news);
    }
}

/// The server hands a message to a conversation.
pub(crate) fn passed(p: Passed) {
    tell(News::Passed(p));
}

/// `msg` is a `result` of the host `epoch`.
fn ended(sess: &str, epoch: &str, seq: u64, at: u64, msg: &Value) {
    changed(sess);
    if let Some(usage) = deck_usage::figures::usages_of(&msg["modelUsage"]) {
        tell(News::Ended {
            sess: sess.into(),
            epoch: epoch.into(),
            seq,
            at,
            usage,
        });
    }
}

/// [`Facts::spent`] of these conversations together.
pub(crate) fn spent<'a>(all: impl IntoIterator<Item = &'a str>, from: u64) -> Option<u64> {
    let facts = lock(&USAGE.get()?.facts);
    let known = all.into_iter().filter_map(|s| facts.spent(s, from));
    known.reduce(|a, b| a + b)
}

/// Its transcript has more.
fn changed(sess: &str) {
    if let Some(u) = USAGE.get() {
        let mut all = lock(&u.changed);
        if !all.contains(sess) {
            all.insert(sess.to_string());
        }
    }
}

/// An event of a host, once the server has taken it in.
pub(crate) struct Heard<'a> {
    /// The conversation it belongs to, and the one there was before it.
    pub sess: Option<&'a str>,
    pub before: Option<&'a str>,
    pub epoch: &'a str,
    pub seq: u64,
    /// Another provider's, as the server knew it before this event.
    pub prov: Option<&'a str>,
    /// What kind of session that is (`cons_of`).
    pub cons: &'a dyn Fn() -> String,
}

/// Tells on what counts here. (Whoever calls holds the registry.)
pub(crate) fn heard(h: Heard, msg: &Value) {
    let (Some(sess), Some(_)) = (h.sess, USAGE.get()) else {
        return;
    };
    let kind = msg["type"].as_str().unwrap_or("");
    // (A result that a new host took over keeps the time of its own.)
    let at = || msg["deck_at"].as_u64().unwrap_or_else(now_ms);
    let runs = kind == "deck_host" && msg["state"] == "running";
    // `/clear`: a new conversation of the same process.
    let cleared = h.before.is_some_and(|b| b != sess);
    if runs || (cleared && kind != "result") {
        let (base, settled) = if runs {
            base_of(&msg["usage_base"])
        } else {
            (Some(Usages::new()), false)
        };
        tell(News::Started(Started {
            sess: sess.into(),
            start: format!("{}/{}", h.epoch, h.seq),
            at: at(),
            cons: (h.cons)(),
            prov: match runs {
                true => msg["provider"].as_str(),
                false => h.prov,
            }
            .map(str::to_string),
            account: msg["account"].as_str().map(str::to_string),
            base,
            settled,
        }));
    }
    match kind {
        "assistant" => changed(sess),
        "user" => {
            if let (Some(id), true) = (msg["uuid"].as_str(), msg["isReplay"] == true) {
                tell(News::Taken {
                    sess: sess.into(),
                    msg: id.into(),
                });
            }
        }
        "result" => {
            let from = deck_agent::handover::origin(msg);
            let (epoch, seq) = from.unwrap_or((h.epoch, h.seq));
            ended(sess, epoch, seq, at(), msg);
        }
        _ => {}
    }
}

/// What a host puts into `running` as `usage_base`, before `claude` starts.
/// `cut`: it does not go on at the end of the conversation.
pub(crate) fn base(sess: &str, cut: bool) -> Value {
    let transcript = crate::api::transcript::find(sess);
    let (models, settled) = deck_usage::base::of(transcript.as_deref(), cut);
    json!({ "models": models, "settled": settled })
}

fn base_of(v: &Value) -> (Option<Usages>, bool) {
    let models = serde_json::from_value(v["models"].clone()).ok().flatten();
    let settled = models.is_some() && v["settled"] == true;
    (models, settled)
}

/// The run a bot's message to a session is of. Known only for the one a
/// session is opened for: a later message says the bot, not the run, and the
/// one that opened the session may be over for days.
pub(crate) fn run_of(bot: &str, run: &str, params: &Value) -> Option<String> {
    let first = params.get("initial").and_then(Value::as_bool) == Some(true);
    first.then(|| deck_usage::bots::by(bot, run)).flatten()
}

/// The kind of session in a pane: what `consumers` tell apart.
pub(crate) fn cons_of(is_main: bool, bot: Option<&str>, is_worker: bool) -> String {
    match bot {
        _ if is_main => stage::MAIN.into(),
        Some(bot) => format!("construct/{bot}"),
        None if is_worker => "worker".into(),
        None => "session".into(),
    }
}

/// The id of what a bot does: one of its tasks, or its rounds.
pub(crate) fn bot_task(bot: &str, task: Option<&str>) -> String {
    match task {
        Some(task) => format!("bot/{bot}/{task}"),
        None => format!("bot/{bot}"),
    }
}

/// What a run without a transcript spent.
pub(crate) fn note(lines: Vec<Line>) {
    if !lines.is_empty() {
        tell(News::Lines(lines));
    }
}

/// A run of a bot is over. (Its engine waits for nothing here.)
pub(crate) fn ran(ran: deck_constructs::Ran) {
    use deck_constructs::ran::Out;
    let bot = ran.who.bot;
    if ran.look {
        return tell(News::Looked(bot, ran.end_ms));
    }
    tell(News::Ran(Run {
        run: ran.who.run,
        v: ran.who.version,
        at: ran.at_ms,
        end: ran.end_ms,
        why: ran.why.map(why_of),
        again: ran.again,
        out: match ran.out {
            Out::Confirmed => bots::Out::Confirmed,
            Out::Said => bots::Out::Said,
            Out::Nothing => bots::Out::Nothing,
            Out::Waits => bots::Out::Waits,
            Out::Failed => bots::Out::Failed,
            Out::Stopped => bots::Out::Stopped,
            Out::Refused => bots::Out::Refused,
        },
        ask: ran.asked,
        // What a source calls its events is a text.
        done: ran.done.iter().map(|k| bots::result(&bot, k)).collect(),
        want: ran.want.map(|k| bots::result(&bot, &k)),
        bot,
    }));
}

/// What was found of a result, for good. Its bot may say so again after a
/// restart: then it is known here.
pub(crate) fn proved(p: deck_constructs::Proof) {
    use bots::Found;
    use deck_constructs::confirm::Word;
    tell(News::Proved(Proof {
        id: bots::result(&p.who.bot, &p.key),
        run: p.who.run,
        bot: p.who.bot,
        at: p.at_ms,
        out: match p.out {
            Word::There => Found::There,
            Word::Missing => Found::Missing,
            Word::Foreign => Found::Foreign,
            Word::Timeout => Found::Timeout,
            Word::Denied => Found::Denied,
            Word::Source => Found::Source,
            Word::Unclear => Found::Unclear,
        },
    }));
}

fn why_of(why: deck_constructs::ran::Why) -> bots::Why {
    use deck_constructs::ran::Why;
    match why {
        Why::Time => bots::Why::Time,
        Why::Event => bots::Why::Event,
        Why::Answer => bots::Why::Answer,
        Why::Service => bots::Why::Service,
    }
}

/// The account a `claude` that starts now runs on.
pub(crate) fn login() -> Option<String> {
    account_id(&crate::api::accounts::login_email()?)
}

/// Emails are not kept: only the account's id.
fn account_id(email: &str) -> Option<String> {
    let all = crate::api::accounts::identities();
    let one = all.into_iter().find(|(_, e)| e.eq_ignore_ascii_case(email));
    one.map(|(id, _)| id)
}

/// A conversation from another node is about to be put here: what it comes
/// with was spent there. (Written at once: its file is there next.)
fn imported(sess: &str, last: Option<&str>, last_at: &str) {
    let Some(u) = USAGE.get() else { return };
    let line = Line::Import(Import {
        sess: sess.into(),
        last: last.map(str::to_string),
        last_at: deck_usage::ms_of(last_at).unwrap_or(0),
        at: now_ms(),
    });
    let _ = u.store.note(&[line], now_ms());
    let _ = u.store.refresh(&mut lock(&u.facts));
}

/// The key of the process that said it: the last start of that host.
fn process(facts: &Facts, sess: &str, epoch: &str, at: u64) -> Option<String> {
    let key = &facts.proc_at(sess, at)?.key;
    key.starts_with(&format!("{sess}/{epoch}/"))
        .then(|| key.clone())
}

fn lines_of(u: &Usage, news: News, ids: &mut HashMap<String, String>) -> Vec<Line> {
    match news {
        News::Passed(p) => vec![Line::Origin(stage::origin(&lock(&u.facts), p))],
        News::Started(s) => {
            let acct = s.account.and_then(|email| {
                if s.prov.is_some() {
                    return Some(email);
                }
                if !ids.contains_key(&email) {
                    ids.insert(email.clone(), account_id(&email)?);
                }
                ids.get(&email).cloned()
            });
            vec![Line::Proc(Proc {
                key: format!("{}/{}", s.sess, s.start),
                sess: Some(s.sess),
                at: s.at,
                prov: s.prov,
                who: Who {
                    acct,
                    cons: Some(s.cons),
                    ..Default::default()
                },
                base: s.base,
                settled: s.settled,
            })]
        }
        News::Ended {
            sess,
            epoch,
            seq,
            at,
            usage,
        } => process(&lock(&u.facts), &sess, &epoch, at)
            .map(|key| {
                Line::Total(Total {
                    key,
                    seq,
                    at,
                    usage,
                    ..Default::default()
                })
            })
            .into_iter()
            .collect(),
        News::Taken { sess, msg } => {
            let bound = lock(&u.facts).taken(&sess, &msg);
            bound.map(Line::Origin).into_iter().collect()
        }
        News::Lines(lines) => lines,
        News::Ran(_) | News::Proved(_) | News::Looked(..) | News::Last(_) => Vec::new(),
    }
}

/// What of it is of the bots' runs. Looks are kept here until their quarter
/// is over; the replies know them at once.
fn notes_of(u: &Usage, news: &News, looks: &mut Counter) -> Vec<Note> {
    let now = match news {
        News::Last(_) => u64::MAX,
        News::Looked(_, at) => *at,
        _ => now_ms(),
    };
    let mut notes = looks.over(now);
    match news {
        // (Told again after a start: one line is enough.)
        News::Ran(run) if lock(&u.facts).bots.knows(run) => {}
        News::Ran(run) => notes.push(Note::Run(run.clone())),
        News::Looked(bot, at) => {
            let known = Note::Looks(looks.look(bot, *at));
            lock(&u.facts).bots.take(known);
        }
        _ => {}
    }
    notes
}

fn writes(u: &Usage, news: &mpsc::Receiver<News>) {
    let mut ids = HashMap::new();
    let mut looks = Counter::new(now_ms());
    let mut failed = false;
    for one in news {
        let notes = notes_of(u, &one, &mut looks);
        let last = match &one {
            News::Last(done) => Some(done.clone()),
            _ => None,
        };
        let proofs: Vec<Proof> = match &one {
            News::Proved(p) if !lock(&u.facts).bots.has(p) => vec![p.clone()],
            _ => Vec::new(),
        };
        let lines = lines_of(u, one, &mut ids);
        if lines.is_empty() && notes.is_empty() && proofs.is_empty() {
            if let Some(done) = last {
                let _ = done.send(());
            }
            continue;
        }
        let done = u
            .store
            .note(&lines, now_ms())
            .and_then(|()| u.store.note_bots(&notes, now_ms()))
            .and_then(|()| u.store.note_proofs(&proofs, now_ms()))
            .and_then(|()| u.store.refresh(&mut lock(&u.facts)));
        if let Some(done) = last {
            let _ = done.send(());
        }
        if let (Err(err), false) = (&done, failed) {
            tracing::warn!(%err, "what Claude spends cannot be written down");
        }
        failed = done.is_err();
    }
}

// ---- the reader ------------------------------------------------------------------

/// The folders of this user's servers: each has its own sessions.
fn servers() -> Vec<PathBuf> {
    let own = crate::config::config_dir();
    let named = std::fs::read_dir(own.join("sessions"))
        .into_iter()
        .flatten();
    let named: Vec<PathBuf> = named.flatten().map(|e| e.path()).collect();
    std::iter::once(own).chain(named).collect()
}

/// The conversations that were Deck's before this was kept: looked for once.
/// Later ones are known by what the server tells, and only from then on.
fn history(store: &Store) -> History {
    const FILE: &str = "history.json";
    let kept: Option<HashSet<String>> = store.load(FILE);
    let known = kept.unwrap_or_else(|| {
        let mut all = HashSet::new();
        for dir in servers() {
            let runs = deck_agent::orchestra::dir(&dir.join("x")).join("runs.json");
            let runs = std::fs::read_to_string(runs).unwrap_or_default();
            let runs = serde_json::from_str::<Value>(&runs).unwrap_or(Value::Null);
            all.extend(
                runs.as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| k.clone()),
            );
            all.extend(deck_accounts::archive::sessions_of(&dir));
        }
        if let Err(err) = store.save(FILE, &all) {
            tracing::warn!(%err, "the conversations of before cannot be written down");
        }
        all
    });
    History { known }
}

/// Waits as the reader has to between two steps; `false`: stop, somebody
/// needs what is new first.
fn pause(u: &Usage, took: Duration) -> bool {
    let until = Instant::now() + took * REST;
    loop {
        if u.urgent.load(Ordering::Relaxed) {
            return false;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() && SENDING.load(Ordering::Relaxed) == 0 {
            return true;
        }
        std::thread::sleep(left.clamp(Duration::from_millis(1), Duration::from_millis(20)));
    }
}

fn reads(u: &Usage, projects: &Path, asked: &mpsc::Receiver<Sender<()>>) {
    let known = history(&u.store);
    // Whoever reads first goes on until it ends; then another server does.
    let mut held: Option<(std::fs::File, Reader)> = None;
    let mut due = Instant::now() + FIRST;
    let mut cleaned = 0;
    loop {
        let mut wait = due.saturating_duration_since(Instant::now());
        if !lock(&u.changed).is_empty() {
            wait = wait.min(SETTLE);
        }
        let waits = match asked.recv_timeout(wait) {
            Ok(done) => Some(done),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        u.urgent.store(false, Ordering::Relaxed);
        if held.is_none() {
            held = u.store.lock().ok().flatten().map(|file| {
                let reader = Reader::open(&u.store, projects, Limits::default());
                (file, reader)
            });
        }
        let whole = waits.is_none() && Instant::now() >= due;
        let only = std::mem::take(&mut *lock(&u.changed));
        let Some((_, reader)) = &mut held else {
            // (The other one hears of nothing here: it sees on its round.)
            if whole {
                due = Instant::now() + SWEEP;
            }
            continue;
        };
        if !whole && only.is_empty() {
            continue;
        }
        let begun = Instant::now();
        let quick = waits.is_some();
        let mut go = |took: Duration| match quick {
            true => begun.elapsed() < CATCH_UP,
            false => pause(u, took),
        };
        let some = (!whole).then_some(&only);
        let pass = reader.pass(&u.store, &u.facts, &known, some, now_ms(), &mut go);
        let behind = match pass {
            Ok(pass) => pass.status.behind > 0,
            Err(err) => {
                tracing::warn!(%err, "the transcripts could not be read for what they cost");
                due = Instant::now() + SWEEP;
                continue;
            }
        };
        if behind && !whole {
            lock(&u.changed).extend(only);
        }
        if whole {
            due = Instant::now() + if behind { SETTLE } else { SWEEP };
            let today = now_ms() / DAY_MS;
            if cleaned != today {
                cleaned = today;
                let limits = Limits::default();
                let oldest = now_ms().saturating_sub(limits.days * DAY_MS);
                lock(&u.facts).bots.forget(oldest);
                if let Err(err) = u.store.clean(now_ms(), limits) {
                    tracing::warn!(%err, "old usage could not be deleted");
                }
            }
        }
    }
}

/// Once, when the server starts.
pub(crate) fn start() {
    let socket = crate::api::socket_path();
    let server = deck_usage::hash(socket.to_string_lossy().as_bytes(), 6);
    let store = match Store::open(&crate::config::config_dir().join("usage"), &server) {
        Ok(store) => store,
        Err(err) => return tracing::warn!(%err, "no usage: its folder cannot be used"),
    };
    let (log, news) = mpsc::channel();
    let (reader, asked) = mpsc::channel();
    let made = USAGE.set(Usage {
        store,
        facts: Mutex::default(),
        reports: Mutex::default(),
        log,
        reader,
        urgent: AtomicBool::new(false),
        changed: Mutex::default(),
    });
    if made.is_err() {
        return;
    }
    let u = USAGE.get().expect("just set");
    let _ = deck_accounts::transfer::ON_SESSION.set(imported);
    let writer = spawn_named("deck-usage-log", move || {
        // What it knew before, first: the news go on from there.
        let _ = u.store.refresh(&mut lock(&u.facts));
        writes(u, &news)
    });
    let reads = spawn_named("deck-usage", move || {
        if let Some(projects) = crate::api::transcript::projects_dir() {
            reads(u, &projects, &asked);
        }
    });
    if let Err(err) = writer.and(reads) {
        tracing::warn!(%err, "no thread to write down what Claude spends");
    }
}

/// The server ends, after its bots did: what they said last is written down.
pub(crate) fn stop() {
    if let Some(u) = USAGE.get() {
        let (done, written) = mpsc::channel();
        if u.log.send(News::Last(done)).is_ok() {
            let _ = written.recv_timeout(LAST_WORDS);
        }
    }
}

// ---- the replies -----------------------------------------------------------------

/// What this node calls things. That of the bots is taken before anything of
/// the usage is locked: whoever has their engine's lock may wait for a disk.
#[derive(Default)]
struct Node {
    bots: BTreeMap<String, String>,
    tasks: BTreeMap<(String, String), String>,
}

impl Node {
    fn of(engine: &deck_constructs::Engine, method: &str, params: &Value) -> Node {
        let tasks = method == "detail" && params["by"] == "task";
        Node {
            bots: match method {
                "report" | "bot" | "bots" => engine.names(),
                _ => BTreeMap::new(),
            },
            tasks: if tasks {
                engine.titles()
            } else {
                BTreeMap::new()
            },
        }
    }
}

impl Names for Node {
    fn account(&self, id: &str) -> Option<String> {
        let all = crate::api::accounts::identities();
        all.into_iter().find(|(i, _)| i == id).map(|(_, e)| e)
    }

    fn session(&self, id: &str) -> (Option<String>, Option<String>) {
        let run = crate::api::orchestra::store()
            .reports
            .run(id)
            .map(|r| r.title.clone());
        let title = run.filter(|t| !t.is_empty()).or_else(|| {
            let path = crate::api::transcript::find(id)?;
            deck_accounts::archive::transcript_title(&path)
        });
        let cwd = crate::api::transcript::cwd_of(id);
        (title, cwd.map(|c| deck_accounts::archive::basename(&c)))
    }

    fn construct(&self, bot: &str) -> Option<String> {
        self.bots.get(bot).cloned()
    }

    fn bot_task(&self, bot: &str, key: &str) -> Option<String> {
        self.tasks.get(&(bot.into(), key.into())).cloned()
    }
}

type Failure = deck_usage::report::Failure;

fn answer(method: &str, params: Value) -> Result<Value, Failure> {
    fn ask<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, Failure> {
        serde_json::from_value(params).map_err(|e| ("invalid_params", e.to_string()))
    }
    fn reply<T: serde::Serialize>(r: Result<T, Failure>) -> Result<Value, Failure> {
        serde_json::to_value(r?).map_err(|e| ("failed", e.to_string()))
    }
    let u = USAGE.get().ok_or((
        "unavailable",
        "this server cannot write down what Claude spends".to_string(),
    ))?;
    let engine = crate::api::construct::engine();
    let node = engine.map_or_else(Node::default, |e| Node::of(e, method, &params));
    let running_of = |bot: &str| -> Vec<Running> {
        let all = engine.map_or_else(Vec::new, |e| e.goes_on_now(bot));
        let of = |g: deck_constructs::Goes| Running {
            run: g.run,
            at: g.since_ms,
            why: g.why.map(why_of),
            again: g.again,
            asked: g.asked,
        };
        all.into_iter().map(of).collect()
    };
    let running = match (method, params["bot"].as_str()) {
        ("bot", Some(bot)) => running_of(bot),
        _ => Vec::new(),
    };
    let all_running: HashMap<String, Vec<Running>> = match method {
        "bots" => (node.bots.keys())
            .map(|bot| (bot.clone(), running_of(bot)))
            .filter(|(_, runs)| !runs.is_empty())
            .collect(),
        _ => HashMap::new(),
    };
    let mut reports = lock(&u.reports);
    let (done, read) = mpsc::channel();
    if !lock(&u.changed).is_empty() {
        u.urgent.store(true, Ordering::Relaxed);
        if u.reader.send(done).is_ok() {
            let _ = read.recv_timeout(CATCH_UP);
        }
    }
    let _ = u.store.refresh(&mut lock(&u.facts));
    let facts = lock(&u.facts);
    let now = now_ms();
    match method {
        "report" => reply(reports.report(&u.store, &facts, &ask(params)?, &node, now)),
        "detail" => reply(reports.detail(&u.store, &facts, &ask(params)?, &node, now)),
        "calls" => reply(reports.calls(&u.store, &facts, &ask(params)?, now)),
        "bot" => {
            let ask = ask(params)?;
            reply(reports.bot(&u.store, &facts, &ask, &node, &running, now))
        }
        "bots" => {
            let ask = ask(params)?;
            reply(reports.bots(&u.store, &facts, &ask, &node, &all_running, now))
        }
        other => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    }
}

/// The reply line for a `deck.usage.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    if !line.contains(PREFIX) {
        return None;
    }
    let request: Value = serde_json::from_str(line).ok()?;
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let params = request.get("params").cloned().unwrap_or(json!({}));
    Some(
        match answer(method, params) {
            Ok(r) => json!({ "id": id, "result": r }),
            Err((code, message)) => {
                json!({ "id": id, "error": { "code": code, "message": message } })
            }
        }
        .to_string(),
    )
}

/// A name a client gave, if it is one: nothing else gets into the store.
pub(crate) fn word(v: Option<&Value>) -> Option<String> {
    let v = v?.as_str()?;
    let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (!v.is_empty() && v.len() <= 32 && v.bytes().all(fits)).then(|| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_message_of_a_session_is_the_run_s_that_opened_it() {
        let by = |params: Value| run_of("bot-1", "18f.1", &params);
        assert_eq!(by(json!({ "initial": true })), Some("bot-1/18f.1".into()));
        // `work start` with a key that is open, `work send`: of a later run, maybe.
        assert_eq!(by(json!({ "from": "agent", "sender": "bot:bot-1" })), None);
        assert_eq!(run_of("bot-1", "", &json!({ "initial": true })), None);
    }

    #[test]
    fn only_its_own_methods_are_answered() {
        assert!(handle(r#"{"id":1,"method":"deck.ask","params":{}}"#).is_none());
        let reply = handle(r#"{"id":7,"method":"deck.usage.report","params":{}}"#).unwrap();
        let reply: Value = serde_json::from_str(&reply).unwrap();
        // (No server runs here, so nothing is written down.)
        assert_eq!(
            (&reply["id"], &reply["error"]["code"]),
            (&json!(7), &json!("unavailable"))
        );
    }

    #[test]
    fn a_base_goes_from_the_host_to_the_server() {
        // (No such conversation: nothing to go on from.)
        let new = base("00000000-0000-4000-8000-00000000beef", false);
        assert_eq!(base_of(&new), (Some(Usages::new()), true));
        let usage = json!({ "m": { "inputTokens": 5, "outputTokens": 6 } });
        let usage = deck_usage::figures::usages_of(&usage);
        let v = json!({ "models": usage, "settled": true });
        assert_eq!(base_of(&v), (usage, true));
        // A host of an older build says nothing; one that does not know, so.
        assert_eq!(base_of(&Value::Null), (None, false));
        assert_eq!(
            base_of(&json!({ "models": null, "settled": true })),
            (None, false)
        );
    }

    #[test]
    fn what_the_bots_say_is_written_down_and_known_at_once() {
        let dir = std::env::temp_dir().join(format!("deck-usage-bots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let u = Usage {
            store: Store::open(&dir, "s1").unwrap(),
            facts: Mutex::default(),
            reports: Mutex::default(),
            log: mpsc::channel().0,
            reader: mpsc::channel().0,
            urgent: AtomicBool::new(false),
            changed: Mutex::default(),
        };
        let now = now_ms();
        let run = Run {
            bot: "bot-0a1b2c3d".into(),
            run: format!("{now:x}.1"),
            v: 1,
            at: now,
            end: now,
            why: Some(bots::Why::Event),
            again: false,
            out: bots::Out::Confirmed,
            ask: 1,
            done: vec![bots::result("bot-0a1b2c3d", "demo-1")],
            want: None,
        };
        let wants = Run {
            run: format!("{now:x}.2"),
            out: bots::Out::Said,
            done: Vec::new(),
            want: Some(bots::result("bot-0a1b2c3d", "demo-2")),
            ..run.clone()
        };
        let proof = Proof {
            bot: wants.bot.clone(),
            run: wants.run.clone(),
            id: wants.want.clone().unwrap(),
            at: now,
            out: bots::Found::There,
        };
        let ask = deck_usage::wire::BotAsk {
            from: (now / deck_usage::QUARTER_MS - 1) * deck_usage::QUARTER_MS,
            to: (now / deck_usage::QUARTER_MS + 1) * deck_usage::QUARTER_MS,
            bot: "bot-0a1b2c3d".into(),
        };
        let node = Node {
            bots: BTreeMap::from([("bot-0a1b2c3d".into(), "Demo reviewer".into())]),
            ..Default::default()
        };
        let said = |facts: &Facts| {
            let mut reports = Reports::default();
            let r = reports.bot(&u.store, facts, &ask, &node, &[], now);
            let r = serde_json::to_value(r.unwrap()).unwrap();
            (r["name"].clone(), r["looks"].clone(), r["results"].clone())
        };
        let is = |looks: u64, results: u64| (json!("Demo reviewer"), json!(looks), json!(results));

        // An open quarter is known before it is on the disk.
        let mut looks = Counter::new(now);
        let looked = News::Looked("bot-0a1b2c3d".into(), now);
        assert!(notes_of(&u, &looked, &mut looks).is_empty());
        assert_eq!(said(&lock(&u.facts)), is(1, 0));
        *lock(&u.facts) = Facts::default();

        let (done, written) = mpsc::channel();
        let (told, news) = mpsc::channel();
        for one in [
            News::Looked("bot-0a1b2c3d".into(), now),
            News::Looked("bot-0a1b2c3d".into(), now),
            News::Ran(run.clone()),
            News::Ran(run.clone()),
            News::Ran(wants),
            News::Proved(proof.clone()),
            News::Proved(proof),
            News::Last(done),
        ] {
            told.send(one).unwrap();
        }
        drop(told);
        writes(&u, &news);
        assert!(written.try_recv().is_ok(), "the end waits for no more");
        assert_eq!(said(&lock(&u.facts)), is(2, 1));
        // Another life of the server reads the same.
        let mut facts = Facts::default();
        let next = Store::open(&dir, "s1").unwrap();
        next.refresh(&mut facts).unwrap();
        assert_eq!(said(&facts), is(2, 1));
        // Said again, it is not written again.
        let proofs = std::fs::read_dir(dir.join("proofs")).unwrap().flatten();
        let proofs: Vec<_> = proofs
            .map(|f| std::fs::read_to_string(f.path()).unwrap())
            .collect();
        assert_eq!(proofs.concat().lines().count(), 1);
        assert_eq!(
            facts.bots.proofs(&ask.bot, ask.from, ask.to).unwrap()["there"],
            1
        );
        // Its bot tells the run again after a crash: there is one line of it.
        *lock(&u.facts) = facts;
        let (told, news) = mpsc::channel();
        let its = format!("\"{}\"", run.run);
        told.send(News::Ran(run)).unwrap();
        drop(told);
        writes(&u, &news);
        let files = std::fs::read_dir(dir.join("bots")).unwrap().flatten();
        let lines = files.map(|f| std::fs::read_to_string(f.path()).unwrap());
        let lines = lines.collect::<String>();
        let runs = lines.lines().filter(|l| l.contains("\"t\":\"run\""));
        assert_eq!(runs.filter(|l| l.contains(&its)).count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_total_goes_to_the_process_that_told_it() {
        let mut facts = Facts::default();
        let start = |key: &str, at| {
            Line::Proc(Proc {
                key: key.into(),
                sess: Some("s".into()),
                at,
                ..Default::default()
            })
        };
        facts.take(start("s/e1/3", 100));
        facts.take(start("s/e1/9", 200));
        facts.take(start("s/e2/1", 300));
        let of = |epoch, at| process(&facts, "s", epoch, at);
        assert_eq!(of("e1", 150).as_deref(), Some("s/e1/3"));
        assert_eq!(of("e1", 250).as_deref(), Some("s/e1/9"));
        assert_eq!(of("e2", 350).as_deref(), Some("s/e2/1"));
        assert_eq!(of("e1", 350), None, "it cannot be told whose it is");
    }

    #[test]
    fn a_client_names_things_but_writes_no_text() {
        assert_eq!(
            word(Some(&json!("slack-tasks"))).as_deref(),
            Some("slack-tasks")
        );
        for no in [
            json!("a text of the user"),
            json!(""),
            json!(5),
            json!("x".repeat(33)),
        ] {
            assert_eq!(word(Some(&no)), None);
        }
    }
}
