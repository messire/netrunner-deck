//! Whose turn it is among the tasks, and what waits until when (ADR 0018).
//! The rules are the bots' (`turn.rs`), the places the node's one `Room`.
//! What waits is on disk: no turn of a model is spent on waiting, and a restart
//! changes neither the time nor the counters.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use deck_constructs::turn::{look_again, weight, At, Full, Room, Want};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::desk::{choice, Desk, Refused, Start};
use crate::route::{name, then, Candidate, Choice, Facts, Need, Route, Routed, Then, Way};
use crate::task::{On, RoleRef, Task, Wait};
use crate::tree::Left;

/// What an attempt left running is looked for again after this.
const TREE_AGAIN_MS: u64 = 60_000;
const TREE_SOON_MS: u64 = 5_000;

/// What this crate cannot know by itself.
pub trait Node {
    /// Every way there is for this task, with the policy's word of this moment.
    fn ways(&self, task: &Task) -> Vec<Candidate>;
    /// The task's role as it is now, and the order it prefers. `Err`: it names
    /// one that is not there.
    fn role(&self, task: &Task) -> Result<Option<(RoleRef, Vec<String>)>, String>;
    /// The user's order of providers or accounts.
    fn order(&self) -> Vec<String>;
    /// What still runs of the attempt before.
    fn left(&self, task: &Task) -> Left;
    /// The pane it goes on in; a new one for a first attempt.
    fn pane(&self, task: &Task) -> Result<String, String>;
    /// The tokens its attempts used up so far.
    fn spent(&self, task: &Task) -> u64 {
        let _ = task;
        0
    }
    /// So long its attempt printed nothing, and no process of it moved. `None`:
    /// not known, or it waits for the user.
    fn quiet_ms(&self, task: &Task) -> Option<u64> {
        let _ = task;
        None
    }
}

/// What a look came to.
#[derive(Debug, Default)]
pub struct Turn {
    /// `starting` on disk, each with an attempt of its own.
    pub begun: Vec<Task>,
    /// Their attempts are over, and their programs are to be ended.
    pub ended: Vec<Task>,
    /// What stopped the look, as a full disk does: what is above holds all the same.
    pub error: Option<Refused>,
}

/// What an attempt used up, as far as it is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spent {
    pub tokens: Option<u64>,
    /// Those that are not among the tokens yet: a turn is told when it is over.
    pub calls: u64,
}

impl Spent {
    pub fn tokens(self) -> u64 {
        self.tokens.unwrap_or(0) + self.calls * crate::steps::CALL_TOKENS
    }
}

/// Who starts and ends the programs of attempts. `pane` and `end` come while the
/// tasks are locked: neither may ask `deck.task.*`, or wait for who does.
pub trait Hands: Send + Sync {
    /// The pane a first attempt works in: a new worker's.
    fn pane(&self, task: &Task) -> Result<String, String>;
    /// `task` is `starting`, its attempt has the token. `Ok`: the program is
    /// there. It is the pane's host that starts it by `tree::Tree::spawn`: on
    /// Windows the program lives no longer than the `Tree`.
    fn start(&self, task: &Task) -> Result<(), String>;
    /// Ends all there is of the task's last attempt.
    fn end(&self, task: &Task) -> Left;
    /// Of all attempts of the task.
    fn spent(&self, task: &Task) -> Spent {
        let _ = task;
        Spent::default()
    }
    /// As [`Node::quiet_ms`].
    fn quiet_ms(&self, task: &Task) -> Option<u64> {
        let _ = task;
        None
    }
}

/// The model calls of the turn each session is in: its tokens are told when
/// it is over.
#[derive(Default)]
pub struct Calls(BTreeMap<String, HashSet<String>>);

impl Calls {
    pub const fn new() -> Calls {
        Calls(BTreeMap::new())
    }

    /// An event of the session's program.
    pub fn heard(&mut self, session: &str, msg: &Value) {
        match msg["type"].as_str() {
            Some("assistant") => {
                let id = msg["message"]["id"].as_str().or(msg["uuid"].as_str());
                if let Some(id) = id {
                    let its = self.0.entry(session.into()).or_default();
                    its.insert(id.into());
                }
            }
            Some("result") => drop(self.0.remove(session)),
            _ => {}
        }
    }

    pub fn of<'a>(&self, sessions: impl Iterator<Item = &'a str>) -> u64 {
        let open = sessions.filter_map(|s| self.0.get(s));
        open.map(|c| c.len() as u64).sum()
    }
}

/// Since when the processes of an attempt do nothing.
#[derive(Default)]
pub struct Still(HashMap<String, Seen>);

