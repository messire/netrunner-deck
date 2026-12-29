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
//! * `deck.policy.set {rev, project? | workspace?, rules}` → as `get`. A server
//!   in which a part that limits by it is missing does not know it
//!   (`unknown_method`), and none sets rules that a running chat would not
//!   keep to (`not_ready`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use deck_agent::guard::{deeds, paths};
use deck_constructs::book::{Ask, Book, Kind as HoldKind, Said, Subject};
use deck_constructs::hold::TaskBook;
use deck_work::effects::{self, once, Kind, Named, Seen};
use deck_work::policy::{
    self, bound, Call, CallPath, Class, Decision, Judged, Knows, Loaded, NotSet, Policy, Questions,
    Rulebook, Set, Shown, ShownState, What, Who,
};
use deck_work::task::{Fence, Task, Tasks};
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
    /// Does every chat that runs keep to the policy? `Err`: which does not.
    pub limits: fn() -> Result<(), String>,
}

static HOST: OnceLock<Host> = OnceLock::new();
static TASKS: OnceLock<Arc<dyn Tasks>> = OnceLock::new();

pub(crate) fn host_is(host: Host) {
    let _ = HOST.set(host);
}

pub(crate) fn tasks_are(tasks: Arc<dyn Tasks>) {
    let _ = TASKS.set(tasks);
}

/// The rules as they are now, with those of `task`.
pub(crate) fn book(task: Option<&str>) -> Rulebook {
    let mut book = Rulebook::new(load());
    book.trees = policy::Trees {
        main: paths::main_of,
        of: paths::trees_of,
    };
    if let Some(id) = task {
        book.tasks = match TASKS.get() {
            Some(tasks) => policy::of_task(&**tasks, id),
            None => Err("this server keeps no tasks".into()),
        };
    }
    book
}

/// The policy as it is at each question, for the other parts of the server.
/// Folders may come as they were written.
pub(crate) struct Now;

impl Policy for Now {
    fn decide(&self, who: &Who, what: &What) -> Decision {
        let book = book(who.task.as_deref());
        if book.off() {
            return Decision::ALLOWED;
        }
        let real = |p: &String| paths::real(p, "");
        let who = Who {
            cwd: who.cwd.as_ref().map(real),
            seen: who.seen.iter().map(real).collect(),
            ..who.clone()
        };
        let what = match what {
            What::See { project } => What::See {
                project: real(project),
            },
            What::Read { path } => What::Read { path: real(path) },
            other => other.clone(),
        };
        book.decide(&who, &what)
    }
    fn class_of(&self, path: &str) -> Option<Class> {
        book(None).class_of(&paths::real(path, ""))
    }
    fn questions(&self, who: &Who) -> Questions {
        let real = |p: &String| paths::real(p, "");
        let who = Who {
            cwd: who.cwd.as_ref().map(real),
            ..who.clone()
        };
        book(who.task.as_deref()).questions(&who)
    }
}

/// The task whose attempt a mark names. `Err`: it does not work any more, or
/// nobody here can tell; then none of its calls runs.
pub(crate) fn task_of(mark: &str) -> Result<Task, String> {
    let tasks = TASKS.get().ok_or("this server keeps no tasks")?;
    once::whose(&**tasks, mark)
}

/// The holds of tasks. A file that cannot be read is told each time.
#[allow(dead_code)] // `deck.task.holds` and the tasks' track use it too.
pub(crate) fn holds() -> Result<&'static TaskBook, String> {
    static BOOK: OnceLock<TaskBook> = OnceLock::new();
    if let Some(book) = BOOK.get() {
        return Ok(book);
    }
    let book = TaskBook::open(&crate::api::socket_path().with_file_name(""), paths::files)?;
    let secrets = || super::construct::engine().map_or(Vec::new(), |e| e.known_secrets());
    let book = book.knowing(secrets);
    Ok(BOOK.get_or_init(|| book))
}

fn token(task: &Task) -> Fence {
    task.attempt
        .as_ref()
        .map(|a| a.token.clone())
        .unwrap_or_default()
}

