//! Taking a bot from one node to another (#73). Deck carries it, step by
//! step; at every step at most one node may run it, and a step repeated
//! after a lost answer changes nothing more:
//!
//! 1. `receive` on the new node: a copy that is `arriving` and cannot start;
//!    its trial runs there.
//! 2. `leave` on the old one: it stops, and starts no more.
//! 3. `handover` on the old one, once it does nothing: cursor, events, keys
//!    of what is through, history, data folder.
//! 4. `accept` on the new one.
//! 5. `gone` on the old one: the copy there is deleted.
//! 6. `settle` on the new one: it runs again as it did before.
//!
//! What contract 2 adds travels too: the bot's life and looks, its tasks, its
//! holds (to be asked anew, a grant stays behind), sessions that were cut, and
//! what it knows from the ledger. So does that its version is one of before
//! (`store::as_before`). `leave` is told the target's `features` and
//! refuses when something would be lost there; a Deck that names none is too
//! old to carry it.
//!
//! Giving up before 5: `refuse` on the new node deletes the copy, then
//! `stay` on the old one. Secrets never travel, only their names; nor does what
//! is still to be confirmed (`confirm`): it ends as unclear on the old node.

use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};

use crate::engine::{files_of, internal, missing, text, Engine, Live, Refusal};
use crate::ledger::{sync_dir, Query, Record};
use crate::spec::{LifeKind, Spec};
use crate::store::{make_dirs, write_whole, Bot, Desired, Meta, RunRecord, Stage, State};
use crate::{confirm, hold, life, queue, runs};

/// What the data folder may weigh to travel.
const DATA_MAX: u64 = 4 * 1024 * 1024;

/// So many records of the ledger go with a bot, and so large all together.
const RECORDS: usize = 500;
const RECORDS_MAX: usize = 1024 * 1024;

type Answer = Result<Value, Refusal>;

fn walk(dir: &Path, on: &mut dyn FnMut(&Path, u64)) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // A link a bot made is not followed out of its folder.
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            walk(&e.path(), on);
        } else if kind.is_file() {
            on(&e.path(), e.metadata().map_or(0, |m| m.len()));
        }
    }
}

pub(crate) fn size_of(dir: &Path) -> u64 {
    let mut sum = 0;
    walk(dir, &mut |_, n| sum += n);
    sum
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    text.as_bytes()
        .chunks(2)
        .map(|p| Some(digit(p[0])? << 4 | digit(*p.get(1)?)?))
        .collect()
}

pub(crate) fn call(engine: &Engine, method: &str, params: &Value) -> Option<Answer> {
    let known = matches!(
        method,
        "receive" | "leave" | "handover" | "accept" | "gone" | "settle" | "refuse" | "stay"
    );
    known.then(|| {
        let id = text(params, "id")?;
        match method {
            "receive" => receive(engine, id, params),
            "leave" => leave(engine, id, text(params, "to")?, params),
            "handover" => handover(engine, id),
            "accept" => accept(engine, id, params),
            "settle" => settle(engine, id),
            "stay" => {
                meta(engine, id, |b| {
                    b.meta.leaving = None;
                    Ok(())
                })?;
                engine.get(id)
            }
            // `gone` and `refuse`: only the copy that may not run goes.
            _ => {
                let ours = engine.read(id, |b| {
                    if method == "gone" {
                        b.meta.leaving.is_some()
                    } else {
                        b.meta.arriving
                    }
                });
                match ours {
                    // It went before the answer got lost.
                    Err(_) => Ok(json!({ "deleted": true })),
                    Ok(false) => Err(("not_moving", "this copy is not being moved".into())),
                    Ok(true) => engine.remove(id).map(|()| json!({ "deleted": true })),
                }
            }
        }
    })
}

/// Changes a bot's own record and writes it down.
fn meta(
    engine: &Engine,
    id: &str,
    f: impl FnOnce(&mut Bot) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    engine
        .with(id, |l| {
            f(&mut l.bot)?;
            l.bot.meta.revision += 1;
            l.bot.save_meta().map_err(internal)
        })
        .map_err(|_| missing(id))?
}