struct Seen {
    busy_ms: u64,
    at_ms: u64,
    moved_ms: u64,
}

/// One that waits still wakes up now and then: less than this part of the time
/// is no work.
const IDLE_PART: u64 = 50;

impl Still {
    /// `busy_ms`: `Tree::busy_ms` of the attempt `run` at `now`. The answer is
    /// when they last did something; not before the first look.
    pub fn since(&mut self, run: &str, busy_ms: u64, now: u64) -> u64 {
        self.0.retain(|_, s| now < s.at_ms + 3_600_000);
        let s = self.0.entry(run.into()).or_insert(Seen {
            busy_ms,
            at_ms: now,
            moved_ms: now,
        });
        let past = now.saturating_sub(s.at_ms);
        if past >= 1000 {
            // (Less than before: one of them ended.)
            if busy_ms.abs_diff(s.busy_ms) * IDLE_PART >= past {
                s.moved_ms = now;
            }
            (s.busy_ms, s.at_ms) = (busy_ms, now);
        }
        s.moved_ms
    }
}

/// Which attempts ended since the last look, however they did.
#[derive(Default)]
pub struct Ends(HashMap<String, (u32, bool)>);

#[derive(Debug, PartialEq, Eq)]
pub struct End {
    pub task: String,
    pub n: u32,
    /// Not in order: what it was told, the next one has to hear.
    pub cut: bool,
    /// Its program has no last word to say: what is there of it is ended.
    pub stop: bool,
}

/// What ended longer ago than this before the server started was seen by the one before.
const LONG_OVER_MS: u64 = 24 * 3_600_000;

impl Ends {
    /// The attempts that ended, and the tasks that are over. After a restart the
    /// last one of each once more.
    pub fn look(&mut self, all: &[Task], now: u64) -> (Vec<End>, Vec<String>) {
        let (mut ends, mut over) = (Vec::new(), Vec::new());
        for t in all {
            let last = t.attempt.as_ref().map_or(0, |a| {
                let works = a.ended_ms.is_none();
                a.n.saturating_sub(works.into())
            });
            let known = self.0.get(&t.id).copied();
            let is = (last, t.at.over());
            if known == Some(is) {
                continue;
            }
            self.0.insert(t.id.clone(), is);
            if known.is_none() && is.1 && t.moved_ms + LONG_OVER_MS < now {
                continue;
            }
            let a = t.attempt.as_ref();
            let on = t.wait.as_ref().map(|w| w.on);
            // Who said that it is done, or what it found, ends by itself.
            let said = t.at == At::Done || matches!(on, Some(On::Review | On::Steps));
            let stop = !said && a.is_some_and(|a| a.n == last && !a.unmarked);
            let (had, was_over) = known.unwrap_or((last.saturating_sub(1), false));
            ends.extend((had + 1..=last).map(|n| End {
                task: t.id.clone(),
                n,
                cut: n < last || t.at != At::Done,
                stop: stop && n == last,
            }));
            if is.1 && !was_over {
                over.push(t.id.clone());
            }
        }
        (ends, over)
    }
}

/// A way that refused, and until when it is left alone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Rest {
    choice: Choice,
    /// In a row, without a word from it when it goes on.
    times: u32,
    until_ms: u64,
}

/// `<data>/rests.json`. What cannot be read is as good as none: the next
/// refusal says it again.
pub struct Rests {
    path: PathBuf,
    all: Vec<Rest>,
}

impl Rests {
    pub fn open(path: &Path) -> Rests {
        let text = std::fs::read(path).unwrap_or_default();
        Rests {
            path: path.into(),
            all: serde_json::from_slice(&text).unwrap_or_default(),
        }
    }

    fn keep(&self) -> Result<(), Refused> {
        let text = serde_json::to_vec(&self.all).unwrap_or_default();
        crate::files::whole(&self.path, &text).map_err(|e| ("disk", e.to_string()))
    }

    /// `until_ms`: what the provider said itself. Without it the rest grows.
    fn refused(&mut self, of: Choice, until_ms: Option<u64>, now: u64) -> Result<(), Refused> {
        let had = self.all.iter().position(|r| r.choice == of);
        let times = had.map_or(0, |i| self.all.swap_remove(i).times) + 1;
        self.all.push(Rest {
            choice: of,
            times: if until_ms.is_some() { 0 } else { times },
            until_ms: until_ms.unwrap_or_else(|| look_again(times, now)),
        });
        self.keep()
    }