/// A question about a call of a task that the user answers later. `Ok`: they
/// allowed it, once. `None`: this task's questions are cards in its chat.
pub(crate) fn held(
    task: &Task,
    by: &By,
    (tool, input): (&str, &Value),
    (rule, risk): (&str, &str),
) -> Option<Result<(), String>> {
    let who = Who {
        cwd: by.cwd.map(|c| paths::real(c, "")),
        ..Default::default()
    };
    if book(Some(&task.id)).questions(&who) != Questions::Hold {
        return None;
    }
    let put = || {
        let holds = holds()?;
        let ask = Ask {
            subject: Subject::Task {
                task: task.id.clone(),
                attempt: task.run().unwrap_or_default(),
            },
            kind: HoldKind::Call,
            tool: tool.into(),
            call: input.clone(),
            cwd: by.cwd.map(Into::into),
            digest: holds.digest(tool, by.cwd, input)?,
            rule: rule.into(),
            risk: risk.into(),
        };
        holds.put(&ask, deck_accounts::now_ms())
    };
    Some(match put() {
        Ok(Said::Goes) => Ok(()),
        Ok(Said::Waits(id)) => Err(format!(
            "ICE rule {rule} asks the user: {risk}. It is held as {id} and did not run. Do not try another way to the same \
end. Go on with what does not depend on it; the user's answer comes to you, and then you make exactly this call again."
        )),
        Ok(Said::No(words)) => Err(format!(
            "The user declined this. That holds for every other way to the same end.{}",
            words.map_or(String::new(), |w| format!(" They said: {w}"))
        )),
        Err(why) => Err(format!("ICE rule {rule} asks the user: {risk}. It did not run. {why}")),
    })
}

/// Finds the end of a call again.
fn digest(tool: &str, input: &Value, id: Option<&str>) -> String {
    match id {
        Some(id) => id.into(),
        None => deck_constructs::digest(format!("{tool} {input}").as_bytes()),
    }
}

fn begins(call: &Call) -> Vec<once::Begins> {
    let one = |(kind, target, _): &(Kind, _, String)| once::Begins {
        kind: *kind,
        target: Clone::clone(target),
    };
    call.effects.iter().map(one).collect()
}

/// Asked before the user is, or a grant of theirs is spent.
pub(crate) fn may_begin(task: &Task, call: &Call) -> Result<(), String> {
    once::may_begin(task, &begins(call))
}

/// What the call does outside is on disk before it runs. `Err`: it must not.
pub(crate) fn begin(
    task: &Task,
    tool: &str,
    input: &Value,
    id: Option<&str>,
    call: &Call,
) -> Result<(), String> {
    let tasks = TASKS.get().ok_or("this server keeps no tasks")?;
    let all = begins(call);
    let digest = digest(tool, input, id);
    once::begin(
        &**tasks,
        &task.id,
        &token(task),
        tool,
        &digest,
        &all,
        deck_accounts::now_ms(),
    )
}

