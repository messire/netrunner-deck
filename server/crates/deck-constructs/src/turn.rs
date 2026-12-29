//! Whose turn it is: the rules of waiting, the same for bots and for tasks
//! (ADR 0018). Pure; `queue.rs` and `deck_work::task` both go by them.

use serde::{Deserialize, Serialize};

/// So much waiting counts as much as one step of priority: whatever comes in
/// later, every task has its turn.
const STEP_MS: u64 = 30 * 60_000;
/// Waiting without a time of its own is looked at again after this; it
/// doubles, up to an hour. What is found new about it wakes it before.
const LOOK_AGAIN_MS: u64 = 600_000;
const LOOK_AGAIN_MAX_MS: u64 = 3_600_000;
/// The priority of what names none; 9 goes first.
pub const USUAL: u8 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    #[default]
    Queued,
    /// On disk before the session starts: found so without one, it is queued.
    Starting,
    Running,
    /// The user is asked.
    Held,
    /// For something outside.
    Waiting,
    /// Its session was cut. The next one is told, and comes before all others.
    Interrupted,
    Done,
    Failed,
    Cancelled,
}

impl At {
    pub fn word(self) -> &'static str {
        match self {
            At::Queued => "queued",
            At::Starting => "starting",
            At::Running => "running",
            At::Held => "held",
            At::Waiting => "waiting",
            At::Interrupted => "interrupted",
            At::Done => "done",
            At::Failed => "failed",
            At::Cancelled => "cancelled",
        }
    }
    /// It is through.
    pub fn over(self) -> bool {
        matches!(self, At::Done | At::Cancelled)
    }
    pub fn ready(self) -> bool {
        matches!(self, At::Queued | At::Interrupted)
    }
}

/// Its turn comes by this, the highest first.
pub fn weight(priority: Option<u8>, queued_ms: u64, now: u64) -> u64 {
    u64::from(priority.unwrap_or(USUAL)) + now.saturating_sub(queued_ms) / STEP_MS
}

/// When what waited `looks` times in a row without a time is looked at again.
pub fn look_again(looks: u32, now: u64) -> u64 {
    let pause = LOOK_AGAIN_MS << looks.saturating_sub(1).min(8);
    now + pause.min(LOOK_AGAIN_MAX_MS)
}

/// What wants to start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Want {
    /// A bot's id, or `task/<id>`.
    pub who: String,
    /// `<provider>:<uuid>`; `None`: the machine's login.
    pub account: Option<String>,
    /// The folder it writes in: one writer at a time.
    pub writes: Option<String>,
    pub weight: u64,
}

/// Why it does not start now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "full", rename_all = "snake_case")]
pub enum Full {
    /// So many work already.
    Workers { limit: u32 },
    /// The node is overloaded, in `load`'s words.
    Load { why: String },
    /// The account's limit.
    Account { until_ms: Option<u64> },
    /// Another one writes in that folder.
    Folder { who: String },
    /// Another one's turn comes first.
    Turn { who: String },
}

/// The one place on a node that bots and tasks ask before a start, so that
/// they do not each fill it. A place is taken until [`Room::leave`].
pub trait Room: Send + Sync {
    fn enter(&self, want: &Want, now: u64) -> Result<(), Full>;
    /// Its session is there and counts by itself from now on. Also after a
    /// restart of the server, for what went on meanwhile: nothing is refused.
    fn began(&self, want: &Want) {
        let _ = want;
    }
    fn leave(&self, who: &str);
}

/// A room for tests: so many places, and one writer a folder.
#[derive(Debug, Default)]
pub struct FakeRoom {
    pub limit: u32,
    inside: std::sync::Mutex<Vec<Want>>,
}

impl FakeRoom {
    pub fn of(limit: u32) -> FakeRoom {
        FakeRoom {
            limit,
            ..Default::default()
        }
    }
}

impl Room for FakeRoom {
    fn enter(&self, want: &Want, _now: u64) -> Result<(), Full> {
        let mut inside = self.inside.lock().unwrap_or_else(|e| e.into_inner());
        let same = |w: &&Want| w.writes.is_some() && w.writes == want.writes;
        if let Some(other) = inside.iter().find(same) {
            return Err(Full::Folder {
                who: other.who.clone(),
            });
        }
        if inside.len() as u32 >= self.limit {
            return Err(Full::Workers { limit: self.limit });
        }
        inside.push(want.clone());
        Ok(())
    }
    fn began(&self, want: &Want) {
        self.leave(&want.who);
        let mut inside = self.inside.lock().unwrap_or_else(|e| e.into_inner());
        inside.push(want.clone());
    }
    fn leave(&self, who: &str) {
        let mut inside = self.inside.lock().unwrap_or_else(|e| e.into_inner());
        inside.retain(|w| w.who != who);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_makes_up_for_priority() {
        let hour = 3_600_000;
        assert_eq!(weight(None, 0, 0), 5);
        assert!(weight(Some(1), 0, 5 * hour) > weight(Some(9), 5 * hour, 5 * hour));
        assert_eq!(look_again(1, 0), 600_000);
        assert_eq!(look_again(40, 0), hour);
    }

    #[test]
    fn a_folder_has_one_writer() {
        let room = FakeRoom::of(2);
        let want = |who: &str, writes: Option<&str>| Want {
            who: who.into(),
            writes: writes.map(Into::into),
            ..Default::default()
        };
        assert_eq!(room.enter(&want("a", Some("/w")), 0), Ok(()));
        let who = "a".to_string();
        assert_eq!(
            room.enter(&want("b", Some("/w")), 0),
            Err(Full::Folder { who })
        );
        assert_eq!(room.enter(&want("c", None), 0), Ok(()));
        assert_eq!(
            room.enter(&want("d", None), 0),
            Err(Full::Workers { limit: 2 })
        );
        room.leave("a");
        assert_eq!(room.enter(&want("b", Some("/w")), 0), Ok(()));
    }
}
