//! `deck.policy.*`: who may see and do what, `<config>/policy.json` (ADR 0018).
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`. What decides is `deck_work::policy`; here is where
//! the file, the sessions and git are asked.
//!
//! * `deck.policy.get` → `{state, why, file}`.
//! * `deck.policy.check {cwd?, session?, task?, provider?, account?, model?,
//!   what, path?, project?, tool?, kind?, host?, node?}` → the decision; `what`
//!   is `send`, `read`, `see`, `tool`, `effect`, `network` or `place`. With
//!   `{what: "leave", method, params}`: may that method send it out?
//! * `deck.policy.set` is not there yet (`unknown_method`): a file is taken
//!   only when every part that limits by it is in (T1's host, T3's search).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use deck_agent::guard::{deeds, paths};
use deck_work::effects::{self, Kind, Named};
use deck_work::policy::{
    self, bound, Call, CallPath, Class, Decision, Judged, Knows, Loaded, Policy, Rulebook, Shown,
    ShownState, What, Who,
};
use deck_work::task::Tasks;
use serde_json::{json, Value};

use super::opt_in::{unknown, Refused};

fn file() -> PathBuf {
    crate::config::config_dir().join("policy.json")
}

/// The file with its folders as they are on this disk.
fn load() -> Loaded {
    let mut loaded = policy::load(&file());
    if let Loaded::Read(f) = &mut loaded {
        let mut all = BTreeMap::new();
        for (path, rules) in std::mem::take(&mut f.projects) {
            let real = paths::real(&path, "");
            if all.contains_key(&real) {
                return Loaded::Broken(format!("{path} is in it twice"));
            }
            all.insert(real, rules);
        }
        f.projects = all;
    }
    loaded
}

// ---- what other parts of the server tell ----

/// What a pane's program runs on, as the program itself said.
#[derive(Debug, Clone, Default)]
pub(crate) struct Program {
    pub provider: Option<String>,
    /// `<provider>:<uuid>`
    pub account: Option<String>,
    pub model: Option<String>,
    pub workspace: Option<String>,
}

/// The host's side of a pane: what its program runs on, and that the class of
/// its session went up. `Err`: the host does not know it yet, so the call that
/// would raise it must not run.
pub(crate) struct Host {
    pub program: fn(pane: &str) -> Program,
    pub raise: fn(pane: &str, class: Class) -> Result<(), String>,
}

static HOST: OnceLock<Host> = OnceLock::new();
static TASKS: OnceLock<Arc<dyn Tasks>> = OnceLock::new();

#[allow(dead_code)] // The host's track calls it.
pub(crate) fn host_is(host: Host) {
    let _ = HOST.set(host);
}

#[allow(dead_code)] // The tasks' track calls it.
pub(crate) fn tasks_are(tasks: Arc<dyn Tasks>) {
    let _ = TASKS.set(tasks);
}

/// The rules as they are now, with those of `task`.
pub(crate) fn book(task: Option<&str>) -> Rulebook {
    let mut book = Rulebook::new(load());
    if let Some(id) = task {
        book.tasks = match TASKS.get() {
            Some(tasks) => policy::of_task(&**tasks, id),
            None => Err("this server keeps no tasks".into()),
        };
    }
    book
}

// ---- a call ----

fn git(dir: &str, args: &[&str]) -> Option<String> {
    let mut command = crate::noninteractive_process::command("git");
    let out = command.arg("-C").arg(dir).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    out.status.success().then_some(text)
}

pub(crate) fn kind_of(word: &str) -> Kind {
    match word {
        "push" => Kind::Push,
        "pr" => Kind::Pr,
        "merge" => Kind::Merge,
        "publish" => Kind::Publish,
        "deploy" => Kind::Deploy,
        _ => Kind::Tool,
    }
}

/// What a call does, as far as it can be read from it.
pub(crate) fn call_of(tool: &str, input: &Value, cwd: &str) -> Call {
    let effect = |d: deeds::Deed| {
        let kind = kind_of(d.kind);
        let said = Named {
            kind,
            place: d.place,
            what: d.what,
            version: d.version,
            dir: d.dir.clone(),
        };
        (kind, effects::target(&said, &git), d.dir)
    };
    let path = |n: paths::Named| CallPath {
        path: n.path,
        deep: n.deep,
    };
    Call {
        tool: tool.into(),
        paths: paths::named(tool, input, cwd)
            .into_iter()
            .map(path)
            .collect(),
        effects: deeds::deeds(tool, input, cwd)
            .into_iter()
            .map(effect)
            .collect(),
        network: deeds::network(tool, input),
        model: deeds::starts_model(tool, input),
    }
}

/// Who makes a call, as the hook says.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct By<'a> {
    pub pane: Option<&'a str>,
    /// Of a bot, which has no pane: it runs on the machine's login.
    pub run: Option<&'a str>,
    pub cwd: Option<&'a str>,
    pub session: Option<&'a str>,
}