    /// It did what it was asked. Was there a rest that ends with it?
    pub fn works(&mut self, c: &Choice) -> Result<bool, Refused> {
        let had = self.all.len();
        self.all.retain(|r| !covers(&r.choice, c));
        if self.all.len() == had {
            return Ok(false);
        }
        self.keep().map(|()| true)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// An account or a login changed: each may be tried again. How often it
    /// refused is not forgotten.
    fn news(&mut self) -> Result<(), Refused> {
        if self.all.iter().all(|r| r.until_ms == 0) {
            return Ok(());
        }
        self.all.iter_mut().for_each(|r| r.until_ms = 0);
        self.keep()
    }

    fn until(&self, c: &Choice, now: u64) -> Option<u64> {
        let of = |r: &&Rest| covers(&r.choice, c) && now < r.until_ms;
        self.all.iter().filter(of).map(|r| r.until_ms).max()
    }
}

/// A rest without a model is the whole account's.
fn covers(rest: &Choice, c: &Choice) -> bool {
    rest.provider == c.provider
        && rest.account == c.account
        && (rest.model.is_none() || rest.model == c.model)
}

pub fn who(task: &Task) -> String {
    format!("task/{}", task.id)
}

fn want(task: &Task, c: &Choice, reads: bool, now: u64) -> Want {
    Want {
        who: who(task),
        account: c.account.clone(),
        writes: (!reads).then(|| task.worktree.clone().unwrap_or(task.cwd.clone())),
        weight: weight(task.priority, task.created_ms, now),
    }
}

pub(crate) fn works(task: &Task) -> bool {
    !task.at.over() && task.attempt.as_ref().is_some_and(|a| a.ended_ms.is_none())
}

/// Does it want a place now? `news`: an account, a login or the policy changed.
fn due(task: &Task, now: u64, news: bool) -> bool {
    let Some(w) = &task.wait else {
        return task.at.ready();
    };
    match (task.at, w.on) {
        (At::Queued | At::Interrupted, On::Room) => true,
        // It was allowed nowhere: only what is new changes that.
        (At::Held, On::Account) => news,
        (At::Held, On::Tree) => w.until_ms.is_none_or(|t| t <= now) || now < task.moved_ms,
        (At::Waiting, On::Account) => {
            // The clock was put back behind the moment it began to wait.
            news || now < task.moved_ms || w.until_ms.is_none_or(|t| t <= now)
        }
        _ => false,
    }
}

impl Desk<'_> {
    /// Gives every place there is to the tasks whose turn it is. The ones it
    /// answers are `starting` on disk, each with an attempt of its own: the
    /// caller starts their programs, then says `up` or [`Desk::stopped`].
    /// Once more before that starts none of them twice.
    pub fn turn(
        &self,
        room: &dyn Room,
        node: &dyn Node,
        route: Route,
        rests: &mut Rests,
        news: bool,
    ) -> Turn {
        let mut out = Turn::default();
        let done = self.gives(room, node, route, rests, news, &mut out);
        out.error = done.err();
        out
    }