fn receive(engine: &Engine, id: &str, params: &Value) -> Answer {
    // An id becomes a folder's name.
    if !id.starts_with("bot-")
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || id.len() > 64
    {
        return Err(("invalid_params", "id is not a bot's".into()));
    }
    match engine.read(id, |b| b.meta.arriving) {
        Ok(true) => return engine.get(id),
        Ok(false) if life::holds(engine, id) => {
            return Err((
                "exists",
                "that bot ended on this node: it is in its archive".into(),
            ))
        }
        Ok(false) => return Err(("exists", "this node has that bot already".into())),
        Err(_) => {}
    }
    let spec = Spec::parse(params.get("spec").cloned().unwrap_or_default())
        .map_err(|e| ("invalid_params", e))?;
    let files = files_of(params.get("files"))?;
    let meta = Meta {
        id: id.into(),
        owner: engine.owner.clone(),
        created_ms: params
            .get("created_ms")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| engine.host.now_ms()),
        version: 1,
        last_version: 1,
        revision: 1,
        request_id: format!("move:{id}"),
        made_by: None,
        parent: None,
        arriving: true,
        leaving: None,
    };
    let bot = Bot::create(&engine.root, meta, spec, &files).map_err(|e| ("invalid_params", e))?;
    engine.adopt(bot)?;
    engine.get(id)
}

/// The parts of contract 2 the bot cannot do without over there.
fn needs(live: &Live) -> Vec<(&'static str, &'static str)> {
    let mut out = Vec::new();
    if live.bot.spec.life().kind != LifeKind::Persistent {
        out.push(("life", "a life that ends by itself"));
    }
    if hold::needs_holds(live) {
        out.push(("holds", "calls and questions that wait for the user"));
    }
    if live.bot.spec.queue.is_some() || !live.tasks.tasks.is_empty() {
        out.push(("queue", "a queue of tasks"));
    }
    if confirm::does(&live.bot.spec) {
        out.push(("confirm", "a program that confirms what its sessions did"));
    }
    if (live.bot.spec.whole()).is_some_and(|(a, _)| a.harness.is_some()) {
        out.push(("harness", "a harness of its own"));
    }
    if crate::first::has(&live.bot.spec) {
        out.push(("first", "a first stage"));
    }
    out
}

fn leave(engine: &Engine, id: &str, to: &str, params: &Value) -> Answer {
    if engine.read(id, |b| b.meta.arriving)? {
        return Err(("moving", "the bot is being moved here".into()));
    }
    let now = engine.host.now_ms();
    let needs =
        engine.read_live(id, |l| life::may_change(l, "leave", now).map(|()| needs(l)))??;
    let there: Option<Vec<&str>> = params
        .get("features")
        .and_then(Value::as_array)
        .map(|f| f.iter().filter_map(Value::as_str).collect());
    for (feature, what) in needs {
        match &there {
            None => {
                return Err((
                    "unsupported",
                    format!("this bot has {what}, and this Deck is too old to carry that: update Deck, then move it"),
                ))
            }
            Some(f) if !f.contains(&feature) => {
                return Err((
                    "unsupported",
                    format!("this bot has {what}, and {to} does not do `{feature}` yet: update deck-server there, then move it"),
                ))
            }
            _ => {}
        }
    }
    let heavy = engine.read(id, |b| size_of(&b.data()))?;
    if heavy > DATA_MAX {
        return Err((
            "too_large",
            format!(
                "its data folder holds {} MB; at most 4 MB can be moved",
                heavy / 1024 / 1024
            ),
        ));
    }
    let mut busy = false;
    meta(engine, id, |b| {
        b.meta.leaving = Some(to.into());
        Ok(())
    })?;
    engine
        .with(id, |l| {
            l.halt();
            busy = !l.idle();
        })
        .map_err(|_| missing(id))?;
    // Its sessions cannot come along: they finish here first.
    Ok(json!({ "stopped": !busy && engine.host.children(id).is_empty() }))
}

