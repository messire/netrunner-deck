//! One transcript, line by line. What is found is finished calls; the state
//! says where to go on, so a file can be cut at any line and read further
//! later with the same outcome.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::facts::Facts;
use crate::figures::{model_name, usages_of, Usages};
use crate::record::{Kind, Record, Who, CLAUDE, COPIED, GUESS_ACCOUNT};
use crate::{ms_of, stage};

/// Prompts a subagent's file may still name.
const PROMPTS: usize = 64;
/// Written so long before its file was made, a line is a copy.
const COPY_MS: u64 = 60_000;

/// What holds at `offset`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct At {
    pub offset: u64,
    /// The last message of the server that the conversation took in.
    pub opener: Option<String>,
    /// The account it began on.
    pub(crate) owner: Option<String>,
    /// It runs on a login, not on a key.
    pub(crate) login: Option<bool>,
    /// Requests without an answer yet: when, and whether they are another try.
    requests: BTreeMap<String, (u64, bool)>,
    /// Something was said since the last request.
    said: bool,
    compacted: bool,
    /// The process of the last call.
    proc: Option<String>,
    called: bool,
    /// The border of the import that was crossed last: a conversation may come
    /// to this folder more than once.
    crossed: Option<String>,
    ts: u64,
    first: Option<u64>,
}

/// The checkpoint of one file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub at: At,
    /// Calls behind `at` that are written already, by their last line's place.
    pub done: Vec<(String, u64)>,
    /// Which message each prompt goes back to.
    pub prompts: Vec<(String, Option<String>)>,
    /// A call was not finished when the file ended.
    pub open: bool,
}

/// What a file is, besides its lines.
pub struct File<'a> {
    pub facts: &'a Facts,
    pub sess: &'a str,
    /// A subagent's.
    pub sub: bool,
    /// Prompts of the conversation a subagent's file belongs to.
    pub parent: &'a [(String, Option<String>)],
    /// The account that conversation began on, and whether that is a login:
    /// a subagent's file does not say.
    pub owner: (Option<String>, Option<bool>),
    /// When the file was made.
    pub born: Option<u64>,
    /// Nothing from before is Deck's; `None`: all of it is.
    pub since: Option<u64>,
    /// Whose it is where no message says so.
    pub who: Option<&'a Who>,
}

struct Open {
    record: Record,
    ends_at: u64,
    stopped: bool,
    foreign: bool,
}

pub struct Scan<'a> {
    file: File<'a>,
    /// Up to the line that is read now.
    now: At,
    /// Where to go on: everything before is written.
    pub state: State,
    open: Vec<Open>,
    pub found: Vec<Record>,
    cost: Option<(u64, Usages)>,
}

fn text<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key)?.as_str().filter(|s| !s.is_empty())
}

/// A person's or the server's words, not the result of a tool.
fn is_prompt(v: &Value) -> bool {
    let content = &v["message"]["content"];
    v["isMeta"] != true
        && (content.is_string()
            || content.as_array().is_some_and(|l| {
                l.iter()
                    .any(|b| b["type"] == "text" || b["type"] == "image")
            }))
}

