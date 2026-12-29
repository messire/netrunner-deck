//! `deck.learn.*`: learned items and the curator (ADR 0018). What they are and
//! when they count is `deck_work::{learn, apply, curate}`; here is where the
//! ledger, transcripts, the policy, the sandbox and the model are asked. Off
//! until `orchestra.json` says `"tasks": true`; by itself it reads finished
//! tasks only when `<config>/curator.json` says `"on": true`.
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

use deck_agent::guard::paths;
use deck_catalog::check::{Ran, Sandbox};
use deck_catalog::item::{Body, Kind, Origin, Role, State};
use deck_catalog::ops::By;
use deck_catalog::resolve::{assign, on_trial};
use deck_catalog::Catalogue;
use deck_constructs::engine::{AskError, Engine};
use deck_constructs::ledger::{Query, Record};
use deck_constructs::turn::At;
use deck_constructs::{run, runs, sandbox};
use deck_work::apply::{fit, hand, Around, Fit};
use deck_work::curate::{self, Kept, Settings, OWN};
use deck_work::learn::{self, Call, Cause, Event};
use deck_work::policy::{bound, Class, Who};
use deck_work::task::{RoleRef, Task};
use serde_json::{json, Value};

use super::harness::key_of;
use super::machine::now_ms;
use super::opt_in::{unknown, Refused};
use super::role::{by, catalogue, changed_tasks, open_tasks, switched_on, task_of};

/// So long the model may take for one answer.
const WITHIN: Duration = Duration::from_secs(300);
/// Finished tasks are looked for this often, and after a refusal this late again.
const LOOK_MS: u64 = 60_000;
const LATER_MS: u64 = 3_600_000;
/// A server that starts reads what ended so long before.
const BACK_MS: u64 = 86_400_000;

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    if !switched_on() {
        return Err(unknown("deck.learn.", method));
    }
    let by = by(params);
    match method {
        "from" => from(params, &by),
        "curator.get" => curator(),
        "curator.set" => {
            if by != By::User {
                return Err(("users_own", "only the user does that, in Deck".into()));
            }
            set(params)?;
            curator()
        }
        _ => match learn::call(catalogue(), method, params, &by, now_ms()) {
            None => Err(unknown("deck.learn.", method)),
            Some(r) => r.map_err(|e| (e.code(), e.to_string())),
        },
    }
}

// ---- the curator's settings and what it keeps ----

fn settings() -> Result<Settings, String> {
    let path = crate::config::config_dir().join("curator.json");
    match std::fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        text => text
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_slice(&t).map_err(|e| e.to_string()))
            .map_err(|e| format!("{}: {e}", path.display())),
    }
}

fn kept<R>(change: impl FnOnce(&mut Kept) -> R) -> Result<R, String> {
    let all = catalogue().shared("curator", change);
    all.map_err(|e| e.to_string())
}

fn curator() -> Result<Value, Refused> {
    let settings = settings().map_err(|e| ("disk", e))?;
    let now = now_ms();
    let shown = kept(|k| {
        // Time alone ends a trial too.
        if settings.on {
            curate::settle(catalogue(), k, now)?;
        }
        Ok::<_, deck_catalog::store::Error>(k.shown(settings, now))
    });
    let shown = shown.map_err(|e| ("disk", e))?;
    Ok(json!(shown.map_err(|e| (e.code(), e.to_string()))?))
}

fn set(params: &Value) -> Result<(), Refused> {
    let disk = |e: String| ("disk", e);
    let mut new = json!(settings().map_err(disk)?);
    for name in ["on", "questions_a_day", "tokens_a_day"] {
        if let Some(value) = params.get(name) {
            new[name] = value.clone();
        }
    }
    let new: Settings =
        serde_json::from_value(new).map_err(|e| ("invalid_params", e.to_string()))?;
    let text = serde_json::to_vec_pretty(&new).map_err(|e| disk(e.to_string()))?;
    let path = crate::config::config_dir().join("curator.json");
    let tmp = path.with_extension("tmp");
    let written = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path));
    written.map_err(|e| disk(format!("{}: {e}", path.display())))
}

// ---- a question ----

/// One at a time on this server.
static ASKING: Mutex<()> = Mutex::new(());

/// Is there a policy at all?
fn limited() -> bool {
    crate::config::config_dir().join("policy.json").exists()
}

