//! Orchestrators (ADR 0011): the rules of [`crate::orchestra`] kept on disk.
//! One [`Store`] per server; `server/src/api/orchestra.rs` holds it and
//! `server/src/api/agent.rs` feeds it.
//!
//! In the store's folder (next to the server's socket):
//!
//! * `journal.json`: MAIN flags, who started whom, the worker events with
//!   their delivery state (recorded → acked → processed) and the
//!   automatic-cycle counters. Written whole after every change, to a
//!   temporary file that is synced and renamed over the old one: after a
//!   crash the file is the old state or the new one, never a part.
//! * `results/<pane>.json`: the reply of every turn a worker finished
//!   (`work result ID --turn N`), written the same way.
//!
//! The server writes them with its locks let go ([`crate::disk`]).
//!
//! The limits are a file of their own in the server's config folder
//! ([`Limits`]), read each time they are asked for.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::disk::{Disk, Part};
use crate::orchestra::{
    self as rules, CycleStop, Event, Kind, Limits, Results, Stage, State, TurnResult,
};
use crate::reports::{OldEvent, Reports, Seen};

/// A slot `work start` was given and has not filled yet.
const RESERVATION: Duration = Duration::from_secs(90);

/// A refusal: the API error code and what to tell the caller.
pub type Refusal = (&'static str, String);

/// The place of a worker that does not work yet, and so is not counted.
#[derive(Debug)]
struct Slot {
    owner: String,
    /// `None`: its session has not connected.
    worker: Option<String>,
    at: Instant,
}

pub struct Store {
    dir: PathBuf,
    limits_file: PathBuf,
    /// Where `work start` keeps its task records (a worker's key or task
    /// names it in a signal).
    records_dir: PathBuf,
    state: State,
    slots: Vec<Slot>,
    /// Workers their own owner is closing: no `closed` signal for those.
    closing: HashSet<String>,
    last_cleanup_ms: u64,
    /// Acknowledged events whose owner was nudged to go on (this run).
    resumed: HashSet<String>,
    /// Which conversation stands behind each worker event (ADR 0012).
    pub reports: Reports,
    disk: Arc<Disk>,
}

/// What `deck.agent.list` adds for a pane.
pub struct Info {
    pub main: bool,
    pub depth: u32,
    pub paused_workers: Vec<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

impl Store {
    /// Opens the store in `dir` (reads the journal a server left there).
    /// It writes through `disk`.
    pub fn open(
        dir: PathBuf,
        limits_file: PathBuf,
        records_dir: PathBuf,
        disk: Arc<Disk>,
    ) -> Store {
        let state = std::fs::read_to_string(dir.join("journal.json"))
            .map(|t| State::from_json(&t))
            .unwrap_or_default();
        Store {
            reports: Reports::open(&dir, Arc::clone(&disk)),
            dir,
            limits_file,
            records_dir,
            state,
            slots: Vec::new(),
            closing: HashSet::new(),
            last_cleanup_ms: 0,
            resumed: HashSet::new(),
            disk,
        }
    }

    pub fn journal_path(&self) -> PathBuf {
        self.dir.join("journal.json")
    }

    fn results_path(&self, worker: &str) -> PathBuf {
        self.dir
            .join("results")
            .join(crate::work::task_file_name(worker))
    }

    fn save(&self) {
        let text = self.state.to_json().to_string();
        self.disk.put(Part::Journal, self.journal_path(), text);
    }

    fn read_results(&self, worker: &str) -> Results {
        self.disk
            .read(Part::Result, &self.results_path(worker))
            .map(|t| Results::from_json(&t))
            .unwrap_or_default()
    }

    fn write_results(&self, worker: &str, results: &Results) {
        let text = results.to_json().to_string();
        self.disk.put(Part::Result, self.results_path(worker), text);
    }

    pub fn limits(&self) -> Limits {
        Limits::from_file(std::fs::read_to_string(&self.limits_file).ok().as_deref())
    }

    pub fn set_limits(&self, set: &Value) -> Result<Limits, String> {
        let path = &self.limits_file;
        let text = std::fs::read_to_string(path).ok();
        let out = Limits::updated_file(text.as_deref(), set);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(self.limits())
    }

    pub fn limits_json(&self) -> Value {
        let mut v = self.limits().to_json();
        v["file"] = json!(self.limits_file.to_string_lossy());
        v
    }

    pub fn is_main(&self, pane: &str) -> bool {
        self.state.mains.contains(pane)
    }

    /// Flags the chat MAIN or not; `true` when that changed it.
    pub fn set_main(&mut self, pane: &str, on: bool) -> bool {
        let changed = if on {
            self.state.mains.insert(pane.to_string())
        } else {
            self.state.mains.remove(pane)
        };
        if changed {
            self.save();
        }
        changed
    }

    /// A host connected. `started_by` is set when `work start` just opened
    /// the pane (a new worker); a host that comes back after a restart says
    /// nothing, and the journal knows. Returns the owner.
    pub fn adopt_owner(&mut self, worker: &str, started_by: Option<&str>) -> Option<String> {
        if let Some(owner) = started_by {
            // One slot of that owner is now this session's, until it works.
            let new = self.state.owners.get(worker).map(String::as_str) != Some(owner);
            let mut free = self.slots.iter_mut().filter(|s| s.worker.is_none());
            if let Some(slot) = free.find(|s| new && s.owner == owner) {
                slot.worker = Some(worker.to_string());
                slot.at = Instant::now();
            }
            self.own(worker, owner);
        }
        self.state.owners.get(worker).cloned()
    }

    /// `worker` is `owner`'s from now on. No start was admitted for it (a run
    /// that is open again), so it takes no slot.
    pub fn own(&mut self, worker: &str, owner: &str) {
        if self.state.owners.get(worker).map(String::as_str) != Some(owner) {
            self.state
                .owners
                .insert(worker.to_string(), owner.to_string());
            self.state.under.remove(worker);
            self.state.settled.remove(worker);
            self.state.bots.remove(worker);
            self.state.taken.remove(worker);
            self.save();
            // The pane id of an earlier, closed worker: its results are
            // not this one's.
            if self.read_results(worker).closed_ms.is_some() {
                self.disk.remove(Part::Result, self.results_path(worker));
            }
        }
    }

    /// The run `by` of a bot started `worker`: known from now on, also after
    /// a restart and when that run is long over.
    pub fn adopt_bot(&mut self, worker: &str, by: rules::BotRun) -> String {
        let owner = rules::bot_owner(&by.bot);
        self.adopt_owner(worker, Some(&owner));
        self.state.bots.insert(worker.to_string(), by);
        self.save();
        owner
    }

    /// The run that started this session itself.
    pub fn started_by_bot(&self, worker: &str) -> Option<rules::BotRun> {
        self.state.bots.get(worker).cloned()
    }

    /// The run this session works for, however many sessions lie between.
    pub fn bot_of(&self, pane: &str) -> Option<rules::BotRun> {
        self.state.bot_of(pane).cloned()
    }

    /// The run whose user this session's questions are for; `None` once the
    /// user wrote there.
    pub fn asks_for(&self, pane: &str) -> Option<rules::BotRun> {
        self.state.asks_for(pane).cloned()
    }

    /// The sessions that work for `bot`, and whether each still owes it
    /// something.
    pub fn sessions_of(&self, bot: &str) -> Vec<(String, rules::BotRun, bool)> {
        self.state
            .panes_of(bot)
            .into_iter()
            .filter_map(|p| Some((self.bot_of(&p)?, self.state.owes(&p), p)))
            .map(|(by, owes, pane)| (pane, by, owes))
            .collect()
    }

    /// What a worker's label says beyond its id: the key `work start` got,
    /// else the start of its task.
    pub fn label_of(&self, worker: &str) -> Option<String> {
        let path = self.records_dir.join(crate::work::task_file_name(worker));
        let record: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        match record.get("key").and_then(Value::as_str) {
            Some(key) if !key.is_empty() => Some(key.to_string()),
            _ => record
                .get("task")
                .and_then(Value::as_str)
                .map(crate::work::title_of),
        }
    }

    /// The conversation `seen` is a worker's run: known from now on. It is
    /// named by its key or task unless `work start` named it.
    pub fn run_open(&mut self, seen: &Seen, title: Option<&str>) {
        let title = match title {
            Some(t) => Some(t.to_string()),
            None if self.reports.run(seen.session).is_none() => self.label_of(seen.pane),
            None => None,
        };
        self.reports.open_run(seen, title, now_ms());
    }

    /// The words of a recorded event, for the report in the owner's chat.
    pub fn note_report(
        &mut self,
        seen: &Seen,
        event: &str,
        turn: u64,
        kind: Kind,
        text: Option<&str>,
    ) {
        self.run_open(seen, None);
        self.reports
            .note(seen.session, event, turn, kind, text, now_ms());
    }

    /// The conversation `by` gave the worker `seen` work: its chat can lead
    /// to that run from now on.
    pub fn note_handed(&mut self, seen: &Seen, epoch: &str, by: &str) {
        self.run_open(seen, None);
        let now = now_ms();
        let id = rules::handed_event_id(seen.pane, epoch, now);
        self.reports.handed(seen.session, &id, by, now);
    }

    /// Those of `ids` no run is known for, as far as the journal and the
    /// kept results tell what they were (a server from before ADR 0012
    /// noted no runs). A result outlives its event in the journal.
    pub fn unlinked(&self, ids: &[String]) -> Vec<OldEvent> {
        let mut results = std::collections::HashMap::new();
        ids.iter()
            .filter(|id| self.reports.session_of(id).is_none())
            .filter_map(|id| {
                // `<worker>/<epoch>/<seq>`; the last two are the result's source.
                let (worker, seq) = id.rsplit_once('/')?;
                let (worker, epoch) = worker.rsplit_once('/')?;
                let source = format!("{epoch}/{seq}");
                let kept: &Results = results
                    .entry(worker.to_string())
                    .or_insert_with(|| self.read_results(worker));
                let turn = kept
                    .turns
                    .iter()
                    .find(|(_, t)| t.source.as_deref() == Some(source.as_str()));
                let event = self.state.events.iter().find(|e| e.id == *id);
                let owner = event
                    .map(|e| e.owner.clone())
                    .or_else(|| self.state.owners.get(worker).cloned());
                let (turn, kind, text, at_ms) = match (turn, event) {
                    (Some((n, t)), e) => {
                        let ended = if t.failed {
                            Kind::Failed
                        } else {
                            Kind::Completed
                        };
                        (*n, e.map_or(ended, |e| e.kind), t.text.clone(), t.ended_ms)
                    }
                    (None, Some(e)) if e.kind != Kind::Closed => {
                        (e.turn, e.kind, None, e.created_ms)
                    }
                    _ => return None,
                };
                Some(OldEvent {
                    id: id.clone(),
                    worker: worker.to_string(),
                    owner,
                    turn,
                    kind,
                    text,
                    at_ms,
                })
            })
            .collect()
    }

    /// The owner did not close the worker after all.
    pub fn not_closing(&mut self, worker: &str) {
        self.closing.remove(worker);
    }

    /// One transition of a worker, for its owner. `false` when the journal
    /// has it already (a host replays its stream when it reconnects).
    pub fn worker_event(
        &mut self,
        worker: &str,
        owner: &str,
        id: String,
        turn: u64,
        kind: Kind,
    ) -> bool {
        let added = self.state.record(Event {
            id,
            worker: worker.to_string(),
            owner: owner.to_string(),
            turn,
            kind,
            created_ms: now_ms(),
            stage: Stage::Recorded,
            sent_ms: None,
            signal: None,
            kept: false,
            acked_ms: None,
            processed_ms: None,
        });
        if added {
            self.save();
        }
        added
    }

    /// Tells `owner` what became of its worker: the event for the journal, and
    /// the words of the conversation (`seen`) behind it. The event goes first:
    /// one that has its words counts as told when a host replays it.
    pub fn tell(
        &mut self,
        seen: Option<&Seen>,
        (worker, owner): (&str, &str),
        id: String,
        (turn, kind): (u64, Kind),
        text: Option<&str>,
    ) {
        self.worker_event(worker, owner, id.clone(), turn, kind);
        if let Some(seen) = seen {
            self.note_report(seen, &id, turn, kind, text);
        }
    }

    /// The reply of a worker's finished turn, kept for `work result --turn`.
    /// Keeps the reply of a worker's turn and says which turn it is. Turns
    /// are counted here, on disk (the server's own count starts again with
    /// every restart): the result of host event `source` (`<epoch>/<seq>`)
    /// keeps the number it got the first time, any other is the next one.
    pub fn keep_result(
        &mut self,
        worker: &str,
        source: &str,
        text: Option<&str>,
        failed: bool,
    ) -> u64 {
        let mut results = self.read_results(worker);
        let known = results
            .turns
            .iter()
            .find(|(_, t)| t.source.as_deref() == Some(source))
            .map(|(n, _)| *n);
        let turn = known.unwrap_or_else(|| results.turns.keys().max().map_or(1, |n| n + 1));
        let ended_ms = known
            .and_then(|n| results.turns.get(&n).map(|t| t.ended_ms))
            .unwrap_or_else(now_ms);
        results.turns.insert(
            turn,
            TurnResult {
                source: Some(source.to_string()),
                text: text.map(str::to_string),
                failed,
                ended_ms,
            },
        );
        self.write_results(worker, &results);
        turn
    }

    /// The number the worker's turn now running will get.
    pub fn next_turn(&self, worker: &str) -> u64 {
        self.read_results(worker)
            .turns
            .keys()
            .max()
            .map_or(1, |n| n + 1)
    }

    /// The owner (or the user, from the owner's chat) asks something of the
    /// worker: the owner gets its result.
    pub fn asked(&mut self, worker: &str) {
        if self.state.settled.remove(worker) {
            self.save();
        }
    }

    /// The owner has all it asked of the worker.
    pub fn settle(&mut self, worker: &str) {
        if self.state.owes(worker) {
            self.state.settled.insert(worker.to_string());
            self.save();
        }
    }

    pub fn owes(&self, worker: &str) -> bool {
        self.state.owes(worker)
    }

    pub fn has_unread(&self, owner: &str) -> bool {
        self.state.has_unread(owner)
    }

    /// The worker's last turn ended well.
    pub fn ended_well(&self, worker: &str) -> bool {
        self.read_results(worker)
            .turns
            .values()
            .next_back()
            .is_some_and(|t| !t.failed)
    }

    pub fn result_of(&self, worker: &str, turn: u64) -> Option<TurnResult> {
        self.read_results(worker).turns.get(&turn).cloned()
    }

    /// The owner's `claude` echoed a signal: its events are acknowledged.
    pub fn owner_echo(&mut self, owner: &str, ids: &[String]) {
        if self.state.ack(owner, ids, now_ms()) {
            self.save();
        }
    }

    /// The owner finished a turn: what it had acknowledged is processed.
    pub fn owner_turn_ended(&mut self, owner: &str) {
        if self.state.processed(owner, now_ms()) {
            self.save();
        }
    }

    /// The owner looked at these workers itself (`work wait`, `work
    /// result`), or is about to close them (`closing`): no signal for what
    /// it saw.
    pub fn seen(&mut self, owner: &str, workers: &[String], closing: bool) {
        let mut changed = false;
        for worker in workers {
            if self.state.owners.get(worker).map(String::as_str) != Some(owner) {
                continue;
            }
            changed |= self.state.seen_by_owner(owner, worker, now_ms());
            if closing {
                self.closing.insert(worker.clone());
            }
        }
        if changed {
            self.save();
        }
    }

    /// The owners that have a signal waiting.
    pub fn owners_due(&self) -> Vec<String> {
        self.state.owners_due(now_ms())
    }

    /// The signal for `owner` (its waiting events, marked sent): the uuid and
    /// the line. `keeps`: see [`State::take_due`].
    pub fn take_signal(&mut self, owner: &str, keeps: bool) -> Option<(String, String)> {
        let (id, events) = self.state.take_due(owner, now_ms(), keeps)?;
        self.save();
        Some((id, rules::signal_text(&events, |w| self.label_of(w))))
    }

    /// The signal was taken and not sent after all: it is due again at once.
    pub fn not_sent(&mut self, owner: &str, id: &str) {
        self.state.not_sent(owner, id);
        self.save();
    }

    /// See [`State::signals_lost`].
    pub fn signals_lost(&mut self, owner: &str, ids: Option<&[String]>) -> Vec<String> {
        self.state.signals_lost(owner, ids)
    }

    /// Events of `owner` about to be sent a second time, as they stand in a
    /// conversation ([`rules::event_mark`]) with their ids.
    pub fn due_again(&self, owner: &str) -> Vec<(String, String)> {
        self.state
            .due_again(owner, now_ms())
            .into_iter()
            .map(|id| (rules::event_mark(&id), id))
            .collect()
    }

    /// Owners that took events in and did not finish a turn since, each
    /// once per run of the server: for the nudge that goes on with them.
    pub fn owners_to_resume(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (owner, ids) in self.state.owners_unprocessed() {
            if ids.iter().any(|id| !self.resumed.contains(id)) {
                out.push(owner);
            }
        }
        out
    }

    /// The nudge went to `owner`: not again for these events.
    pub fn resumed(&mut self, owner: &str) {
        for (o, ids) in self.state.owners_unprocessed() {
            if o == owner {
                self.resumed.extend(ids);
            }
        }
    }

    /// The owner sends its worker one more message on its own.
    pub fn cycle(&mut self, owner: &str, worker: &str) -> Result<u32, CycleStop> {
        let limit = self.limits().cycles;
        let result = self.state.cycle(owner, worker, limit);
        self.save();
        result
    }

    /// ... and it was not taken.
    pub fn uncycle(&mut self, owner: &str, worker: &str) {
        self.state.uncycle(owner, worker);
        self.save();
    }

    /// The user wrote in that chat: its automatic rounds start again.
    pub fn user_wrote(&mut self, pane: &str) {
        if self.state.user_wrote(pane) {
            self.save();
        }
    }

    fn busy(&mut self, working: usize) -> usize {
        let now = Instant::now();
        self.slots
            .retain(|s| now.duration_since(s.at) < RESERVATION);
        working + self.slots.len()
    }

    /// `work start` asks before it opens anything: may `parent` have one
    /// more worker? `working` is how many workers work on this server now.
    /// A yes holds a slot until the new session works (90 s at most, and again
    /// from when it connects), so two starts cannot both take the last one.
    pub fn admit(
        &mut self,
        parent: Option<&str>,
        working: usize,
        overload: impl FnOnce() -> Option<String>,
    ) -> Result<Value, Refusal> {
        let limits = self.limits();
        let depth = parent.map_or(0, |p| self.state.depth(p)) + 1;
        if parent.is_some() && depth > limits.depth {
            return Err((
                "depth_limit",
                format!(
                    "not started: this session is {} deep and workers may be at most {} deep \
(limit `depth` of this server). Nothing was opened. Do the work yourself or ask the user.",
                    depth - 1,
                    limits.depth
                ),
            ));
        }
        let busy = self.busy(working);
        if let Some(why) = full(&limits, busy, overload) {
            return Err((
                "worker_limit",
                format!(
                    "not started: {why}. Nothing was opened. Wait for the next one that ends \
(`deck-server work wait --any ID...`), go on with its result, then start again."
                ),
            ));
        }
        if let Some(parent) = parent {
            self.slots.push(Slot {
                owner: parent.to_string(),
                worker: None,
                at: Instant::now(),
            });
        }
        Ok(json!({ "depth": depth, "working": busy, "limits": limits.to_json() }))
    }

    /// A start that was admitted opened nothing after all: its slot is free.
    pub fn release(&mut self, parent: Option<&str>) {
        let its = |s: &Slot| s.worker.is_none() && Some(s.owner.as_str()) == parent;
        if let Some(at) = self.slots.iter().position(its) {
            self.slots.remove(at);
        }
    }

    /// `worker` works now and is counted as such, or it will not.
    pub fn slot_over(&mut self, worker: &str) {
        self.slots.retain(|s| s.worker.as_deref() != Some(worker));
    }

    /// An agent sends an idle worker more work: that takes a slot too, held
    /// until it works. `false`: it had one already.
    pub fn slot_for(
        &mut self,
        worker: &str,
        working: usize,
        overload: impl FnOnce() -> Option<String>,
    ) -> Result<bool, Refusal> {
        self.busy(0);
        if self
            .slots
            .iter()
            .any(|s| s.worker.as_deref() == Some(worker))
        {
            return Ok(false);
        }
        self.slot_free(working, overload)?;
        self.slots.push(Slot {
            owner: self.state.owners.get(worker).cloned().unwrap_or_default(),
            worker: Some(worker.to_string()),
            at: Instant::now(),
        });
        Ok(true)
    }

    /// Whether one more may work now; nothing is held.
    pub fn slot_free(
        &mut self,
        working: usize,
        overload: impl FnOnce() -> Option<String>,
    ) -> Result<(), Refusal> {
        let limits = self.limits();
        let busy = self.busy(working);
        match full(&limits, busy, overload) {
            None => Ok(()),
            Some(why) => Err((
                "worker_limit",
                format!(
                    "not sent: {why}. Wait for the next one that ends \
(`deck-server work wait --any ID...`), go on with its result, then send again."
                ),
            )),
        }
    }

    pub fn info(&self, pane: &str) -> Info {
        Info {
            main: self.state.mains.contains(pane),
            depth: self.state.depth(pane),
            paused_workers: self.state.paused_workers(pane),
        }
    }

    /// A pane was closed for good. A worker's owner gets `closed` (unless
    /// it closed the worker itself); what the pane owned is forgotten.
    pub fn pane_closed(&mut self, pane: &str, epoch: &str, session: Option<&str>) {
        // Its owner has the result already: that the tab is gone is no news.
        let owner = self.state.owners.get(pane).cloned();
        // And a bot reads no signals.
        let quiet =
            self.state.settled.contains(pane) || owner.as_deref().is_some_and(rules::is_bot);
        if let (Some(session), Some(owner)) = (session, owner.as_deref()) {
            if !quiet && !self.closing.contains(pane) {
                let seen = Seen {
                    session,
                    pane,
                    owner: Some(owner),
                };
                let id = rules::closed_event_id(pane, epoch);
                self.note_report(&seen, &id, 0, Kind::Closed, None);
            }
        }
        if let Some(session) = session {
            self.reports.closed(session, now_ms());
        }
        self.slot_over(pane);
        let by_owner = self.closing.remove(pane);
        let mut changed = false;
        if let Some(owner) = owner {
            if by_owner {
                changed |= self.state.seen_by_owner(&owner, pane, now_ms());
            } else if !quiet {
                changed |= self.state.record(Event {
                    id: rules::closed_event_id(pane, epoch),
                    worker: pane.to_string(),
                    owner,
                    turn: 0,
                    kind: Kind::Closed,
                    created_ms: now_ms(),
                    stage: Stage::Recorded,
                    sent_ms: None,
                    signal: None,
                    kept: false,
                    acked_ms: None,
                    processed_ms: None,
                });
            }
            let mut results = self.read_results(pane);
            if results.closed_ms.is_none() && !results.turns.is_empty() {
                results.closed_ms = Some(now_ms());
                self.write_results(pane, &results);
            }
        }
        changed |= self.state.forget_pane(pane);
        if changed {
            self.save();
        }
    }

    /// Deletes what is past its keep time: processed events a day after
    /// their ACK, and a closed worker's results after a week (never while
    /// an event of that worker is still on its way). At the server's start
    /// (`force`), then once a day.
    pub fn cleanup(&mut self, force: bool) {
        let now = now_ms();
        if !force && now.saturating_sub(self.last_cleanup_ms) < rules::DAY_MS {
            return;
        }
        self.last_cleanup_ms = now;
        if self.state.cleanup(now) {
            self.save();
        }
        for entry in std::fs::read_dir(self.dir.join("results"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            let Some(text) = self.disk.read(Part::Result, &path) else {
                continue;
            };
            let results = Results::from_json(&text);
            // The file is named by the pane id made safe; events name the id.
            let name = path.file_name().and_then(|n| n.to_str());
            let held = self.state.events.iter().any(|e| {
                e.stage != Stage::Processed
                    && name == Some(crate::work::task_file_name(&e.worker).as_str())
            });
            if results.expired(now, held) {
                self.disk.remove(Part::Result, path);
            }
        }
    }

    /// `deck.agent.journal`: the events of an owner's workers (or all).
    pub fn journal(&self, owner: Option<&str>) -> Value {
        let all = self.state.to_json();
        let events: Vec<Value> = all["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| owner.is_none() || e["owner_id"].as_str() == owner)
            .cloned()
            .collect();
        json!({ "events": events, "file": self.journal_path().to_string_lossy() })
    }

    /// Where an event is on its way (for a look from outside, and tests).
    pub fn stage_of(&self, event_id: &str) -> Option<Stage> {
        self.state
            .events
            .iter()
            .find(|e| e.id == event_id)
            .map(|e| e.stage)
    }
}

/// Why not one more worker may work beside `busy` others: the user's number,
/// or the node itself. `overload` is asked only when it decides.
fn full(limits: &Limits, busy: usize, overload: impl FnOnce() -> Option<String>) -> Option<String> {
    match limits.workers {
        Some(n) if busy >= n as usize => Some(format!(
            "{busy} workers work on this server and the limit is {n} (limit `workers`)"
        )),
        None if busy >= rules::FREELY => Some(format!(
            "{busy} workers work on this server, and {}",
            overload()?
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "deck-orchestra-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(dir: &Path) -> Store {
        Store::open(
            dir.join("orchestra"),
            dir.join("config").join("orchestra.json"),
            dir.join("work"),
            Arc::default(),
        )
    }

    #[test]
    fn a_bots_worker_is_known_after_a_restart_and_its_end_signals_nobody() {
        let dir = temp("bot");
        let mut s = open(&dir);
        let by = rules::BotRun {
            bot: "bot-1".into(),
            version: 2,
            task: Some("T-1".into()),
            run: "r1".into(),
        };
        assert!(s.admit(Some("bot:bot-1"), 0, || None).is_ok());
        s.adopt_bot("w1:p2", by.clone());
        s.adopt_owner("w1:p3", Some("w1:p2"));
        assert_eq!((s.info("w1:p2").depth, s.info("w1:p3").depth), (1, 2));
        drop(s);
        let mut s = open(&dir);
        assert_eq!(s.bot_of("w1:p3"), Some(by.clone()));
        assert_eq!(
            (s.started_by_bot("w1:p3"), s.started_by_bot("w1:p2")),
            (None, Some(by))
        );
        assert_eq!(s.sessions_of("bot-1").len(), 2);
        s.pane_closed("w1:p2", "e", Some("s1"));
        assert!(s.owners_due().is_empty());
        assert_eq!(s.bot_of("w1:p2"), None);
    }

    #[test]
    fn a_bots_session_is_the_users_chat_once_the_user_wrote_there() {
        let dir = temp("taken");
        let mut s = open(&dir);
        let by = rules::BotRun {
            bot: "bot-1".into(),
            version: 1,
            task: None,
            run: "r1".into(),
        };
        s.adopt_bot("w1:p2", by.clone());
        s.adopt_owner("w1:p3", Some("w1:p2"));
        // Its bot or another agent writes: nobody sits there for that.
        let _ = s.cycle("bot:bot-1", "w1:p2");
        s.asked("w1:p2");
        assert_eq!(s.asks_for("w1:p2"), Some(by.clone()));
        s.user_wrote("w1:p3");
        assert_eq!(s.asks_for("w1:p3"), None);
        assert_eq!(s.asks_for("w1:p2"), Some(by.clone()), "not the one above");
        s.user_wrote("w1:p2");
        s.adopt_owner("w1:p4", Some("w1:p2"));
        drop(s);
        let mut s = open(&dir);
        assert_eq!((s.asks_for("w1:p2"), s.asks_for("w1:p4")), (None, None));
        // It is the bot's child all the same: its end waits for it.
        assert_eq!(s.bot_of("w1:p2"), Some(by.clone()));
        // Pane ids come back.
        s.pane_closed("w1:p2", "e", Some("s1"));
        s.adopt_bot("w1:p2", by.clone());
        assert_eq!(s.asks_for("w1:p2"), Some(by));
    }

    #[test]
    fn an_event_without_a_run_is_told_from_the_journal_and_the_results() {
        let dir = temp("unlinked");
        let mut s = open(&dir);
        s.adopt_owner("w1:p2", Some("w1:p1"));
        s.keep_result("w1:p2", "e/5", Some("first"), false);
        s.worker_event("w1:p2", "w1:p1", "w1:p2/e/5".into(), 1, Kind::Completed);
        s.worker_event("w1:p2", "w1:p1", "w1:p2/e/7".into(), 2, Kind::Blocked);
        // Its event is gone from the journal already.
        s.keep_result("w1:p2", "e/9", Some("second"), true);
        let ids = ["w1:p2/e/5", "w1:p2/e/7", "w1:p2/e/9", "w1:p2/e/11", "x"].map(String::from);
        let old = s.unlinked(&ids);
        let brief: Vec<_> = old
            .iter()
            .map(|e| (e.id.as_str(), e.turn, e.kind, e.text.as_deref()))
            .collect();
        assert_eq!(
            brief,
            [
                ("w1:p2/e/5", 1, Kind::Completed, Some("first")),
                ("w1:p2/e/7", 2, Kind::Blocked, None),
                ("w1:p2/e/9", 2, Kind::Failed, Some("second")),
            ]
        );
        assert!(old.iter().all(|e| e.owner.as_deref() == Some("w1:p1")));
        // Known to a run: nothing to look for.
        let seen = Seen {
            session: "S",
            pane: "w1:p2",
            owner: None,
        };
        s.note_report(&seen, "w1:p2/e/5", 1, Kind::Completed, Some("first"));
        assert_eq!(s.unlinked(&ids).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn journal_survives_a_restart_and_results_are_kept_per_turn() {
        let dir = temp("restart");
        let mut s = open(&dir);
        s.set_main("w1:p1", true);
        assert_eq!(
            s.adopt_owner("w1:p2", Some("w1:p1")).as_deref(),
            Some("w1:p1")
        );
        assert!(s.worker_event("w1:p2", "w1:p1", "w1:p2/e/5".into(), 1, Kind::Completed));
        assert!(!s.worker_event("w1:p2", "w1:p1", "w1:p2/e/5".into(), 1, Kind::Completed));
        assert_eq!(s.keep_result("w1:p2", "e1/5", Some("first"), false), 1);
        assert_eq!(s.keep_result("w1:p2", "e1/9", Some("second"), true), 2);
        // The same result seen again (replayed after a restart) keeps its turn;
        // a new host run goes on counting.
        assert_eq!(s.keep_result("w1:p2", "e1/5", Some("first"), false), 1);
        assert_eq!(s.next_turn("w1:p2"), 3);
        assert_eq!(s.next_turn("w1:p9"), 1);
        assert!(s.disk.flush().is_empty());

        // The server restarts: everything is read back from disk.
        let mut s = open(&dir);
        assert!(s.is_main("w1:p1"));
        // The host comes back without saying who started it.
        assert_eq!(s.adopt_owner("w1:p2", None).as_deref(), Some("w1:p1"));
        assert_eq!(s.stage_of("w1:p2/e/5"), Some(Stage::Recorded));
        assert_eq!(
            s.result_of("w1:p2", 1).unwrap().text.as_deref(),
            Some("first")
        );
        assert!(s.result_of("w1:p2", 2).unwrap().failed);
        assert!(s.result_of("w1:p2", 3).is_none());

        // Delivered, acknowledged, processed: each step is on disk.
        let line = s.take_signal("w1:p1", false).unwrap().1;
        assert!(line.contains("w1:p2 turn 1 completed (event w1:p2/e/5)"));
        assert!(s.take_signal("w1:p1", false).is_none());
        // A crash after the send, before the ACK: recorded again, so the
        // restarted server sends it again.
        let mut s = open(&dir);
        assert_eq!(s.stage_of("w1:p2/e/5"), Some(Stage::Recorded));
        assert!(
            s.due_again("w1:p1").is_empty(),
            "not before a minute went by"
        );
        s.owner_echo("w1:p1", &rules::signal_ids(&line));
        let mut s = open(&dir);
        assert_eq!(s.stage_of("w1:p2/e/5"), Some(Stage::Acked));
        assert!(s.take_signal("w1:p1", false).is_none());
        // A crash after the ACK, before the owner's turn ended: the owner
        // is nudged once to go on, and nothing is sent again.
        assert_eq!(s.owners_to_resume(), ["w1:p1"]);
        s.resumed("w1:p1");
        assert!(s.owners_to_resume().is_empty());
        s.owner_turn_ended("w1:p1");
        let s = open(&dir);
        assert_eq!(s.stage_of("w1:p2/e/5"), Some(Stage::Processed));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_signal_names_the_worker_by_its_key_or_task() {
        let dir = temp("label");
        let mut s = open(&dir);
        std::fs::create_dir_all(dir.join("work")).unwrap();
        std::fs::write(
            dir.join("work").join(crate::work::task_file_name("w1:p2")),
            json!({"task": "Fix the login page\nmore", "key": "login"}).to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("work").join(crate::work::task_file_name("w1:p3")),
            json!({"task": "Write the tests", "key": null}).to_string(),
        )
        .unwrap();
        s.worker_event("w1:p2", "m", "w1:p2/e/1".into(), 2, Kind::Blocked);
        s.worker_event("w1:p3", "m", "w1:p3/e/1".into(), 1, Kind::Failed);
        let line = s.take_signal("m", false).unwrap().1;
        assert!(line.contains("w1:p2 [login] turn 2 waits for the user"));
        assert!(line.contains("w1:p3 [Write the tests] turn 1 failed"));
        assert_eq!(line.lines().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_closed_worker_tells_its_owner_unless_the_owner_closed_it() {
        let dir = temp("closed");
        let mut s = open(&dir);
        s.adopt_owner("a", Some("m"));
        s.adopt_owner("b", Some("m"));
        s.keep_result("a", "e/1", Some("x"), false);
        s.seen("m", &["b".to_string()], true);
        s.pane_closed("a", "e1", None);
        s.pane_closed("b", "e1", None);
        let line = s.take_signal("m", false).unwrap().1;
        assert!(line.contains("a was closed") && !line.contains("b was"));
        // Its results stay for the owner to read.
        assert_eq!(s.result_of("a", 1).unwrap().text.as_deref(), Some("x"));
        // A new worker in the same pane does not inherit them.
        s.adopt_owner("a", Some("m"));
        assert!(s.result_of("a", 1).is_none());
        // The owner goes: nothing is left to tell it.
        s.pane_closed("m", "e1", None);
        assert!(s.take_signal("m", false).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_worker_owes_one_result_per_task_of_its_owner() {
        let dir = temp("owes");
        let mut s = open(&dir);
        assert!(!s.owes("w"), "nobody started it");
        s.adopt_owner("w", Some("m"));
        assert!(s.owes("w"));
        s.keep_result("w", "e/1", Some("done"), false);
        s.worker_event("w", "m", "w/e/1".into(), 1, Kind::Completed);
        assert!(s.has_unread("m") && s.ended_well("w"));
        s.settle("w");
        // Kept over a restart, also when the host says again who started it.
        let mut s = open(&dir);
        s.adopt_owner("w", Some("m"));
        assert!(!s.owes("w"));
        s.asked("w");
        assert!(s.owes("w"));
        s.keep_result("w", "e/2", None, true);
        assert!(!s.ended_well("w"));
        s.seen("m", &["w".to_string()], false);
        assert!(!s.has_unread("m"));
        // The user closes a worker whose result is known: no news.
        s.settle("w");
        s.pane_closed("w", "e", None);
        assert!(s.take_signal("m", false).is_none());
        // The next one in that pane starts afresh.
        s.adopt_owner("w", Some("m"));
        assert!(s.owes("w"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_slot_is_held_until_its_worker_works() {
        let dir = temp("slots");
        let mut s = open(&dir);
        let calm = || None;
        s.set_limits(&json!({ "workers": 1 })).unwrap();
        for worker in ["a", "b"] {
            s.adopt_owner(worker, Some("m"));
        }
        // Two messages to idle workers, before a turn begins.
        assert_eq!(s.slot_for("a", 0, calm), Ok(true));
        assert_eq!(s.slot_for("b", 0, calm).unwrap_err().0, "worker_limit");
        assert_eq!(s.slot_for("a", 0, calm), Ok(false), "it has its slot");
        // It works, and is counted; then it is idle again.
        s.slot_over("a");
        assert!(s.slot_for("b", 1, calm).is_err());
        assert_eq!(s.slot_for("b", 0, calm), Ok(true));
        // Closed before it worked.
        s.pane_closed("b", "1", None);
        // A run that is open again has no slot, and takes none from a start.
        assert!(s.admit(Some("m"), 0, calm).is_ok());
        s.own("old", "m");
        s.slot_over("old");
        assert!(s.slot_free(0, calm).is_err());
        s.adopt_owner("new", Some("m"));
        // Its host links again: that is no other start.
        s.slot_over("new");
        assert!(s.admit(Some("m"), 0, calm).is_ok());
        s.adopt_owner("new", Some("m"));
        s.slot_over("new");
        assert!(s.slot_free(0, calm).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn admission_holds_depth_and_the_number_of_workers() {
        let dir = temp("admit");
        let mut s = open(&dir);
        let calm = || None;
        let hot = || Some("the node is overloaded".to_string());
        // Nobody set a number: none stands in the way, only the node does,
        // and not to the first few.
        assert_eq!(s.limits().workers, None);
        assert!(s.admit(None, 500, calm).is_ok());
        assert!(s.admit(None, 7, hot).is_ok() && s.slot_free(7, hot).is_ok());
        let (code, text) = s.admit(None, 8, hot).unwrap_err();
        assert!(code == "worker_limit" && text.contains("overloaded") && text.contains("--any"));
        assert!(s.slot_free(8, hot).is_err());
        s.set_limits(&json!({"depth": 2, "workers": 3})).unwrap();
        assert_eq!(
            s.limits(),
            Limits {
                cycles: 10,
                depth: 2,
                workers: Some(3)
            }
        );
        s.adopt_owner("a", Some("root"));
        s.adopt_owner("b", Some("a"));
        assert_eq!((s.info("root").depth, s.info("b").depth), (0, 2));
        // A worker at the depth limit may not start one; nothing is held.
        let (code, text) = s.admit(Some("b"), 0, calm).unwrap_err();
        assert_eq!(code, "depth_limit");
        assert!(text.contains("at most 2 deep") && text.contains("Nothing was opened"));
        // A MAIN is not a new root: its depth counts all the same.
        s.set_main("b", true);
        assert_eq!(s.admit(Some("b"), 0, calm).unwrap_err().0, "depth_limit");
        // Slots: two work, one start is under way: the third is the last.
        assert!(s.admit(Some("root"), 2, calm).is_ok());
        let (code, text) = s.admit(Some("root"), 2, calm).unwrap_err();
        assert_eq!(code, "worker_limit");
        assert!(text.contains("limit is 3"));
        // The user's own number holds as it is, whatever the load.
        assert!(s.admit(Some("root"), 1, hot).is_ok());
        s.release(Some("root"));
        assert_eq!(s.slot_free(2, calm).unwrap_err().0, "worker_limit");
        // Its session connected and is idle: the slot is held until it works.
        s.adopt_owner("new", Some("root"));
        assert_eq!(
            s.admit(Some("root"), 2, calm).unwrap_err().0,
            "worker_limit"
        );
        s.slot_over("new");
        assert!(s.slot_free(2, calm).is_ok());
        // An admitted start that opened nothing gives its slot back.
        assert!(s.admit(Some("root"), 2, calm).is_ok());
        s.release(Some("root"));
        assert!(s.admit(Some("root"), 2, calm).is_ok());
        // The user's own shell (no parent) is held by the worker limit only.
        assert_eq!(s.admit(None, 3, calm).unwrap_err().0, "worker_limit");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cycle_limit_is_the_servers_and_survives_a_restart() {
        let dir = temp("cycles");
        let mut s = open(&dir);
        s.set_limits(&json!({"cycles": 2})).unwrap();
        assert_eq!(s.cycle("m", "a"), Ok(1));
        assert_eq!(s.cycle("m", "a"), Ok(2));
        assert_eq!(
            s.cycle("m", "a"),
            Err(CycleStop {
                first: true,
                limit: 2
            })
        );
        let mut s = open(&dir);
        assert_eq!(
            s.cycle("m", "a"),
            Err(CycleStop {
                first: false,
                limit: 2
            })
        );
        assert_eq!(s.info("m").paused_workers, ["a"]);
        assert_eq!(s.cycle("m", "b"), Ok(1));
        s.user_wrote("m");
        let mut s = open(&dir);
        assert_eq!(s.cycle("m", "a"), Ok(1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cleanup_keeps_what_is_not_through() {
        let dir = temp("cleanup");
        let mut s = open(&dir);
        s.adopt_owner("w", Some("m"));
        s.worker_event("w", "m", "w/e/1".into(), 1, Kind::Completed);
        s.keep_result("w", "e/1", Some("r"), false);
        // Closed long ago, but its event never reached the owner.
        let mut r = s.read_results("w");
        r.closed_ms = Some(1);
        s.write_results("w", &r);
        s.cleanup(true);
        assert!(s.result_of("w", 1).is_some());
        assert_eq!(s.stage_of("w/e/1"), Some(Stage::Recorded));
        // Read by the owner: now the old results can go.
        s.seen("m", &["w".to_string()], false);
        s.cleanup(true);
        assert!(s.result_of("w", 1).is_none());
        // The event itself stays for a day after its ACK.
        assert_eq!(s.stage_of("w/e/1"), Some(Stage::Processed));
        // Not forced: once a day only.
        s.cleanup(false);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_stranger_cannot_mark_a_worker_seen() {
        let dir = temp("seen");
        let mut s = open(&dir);
        s.adopt_owner("w", Some("m"));
        s.worker_event("w", "m", "w/e/1".into(), 1, Kind::Completed);
        s.seen("other", &["w".to_string()], true);
        assert_eq!(s.stage_of("w/e/1"), Some(Stage::Recorded));
        s.pane_closed("w", "e", None);
        assert!(s
            .take_signal("m", false)
            .unwrap()
            .1
            .contains("w was closed"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