impl<'a> Scan<'a> {
    pub fn new(file: File<'a>, state: State) -> Scan<'a> {
        Scan {
            now: state.at.clone(),
            file,
            state,
            open: Vec::new(),
            found: Vec::new(),
            cost: None,
        }
    }

    /// One whole line at `start`; the next one begins at `end`.
    pub fn line(&mut self, line: &str, start: u64, end: u64) {
        self.now.offset = start;
        if !line.trim().is_empty() {
            match serde_json::from_str::<Value>(line) {
                Ok(v) if v.is_object() => self.row(&v, end),
                _ => {
                    let id = format!("bad/{}/{start}", self.file.sess);
                    let at = self.now.ts;
                    self.note(Kind::Bad, id, at);
                }
            }
        }
        self.now.offset = end;
        self.settle();
    }

    /// With nothing open, everything so far is behind us.
    fn settle(&mut self) {
        if self.open.is_empty() && self.state.at.offset != self.now.offset {
            self.state.at = self.now.clone();
            self.state.done.clear();
        }
    }

    /// The end of what is there. `quiet`: nobody has written for long.
    pub fn end(&mut self, quiet: bool) {
        // One that had its end is told now: often nothing follows it for hours.
        // Should it go on, it is read again from its beginning, as any other.
        self.finish(|o| quiet || o.stopped);
        if quiet {
            self.settle();
        }
        self.state.open = !self.open.is_empty();
        // Of the last one only: they grow.
        if let Some((at, usage)) = self.cost.take() {
            let import = self.file.facts.import(self.file.sess).is_some();
            if !import && !self.file.facts.has_process(self.file.sess) {
                let mut r = Record::new(Kind::Cost, format!("cost/{}", self.file.sess), at);
                r.sess = Some(self.file.sess.to_string());
                r.from = self.now.first;
                r.usage = usage;
                self.found.push(r);
            }
        }
    }

    fn mine(&self, at: u64) -> bool {
        self.file.since.is_none_or(|since| at >= since)
    }

    fn note(&mut self, kind: Kind, id: String, at: u64) {
        if self.mine(at) && !self.is_foreign(at) {
            let mut r = Record::new(kind, id, at);
            r.sess = Some(self.file.sess.to_string());
            self.found.push(r);
        }
    }

    fn is_foreign(&self, at: u64) -> bool {
        let import = self.file.facts.import(self.file.sess);
        import.is_some_and(|i| {
            let crossed = i.last.is_some() && self.now.crossed == i.last;
            !crossed && at <= i.last_at
        })
    }

    fn row(&mut self, v: &Value, end: u64) {
        if let Some(at) = text(v, "timestamp").and_then(ms_of) {
            self.now.ts = at;
            self.now.first.get_or_insert(at);
        }
        let at = self.now.ts;
        let kind = text(v, "type").unwrap_or_default();
        let uuid = text(v, "uuid");
        let message = (kind == "assistant")
            .then(|| text(&v["message"], "id"))
            .flatten();
        if uuid.is_some() {
            // Another row: what had its end before is over.
            self.finish(|o| o.stopped && Some(o.record.id.as_str()) != message);
        }
        match kind {
            "session-owner" => self.now.owner = text(v, "accountUuid").map(str::to_string),
            "api-request-route" => {
                self.now.login = text(v, "credential").map(|c| c == "login");
            }
            "system" if text(v, "subtype") == Some("compact_boundary") => {
                let id = uuid.map_or_else(|| format!("compact/{at}"), str::to_string);
                self.note(Kind::Compact, id, at);
                self.now.compacted = true;
            }
            "cost-state" => {
                if let Some(usage) = usages_of(&v["modelUsage"]) {
                    self.cost = Some((at, usage));
                }
            }
            "api-request" => {
                if let Some(id) = text(v, "id") {
                    let again = !self.now.said && !self.now.requests.is_empty();
                    self.now.requests.insert(id.to_string(), (at, again));
                    self.now.said = false;
                }
            }
            "user" => {
                self.now.said = true;
                if is_prompt(v) && !self.file.sub {
                    self.finish(|_| true);
                    self.unanswered(u64::MAX);
                    self.took_in(uuid);
                }
                self.prompt(v, at);
            }
            "attachment" if v["attachment"]["type"] == "queued_command" => {
                self.now.said = true;
                self.took_in(text(&v["attachment"], "source_uuid"));
            }
            "assistant" => self.said(v, message, at, end),
            _ => {}
        }
        // (The border itself still came with the rest.)
        if let (Some(uuid), Some(import)) = (uuid, self.file.facts.import(self.file.sess)) {
            if import.last.as_deref() == Some(uuid) {
                self.now.crossed = Some(uuid.to_string());
            }
        }
    }

    /// A message the server passed on begins something; what Claude Code puts
    /// there itself goes on with what was before.
    fn took_in(&mut self, uuid: Option<&str>) {
        if let Some(uuid) = uuid.filter(|u| self.file.facts.origin(u).is_some()) {
            self.now.opener = Some(uuid.to_string());
        }
    }

    fn prompt(&mut self, v: &Value, at: u64) {
        let id = text(v, "promptId");
        if self.file.sub {
            if self.now.opener.is_none() {
                let named = id.and_then(|id| self.file.parent.iter().find(|(p, _)| p == id));
                self.now.opener = named.and_then(|(_, o)| o.clone()).or_else(|| {
                    let sent = self.file.facts.sent_before(self.file.sess, at);
                    sent.map(|o| o.msg.clone())
                });
            }
        } else if let Some(id) = id {
            if self.state.prompts.last().is_none_or(|(p, _)| p != id) {
                self.state.prompts.retain(|(p, _)| p != id);
                self.state
                    .prompts
                    .push((id.to_string(), self.now.opener.clone()));
                let more = self.state.prompts.len().saturating_sub(PROMPTS);
                self.state.prompts.drain(..more);
            }
        }
    }

    /// Requests from before `at` that no answer will come to.
    fn unanswered(&mut self, at: u64) {
        let old: Vec<(String, u64)> = self
            .now
            .requests
            .iter()
            .filter(|(_, (t, _))| *t < at)
            .map(|(id, (t, _))| (id.clone(), *t))
            .collect();
        for (id, t) in old {
            self.now.requests.remove(&id);
            self.note(Kind::Request, id, t);
        }
    }

    fn said(&mut self, v: &Value, id: Option<&str>, at: u64, end: u64) {
        let message = &v["message"];
        let model = text(message, "model").unwrap_or_default();
        let Some(id) = id.filter(|_| model != "<synthetic>") else {
            return;
        };
        let stopped = text(message, "stop_reason").is_some();
        let n = |name: &str| message["usage"][name].as_u64();
        let place = match self.open.iter().position(|o| o.record.id == id) {
            Some(i) => i,
            None => {
                let foreign = self.is_foreign(at);
                let record = self.begin(v, id, model, at);
                self.open.push(Open {
                    record,
                    ends_at: 0,
                    stopped: false,
                    foreign,
                });
                self.open.len() - 1
            }
        };
        let o = &mut self.open[place];
        let r = &mut o.record;
        r.end = r.end.max(at);
        r.input = r.input.max(n("input_tokens"));
        r.cr = r.cr.max(n("cache_read_input_tokens"));
        r.cw = r.cw.max(n("cache_creation_input_tokens"));
        r.cw1h = r
            .cw1h
            .max(message["usage"]["cache_creation"]["ephemeral_1h_input_tokens"].as_u64());
        // Without its end the figure is only where it stood.
        if stopped {
            r.out = r.out.max(n("output_tokens"));
        }
        let fast = message["usage"]["speed"] == "fast";
        let us = message["usage"]["inference_geo"] == "us";
        let percent = if fast { 200 } else { 100 } * if us { 110 } else { 100 } / 100;
        r.price = (percent != 100).then_some(percent);
        o.stopped |= stopped;
        o.ends_at = end;
    }

    /// The first line of a call.
    fn begin(&mut self, v: &Value, id: &str, model: &str, at: u64) -> Record {
        let request = text(v, "requestRef").and_then(|r| self.now.requests.remove(r));
        let (from, again) = request.map_or((at, false), |(t, again)| (t.min(at), again));
        if request.is_some() {
            self.unanswered(from);
        }
        self.now.said = false;
        let sess = self.file.sess;
        let facts = self.file.facts;
        let mut r = Record::new(Kind::Call, id.to_string(), from);
        // (Known by its request; `Open::record` gets its end line by line.)
        r.ms = request.map(|_| 0);
        r.prov = CLAUDE.into();
        r.model = model_name(model);
        r.sess = Some(sess.to_string());
        let side = self.file.sub || v["isSidechain"] == true;
        let agent = text(v, "attributionAgent").unwrap_or("subagent");
        r.agent = side.then(|| agent.to_string());
        r.msg = self.now.opener.clone();
        let origin = self.now.opener.as_deref().and_then(|m| facts.origin(m));
        let proc = facts.proc_at(sess, from);
        if let Some(o) = origin {
            r.who = o.who.clone();
        } else if let Some(p) = proc {
            r.who.cons = p.who.cons.clone();
        } else if let Some(who) = self.file.who {
            r.who = who.clone();
        }
        r.who.stage = stage::of_call(
            r.who.stage.as_deref(),
            r.who.cons.as_deref(),
            r.agent.as_deref(),
        );
        r.who.acct = proc.and_then(|p| p.who.acct.clone());
        let owner = self.now.owner.as_ref().or(self.file.owner.0.as_ref());
        if let (None, Some(owner)) = (&r.who.acct, owner) {
            r.who.acct = Some(owner.clone());
            r.inc.push(GUESS_ACCOUNT.into());
        }
        r.plan = match (self.now.login.or(self.file.owner.1), proc) {
            // Deck takes every key away from what it starts.
            (Some(true), _) | (None, Some(_)) => Some("subscription".into()),
            (Some(false), _) => Some("api".into()),
            (None, None) => None,
        };
        if self.file.born.is_some_and(|b| from + COPY_MS < b) {
            r.inc.push(COPIED.into());
        }
        let key = proc.map(|p| p.key.clone());
        let changed = self.now.called && key.is_some() && key != self.now.proc;
        r.mark = if again {
            Some("retry")
        } else if changed {
            let old = self.now.proc.as_ref().and_then(|k| facts.procs.get(k));
            let moved = old.is_some_and(|o| {
                o.who.acct.is_some() && r.who.acct.is_some() && o.who.acct != r.who.acct
            });
            Some(if moved { "switch" } else { "resume" })
        } else if self.now.compacted {
            Some("compact")
        } else {
            None
        }
        .map(str::to_string);
        self.now.proc = key;
        self.now.called = true;
        self.now.compacted = false;
        r
    }

    fn finish(&mut self, over: impl Fn(&Open) -> bool) {
        let (over, open) = std::mem::take(&mut self.open)
            .into_iter()
            .partition::<Vec<_>, _>(|o| over(o));
        self.open = open;
        for o in over {
            let mut r = o.record;
            let written = self
                .state
                .done
                .iter()
                .any(|(id, to)| *id == r.id && o.ends_at <= *to);
            if written {
                continue;
            }
            self.state.done.push((r.id.clone(), o.ends_at));
            if !self.mine(r.at) {
                continue;
            }
            r.ms = r.ms.map(|_| r.end - r.at);
            if o.foreign {
                let mut f = Record::new(Kind::Foreign, r.id, r.at);
                f.sess = r.sess;
                r = f;
            }
            self.found.push(r);
        }
    }
}