/// May the model read what is of this folder, and of this task's sessions?
fn may_ask(folder: &str, task: Option<(&Task, &[Record])>) -> Result<(), String> {
    if !limited() {
        return Ok(());
    }
    let ids = task.map_or(Vec::new(), |(t, records)| learn::sessions(t, records));
    let mut sessions = Vec::new();
    for id in ids {
        let mut bound = bound::read(&crate::config::config_dir(), &id)?;
        // It may have worked in another folder than the task has now.
        let folders = deck_accounts::archive::folders_of(&id).unwrap_or_default();
        bound
            .seen
            .extend(folders.iter().map(|f| paths::real(f, "")));
        sessions.push((id, bound));
    }
    let task = task.map(|(t, _)| t.id.clone());
    let who = Who {
        task: task.clone(),
        provider: Some("claude".into()),
        account: deck_accounts::machine::login_account(),
        ..Default::default()
    };
    let book = super::policy::book(task.as_deref());
    learn::may_read(&book, &who, &paths::real(folder, ""), &sessions)
}

/// Counted before it is asked, within the limits of the day.
fn ask(system: &str, prompt: &str) -> Result<String, String> {
    let limits = settings()?;
    kept(|k| k.day.take(&limits, now_ms()))??;
    let stop = AtomicBool::new(false);
    let stage = deck_usage::stage::SERVICE;
    let who = super::ask::of_component("learning", None, stage);
    let said = super::ask::claude_answers(who, system, prompt, None, WITHIN, &stop);
    let tokens = said.as_ref().ok().and_then(|(_, cost)| {
        let of = |name: &str| cost[name].as_u64();
        let (read, write) = (of("cache_read"), of("cache_write"));
        Some(of("in")? + of("out")? + read.unwrap_or(0) + write.unwrap_or(0))
    });
    kept(|k| k.day.used(tokens, now_ms()))?;
    said.map(|(text, _)| text).map_err(|e| match e {
        AskError::Later { reason, .. } => reason,
        AskError::Failed(why) => why,
    })
}

/// The node's sandbox, without network and without a secret.
struct Walled;

impl Sandbox for Walled {
    fn run(&self, script: &str, input: &str, within_ms: u64) -> Ran {
        let none = |why: String| Ran::NoSandbox { why };
        if let Err(why) = sandbox::support() {
            return none(why);
        }
        // `#!/usr/bin/env python3` and `#!/bin/sh`.
        let first = script.lines().next().and_then(|l| l.strip_prefix("#!"));
        let program = first
            .and_then(|l| l.split_whitespace().last())
            .unwrap_or("sh");
        let program = program.rsplit('/').next().unwrap_or(program);
        if !["sh", "bash", "python3", "node"].contains(&program) {
            return none(format!("{program} does not run there"));
        }
        let mark = runs::random();
        let dir = crate::session::data_dir().join("learn-try").join(&mark);
        let (package, data) = (dir.join("package"), dir.join("data"));
        let ran = (|| {
            let err = |e: std::io::Error| e.to_string();
            std::fs::create_dir_all(&package).map_err(err)?;
            std::fs::create_dir_all(&data).map_err(err)?;
            std::fs::write(package.join("script"), script).map_err(err)?;
            std::fs::write(package.join("input.json"), input).map_err(err)?;
            let (package, data) = (
                run::canonical(&package).map_err(err)?,
                run::canonical(&data).map_err(err)?,
            );
            let mut out = String::new();
            let job = run::Job {
                argv: &[program.to_string(), "script".into()],
                package: &package,
                data: &data,
                step: "try",
                trial: true,
                input: String::new(),
                secrets: &[],
                walls: sandbox::Walls {
                    network: false,
                    read: Vec::new(),
                    processes: 16,
                    memory_mb: 512,
                },
                timeout: Some(Duration::from_millis(within_ms)),
                output_max: 256 * 1024,
                mark: &mark,
                stop: Default::default(),
            };
            let end = run::run(&job, |line| {
                out.push_str(line);
                out.push('\n');
            })?;
            let code = match end.end {
                run::End::Exit(code) => Some(code),
                _ => None,
            };
            Ok::<Ran, String>(Ran::Ended { code, out })
        })();
        sandbox::forget(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        ran.unwrap_or_else(none)
    }
}

// ---- chosen material ----

fn from(params: &Value, by: &By) -> Result<Value, Refused> {
    let invalid = |why: String| ("invalid_params", why);
    let path = params["path"].as_str().filter(|p| !p.is_empty());
    let path = path.ok_or_else(|| invalid("path: a file or a folder".into()))?;
    let real = run::canonical(Path::new(path)).map_err(|e| invalid(format!("{path}: {e}")))?;
    let task = task_of(params);
    if let By::Agent(_) = by {
        // Its own reading is checked by ICE; this must be no way around.
        let own = task
            .as_ref()
            .and_then(|t| run::canonical(Path::new(&t.cwd)).ok());
        if !own.is_some_and(|dir| real.starts_with(dir)) {
            let why = "an agent takes material only from the folder of its task";
            return Err(("denied", why.into()));
        }
    }
    let engine = super::construct::engine();
    let engine = engine.ok_or(("not_ready", "this server has no ledger yet".to_string()))?;
    let folder = match real.is_dir() {
        true => real.as_path(),
        false => real.parent().unwrap_or(&real),
    };
    let folder = folder.to_string_lossy().into_owned();
    let of = task.as_ref().map(|t| (t, records(engine, &t.id)));
    let of = of.as_ref().map(|(t, records)| (*t, records.as_slice()));
    may_ask(&folder, of).map_err(|why| ("denied", why))?;
    let (text, hash) = learn::chosen(&real).map_err(invalid)?;
    let scope = key_of(&folder).unwrap_or_else(|| format!("material/{}", &hash[..12]));
    let _one = match ASKING.try_lock() {
        Ok(one) => one,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            return Err((
                "not_ready",
                "something else is being read: ask again later".into(),
            ));
        }
    };
    let event = Event {
        cause: Cause::Material {
            path: real.to_string_lossy().into_owned(),
            hash,
        },
        goal: "",
        records: &[],
        calls: &[],
        scope: &scope,
        outcome: None,
        text: Some(&text),
        origin: match &task {
            Some(t) => Origin::Agent { task: t.id.clone() },
            None => Origin::Import { task: None },
        },
        secrets: &engine.known_secrets(),
    };
    let learnt = learn::learn(
        catalogue(),
        engine.ledger(),
        &event,
        &ask,
        &Walled,
        now_ms(),
    );
    Ok(json!(learnt.map_err(|why| ("failed", why))?))
}

