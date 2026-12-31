//! What the bots' engine says of their runs: what each was there for and how
//! it ended (#219). The calls name their run (`Who::by`), so the two meet
//! without a guess. Ids, times and numbers only.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::QUARTER_MS;

/// What a run was there for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// Its schedule, or the time it had asked to be woken at.
    Time,
    Event,
    /// It goes on with what the user answered.
    Answer,
    /// Nothing of the bot's own work: a trial, a postmortem.
    Service,
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Out {
    /// The bot's program wrote it, or found it written.
    Confirmed,
    /// Claude says it did something, and nothing else does.
    Said,
    Nothing,
    /// For the user, or for something outside.
    Waits,
    Failed,
    Stopped,
    /// By a limit, before the model was asked.
    Refused,
    /// Only in a reply: it goes on, or nobody said how it ended.
    Running,
    Unknown,
}

/// A run that asked the model or did something, once it is over.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub bot: String,
    pub run: String,
    /// The bot's version.
    #[serde(default)]
    pub v: u32,
    pub at: u64,
    pub end: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Why>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub again: bool,
    pub out: Out,
    /// So often it asked the model.
    #[serde(default)]
    pub ask: u32,
    /// The confirmed results ([`result`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done: Vec<String>,
    /// The result it said it reached and its bot's program looks for
    /// ([`Proof`]); `None`: nothing will confirm it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
}

/// What was found of a result a session said it reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Found {
    There,
    Missing,
    /// There is one, but not of this bot and task.
    Foreign,
    Timeout,
    Denied,
    /// The source could not be asked.
    Source,
    Unclear,
}

impl Found {
    fn code(self) -> &'static str {
        match self {
            Found::There => "there",
            Found::Missing => "missing",
            Found::Foreign => "foreign",
            Found::Timeout => "timeout",
            Found::Denied => "denied",
            Found::Source => "source",
            Found::Unclear => "unclear",
        }
    }
}

/// The last word about a [`Run::want`]. It comes after the line of its run,
/// maybe days, and changes nothing in that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proof {
    pub bot: String,
    pub run: String,
    /// [`result`].
    pub id: String,
    pub at: u64,
    pub out: Found,
}

/// Checks that found nothing and asked no model: so many in a quarter of an
/// hour of one life of a server. The largest `n` of an `id` counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Looks {
    pub bot: String,
    pub id: String,
    /// The first of them.
    pub at: u64,
    pub n: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Note {
    Run(Run),
    Looks(Looks),
}

/// A run that goes on, as far as its engine knows.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub run: String,
    pub at: u64,
    pub why: Option<Why>,
    pub again: bool,
    pub asked: bool,
}

/// How a call names the run of a bot it belongs to.
pub fn by(bot: &str, run: &str) -> Option<String> {
    (!run.is_empty()).then(|| format!("{bot}/{run}"))
}

/// A result by what it is the result of: a retry has the same.
pub fn result(bot: &str, key: &str) -> String {
    crate::hash(format!("{bot}\n{key}").as_bytes(), 8)
}

/// When a run began, by its id (`<ms in hex>.<n>`).
pub(crate) fn began(run: &str) -> Option<u64> {
    u64::from_str_radix(run.split_once('.')?.0, 16).ok()
}

#[derive(Debug, Default)]
struct Bot {
    runs: HashMap<String, Run>,
    looks: HashMap<String, Looks>,
    proofs: HashMap<String, Proof>,
}

/// So many runs and quarters of looks are held, some 350 bytes each.
const KEPT: usize = 100_000;

/// All that was said, by bot. A line for each run that asked or did something:
/// the oldest go when there are too many, and then `since` says so. (Those
/// that go on are not here: their engine knows them.)
#[derive(Debug, Default)]
pub struct Bots {
    all: HashMap<String, Bot>,
    since: Option<u64>,
    /// Older ones are not taken, whatever file they come from.
    from: u64,
    held: usize,
}

impl Bots {
    /// Said again, it changes nothing: the first word about a run stays.
    pub fn take(&mut self, note: Note) {
        // (A run may have begun before anything was noted here.)
        let (Note::Run(Run { end: at, .. }) | Note::Looks(Looks { at, .. })) = &note;
        if *at < self.from {
            return;
        }
        self.since = Some(self.since.map_or(*at, |s| s.min(*at)));
        match note {
            Note::Run(r) => {
                let bot = self.all.entry(r.bot.clone()).or_default();
                bot.runs.entry(r.run.clone()).or_insert_with(|| {
                    self.held += 1;
                    r
                });
            }
            Note::Looks(l) => {
                let bot = self.all.entry(l.bot.clone()).or_default();
                let old = bot.looks.entry(l.id.clone()).or_insert_with(|| {
                    self.held += 1;
                    l.clone()
                });
                old.n = old.n.max(l.n);
            }
        }
        if self.held > KEPT {
            // Some more than one, or each new line would look for the oldest.
            let runs = self.all.values().flat_map(|b| b.runs.values());
            let looks = self.all.values().flat_map(|b| b.looks.values());
            let times = runs.map(|r| r.end).chain(looks.map(|l| l.at));
            let mut times: Vec<u64> = times.collect();
            let (_, last, _) = times.select_nth_unstable(KEPT / 8);
            let last = *last;
            self.forget(last + 1);
        }
    }