/// What the bot knows and what is not through, the oldest first.
fn records(engine: &Engine, id: &str) -> Result<Vec<Record>, Refusal> {
    let open = engine.read(id, |b| {
        let keys = b.state.events.iter().map(|e| e.key.clone());
        keys.collect::<std::collections::HashSet<_>>()
    })?;
    let q = Query {
        bot: Some(id.into()),
        limit: 20 * RECORDS,
        ..Default::default()
    };
    let (all, _) = engine.ledger.search(&q).map_err(|e| ("unavailable", e))?;
    let mut size = 0;
    let known = |k: &str| {
        matches!(
            k,
            "fact" | "hypothesis" | "attempt" | "decision" | "next" | "end"
        )
    };
    let mut out: Vec<Record> = all
        .into_iter()
        .filter(|r| known(&r.kind) || r.task.as_ref().is_some_and(|t| open.contains(t)))
        .take(RECORDS)
        .take_while(|r| {
            size += r.text.len() + r.data.to_string().len() + 200;
            size <= RECORDS_MAX
        })
        .map(|mut r| {
            // Its number is another one there; a step repeated is still one record.
            let op = format!("{id}/moved/{}/{}", r.at_ms, r.seq);
            r.op.get_or_insert(op);
            r
        })
        .collect();
    out.reverse();
    Ok(out)
}

fn handover(engine: &Engine, id: &str) -> Answer {
    if !engine.host.children(id).is_empty() {
        return Err(("busy", "sessions the bot opened are still at work".into()));
    }
    engine.write_notes();
    let records = records(engine, id)?;
    engine
        .with(id, |l| {
            let b = &l.bot;
            if b.meta.leaving.is_none() {
                return Err(("not_moving", "the bot does not leave this node".into()));
            }
            if !l.idle() {
                return Err(("busy", "the bot still finishes its work".into()));
            }
            let root = b.data();
            let mut data = serde_json::Map::new();
            let mut lost = None;
            walk(&root, &mut |p, _| {
                let name = p.strip_prefix(&root).ok().and_then(Path::to_str).map(|n| n.replace('\\', "/"));
                match (name, std::fs::read(p)) {
                    (Some(n), Ok(bytes)) => drop(data.insert(n, json!(hex(&bytes)))),
                    (_, r) => lost = Some(format!("{}: {}", p.display(), r.err().map_or("not a name".into(), |e| e.to_string()))),
                }
            });
            match lost {
                Some(e) => Err(internal(e)),
                None => Ok(json!({ "as_before": b.as_before(b.meta.version), "state": b.state, "history": b.history, "data": data, "version": b.meta.version,
                    "life": life::pack(l), "tasks": *l.tasks, "holds": hold::leaving(l), "cut": l.sessions.cut, "ledger": records })),
            }
        })
        .map_err(|_| missing(id))?
}