// ---- finished tasks ----

/// What the ledger has of a task, the oldest first.
fn records(engine: &Engine, task: &str) -> Vec<Record> {
    let of = Query {
        task: Some(task.into()),
        limit: 500,
        ..Default::default()
    };
    let mut found = engine.ledger().search(&of).map(|r| r.0).unwrap_or_default();
    found.sort_by_key(|r| r.seq);
    found
}

/// The tool calls of all sessions that worked on it.
fn calls(task: &Task, records: &[Record]) -> Vec<Call> {
    let mut all = Vec::new();
    for session in learn::sessions(task, records) {
        let text = super::transcript::tail(&session).unwrap_or_default();
        all.extend(learn::calls(&text, &session));
    }
    all
}

/// Called by the server's own loop every second. What it finds is worked
/// through beside it: an answer of a model takes minutes.
pub(crate) fn look() {
    static LAST: AtomicU64 = AtomicU64::new(0);
    static WORKS: AtomicBool = AtomicBool::new(false);
    let now = now_ms();
    if now.saturating_sub(LAST.load(Ordering::Relaxed)) < LOOK_MS || !switched_on() {
        return;
    }
    let Some(engine) = super::construct::engine() else {
        return;
    };
    if WORKS.swap(true, Ordering::Relaxed) {
        return;
    }
    LAST.store(now, Ordering::Relaxed);
    let spawned = crate::thread_spawn::spawn_named("deck-learn", move || {
        struct Done;
        impl Drop for Done {
            fn drop(&mut self) {
                WORKS.store(false, Ordering::Relaxed);
            }
        }
        let _done = Done;
        if let Err(why) = events(engine, now) {
            tracing::warn!(%why, "what finished tasks teach waits");
            LAST.store(now + LATER_MS - LOOK_MS, Ordering::Relaxed);
        }
    });
    if spawned.is_err() {
        WORKS.store(false, Ordering::Relaxed);
    }
}