    /// Lets go of what was over before `at`: the files of it are deleted.
    pub fn forget(&mut self, at: u64) {
        self.from = self.from.max(at);
        self.since = self.since.map(|s| s.max(at));
        self.held = 0;
        self.all.retain(|_, b| {
            b.runs.retain(|_, r| r.end >= at);
            b.looks.retain(|_, l| l.at >= at);
            // (No earlier than the end of its run.)
            b.proofs.retain(|_, p| p.at >= at);
            self.held += b.runs.len() + b.looks.len();
            !b.runs.is_empty() || !b.looks.is_empty()
        });
    }

    /// Was that run written down before? Its bot tells it again after a crash.
    pub fn knows(&self, r: &Run) -> bool {
        r.end < self.from || self.run(&r.bot, &r.run).is_some()
    }

    /// What was found once stays found; of other words the newest counts.
    pub fn proved(&mut self, proof: Proof) {
        if !self.has(&proof) {
            let bot = self.all.entry(proof.bot.clone()).or_default();
            bot.proofs.insert(proof.id.clone(), proof);
        }
    }

    /// It would change nothing.
    pub fn has(&self, proof: &Proof) -> bool {
        if proof.at < self.from {
            return true;
        }
        let old = (self.all.get(&proof.bot)).and_then(|b| b.proofs.get(&proof.id));
        old.is_some_and(|old| match (old.out, proof.out) {
            (Found::There, _) => true,
            (_, Found::There) => false,
            _ => old.at >= proof.at,
        })
    }

    /// Since when anything is said of runs on this node.
    pub fn since(&self) -> Option<u64> {
        self.since
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &str> {
        self.all.keys().map(String::as_str)
    }

    /// When it first and last ran or looked, of all that is known.
    pub(crate) fn span(&self, bot: &str) -> Option<(u64, u64)> {
        let looks = self.all.get(bot)?.looks.values().map(|l| (l.at, l.at));
        let all = self.runs(bot).map(|r| (r.at, r.end)).chain(looks);
        all.reduce(|(a, b), (from, to)| (a.min(from), b.max(to)))
    }

    pub(crate) fn run(&self, bot: &str, run: &str) -> Option<&Run> {
        self.all.get(bot)?.runs.get(run)
    }

    pub(crate) fn runs(&self, bot: &str) -> impl Iterator<Item = &Run> {
        self.all.get(bot).into_iter().flat_map(|b| b.runs.values())
    }

    pub(crate) fn looks(&self, bot: &str, from: u64, to: u64) -> u64 {
        let looks = self.all.get(bot).into_iter().flat_map(|b| b.looks.values());
        let there = looks.filter(|l| (from..to).contains(&l.at));
        there.map(|l| l.n).sum()
    }

    /// How many results its sessions spoke of are where, each once, by when
    /// their run ended; `None`: nobody looks for any of them.
    pub fn proofs(&self, bot: &str, from: u64, to: u64) -> Option<BTreeMap<String, u64>> {
        let known = &self.all.get(bot)?.proofs;
        let runs = || self.runs(bot).filter(|r| (from..to).contains(&r.end));
        let wanted: HashSet<&String> = runs().filter_map(|r| r.want.as_ref()).collect();
        if wanted.is_empty() {
            return None;
        }
        // (Confirmed by its run already: it is in `results`.)
        let done: HashSet<&String> = runs().flat_map(|r| &r.done).collect();
        let mut all = BTreeMap::new();
        for id in wanted.difference(&done) {
            let code = known.get(*id).map_or("waiting", |p| p.out.code());
            *all.entry(code.to_string()).or_default() += 1;
        }
        let none = runs()
            .filter(|r| r.out == Out::Said && r.want.is_none() && r.why != Some(Why::Service));
        let none = none.count() as u64;
        if none > 0 {
            all.insert("none".into(), none);
        }
        Some(all)
    }

    pub(crate) fn results(&self, bot: &str, from: u64, to: u64) -> u64 {
        let runs = self.runs(bot).filter(|r| (from..to).contains(&r.end));
        let all: HashSet<&String> = runs.flat_map(|r| &r.done).collect();
        all.len() as u64
    }
}

/// Counts the looks of this life of the server until their quarter is over:
/// one line for each quarter, not one for each look.
#[derive(Debug)]
pub struct Counter {
    life: String,
    open: HashMap<String, Looks>,
}

impl Counter {
    /// `started`: when this server did, so that no two lives share a line.
    pub fn new(started: u64) -> Counter {
        Counter {
            life: format!("{started:x}"),
            open: HashMap::new(),
        }
    }

    /// One more; what is known of its quarter now.
    pub fn look(&mut self, bot: &str, at: u64) -> Looks {
        let id = format!("{}.{}", at / QUARTER_MS, self.life);
        let new = || Looks {
            bot: bot.into(),
            id: id.clone(),
            at,
            n: 0,
        };
        let one = self.open.entry(bot.into()).or_insert_with(new);
        if one.id != id {
            *one = new();
        }
        one.n += 1;
        one.clone()
    }

    /// Those whose quarter is over at `now`, to be written down.
    pub fn over(&mut self, now: u64) -> Vec<Note> {
        let over = |l: &Looks| l.at / QUARTER_MS < now / QUARTER_MS;
        let names: Vec<String> = (self.open.iter())
            .filter(|(_, l)| over(l))
            .map(|(b, _)| b.clone())
            .collect();
        let taken = names.iter().filter_map(|b| self.open.remove(b));
        taken.map(Note::Looks).collect()
    }
}