impl By<'_> {
    /// Under which its class is kept.
    fn key(&self) -> Option<&str> {
        self.session.or(self.run).or(self.pane)
    }

    fn who(&self) -> Result<Who, String> {
        let mut who = Who {
            session: self.session.map(Into::into),
            cwd: self.cwd.map(|c| paths::real(c, "")),
            ..Default::default()
        };
        if let Some(key) = self.key() {
            bound::read(&crate::config::config_dir(), key)?.on(&mut who);
        }
        Ok(who)
    }
}

/// What the policy says of a call, and what is to be kept before it runs.
pub(crate) struct Limits {
    pub decision: Decision,
    raise: Option<(String, Option<Class>, Vec<String>, Option<String>)>,
}

/// `None`: there is no policy, and all goes on as ever.
pub(crate) fn judge(by: &By, tool: &str, input: &Value) -> Option<Limits> {
    let book = book(None);
    if book.off() {
        return None;
    }
    let denied = |why: String| Limits {
        decision: Decision::Denied { why, instead: None },
        raise: None,
    };
    let mut who = match by.who() {
        Ok(who) => who,
        Err(why) => {
            return Some(denied(format!(
                "what this session is bound by cannot be read: {why}"
            )))
        }
    };
    let program = match (by.run, by.pane, HOST.get()) {
        (Some(_), ..) => Program {
            provider: Some("claude".into()),
            account: deck_accounts::machine::login_account(),
            ..Default::default()
        },
        (None, Some(pane), Some(host)) => (host.program)(pane),
        _ => Program::default(),
    };
    (who.provider, who.account) = (program.provider, program.account);
    (who.model, who.workspace) = (program.model, program.workspace);
    let call = call_of(tool, input, by.cwd.unwrap_or(""));
    let Judged { decision, seen } = book.judge(&who, &call);
    let raise = (!seen.is_empty()).then(|| {
        let class = book.class_with(&who, &seen);
        let pane = by.pane.filter(|_| by.run.is_none()).map(Into::into);
        (by.key().unwrap_or("").to_string(), class, seen, pane)
    });
    Some(Limits { decision, raise })
}

impl Limits {
    /// The call is going to run: what it shows the session is on disk, and
    /// known to its host, before it does.
    pub fn keep(&self) -> Result<(), String> {
        let Some((key, class, seen, pane)) = &self.raise else {
            return Ok(());
        };
        if key.is_empty() {
            return Err("it is not known which session this is".into());
        }
        bound::raise(&crate::config::config_dir(), key, *class, seen)?;
        match (pane, class, HOST.get()) {
            (Some(pane), Some(class), Some(host)) => (host.raise)(pane, *class),
            (Some(_), Some(_), None) => Err("this server's hosts cannot be told".into()),
            _ => Ok(()),
        }
    }
}

/// The hook's own answer while the server is away. `None`: as without a policy.
pub(crate) fn away(by: &By, tool: &str, input: &Value, attempt: bool) -> Option<String> {
    let book = book(None);
    if book.off() && !attempt {
        return None;
    }
    let call = call_of(tool, input, by.cwd.unwrap_or(""));
    match by.who() {
        Ok(who) => book.away(&who, &call, attempt),
        Err(why) if !book.off() => Some(why),
        Err(_) => book.away(&Who::default(), &call, attempt),
    }
}