fn accept(engine: &Engine, id: &str, params: &Value) -> Answer {
    let bad = |e: String| ("invalid_params", e);
    let state: State = serde_json::from_value(params.get("state").cloned().unwrap_or_default())
        .map_err(|e| bad(e.to_string()))?;
    let history: Vec<RunRecord> =
        serde_json::from_value(params.get("history").cloned().unwrap_or(json!([])))
            .map_err(|e| bad(e.to_string()))?;
    let mut data = crate::store::Files::new();
    for (name, v) in params
        .get("data")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        data.insert(name.clone(), v.as_str().unwrap_or_default().to_string());
    }
    // The names are checked like a package's: none leads out of the folder.
    for name in data.keys() {
        crate::store::check_files(&[(name.clone(), String::new())].into()).map_err(bad)?;
    }
    let part = |name: &str| params.get(name).cloned().unwrap_or(Value::Null);
    let tasks: Option<queue::State> =
        serde_json::from_value(part("tasks")).map_err(|e| bad(format!("tasks: {e}")))?;
    let cut: Option<Vec<runs::Cut>> =
        serde_json::from_value(part("cut")).map_err(|e| bad(format!("cut: {e}")))?;
    let records: Option<Vec<Record>> =
        serde_json::from_value(part("ledger")).map_err(|e| bad(format!("ledger: {e}")))?;
    if !engine.read(id, |b| b.meta.arriving)? {
        return Err(("not_moving", "the bot does not arrive here".into()));
    }
    let secrets = engine.known_secrets();
    for r in records.into_iter().flatten().take(RECORDS) {
        // Only what is the bot's own, and once however often this is asked.
        if r.bot.as_deref() == Some(id) && r.op.is_some() {
            engine
                .ledger
                .append(r, &secrets)
                .map_err(|e| ("unavailable", e))?;
        }
    }
    engine
        .with(id, |l| {
            life::unpack(l, &part("life"))?;
            *l.tasks = tasks.unwrap_or_default();
            let held = part("holds");
            if held.is_object() {
                hold::arrives(engine, l, &held).map_err(bad)?;
            }
            l.sessions.cut = cut.unwrap_or_default();
            Ok(())
        })
        .map_err(|_| missing(id))??;
    // This node's own hooks: whoever agreed there did not agree to that here.
    let spec = engine.read(id, |b| b.spec.clone())?;
    let no_guards = engine.without_guards(&spec);
    meta(engine, id, |b| {
        if part("as_before") == true {
            b.mark_as_before(b.meta.version).map_err(internal)?;
        }
        let dir = b.data();
        let _ = std::fs::remove_dir_all(&dir);
        let failed = |e: std::io::Error| internal(e.to_string());
        make_dirs(&dir).map_err(failed)?;
        // The old node deletes its copy next: all of it is on disk by then.
        let mut folders = std::collections::BTreeSet::new();
        for (name, text) in &data {
            let bytes = unhex(text).ok_or_else(|| bad(format!("data of {name} is broken")))?;
            let path = dir.join(name);
            let folder = path.parent().unwrap_or(&dir);
            make_dirs(folder).map_err(failed)?;
            let mut f = std::fs::File::create(&path).map_err(failed)?;
            f.write_all(&bytes)
                .and_then(|()| f.sync_all())
                .map_err(failed)?;
            folders.insert(folder.to_path_buf());
        }
        for folder in &folders {
            sync_dir(folder).map_err(failed)?;
        }
        // What was tried and which versions there are is this node's own.
        let (trial, tested) = (b.state.trial.clone(), b.state.tested.clone());
        b.state = State {
            trial,
            tested,
            asks: Default::default(),
            no_hooks: Vec::new(),
            ..state
        };
        if no_guards {
            let asks = vec![crate::profile::NO_HOOKS.to_string()];
            b.state.asks.insert(b.meta.version, asks);
            if b.state.desired == Desired::Active {
                b.state.desired = Desired::Stopped;
                b.state.waiting = Some(
                    "it moved here and asks you first: hooks of this machine's settings would not run in it".into(),
                );
            }
        }
        for e in &mut b.state.events {
            if e.stage == Stage::Acting {
                e.stage = Stage::Unknown;
            }
        }
        b.history = history.into();
        let lines: String = b
            .history
            .iter()
            .map(|r| serde_json::to_string(r).unwrap_or_default() + "\n")
            .collect();
        write_whole(&b.dir.join("history.jsonl"), &lines).map_err(internal)
    })?;
    engine.get(id)
}

fn settle(engine: &Engine, id: &str) -> Answer {
    let now = engine.host.now_ms();
    if engine.read(id, |b| b.meta.arriving)? {
        meta(engine, id, |b| {
            if b.state.desired == Desired::Active && !b.state.tested.contains(&b.meta.version) {
                return Err((
                    "not_tested",
                    "it has not passed a trial on this node".into(),
                ));
            }
            b.meta.arriving = false;
            if b.state.desired == Desired::Active && b.spec.trigger != crate::spec::Trigger::Event {
                b.state.next_ms = Some(now);
            }
            Ok(())
        })?;
    }
    engine.get(id)
}
