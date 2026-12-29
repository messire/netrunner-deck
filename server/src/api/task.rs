//! `deck.task.*`: tasks, their attempts, effects, plan, reviews and holds (ADR 0018).
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`. What may be done is `deck_work::desk`'s to say.
//!
//! A call of an agent names its `pane`, and the `mark` of its environment; one
//! without either is the user's. All of it is off until `<config>/orchestra.json`
//! says `"tasks": true`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use deck_accounts::provider_accounts as accounts;
use deck_agent::provider::{self as provider, catalog};
use deck_constructs::book::{Answer as Said, Book, List as Holds, Subject};
use deck_constructs::engine::Engine;
use deck_constructs::hold::Untold;
use deck_constructs::turn::At;
use deck_work::brief::{self, Of};
use deck_work::desk::{there, By, Desk};
use deck_work::files::FileTasks;
use deck_work::plan::Plan;
use deck_work::policy::{Policy, What, Who};
use deck_work::route::{self, Candidate, Choice};
use deck_work::task::{
    Attempt, EffectSaid, Fence, Handover, List, Note, Open, RoleRef, Task, Tasks,
};
use deck_work::tree::{Left, Tree};
use deck_work::wait::{self, Hands, Node, Rests};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};

/// Who starts and ends the programs of attempts: set once by the pane's side.
/// Until then no task begins by itself, and none changes hands.
pub(crate) static HANDS: OnceLock<&'static dyn Hands> = OnceLock::new();
/// An account, a login, a limit or the policy changed: whoever waits for one
/// is looked at again, once.
pub(crate) static NEWS: AtomicBool = AtomicBool::new(false);
/// As [`NEWS`], but no account that refused is tried before its time.
pub(crate) static AGAIN: AtomicBool = AtomicBool::new(false);

pub(crate) fn on() -> bool {
    let path = crate::config::config_dir().join("orchestra.json");
    deck_work::tasks_on(std::fs::read_to_string(path).ok().as_deref())
}

/// The tasks of this server. An error is said each time and tried again.
fn files() -> Result<&'static FileTasks, Refused> {
    static FILES: OnceLock<Arc<FileTasks>> = OnceLock::new();
    if let Some(files) = FILES.get() {
        return Ok(files);
    }
    let files =
        FileTasks::open(crate::session::data_dir().join("tasks")).map_err(|e| ("disk", e))?;
    for (path, why) in files.broken() {
        tracing::warn!(path = %path.display(), %why, "a task that cannot be read");
    }
    let files = FILES.get_or_init(|| Arc::new(files));
    // Their rules limit what their attempts do.
    super::policy::tasks_are(files.clone());
    Ok(files)
}

/// One change at a time: what is read stays true until it is written.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The desk, for the time [`alone`] is held.
fn desk() -> Result<Desk<'static>, Refused> {
    static LOADED: AtomicBool = AtomicBool::new(false);
    let engine = super::construct::engine();
    let desk = Desk {
        tasks: files()?,
        ledger: engine.map(|e| e.ledger()),
        secrets: engine.map(|e| e.known_secrets()).unwrap_or_default(),
        now: deck_accounts::now_ms(),
    };
    // Not before there is a ledger to tell.
    if engine.is_some() && !LOADED.swap(true, Ordering::Relaxed) {
        if let Err(e) = desk.loaded(|t| there(&tree(t)?.look(), late())) {
            LOADED.store(false, Ordering::Relaxed);
            return Err(e);
        }
    }
    Ok(desk)
}

/// So long the hosts of before have to come back with their programs.
fn late() -> bool {
    static SINCE: OnceLock<Instant> = OnceLock::new();
    SINCE.get_or_init(Instant::now).elapsed() >= Duration::from_secs(60)
}

/// The attempts of before the server, until all are known: those to start once more.
fn before() -> Result<Vec<Task>, Refused> {
    static KNOWN: AtomicBool = AtomicBool::new(false);
    if KNOWN.load(Ordering::Relaxed) {
        return Ok(Vec::new());
    }
    let _alone = alone();
    let desk = desk()?;
    let last = late();
    let untold = desk.loaded(|t| there(&tree(t)?.look(), last))?;
    KNOWN.store(last, Ordering::Relaxed);
    Ok(untold)
}

/// The tasks that are not over, for the ledger's size; `None`: not known.
pub(crate) fn open_ids() -> Option<std::collections::HashSet<String>> {
    let files = on().then(files)?.ok()?;
    if !files.broken().is_empty() {
        return None;
    }
    let open = |t: &Task| !t.at.over();
    let all = files.all().ok()?.into_iter().filter(open);
    Some(all.map(|t| t.id).collect())
}

fn policy() -> &'static dyn Policy {
    &super::policy::Now
}

fn read<T: DeserializeOwned>(params: &Value) -> Result<T, Refused> {
    serde_json::from_value(params.clone()).map_err(|e| ("invalid_params", e.to_string()))
}

fn word<'a>(params: &'a Value, name: &str) -> Option<&'a str> {
    let word = params.get(name).and_then(Value::as_str);
    word.filter(|w| !w.is_empty())
}

fn id(params: &Value) -> Result<&str, Refused> {
    word(params, "id").ok_or(("invalid_params", "id is required".into()))
}

fn by(params: &Value) -> By {
    let own = |name| word(params, name).map(str::to_string);
    By {
        pane: own("pane"),
        mark: own("mark"),
    }
}

/// What the policy knows of the caller; `None`: the user, who sees all.
fn who(desk: &Desk, by: &By, params: &Value) -> Result<Option<Who>, Refused> {
    if *by == By::default() {
        return Ok(None);
    }
    let task = desk.of_caller(by)?;
    let attempt = task.as_ref().and_then(|t| t.attempt.clone());
    let attempt = attempt.unwrap_or_default();
    let some = |s: String| Some(s).filter(|s| !s.is_empty());
    Ok(Some(Who {
        cwd: match &task {
            Some(t) => Some(t.cwd.clone()),
            None => word(params, "from_cwd").map(Into::into),
        },
        class: task.as_ref().and_then(|t| t.class),
        task: task.map(|t| t.id),
        session: some(attempt.session),
        provider: some(attempt.provider),
        account: attempt.account,
        model: attempt.model,
        ..Default::default()
    }))
}

fn sees(who: &Option<Who>, task: &Task) -> bool {
    let project = task.cwd.clone();
    who.as_ref()
        .is_none_or(|w| policy().decide(w, &What::See { project }).allowed())
}

/// The session of the caller's pane, as the first attempt of a task.
fn here(pane: Option<&str>) -> Result<Attempt, Refused> {
    let none = || {
        (
            "invalid_params",
            "here: only a chat of Deck can be one".to_string(),
        )
    };
    let pane = pane.ok_or_else(none)?;
    let all =
        super::construct::ask_self("deck.agent.list", json!({})).map_err(|e| ("not_ready", e))?;
    let mut all = all["agents"].as_array().into_iter().flatten();
    let chat = all.find(|a| a["pane_id"] == pane).ok_or_else(none)?;
    let own = |name: &str| chat[name].as_str().map(str::to_string);
    Ok(Attempt {
        pane: pane.into(),
        session: own("session_id").unwrap_or_default(),
        provider: own("provider").unwrap_or("claude".into()),
        model: own("model"),
        ..Default::default()
    })
}

fn open(params: &Value, by: &By) -> Result<Task, Refused> {
    let mut o: Open = read(params)?;
    if let Some(cwd) = &o.cwd {
        let real = std::fs::canonicalize(cwd).ok().filter(|p| p.is_dir());
        let real = real.ok_or_else(|| ("invalid_params", format!("{cwd} is no folder")))?;
        let real = real.to_string_lossy();
        // Not in the form with `\\?\`, which programs do not take.
        o.cwd = Some(real.strip_prefix(r"\\?\").unwrap_or(&real).into());
    }
    // It asks the registry: before anything is locked.
    let first = o.here.then(|| here(by.pane.as_deref())).transpose()?;
    let class = o.cwd.as_deref().and_then(|c| policy().class_of(c));
    let task = {
        let _alone = alone();
        desk()?.open(&o, by, first, class, None)?
    };
    if let Some(a) = task.attempt.as_ref().filter(|a| a.unmarked) {
        // Once it is idle its program starts again, under a mark.
        let _ = super::construct::ask_self("deck.agent.restart", json!({ "pane_id": a.pane }));
    }
    Ok(task)
}

/// The attempts of before may call something as soon as the server is up.
pub(crate) fn start() {
    if let (true, Err((_, why))) = (on(), files()) {
        tracing::warn!(%why, "the tasks cannot be read");
    }
    late();
}

/// The open task that `pane` works on, for its host, which is about to start
/// its program: one that had no mark has one from now on.
/// `chosen`: see [`takes`].
pub(crate) fn of_pane(pane: &str, chosen: &Value) -> Result<Option<(Task, Attempt)>, Refused> {
    if !on() {
        return Ok(None);
    }
    let _alone = alone();
    let desk = desk()?;
    let all = desk.tasks.all().map_err(deck_work::desk::refused)?;
    let its = |t: &Task| {
        t.attempt
            .as_ref()
            .filter(|a| a.pane == pane)
            .map(|a| a.since_ms)
    };
    let open = all.into_iter().filter(|t| !t.at.over());
    let Some(mut task) = open.filter(|t| its(t).is_some()).max_by_key(its) else {
        return Ok(None);
    };
    let id = task.id.clone();
    let left = task.attempt.as_mut().and_then(|a| {
        let left = a.session.clone();
        takes(a, &id, chosen).then_some(left)
    });
    if let Some(left) = left {
        task.keep_session(&left);
        task = desk.put(&task)?;
    }
    let bare = |a: &&mut Attempt| a.unmarked && a.ended_ms.is_none();
    if let Some(a) = task.attempt.as_mut().filter(bare) {
        (a.unmarked, a.token) = (false, Fence::new());
        task = desk.put(&task)?;
    }
    Ok(task.attempt.clone().map(|a| (task, a)))
}

/// The user took another conversation in the attempt's chat, `{session,
/// provider, account, attempt?}`: it is the attempt's from now on. Not if the
/// task changed hands meanwhile.
fn takes(a: &mut Attempt, id: &str, chosen: &Value) -> bool {
    let word = |k: &str| chosen[k].as_str().filter(|w| !w.is_empty());
    let Some(session) = word("session").filter(|s| deck_agent::valid_session_id(s)) else {
        return false;
    };
    let by = &chosen["attempt"];
    let its = match by.is_null() {
        true => a.unmarked,
        false => by["task"] == id && by["n"] == a.n && by["token"] == a.token.0.as_str(),
    };
    if !its || a.ended_ms.is_some() || a.session == session {
        return false;
    }
    a.session = session.into();
    if let Some(provider) = word("provider") {
        a.provider = provider.into();
        a.account = word("account").map(Into::into);
    }
    true
}

/// The panes in which an attempt works.
pub(crate) fn panes() -> Result<Vec<String>, String> {
    if !on() {
        return Ok(Vec::new());
    }
    let all = files().map_err(|(_, why)| why)?.all();
    let all = all.map_err(|e| deck_work::desk::refused(e).1)?;
    let open = all.into_iter().filter(|t| !t.at.over());
    let works = open.filter_map(|t| t.attempt.filter(|a| a.ended_ms.is_none()));
    Ok(works.map(|a| a.pane).collect())
}

/// The pane that works on the task above. (Not locked: it is asked for while
/// the tasks are.)
pub(crate) fn pane_above(task: &Task) -> Option<String> {
    let above = files().ok()?.get(task.parent.as_ref()?).ok()?;
    let a = above.attempt.filter(|a| a.ended_ms.is_none())?;
    Some(a.pane).filter(|p| !p.is_empty())
}

// ---- whose turn it is ----

fn tree(task: &Task) -> Option<Tree> {
    let a = task.attempt.as_ref()?;
    Some(Tree::of(&crate::session::data_dir(), &task.id, a))
}

fn rests() -> MutexGuard<'static, Rests> {
    static RESTS: OnceLock<Mutex<Rests>> = OnceLock::new();
    let open = || Mutex::new(Rests::open(&crate::session::data_dir().join("rests.json")));
    let rests = RESTS.get_or_init(open);
    rests.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the other parts of this server know, asked once for one look; a part
/// that is not there knows nothing.
#[derive(Default)]
struct Here {
    providers: std::cell::OnceCell<Vec<catalog::Shown>>,
    accounts: std::cell::OnceCell<Vec<accounts::Account>>,
}

fn asked<T: DeserializeOwned>(answer: Result<Value, Refused>) -> Option<T> {
    serde_json::from_value(answer.ok()?).ok()
}

fn billing(b: accounts::Billing) -> route::Billing {
    match b {
        accounts::Billing::Confirmed => route::Billing::Confirmed,
        accounts::Billing::Local => route::Billing::Local,
        accounts::Billing::Unknown => route::Billing::Unknown,
        accounts::Billing::Refused => route::Billing::Refused,
    }
}
fn own_billing(b: provider::Billing) -> route::Billing {
    match b {
        provider::Billing::Confirmed => route::Billing::Confirmed,
        provider::Billing::Local => route::Billing::Local,
        provider::Billing::Unknown => route::Billing::Unknown,
        provider::Billing::Refused => route::Billing::Refused,
    }
}
fn limit(l: &accounts::Limit) -> route::Limit {
    match l {
        accounts::Limit::HasRoom => route::Limit::HasRoom,
        accounts::Limit::UsedUp { until_ms } => route::Limit::UsedUp {
            until_ms: *until_ms,
        },
        accounts::Limit::NotKnown => route::Limit::NotKnown,
    }
}

impl Node for Here {
    fn ways(&self, task: &Task) -> Vec<Candidate> {
        let none = json!({});
        let providers = self.providers.get_or_init(|| {
            let list: Option<catalog::List> = asked(super::providers::answer("list", &none));
            list.unwrap_or_default().providers
        });
        let known = self.accounts.get_or_init(|| {
            let list: Option<accounts::List> = asked(super::providers::answer("accounts", &none));
            list.unwrap_or_default().accounts
        });
        let mut out = Vec::new();
        for p in providers {
            if !p.enabled || p.support != provider::Able::Yes {
                continue;
            }
            // Claude is this machine's login: AUTO-SWITCH says which one that is.
            let claude = p.id == provider::CLAUDE;
            let own = known.iter().filter(|a| a.provider == p.id);
            let own: Vec<_> = own.filter(|a| !claude || a.active).map(Some).collect();
            let own = if own.is_empty() { vec![None] } else { own };
            let usual = p.models.iter().find(|m| m.usual);
            // Without a name: the one it takes by itself.
            let models = std::iter::once((None, usual));
            let models = models.chain(p.models.iter().map(|m| (Some(m.id.clone()), Some(m))));
            for (model, about) in models {
                for a in &own {
                    let mut who = Who {
                        task: Some(task.id.clone()),
                        cwd: Some(task.cwd.clone()),
                        class: task.class,
                        provider: Some(p.id.clone()),
                        account: a.map(|a| a.id.clone()),
                        ..Default::default()
                    };
                    who.model = model.clone().or(about.map(|m| m.id.clone()));
                    out.push(Candidate {
                        choice: Choice {
                            provider: p.id.clone(),
                            account: a.filter(|_| !claude).map(|a| a.id.clone()),
                            model: model.clone(),
                        },
                        signed_in: a.map_or(p.signed_in == provider::Able::Yes, |a| a.signed_in),
                        billing: a.map_or(own_billing(p.billing), |a| billing(a.billing)),
                        limit: match (a, &p.limit) {
                            (Some(a), _) => limit(&a.limit),
                            // It has no accounts: its program says it.
                            (None, provider::Limit::HasRoom) => route::Limit::HasRoom,
                            (None, provider::Limit::UsedUp { until_ms }) => route::Limit::UsedUp {
                                until_ms: *until_ms,
                            },
                            (None, provider::Limit::NotKnown) => route::Limit::NotKnown,
                        },
                        can: can(&p.can),
                        context: about.and_then(|m| m.context),
                        images: about.is_some_and(|m| m.images),
                        policy: policy().decide(&who, &What::Send),
                        running: 0,
                        rest_until_ms: None,
                    });
                }
            }
        }
        out
    }

    fn role(&self, task: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String> {
        super::learn::role_for(task)
    }

    fn spent(&self, task: &Task) -> u64 {
        HANDS.get().map_or(0, |h| h.spent(task).tokens())
    }

    fn quiet_ms(&self, task: &Task) -> Option<u64> {
        HANDS.get()?.quiet_ms(task)
    }

    /// Theirs is the list's.
    fn order(&self) -> Vec<String> {
        Vec::new()
    }

    fn left(&self, task: &Task) -> Left {
        let look = tree(task).map_or(Left::Gone, |t| t.look());
        match (HANDS.get(), look) {
            (_, Left::Gone) => Left::Gone,
            (Some(hands), _) => hands.end(task),
            (None, left) => left,
        }
    }

    fn pane(&self, task: &Task) -> Result<String, String> {
        match (&task.attempt, HANDS.get()) {
            (Some(a), _) if !a.pane.is_empty() && !super::agent::pane_gone(&a.pane) => {
                Ok(a.pane.clone())
            }
            (_, Some(hands)) => hands.pane(task),
            _ => Err("nobody starts programs here".into()),
        }
    }
}

fn can(all: &provider::Abilities) -> std::collections::BTreeMap<String, bool> {
    let known = all.0.iter().filter_map(|(a, able)| match able {
        provider::Able::Yes => Some((a.word().to_string(), true)),
        provider::Able::No { .. } => Some((a.word().to_string(), false)),
        provider::Able::Unknown => None,
    });
    known.collect()
}

/// Once a second, on a thread of its own: whose turn it is begins.
pub(crate) fn look(engine: &Engine) {
    static LAST: Mutex<u64> = Mutex::new(0);
    let Some(hands) = HANDS.get().filter(|_| on()) else {
        return;
    };
    // Tasks may be switched on while the server runs.
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(|| super::accounts::on_news(|| NEWS.store(true, Ordering::Relaxed)));
    let now = deck_accounts::now_ms();
    let accounts = NEWS.swap(false, Ordering::Relaxed) | policy_changed();
    let news = AGAIN.swap(false, Ordering::Relaxed) | accounts;
    {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if !news && now.abs_diff(*last) < 5_000 {
            return;
        }
        *last = now;
    }
    if let Err((_, why)) = closed(*hands) {
        tracing::warn!(%why, "attempts without a pane");
    }
    // Before others begin: one that has just begun has no program yet, as
    // one that was lost.
    let untold = before().unwrap_or_else(|(_, why)| {
        tracing::warn!(%why, "attempts of before");
        Vec::new()
    });
    if accounts {
        if let Err((_, why)) = rests().news() {
            tracing::warn!(%why, "providers that may be tried again");
        }
    }
    let turn = {
        let _alone = alone();
        desk().map(|d| d.turn(engine, &Here::default(), route::route, &mut rests(), news))
    };
    let turn = turn.unwrap_or_else(|e| wait::Turn {
        error: Some(e),
        ..Default::default()
    });
    if let Some((_, why)) = &turn.error {
        tracing::warn!(%why, "tasks that wait");
    }
    let marked = |t: &&Task| t.attempt.as_ref().is_some_and(|a| !a.unmarked);
    turn.ended
        .iter()
        .filter(marked)
        .for_each(|t| drop(hands.end(t)));
    if let Err((_, why)) = tell() {
        tracing::warn!(%why, "steps that need a look");
    }
    if let Err((_, why)) = ended() {
        tracing::warn!(%why, "attempts that ended");
    }
    if let Err((_, why)) = hear_all() {
        tracing::warn!(%why, "answers of the user");
    }
    // Its session has heard nothing yet, whatever was written down.
    untold.iter().for_each(|t| drop(is_over(t, true)));
    let again = untold.len();
    for (i, task) in untold.into_iter().chain(turn.begun).enumerate() {
        let n = task.attempt.as_ref().map_or(0, |a| a.n);
        let told = answered(&task);
        // One that runs already has its kit.
        let kit = if i < again { Ok(()) } else { equip(&task) };
        let done = match kit.and_then(|()| hands.start(&task)) {
            Ok(()) => {
                was_told(&task, &told);
                let _alone = alone();
                desk().and_then(|d| d.up(&task.id, n)).map(drop)
            }
            Err(why) => {
                tracing::warn!(task = %task.id, %why, "an attempt did not start");
                let pane = task.attempt.as_ref().map_or("", |a| &a.pane);
                match super::agent::pane_gone(pane) {
                    // That says nothing about who was to work there.
                    true => cut(&task.id, n),
                    false => stopped(&task.id, n, "lost", None),
                }
            }
        };
        if let Err((_, why)) = done {
            tracing::warn!(task = %task.id, %why, "an attempt");
        }
    }
}

/// Not the contents: who waits for a decision is looked at again.
fn policy_changed() -> bool {
    static SEEN: Mutex<Option<String>> = Mutex::new(None);
    let text = std::fs::read(crate::config::config_dir().join("policy.json"));
    let now = deck_constructs::digest(&text.unwrap_or_default());
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.replace(now.clone())
        .is_some_and(|before| before != now)
}

fn subject(task: &Task) -> Option<Subject> {
    Some(Subject::Task {
        task: task.id.clone(),
        attempt: task.run()?,
    })
}

fn is_over(task: &Task, cut: bool) -> Result<(), String> {
    match subject(task) {
        Some(s) => super::policy::holds()?.over(&s, cut),
        None => Ok(()),
    }
}

/// What ended since the last look gives back what it had: its copies of the
/// kit, the grants it did not use; and what the user was asked is written down.
fn ended() -> Result<(), Refused> {
    static ENDS: Mutex<Option<wait::Ends>> = Mutex::new(None);
    let book = super::policy::holds().map_err(|e| ("disk", e))?;
    let (ends, over, all) = {
        let _alone = alone();
        let desk = desk()?;
        book.open(None).iter().for_each(|h| desk.held_so(h));
        let all = desk.tasks.all().map_err(deck_work::desk::refused)?;
        let mut ends = ENDS.lock().unwrap_or_else(PoisonError::into_inner);
        let (ends, over) = ends.get_or_insert_default().look(&all, desk.now);
        (ends, over, all)
    };
    let told = |what: Result<(), String>| {
        if let Err(why) = what {
            tracing::warn!(%why, "an attempt that ended");
        }
    };
    for e in ends {
        // Whoever wrote that it ended may not have come to end it.
        if let Some(t) = all.iter().find(|t| e.stop && t.id == e.task) {
            Here::default().left(t);
        }
        let attempt = deck_work::task::attempt_id(&e.task, e.n);
        let data = crate::session::data_dir();
        told(deck_work::kit::clear(&data, &attempt).map_err(|e| e.to_string()));
        let task = e.task;
        told(book.over(&Subject::Task { task, attempt }, e.cut));
    }
    over.iter().for_each(|t| told(book.withdraw(t)));
    Ok(())
}

/// The user's answers that the brief of an attempt has, so that it can be read twice.
static ANSWERS: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

/// What the next session of a task has to hear of them, for its brief. After
/// that was sent: [`was_told`].
fn answered(task: &Task) -> Vec<Untold> {
    let (Some(subject), Some(run)) = (subject(task), task.run()) else {
        return Vec::new();
    };
    let told = super::policy::holds().map(|b| b.untold(&subject));
    let told = told.unwrap_or_default();
    if !told.is_empty() {
        let mut answers = ANSWERS.lock().unwrap_or_else(PoisonError::into_inner);
        answers.retain(|(had, _)| *had != run);
        answers.push((run, told.iter().map(|t| t.text.clone()).collect()));
    }
    told
}

fn was_told(task: &Task, these: &[Untold]) {
    let Some(subject) = subject(task) else { return };
    let kept = super::policy::holds().and_then(|b| b.was_told(&subject, these));
    if let Err(why) = kept {
        tracing::warn!(task = %task.id, %why, "it may be told an answer twice");
    }
}

/// Says the user's answers to the session that works on the task now. One
/// that starts has them in its brief, and what cannot be sent stays for the
/// next look.
fn hear(task: &Task) -> Result<(), String> {
    let live = task.attempt.as_ref().filter(|a| a.ended_ms.is_none());
    let live = live.filter(|_| !task.at.over() && task.at != At::Starting);
    let (Some(a), Some(subject)) = (live, subject(task)) else {
        return Ok(());
    };
    for t in super::policy::holds()?.untold(&subject) {
        // The same id if it is said again: it is taken once.
        let id = format!("answer {}/a{}/{}/{}", task.id, a.n, t.hold, t.seq);
        let id = deck_agent::message_id(&id);
        let send = json!({ "pane_id": a.pane, "text": t.text, "uuid": id, "from": "agent" });
        super::construct::ask_self("deck.agent.send", send)?;
        was_told(task, &[t]);
    }
    Ok(())
}

fn hear_all() -> Result<(), Refused> {
    let all = files()?.all().map_err(deck_work::desk::refused)?;
    for t in &all {
        if let Err(why) = hear(t) {
            tracing::warn!(task = %t.id, %why, "the user's answer is not sent yet");
        }
    }
    Ok(())
}

/// The kit of an attempt that is about to start, where its program finds it.
fn equip(task: &Task) -> Result<(), String> {
    let a = task.attempt.as_ref().ok_or("it has no attempt")?;
    // The version it began with, on trial or not.
    let role = a.role.as_ref().map(|r| {
        let all = super::role::catalogue();
        deck_catalog::resolve::resolved(all, &r.id, r.version).map_err(|e| e.to_string())
    });
    let role = role.transpose()?;
    let kit = || {
        let model = a.model.as_deref();
        super::harness::kit_for(task, a.n, &a.provider, model, role.as_ref())
    };
    // An item may change between the choice and the copy: then it is chosen anew.
    let (_, files) = match kit().or_else(|_| kit()) {
        Ok(kit) => kit,
        // Without the role it is another worker; without the rest it is one with less.
        Err(why) if role.is_some() => return Err(why),
        Err(why) => {
            tracing::warn!(task = %task.id, %why, "it starts without a kit");
            return Ok(());
        }
    };
    let text = serde_json::to_vec(&files).map_err(|e| e.to_string())?;
    let path = files_of(&task.id, a.n);
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn files_of(task: &str, n: u32) -> std::path::PathBuf {
    let attempt = deck_work::task::attempt_id(task, n);
    deck_work::kit::folder(&crate::session::data_dir(), &attempt).join("files.json")
}

/// The kit of attempt `n` for the program that is about to take it. Only then
/// it counts as given: `deck.task.kit` shows no kit that no session got.
pub(crate) fn kit_files(task: &str, n: u32) -> Option<provider::KitFiles> {
    let files = serde_json::from_slice(&std::fs::read(files_of(task, n)).ok()?).ok()?;
    let attempt = deck_work::task::attempt_id(task, n);
    let (kit, _) = deck_work::kit::read(&crate::session::data_dir(), &attempt);
    let hash = deck_constructs::digest(json!(kit?).to_string().as_bytes());
    let _alone = alone();
    desk().ok()?.given(task, n, &hash).ok()?;
    Some(files)
}

fn cut(id: &str, n: u32) -> Result<(), Refused> {
    let _alone = alone();
    desk()?.cut(id, n, "its tab was closed", None).map(drop)
}

/// Attempts whose tab was closed do not work any more, and give their place
/// back. Seen twice: a server that just started may not have all its panes.
fn closed(hands: &dyn Hands) -> Result<(), Refused> {
    static GONE: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());
    let all = {
        let _alone = alone();
        let all = desk()?.tasks.all();
        all.map_err(deck_work::desk::refused)?
    };
    let works = |t: &Task| {
        let a = t.attempt.as_ref().filter(|a| a.ended_ms.is_none())?;
        let open = !t.at.over() && t.at != At::Starting && !a.pane.is_empty();
        (open && super::agent::pane_gone(&a.pane)).then(|| (t.id.clone(), a.n))
    };
    let now: Vec<_> = all.iter().filter_map(works).collect();
    let before = {
        let mut gone = GONE.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *gone, now.clone())
    };
    for t in &all {
        let its = |(id, _): &&(String, u32)| *id == t.id;
        if let Some((id, n)) = now.iter().find(its).filter(|g| before.contains(g)) {
            cut(id, *n)?;
            hands.end(t);
        }
    }
    Ok(())
}

/// Whoever made a plan hears of its steps the way they hear of their workers.
fn tell() -> Result<(), Refused> {
    let _alone = alone();
    let desk = desk()?;
    for t in desk.to_tell(&Here::default())? {
        let who = (t.step.as_str(), t.to.as_str());
        let kind = (0, deck_agent::orchestra::Kind::Step);
        super::orchestra::store().tell(None, who, t.event.clone(), kind, None);
        desk.was_told(&t);
    }
    Ok(())
}

/// The program of attempt `n` stopped, with the word of `provider::Fault`.
pub(crate) fn stopped(id: &str, n: u32, fault: &str, until: Option<u64>) -> Result<(), Refused> {
    let _alone = alone();
    let desk = desk()?;
    desk.stopped(&mut rests(), id, n, fault, until).map(drop)
}

/// A turn of `session` in `pane` went well: whoever waits because its provider
/// refused before may go on.
pub(crate) fn worked(pane: &str, session: &str) -> Result<(), Refused> {
    if !on() || rests().is_empty() {
        return Ok(());
    }
    let all = files()?.all().map_err(deck_work::desk::refused)?;
    let its = |a: &&Attempt| a.ended_ms.is_none() && a.pane == pane && a.session == session;
    let mut all = all.iter().filter_map(|t| t.attempt.as_ref());
    let Some(a) = all.find(its) else {
        return Ok(());
    };
    if rests().works(&deck_work::desk::choice(a))? {
        AGAIN.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// The user's alone: an agent does not answer for them.
fn users_own(by: &By) -> Result<(), Refused> {
    if *by == By::default() {
        return Ok(());
    }
    Err(("users_own", "only the user answers what is asked".into()))
}

fn seen(desk: &Desk, by: &By, params: &Value) -> Result<Task, Refused> {
    let task = desk.get(id(params)?);
    let who = who(desk, by, params)?;
    // Not even that it is there.
    let none = || ("not_found", "there is no such task".to_string());
    task.and_then(|t| if sees(&who, &t) { Ok(t) } else { Err(none()) })
}

/// What waits for the user, a line each.
fn waiting(task: &str) -> Vec<String> {
    let open = super::policy::holds()
        .map(|b| b.open(Some(task)))
        .unwrap_or_default();
    let line = |h: deck_constructs::book::Shown| match h.call["question"].as_str() {
        Some(q) => format!("{}: {q}", h.id),
        None => format!("{} ({}): {}", h.id, h.rule, h.risk),
    };
    open.into_iter().map(line).collect()
}

/// The kit of the last attempt, as it was written down for it.
fn kit(task: &Task) -> deck_work::kit::Shown {
    let got = task.attempt.as_ref().is_some_and(|a| a.kit.is_some());
    let run = task.run().filter(|_| got);
    let read = |run: String| deck_work::kit::read(&crate::session::data_dir(), &run).0;
    deck_work::kit::Shown {
        kit: run.and_then(read),
    }
}

/// The state of the task's files, if steps of it need a yes to theirs. It may
/// take a while: nobody waits for it.
fn reviewed(id: &str) -> Result<Option<String>, Refused> {
    let task = {
        let _alone = alone();
        desk()?.get(id)?
    };
    let steps = task.plan.iter().flat_map(|p| &p.steps);
    let mut asked = steps.filter_map(|s| s.review.as_ref());
    if !asked.any(|r| r.required) {
        return Ok(None);
    }
    let folder = task.worktree.as_ref().unwrap_or(&task.cwd);
    let state = deck_work::review::tree(std::path::Path::new(folder));
    state.map(Some).map_err(|e| ("not_ready", e))
}

fn told(desk: &Desk, id: &str) -> Result<String, Refused> {
    let task = desk.get(id)?;
    let kept = |id: &String| desk.tasks.get(id).ok();
    let children: Vec<Task> = task.children.iter().filter_map(kept).collect();
    let mut above = Vec::new();
    let mut up = task.parent.as_ref().and_then(kept);
    while let Some(t) = up {
        up = t.parent.as_ref().and_then(kept);
        above.push(t);
    }
    let folder = task.worktree.as_ref().unwrap_or(&task.cwd);
    let of = desk.reviewed(&task)?;
    let review = of.map(|of| {
        let folder = std::path::Path::new(of.worktree.as_ref().unwrap_or(&of.cwd));
        deck_work::review::told(&of, &deck_work::review::tree(folder))
    });
    let of = Of {
        review,
        above: &above,
        children: &children,
        holds: {
            let answers = ANSWERS.lock().unwrap_or_else(PoisonError::into_inner);
            let its = answers
                .iter()
                .filter(|(run, _)| Some(run) == task.run().as_ref());
            its.flat_map(|(_, l)| l.clone())
                .chain(waiting(id))
                .collect()
        },
        now: Some(brief::look(std::path::Path::new(folder))),
    };
    Ok(brief::brief(desk.ledger, &task, of))
}

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !on() {
        return Err(unknown("deck.task.", method));
    }
    let by = by(params);
    let shown = |desk: &Desk, id: &str| desk.show(id).map(|s| json!(s));
    let task = match method {
        "open" => open(params, &by)?,
        "list" => {
            let _alone = alone();
            let desk = desk()?;
            let who = who(&desk, &by, params)?;
            let all = desk.tasks.all().map_err(deck_work::desk::refused)?;
            let mut tasks: Vec<_> = all.iter().filter(|t| sees(&who, t)).collect();
            tasks.sort_by_key(|t| (std::cmp::Reverse(t.created_ms), t.id.clone()));
            return Ok(json!(List {
                tasks: tasks.into_iter().map(Task::short).collect(),
                now_ms: desk.now,
            }));
        }
        "show" | "brief" => {
            let desk = {
                let _alone = alone();
                desk()?
            };
            let own = if params["mine"] == true {
                let none = || ("not_found", "this session works on no task".to_string());
                Some(desk.of_caller(&by)?.ok_or_else(none)?.id)
            } else {
                None
            };
            let id = own.as_deref().map_or_else(|| id(params), Ok)?;
            let who = who(&desk, &by, params)?;
            if !sees(&who, &desk.get(id)?) {
                // Not even that it is there.
                return Err(("not_found", "there is no such task".into()));
            }
            if method == "brief" {
                return Ok(json!({ "text": told(&desk, id)? }));
            }
            return shown(&desk, id);
        }
        "note" => {
            let _alone = alone();
            desk()?.note(&read::<Note>(params)?, params, &by)?
        }
        "effect" => {
            let _alone = alone();
            desk()?.effect(&read::<EffectSaid>(params)?, &by)?
        }
        "review" => {
            let said: deck_work::review::Said = read(params)?;
            let task = {
                let _alone = alone();
                desk()?.get(&said.id)?
            };
            // It may take a while: nobody waits for it.
            let folder = task.worktree.as_ref().unwrap_or(&task.cwd);
            let now = deck_work::review::tree(std::path::Path::new(folder));
            let now = now.map_err(|e| ("not_ready", e))?;
            let _alone = alone();
            desk()?.review(said, &by, &now)?
        }
        "plan" => {
            let plan: Plan = read(&params["plan"])?;
            let rev = params["rev"].as_u64();
            let rev = rev.ok_or(("invalid_params", "rev is required".to_string()))?;
            let of = {
                let _alone = alone();
                desk()?.get(id(params)?)?
            };
            let role = |role: &str| super::role::assigned(role, &of).map(drop);
            let _alone = alone();
            desk()?.plan(id(params)?, rev, plan, &by, &role)?
        }
        "handover" => {
            let hands = HANDS.get().ok_or_else(|| unknown("deck.task.", method))?;
            let h: Handover = read(params)?;
            let task = {
                let _alone = alone();
                desk()?.handover(&h, &by)?
            };
            if task.attempt.is_some() {
                hands.end(&task);
            }
            NEWS.store(true, Ordering::Relaxed);
            task
        }
        "route" => {
            let (task, all) = {
                let _alone = alone();
                let desk = desk()?;
                let all = desk.tasks.all().map_err(deck_work::desk::refused)?;
                (seen(&desk, &by, params)?, all)
            };
            let here = Here::default();
            let prefer = here.role(&task).map_err(|e| ("not_found", e))?;
            let prefer = prefer.map(|(_, p)| p).unwrap_or_default();
            let now = deck_accounts::now_ms();
            let at_work = wait::at_work(&all);
            let routed = wait::routed(&task, prefer, &here, route::route, &rests(), &at_work, now);
            return Ok(json!(routed));
        }
        "kit" => {
            let _alone = alone();
            return Ok(json!(kit(&seen(&desk()?, &by, params)?)));
        }
        "holds" | "hold.answer" => {
            let book = super::policy::holds().map_err(|e| ("disk", e))?;
            let task = {
                let _alone = alone();
                seen(&desk()?, &by, params)?
            };
            if method == "hold.answer" {
                users_own(&by)?;
                let said: Said = read(params)?;
                let hold = word(params, "hold").unwrap_or("");
                if !book.open(Some(&task.id)).iter().any(|h| h.id == hold) {
                    return Err(("not_found", format!("the task asks nothing under {hold}")));
                }
                let seq = params["seq"].as_u64().unwrap_or(0);
                let shown = book.answer(hold, seq, &said, deck_accounts::now_ms());
                let shown = shown.map_err(|e| ("conflict", e))?;
                {
                    let _alone = alone();
                    desk()?.held_so(&shown);
                }
                // To the session that works on it now, else with the next brief.
                if let Err(why) = hear(&task) {
                    tracing::warn!(task = %task.id, %why, "the user's answer is not sent yet");
                }
            }
            let holds = book.open(Some(&task.id));
            return Ok(json!(Holds { holds }));
        }
        "done" | "cancel" => {
            let state = match method {
                "done" if by != By::default() => reviewed(id(params)?)?,
                _ => None,
            };
            let lock = alone();
            let desk = desk()?;
            let (id, rev) = (id(params)?, params.get("rev").and_then(Value::as_u64));
            if method == "done" {
                let result = word(params, "result").unwrap_or("");
                desk.done_in(id, rev, result, &by, state.as_deref())?
            } else {
                let gone = desk.cancel(id, rev, &by)?;
                drop(lock);
                // A chat that was there before its task is the user's to close.
                let marked = |t: &&Task| t.attempt.as_ref().is_some_and(|a| !a.unmarked);
                if let Some(hands) = HANDS.get() {
                    gone.iter().filter(marked).for_each(|t| drop(hands.end(t)));
                }
                // The task itself is the first.
                gone.into_iter().next().expect("itself at least")
            }
        }
        _ => return Err(unknown("deck.task.", method)),
    };
    let _alone = alone();
    shown(&desk()?, &task.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attempt_goes_on_with_the_conversation_the_user_took() {
        let of = |n: u32, unmarked: bool| Attempt {
            n,
            unmarked,
            session: "s-1".into(),
            provider: "claude".into(),
            token: Fence("x".into()),
            ..Attempt::default()
        };
        let by = json!({ "task": "t", "n": 2, "token": "x" });
        let chosen = |attempt: Value| {
            json!({ "session": "s-2", "provider": "codex",
                "account": "codex:a", "attempt": attempt })
        };
        let mut a = of(2, false);
        assert!(!takes(&mut a, "t", &Value::Null));
        assert!(takes(&mut a, "t", &chosen(by.clone())));
        assert_eq!((&*a.session, &*a.provider), ("s-2", "codex"));
        assert_eq!(a.account.as_deref(), Some("codex:a"));
        assert!(!takes(&mut a, "t", &chosen(by.clone())), "it has it");
        // It changed hands meanwhile, is over, or is not this host's.
        assert!(!takes(&mut of(3, false), "t", &chosen(by.clone())));
        assert!(!takes(&mut of(2, false), "other", &chosen(by.clone())));
        let mut over = of(2, false);
        over.ended_ms = Some(1);
        assert!(!takes(&mut over, "t", &chosen(by)));
        // A chat that became a task's, whose host does not know of it yet.
        assert!(!takes(&mut of(1, false), "t", &chosen(Value::Null)));
        assert!(takes(&mut of(1, true), "t", &chosen(Value::Null)));
    }
}