// ---- the ways out ----

struct Here;

impl Knows for Here {
    fn real(&self, path: &str) -> String {
        paths::real(path, "")
    }
    fn session(&self, id: &str) -> Result<Who, String> {
        let gone = || format!("nobody can tell what the session {id} has seen");
        let folders = deck_accounts::archive::folders_of(id).ok_or_else(gone)?;
        let mut who = Who {
            seen: folders.iter().map(|f| paths::real(f, "")).collect(),
            ..Default::default()
        };
        bound::read(&crate::config::config_dir(), id)?.on(&mut who);
        Ok(who)
    }
    fn here(&self) -> String {
        let path = crate::api::socket_path().with_file_name("node-id");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .trim()
            .into()
    }
}

/// Asked by `deck_accounts::machine` before text leaves this machine.
pub(crate) fn may_leave(method: &str, params: &Value) -> Result<(), String> {
    policy::leaves(&book(None), method, params, &Here)
}

/// May the machine's account have what is in `folder`? For the model calls the
/// server makes itself.
pub(crate) fn may_send(folder: &str, model: Option<&str>) -> Result<(), String> {
    let book = book(None);
    if book.off() {
        return Ok(());
    }
    let who = Who {
        cwd: Some(paths::real(folder, "")),
        provider: Some("claude".into()),
        account: deck_accounts::machine::login_account(),
        model: model.map(Into::into),
        ..Default::default()
    };
    match book.decide(&who, &What::Send) {
        Decision::Denied { why, .. } => Err(why),
        _ => Ok(()),
    }
}

// ---- what a client asks ----

fn shown() -> Shown {
    let (state, why, file) = match load() {
        Loaded::None => (ShownState::None, None, None),
        Loaded::Read(f) => (ShownState::Read, None, Some(*f)),
        Loaded::Broken(why) => (ShownState::Broken, Some(why), None),
    };
    Shown { state, why, file }
}

fn check(params: &Value) -> Result<Decision, Refused> {
    let word = |k: &str| {
        params[k]
            .as_str()
            .filter(|w| !w.is_empty())
            .map(str::to_string)
    };
    let need = |k: &str| word(k).ok_or(("invalid_params", format!("{k} is required")));
    let real = |p: String| paths::real(&p, "");
    let what = match need("what")?.as_str() {
        "leave" => {
            let said = may_leave(&need("method")?, &params["params"]);
            return Ok(match said {
                Ok(()) => Decision::ALLOWED,
                Err(why) => Decision::Denied { why, instead: None },
            });
        }
        "send" => What::Send,
        "read" => What::Read {
            path: real(need("path")?),
        },
        "see" => What::See {
            project: real(need("project")?),
        },
        "tool" => What::Tool {
            name: need("tool")?,
        },
        "effect" => What::Effect {
            kind: kind_of(&need("kind")?),
            target: None,
        },
        "network" => What::Network { host: word("host") },
        "place" => What::Place {
            node: need("node")?,
        },
        other => return Err(("invalid_params", format!("{other} is nothing to ask about"))),
    };
    let task = word("task");
    let mut who = Who {
        cwd: word("cwd").map(real),
        session: word("session"),
        workspace: word("workspace"),
        provider: word("provider"),
        account: word("account"),
        model: word("model"),
        ..Default::default()
    };
    if who.provider.is_none() {
        let of = |a: &String| Some(a.split_once(':')?.0.to_string());
        who.provider = who.account.as_ref().and_then(of);
    }
    if let Some(s) = who.session.clone() {
        let bound = bound::read(&crate::config::config_dir(), &s);
        bound.map_err(|e| ("disk", e))?.on(&mut who);
    }
    let book = book(task.as_deref());
    who.task = task;
    Ok(book.decide(&who, &what))
}

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    match method {
        "get" => Ok(json!(shown())),
        "check" => check(params).map(|d| json!(d)),
        _ => Err(unknown("deck.policy.", method)),
    }
}