/// What ended since the last time. Without an event nothing is asked, read or
/// written. `Err`: some of it is looked at again later.
fn events(engine: &Engine, now: u64) -> Result<(), String> {
    // Kept on disk too: what ended before a stop of days is read after it.
    static SINCE: AtomicU64 = AtomicU64::new(0);
    let place = crate::session::data_dir().to_string_lossy().into_owned();
    let since = match SINCE.load(Ordering::Relaxed) {
        0 => kept(|k| k.since.get(&place).copied())?.unwrap_or(now.saturating_sub(BACK_MS)),
        n => n,
    };
    // A failed one may go on in other hands: it is only marked.
    let mut tasks = changed_tasks(since);
    tasks.retain(|t| t.at.over() || t.at == At::Failed);
    let on = settings()?.on;
    let secrets = engine.known_secrets();
    let mut late = Ok(());
    for task in &tasks {
        let spent = || super::task::HANDS.get().and_then(|h| h.spent(task).tokens);
        if task.at == At::Failed {
            let tokens = spent();
            kept(|k| k.failed(task, tokens, now))?;
            continue;
        }
        let records = records(engine, &task.id);
        let project = key_of(&task.cwd);
        if task.at != At::Cancelled {
            for (id, n) in learn::taken(&records) {
                let ok = task.at == At::Done;
                let noted = learn::ended(catalogue(), (&id, n), &task.id, ok, now);
                noted.map_err(|e| e.to_string())?;
            }
        }
        let allowed = may_ask(&task.cwd, Some((task, &records)));
        let mut counted = task.clone();
        if allowed.is_err() || !on {
            // Its words are for nobody else: only that it ended counts.
            counted.class = Some(Class::Private);
        }
        let tokens = spent();
        let end = curate::End {
            tokens,
            project: project.as_deref(),
            secrets: &secrets,
            now_ms: now,
        };
        kept(|k| k.ended(&counted, end))?;
        if on && task.at == At::Done && allowed.is_ok() {
            if let Err(why) = teach(engine, task, &records, project, now) {
                late = Err(why);
            }
        }
    }
    if on {
        late = late.and(postmortems(engine, since, now));
    }
    if on && !tasks.is_empty() {
        let open = open_tasks();
        let used = |role: &str| {
            let given = |t: &Task| t.attempt.as_ref()?.role.as_ref().map(|r| r.id == role);
            let asked = |t: &Task| t.role.as_deref() == Some(role);
            open.iter().any(|t| asked(t) || given(t) == Some(true))
        };
        let settled = kept(|k| {
            curate::settle(catalogue(), k, now)
                .and_then(|()| curate::tidy(catalogue(), k, &used, now))
        })?;
        settled.map_err(|e| e.to_string())?;
        late = late.and(mend(engine, now));
    }
    late?;
    // A second back: a file may have been written while this began.
    let next = now.saturating_sub(1000);
    if !tasks.is_empty() || SINCE.load(Ordering::Relaxed) == 0 {
        kept(|k| k.since.insert(place, next))?;
    }
    SINCE.store(next, Ordering::Relaxed);
    Ok(())
}

fn asking() -> MutexGuard<'static, ()> {
    ASKING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn teach(
    engine: &Engine,
    task: &Task,
    records: &[Record],
    project: Option<String>,
    now: u64,
) -> Result<(), String> {
    let cause = Cause::Task {
        task: task.id.clone(),
    };
    if engine.ledger().has(&cause.op()) {
        return Ok(());
    }
    let known: Vec<_> = learn::offered(catalogue(), &By::User)
        .into_iter()
        .map(|(_, body)| body)
        .filter(|l| l.scope.is_none() || l.scope == project)
        .collect();
    if learn::worth(task, records, &known).is_none() {
        return Ok(());
    }
    let own = format!("task/{}", task.id);
    let calls = calls(task, records);
    let event = Event {
        cause,
        goal: &task.goal,
        records,
        calls: &calls,
        scope: project.as_deref().unwrap_or(&own),
        outcome: task.result.clone(),
        text: None,
        origin: Origin::Agent {
            task: task.id.clone(),
        },
        secrets: &engine.known_secrets(),
    };
    let _one = asking();
    learn::learn(catalogue(), engine.ledger(), &event, &ask, &Walled, now).map(drop)
}

/// A postmortem has no calls to show: what comes of it are signs, facts by
/// word and guesses, and so a draft.
fn postmortems(engine: &Engine, since: u64, now: u64) -> Result<(), String> {
    // Whose data they hold is not known here: with a policy none is sent.
    if limited() {
        return Ok(());
    }
    let of = Query {
        kind: Some("postmortem".into()),
        from_ms: Some(since),
        limit: 20,
        ..Default::default()
    };
    for record in engine.ledger().search(&of)?.0 {
        let cause = Cause::Postmortem { seq: record.seq };
        if engine.ledger().has(&cause.op()) || record.text.is_empty() {
            continue;
        }
        let scope = format!("bot/{}", record.bot.as_deref().unwrap_or("-"));
        let event = Event {
            cause,
            goal: "What went wrong, and why",
            records: std::slice::from_ref(&record),
            calls: &[],
            scope: &scope,
            outcome: None,
            text: None,
            origin: Origin::Curator,
            secrets: &engine.known_secrets(),
        };
        let _one = asking();
        learn::learn(catalogue(), engine.ledger(), &event, &ask, &Walled, now)?;
    }
    Ok(())
}

// ---- roles ----