    fn gives(
        &self,
        room: &dyn Room,
        node: &dyn Node,
        route: Route,
        rests: &mut Rests,
        news: bool,
        out: &mut Turn,
    ) -> Result<(), Refused> {
        let now = self.now;
        self.steps(node, &mut out.ended)?;
        if news {
            rests.news()?;
        }
        let all = self.tasks.all().map_err(crate::desk::refused)?;
        let by_id = all.iter().map(|t| (&*t.id, t)).collect();
        // A step that changes no files shares the folder, and whoever has open
        // steps leaves it to them: each would wait for the other else.
        let left_to: HashSet<&str> = all
            .iter()
            .filter(|t| !t.at.over())
            .filter_map(|t| t.parent.as_deref())
            .collect();
        let reads = |t: &Task| {
            left_to.contains(&*t.id) || crate::steps::step_of(&by_id, t).is_some_and(|s| !s.writes)
        };
        let readers: HashSet<String> = all
            .iter()
            .filter(|t| reads(t))
            .map(|t| t.id.clone())
            .collect();
        // So many steps of a task may work at once, and so many do.
        let most: HashMap<String, u32> = all
            .iter()
            .filter_map(|t| {
                let own = t.plan.as_ref().and_then(|p| p.limits.workers);
                let both = own.into_iter().chain(t.limits.workers);
                Some((t.id.clone(), both.min()?))
            })
            .collect();
        let mut steps: HashMap<String, u32> = HashMap::new();
        for up in all
            .iter()
            .filter(|t| works(t))
            .filter_map(|t| t.parent.clone())
        {
            *steps.entry(up).or_default() += 1;
        }
        // The room knows nothing after a restart, and nobody else tells it of an end.
        let mut at_work = at_work(&all);
        let stays = |t: &Task| {
            if let Some(a) = &t.attempt {
                room.began(&want(t, &choice(a), readers.contains(&t.id), now));
            }
        };
        for t in &all {
            let left = t.wait.as_ref().is_some_and(|w| w.on == On::Tree)
                || out.ended.iter().any(|e| e.id == t.id);
            match t.at {
                At::Starting if works(t) => {}
                _ if works(t) => stays(t),
                // What it left running may write still.
                _ if left && !t.at.over() => stays(t),
                // Whether anything of it runs is seen below.
                _ if due(t, now, news) => {}
                _ => room.leave(&who(t)),
            }
        }
        let mut turn: Vec<Task> = all.into_iter().filter(|t| due(t, now, news)).collect();
        turn.sort_by_cached_key(|t| {
            let weight = weight(t.priority, t.created_ms, now);
            let cut = t.attempt.is_some();
            (Reverse(cut), Reverse(weight), t.created_ms, t.id.clone())
        });
        for mut t in turn {
            let left = match &t.attempt {
                Some(_) => node.left(&t),
                None => Left::Gone,
            };
            if left != Left::Gone {
                // Its attempt is over, so its program has to go; mostly that
                // is a matter of seconds.
                stays(&t);
                out.ended.push(t.clone());
                let again = t.wait.as_ref().is_some_and(|w| w.on == On::Tree);
                let wait = Wait {
                    on: On::Tree,
                    what: crate::desk::left_words(&left),
                    until_ms: Some(now + if again { TREE_AGAIN_MS } else { TREE_SOON_MS }),
                    looks: 0,
                };
                self.waits(&mut t, At::Held, wait)?;
                continue;
            }
            // The next one asks for a place of its own, on another account maybe.
            if t.attempt.is_some() {
                room.leave(&who(&t));
            }
            let full = t.parent.as_ref().and_then(|up| {
                let most = *most.get(up)?;
                (steps.get(up).copied().unwrap_or(0) >= most).then_some(most)
            });
            if let Some(most) = full {
                let wait = Wait {
                    on: On::Room,
                    what: format!("{most} steps of its plan work already"),
                    until_ms: None,
                    looks: 0,
                };
                let at = if t.attempt.is_some() {
                    At::Interrupted
                } else {
                    At::Queued
                };
                self.waits(&mut t, at, wait)?;
                continue;
            }
            let role = match node.role(&t) {
                Ok(role) => role,
                Err(what) => {
                    let wait = Wait {
                        on: On::Account,
                        what,
                        until_ms: None,
                        looks: 0,
                    };
                    self.waits(&mut t, At::Held, wait)?;
                    continue;
                }
            };
            let prefer = role.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
            let (to, why) = match routed(&t, prefer, node, route, rests, &at_work, now).way {
                Way::Pick { choice, why } => (choice, why.join("; ")),
                Way::Wait { until_ms, why, .. } => {
                    let looks = t.wait.as_ref().map_or(0, |w| w.looks);
                    let looks = if until_ms.is_some() { 0 } else { looks + 1 };
                    let wait = Wait {
                        on: On::Account,
                        what: why.join("; "),
                        until_ms: Some(until_ms.unwrap_or_else(|| look_again(looks, now))),
                        looks,
                    };
                    self.waits(&mut t, At::Waiting, wait)?;
                    continue;
                }
                Way::Never { why } => {
                    let wait = Wait {
                        on: On::Account,
                        what: why.join("; "),
                        until_ms: None,
                        looks: 0,
                    };
                    self.waits(&mut t, At::Held, wait)?;
                    continue;
                }
            };
            if let Err(full) = room.enter(&want(&t, &to, readers.contains(&t.id), now), now) {
                let at = if t.attempt.is_some() {
                    At::Interrupted
                } else {
                    At::Queued
                };
                let wait = Wait {
                    on: On::Room,
                    what: full_words(&full),
                    until_ms: None,
                    looks: 0,
                };
                self.waits(&mut t, at, wait)?;
                continue;
            }
            let begun = self.begins(&t, node, &to, role.map(|(r, _)| r), why);
            match begun {
                Ok(t) => {
                    at_work.push((t.id.clone(), to));
                    if let Some(up) = &t.parent {
                        *steps.entry(up.clone()).or_default() += 1;
                    }
                    out.begun.push(t);
                }
                Err(e) => {
                    room.leave(&who(&t));
                    // Its own trouble is on its file; a full disk is everybody's.
                    if e.0 == "disk" {
                        return Err(e);
                    }
                }
            }
        }
        Ok(())
    }

