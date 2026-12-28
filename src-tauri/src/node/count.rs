//! How many answers came since the user was last told of one
//! (docs/adr/0017-node-sync.md, "Notifications"). A record names only the
//! newest; those between are in the transcript, and the server finds them
//! (`deck.agent.replies`).
//!
//! Asked for in the background, for what is news only, by one thread of the
//! node: so never two requests at once. The news does not wait for it.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use serde_json::{json, Value};

use super::told::{Known, News, What};
use super::{lock, Node, State};
use crate::herdr::How;

/// The most sessions that a server takes in one request.
const SESSIONS: usize = 512;
/// How often the search goes on after a reply that had not all of a session.
const ROUNDS: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    /// Not all is read.
    Open,
    Count(u32),
    /// The server cannot tell.
    Unknown,
    /// There was no reply. It is asked again over the next connection.
    Failed,
}

/// The answers of one session after `told` up to `newest`.
#[derive(Debug)]
struct Search {
    told: String,
    newest: String,
    found: Found,
    /// Counted so far, up to this answer.
    before: u32,
    after: String,
    rounds: u32,
}

impl Search {
    fn new(told: &str, newest: &str) -> Search {
        Search {
            told: told.into(),
            newest: newest.into(),
            found: Found::Open,
            before: 0,
            after: told.into(),
            rounds: 0,
        }
    }

    /// What a reply says of this session.
    fn read(&mut self, answers: Option<&Vec<Value>>, more: bool, far: bool) {
        self.found = Found::Unknown;
        let Some(answers) = answers.filter(|_| !far) else {
            return;
        };
        let is_newest = |a: &Value| a["id"] == *self.newest;
        if let Some(at) = answers.iter().position(is_newest) {
            self.found = Found::Count(self.before + at as u32 + 1);
            return;
        }
        self.rounds += 1;
        let last = answers.last().and_then(|a| a["id"].as_str());
        if let Some(last) = last.filter(|_| more && self.rounds < ROUNDS) {
            self.before += answers.len() as u32;
            self.after = last.into();
            self.found = Found::Open;
        }
    }
}

/// By session.
#[derive(Default)]
pub(super) struct Counts(HashMap<String, Search>);

impl Counts {
    /// Of these news, as far as it is known; one alone needs no number.
    pub(super) fn of(&self, news: &News, told: Option<&str>) -> Option<u32> {
        let search = self.0.get(&news.session)?;
        let same = Some(search.told.as_str()) == told && search.newest == news.id;
        match search.found {
            Found::Count(n) if same && n > 1 => Some(n),
            _ => None,
        }
    }

    /// A new connection.
    pub(super) fn try_again(&mut self) {
        self.0.retain(|_, s| s.found != Found::Failed);
    }

    /// The reply to a request for `asked`, `None` when there was none.
    fn read(&mut self, asked: &[(String, String)], reply: Option<&Value>) {
        for (n, (session, after)) in asked.iter().enumerate() {
            let Some(search) = self.0.get_mut(session).filter(|s| s.after == *after) else {
                continue;
            };
            let Some(reply) = reply else {
                search.found = Found::Failed;
                continue;
            };
            let named = |list: &str| {
                let mut ids = reply[list].as_array().into_iter().flatten();
                ids.any(|id| *id == **session)
            };
            // The first one is always read, so every request brings something
            // to its end. (If it was not, it is not asked for again.)
            if n == 0 || !named("unread") {
                let answers = reply["sessions"][session].as_array();
                search.read(answers, named("more"), named("far"));
            }
        }
    }
}

impl State {
    /// The next sessions to ask for, each with the answer to begin after.
    fn next_to_count(&mut self) -> Vec<(String, String)> {
        let mut asked = Vec::new();
        let mut open = HashSet::new();
        // (Without a connection nothing is news; what was found stays right.)
        let Known::Is(told) = &self.told else {
            return asked;
        };
        if !self.mode.news {
            return asked;
        }
        for news in self.news.values().flatten() {
            let Some(id) = told.reply(&news.session) else {
                continue;
            };
            if news.what != What::Reply || !open.insert(news.session.clone()) {
                continue;
            }
            let searches = &mut self.counts.0;
            let search = searches
                .entry(news.session.clone())
                .or_insert_with(|| Search::new(id, &news.id));
            if search.told != id || search.newest != news.id {
                *search = Search::new(id, &news.id);
            }
            if search.found == Found::Open && asked.len() < SESSIONS {
                asked.push((news.session.clone(), search.after.clone()));
            }
        }
        self.counts.0.retain(|session, _| open.contains(session));
        asked
    }
}

impl Node {
    pub(super) fn ring_count(&self) {
        lock(&self.bell).count = true;
        self.rung.notify_all();
    }

    pub(super) fn count_answers(&self) {
        loop {
            {
                let bell = lock(&self.bell);
                let quiet = |b: &mut super::Bell| !b.over && !b.count;
                let waited = self.rung.wait_while(bell, quiet);
                let mut bell = waited.unwrap_or_else(PoisonError::into_inner);
                if bell.over {
                    return;
                }
                bell.count = false;
            }
            loop {
                let asked = lock(&self.state).next_to_count();
                if asked.is_empty() {
                    break;
                }
                let Some(cancel) = self.counting.next() else {
                    return;
                };
                let sessions: Vec<Value> = asked
                    .iter()
                    .map(|(session, after)| json!({ "session": session, "after": after }))
                    .collect();
                let how = How {
                    cancel: Some(&cancel),
                    ..How::default()
                };
                let params = json!({ "sessions": sessions });
                let reply = self.wire.call("deck.agent.replies", params, how);
                if let Err(err) = &reply {
                    tracing::info!(server = %self.server, %err, "the answers since the last one told are not counted");
                }
                {
                    let mut state = lock(&self.state);
                    state.counts.read(&asked, reply.as_ref().ok());
                    state.look_at_news = true;
                }
                self.ring();
            }
        }
    }
}