fn role_at(id: &str) -> Option<(deck_catalog::Item, Role)> {
    let item = catalogue().get(Kind::Role, id).ok()?;
    match catalogue().version(Kind::Role, id, 0).ok()?.body {
        Body::Role(role) => Some((item, role)),
        Body::Learned(_) => None,
    }
}

/// A role that reviews blamed in more than one task gets a changed version, on
/// trial.
fn mend(engine: &Engine, now: u64) -> Result<(), String> {
    let Some((_, curator)) = role_at(OWN) else {
        return Ok(());
    };
    for id in kept(|k| k.faults.keys().cloned().collect::<Vec<_>>())? {
        let Some((item, role)) = role_at(&id) else {
            continue;
        };
        if item.pinned || item.state != State::Active || id == OWN {
            continue;
        }
        let Some(faults) = kept(|k| k.repeated(&id, item.active))? else {
            continue;
        };
        let secrets = engine.known_secrets();
        let (system, prompt) = curate::question(&curator, &id, &role, &faults);
        let prompt = deck_constructs::secrets::clean(&prompt, &secrets);
        let _one = asking();
        // Without an answer the remarks stay for the next time.
        let said = ask(&system, &prompt)?;
        match curate::changed(&said, &role, &faults, &secrets) {
            Ok(None) => kept(|k| k.heard(&id, &faults))?,
            Err(why) => {
                tracing::warn!(role = %id, %why, "the curator's answer was refused");
                kept(|k| k.heard(&id, &faults))?;
            }
            Ok(Some(new)) => {
                let tried = kept(|k| curate::propose(catalogue(), k, &item, new, &faults, now))?;
                if let Err(why) = tried {
                    // Somebody changed the role meanwhile: theirs counts.
                    tracing::info!(role = %id, %why, "no trial");
                }
            }
        }
    }
    Ok(())
}

/// The role a task's next attempt works under, and the order it prefers; the
/// one place where a trial decides about the version. `Err`: it names one it
/// cannot have.
#[allow(dead_code)] // `Node::role` in `api/task.rs` asks it (#138).
pub(crate) fn role_for(task: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String> {
    let Some(id) = &task.role else {
        return Ok(None);
    };
    let project = key_of(&task.cwd);
    // A step may take what was made for the task above it.
    let top = task.id.split('/').next().unwrap_or(&task.id);
    let mut role = assign(catalogue(), id, Some(&task.id), project.as_deref());
    let mut whose = task.id.as_str();
    if role.is_err() {
        role = assign(catalogue(), id, Some(top), project.as_deref());
        whose = top;
    }
    let mut role = role.map_err(|e| e.to_string())?;
    // Switched off, the version that counts is the one for everybody.
    let mut n = role.version;
    let item = catalogue().get(Kind::Role, id).map_err(|e| e.to_string())?;
    if item.active == n && settings()?.on {
        n = kept(|k| k.version(&item, task, project.as_deref()))?;
    }
    if n != role.version {
        let new = on_trial(catalogue(), id, n, Some(whose), project.as_deref());
        role = new.map_err(|e| e.to_string())?;
    }
    let is = RoleRef {
        id: role.id,
        version: role.version,
        hash: role.hash,
    };
    Ok(Some((is, role.role.prefer)))
}

// ---- learned items in the index ----

/// How `body` fits the case the caller is in.
pub(crate) fn fits(
    body: &deck_catalog::item::Learned,
    task: Option<&Task>,
    besides: &str,
) -> (Fit, String) {
    let mut lines: Vec<String> = besides.lines().map(str::to_string).collect();
    if let (Some(task), Some(engine)) = (task, super::construct::engine()) {
        let records = records(engine, &task.id);
        let calls = calls(task, &records);
        lines.extend(learn::lines(&task.goal, &records, &calls));
    }
    let around = Around {
        lines,
        // Whoever may not see it was not offered it.
        scope: body.scope.clone(),
    };
    let fit = fit(body, &around);
    let text = hand(body, &fit);
    (fit, text)
}

/// Notes that a task works with an item, or at once how that ended.
pub(crate) fn uses(
    task: &Task,
    id: &str,
    version: u32,
    worked: Option<bool>,
) -> Result<(), Refused> {
    if let Some(ok) = worked {
        let ended = learn::ended(catalogue(), (id, version), &task.id, ok, now_ms());
        return ended.map_err(|e| (e.code(), e.to_string()));
    }
    let Some(engine) = super::construct::engine() else {
        return Ok(());
    };
    let note = learn::takes_note(&task.id, id, version, now_ms());
    let noted = engine.ledger().append(note, &engine.known_secrets());
    noted.map(drop).map_err(|e| ("disk", e))
}