/// The call is over; `refused`: it did not run after all.
pub(crate) fn ended(
    mark: &str,
    tool: &str,
    input: &Value,
    id: Option<&str>,
    how: &Value,
) -> Result<bool, String> {
    let task = task_of(mark)?;
    let tasks = TASKS.get().ok_or("this server keeps no tasks")?;
    let seen = Seen {
        refused: how["refused"] == true,
        ok: how["ok"].as_bool(),
        left: how["left"] == true,
        last: deeds::deeds(tool, input, "").iter().all(|d| d.last),
    };
    let digest = digest(tool, input, id);
    let now = deck_accounts::now_ms();
    once::ended(
        &**tasks,
        &task.id,
        &token(&task),
        &digest,
        seen,
        how["url"].as_str(),
        now,
    )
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
    let named = paths::named(tool, input, cwd);
    let strange = paths::unread(tool, input)
        || paths::too_many(&named)
        || named.iter().any(|n| paths::strange(&n.path));
    let path = |n: paths::Named| CallPath {
        path: n.path,
        deep: n.deep,
    };
    Call {
        tool: tool.into(),
        paths: named.into_iter().map(path).collect(),
        strange,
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
    pub call: Call,
    raise: Option<Raise>,
}

/// What the session is bound by once the call has run.
struct Raise {
    /// Under which it is kept; empty: not known.
    key: String,
    class: Option<Class>,
    seen: Vec<String>,
    pane: Option<String>,
}

/// `None`: there is no policy, and all goes on as ever.
pub(crate) fn judge(by: &By, task: Option<&Task>, tool: &str, input: &Value) -> Option<Limits> {
    let book = book(task.map(|t| t.id.as_str()));
    if book.off() {
        return None;
    }
    let denied = |why: String| Limits {
        decision: Decision::Denied { why, instead: None },
        call: Call::default(),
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
    who.task = task.map(|t| t.id.clone());
    let call = call_of(tool, input, by.cwd.unwrap_or(""));
    let Judged {
        decision,
        mut seen,
        stays,
    } = book.judge(&who, &call);
    let raise = (!seen.is_empty() || !stays.is_empty()).then(|| {
        let class = book.class_with(&who, &seen);
        // Its host knows already where the session works.
        let new = !seen.is_empty() && by.run.is_none();
        let pane = by.pane.filter(|_| new).map(Into::into);
        seen.extend(stays);
        Raise {
            key: by.key().unwrap_or("").into(),
            class,
            seen,
            pane,
        }
    });
    Some(Limits {
        decision,
        call,
        raise,
    })
}

impl Limits {
    /// The call is going to run: what it shows the session is on disk, and
    /// known to its host, before it does.
    pub fn keep(&self) -> Result<(), String> {
        let Some(raise) = &self.raise else {
            return Ok(());
        };
        let Raise {
            key,
            class,
            seen,
            pane,
        } = raise;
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
        // It may have been a worktree of a limited project.
        let there = |f: &String| std::path::Path::new(f).is_dir();
        let limits = matches!(load(), Loaded::Read(f) if !f.projects.is_empty());
        if limits && !folders.iter().all(there) {
            return Err(format!(
                "a folder of the session {id} is gone, so nobody can tell which project it was of"
            ));
        }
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

/// `limits`: whether the chats keep to it; `None`: a part that limits by it is
/// not in this server.
fn set(
    file: &std::path::Path,
    limits: Option<Result<(), String>>,
    params: &Value,
) -> Result<(), Refused> {
    let limits = limits.ok_or_else(|| unknown("deck.policy.", "set"))?;
    let invalid = |e: String| ("invalid_params", e);
    let mut set: Set =
        serde_json::from_value(params.clone()).map_err(|e| invalid(e.to_string()))?;
    if set.rules.is_some() {
        limits.map_err(|why| ("not_ready", why))?;
    }
    if let Some(p) = &set.project {
        let real = paths::real(p, "");
        // Under the name it has in the file: by hand it may be another.
        let named = match policy::load(file) {
            Loaded::Read(f) => f.projects.into_keys().find(|k| paths::real(k, "") == real),
            _ => None,
        };
        set.project = Some(named.unwrap_or(real));
    }
    policy::store(file, &set).map(drop).map_err(|no| match no {
        NotSet::Stale { rev } => (
            "conflict",
            format!("somebody changed it since: it is at {rev} now"),
        ),
        NotSet::Invalid(why) => invalid(why),
        NotSet::Disk(why) => ("disk", why),
    })
}

/// Are the parts here that limit by it, and do the chats keep to it?
fn limits() -> Option<Result<(), String>> {
    let host = HOST
        .get()
        .filter(|_| deck_accounts::machine::asks_first())?;
    Some((host.limits)())
}

pub(crate) fn answer(method: &str, params: &Value) -> Result<Value, Refused> {
    match method {
        "get" => Ok(json!(shown())),
        "check" => check(params).map(|d| json!(d)),
        "set" => set(&file(), limits(), params).map(|()| json!(shown())),
        _ => Err(unknown("deck.policy.", method)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_set_only_where_all_keep_to_them() {
        let dir = std::env::temp_dir().join(format!("deck-policy-set-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("work")).unwrap();
        let file = dir.join("policy.json");
        let work = dir.join("work");
        let ask = |rev: u64, rules: Value| json!({ "rev": rev, "project": work, "rules": rules });
        let private = || json!({ "data": "private" });
        let code = |limits, params: &Value| set(&file, limits, params).map_err(|(code, _)| code);
        let all = || Some(Ok(()));

        // A server without the part, and a chat of the version before.
        assert_eq!(code(None, &ask(0, private())), Err("unknown_method"));
        let old = || Some(Err("a chat is still on the version before".to_string()));
        assert_eq!(code(old(), &ask(0, private())), Err("not_ready"));
        let typo = json!({ "rev": 0, "projcet": work, "rules": private() });
        assert_eq!(
            code(all(), &typo),
            Err("invalid_params"),
            "not for the node"
        );
        assert!(!file.exists());

        assert_eq!(code(all(), &ask(0, private())), Ok(()));
        assert_eq!(code(all(), &ask(0, private())), Err("conflict"));
        let Loaded::Read(f) = policy::load(&file) else {
            panic!("no file");
        };
        let real = paths::real(&work.display().to_string(), "");
        assert_eq!(f.projects.keys().collect::<Vec<_>>(), [&real]);
        // To lift them an old chat is no hindrance.
        assert_eq!(code(old(), &ask(1, Value::Null)), Ok(()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