    fn begins(
        &self,
        t: &Task,
        node: &dyn Node,
        to: &Choice,
        role: Option<RoleRef>,
        why: String,
    ) -> Result<Task, Refused> {
        let pane = node.pane(t).map_err(|e| ("not_ready", e))?;
        let start = Start {
            choice: to.clone(),
            pane,
            session: crate::desk::uuid(),
            role,
            kit: None,
            why,
        };
        let mut t = t.clone();
        if t.base.is_none() && t.attempt.is_none() {
            let folder = Path::new(t.worktree.as_ref().unwrap_or(&t.cwd));
            let head = crate::brief::git(folder, &["rev-parse", "HEAD"]);
            t.base = head.map(|h| String::from_utf8_lossy(&h).trim().to_string());
            if t.base.is_some() {
                t = self.put(&t)?;
            }
        }
        self.begin(&t.id, t.rev, &start, &Left::Gone)
    }

    /// Written only if it says something new: many wait, and often.
    fn waits(&self, t: &mut Task, at: At, wait: Wait) -> Result<(), Refused> {
        if t.at == at && t.wait.as_ref() == Some(&wait) {
            return Ok(());
        }
        self.moves(t, at, Some(wait));
        // Since when it waits, by the clock of now.
        t.moved_ms = self.now;
        self.put(t).map(drop)
    }

    /// The program of attempt `n` stopped, or was refused. `fault`: a word of
    /// `deck_agent::provider::Fault`. `network` and `overloaded` change nothing:
    /// the same attempt goes on by the retry there is.
    pub fn stopped(
        &self,
        rests: &mut Rests,
        id: &str,
        n: u32,
        fault: &str,
        until_ms: Option<u64>,
    ) -> Result<Task, Refused> {
        let task = self.get(id)?;
        let Some(a) = task.attempt.as_ref().filter(|a| a.n == n && works(&task)) else {
            return Ok(task);
        };
        if matches!(fault, "network" | "overloaded") {
            return Ok(task);
        }
        let mut of = choice(a);
        if then(fault) == Then::DropAccount {
            of.model = None;
        }
        let until = until_ms.filter(|t| fault == "limit" && *t > self.now);
        rests.refused(of.clone(), until, self.now)?;
        self.cut(id, n, &format!("{} said: {fault}", name(&of)), None)
    }
}

fn need(t: &Task, prefer: Vec<String>) -> Need {
    Need {
        // Somebody must be there to answer for its calls.
        abilities: t.class.iter().map(|_| "bound".to_string()).collect(),
        fixed: t.fixed.clone(),
        prefer,
        ..Default::default()
    }
}

/// What the router says of this task now. `at_work`: [`at_work`]. Its own
/// attempt does not stand in its way, nor those above it: they wait for it.
pub fn routed(
    t: &Task,
    prefer: Vec<String>,
    node: &dyn Node,
    route: Route,
    rests: &Rests,
    at_work: &[(String, Choice)],
    now: u64,
) -> Routed {
    let mut ways = node.ways(t);
    let above = |id: &str| {
        t.id.strip_prefix(id)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let others = || at_work.iter().filter(|(id, _)| !above(id)).map(|(_, c)| c);
    for c in &mut ways {
        // One account is one, whichever model works there.
        let same = |w: &&Choice| w.provider == c.choice.provider && w.account == c.choice.account;
        c.running = c.running.max(others().filter(same).count() as u32);
        c.rest_until_ms = c.rest_until_ms.max(rests.until(&c.choice, now));
    }
    let facts = Facts {
        order: node.order(),
        switches: t.switches.clone(),
    };
    route(&need(t, prefer), &ways, &facts, now)
}

/// The attempts that work, each by its task and its choice.
pub fn at_work(all: &[Task]) -> Vec<(String, Choice)> {
    let live = all.iter().filter(|t| works(t));
    live.filter_map(|t| Some((t.id.clone(), choice(t.attempt.as_ref()?))))
        .collect()
}

fn full_words(full: &Full) -> String {
    match full {
        Full::Workers { limit } => format!("{limit} work already"),
        Full::Load { why } => why.clone(),
        Full::Account { .. } => "the account is used up".into(),
        Full::Folder { who } => format!("{who} writes in this folder"),
        Full::Turn { who } => format!("{who} comes first"),
    }
}

#[cfg(test)]
#[path = "wait_tests.rs"]
mod tests;
