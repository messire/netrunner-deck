//! What System Health asks of the agents (docs/adr/0020-system-health.md,
//! "Processes"): how many work, wait or are stuck, and which processes their
//! hosts are. Each question holds the registry once, for as long as it takes to
//! go through it.

use std::time::{Duration, Instant};

use super::{registry, Agent};

/// A turn in which nothing came for so long, and nothing is known that it
/// waits for, is stuck.
const STALLED: Duration = Duration::from_secs(3 * 60);

/// Agents whose host is linked; of another one nobody knows what it does.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Agents {
    /// A turn runs. The stuck ones are among them.
    pub active: usize,
    /// It asks something, and nobody has answered.
    pub waiting: usize,
    pub stalled: usize,
}

impl Agents {
    fn add(&mut self, agent: &Agent, now: Instant) {
        if agent.epoch.is_empty() || !agent.host_connected {
            return;
        }
        let asked = agent.tracker.open_requests();
        let open = asked.iter().any(|id| !agent.answered.contains(*id));
        if open {
            self.waiting += 1;
        } else if agent.tracker.status() != deck_agent::Status::Idle {
            self.active += 1;
            let silent = agent
                .heard
                .map(|heard| now.saturating_duration_since(heard));
            if agent.tracker.owes_a_word() && silent.is_some_and(|s| s >= STALLED) {
                self.stalled += 1;
            }
        }
    }
}

pub(crate) fn agents() -> Agents {
    let mut all = Agents::default();
    let reg = registry();
    let now = Instant::now();
    reg.values().for_each(|agent| all.add(agent, now));
    all
}

/// Epoch, pane and session of each agent that has a host.
pub(crate) fn hosts() -> Vec<(String, String, Option<String>)> {
    let reg = registry();
    let there = reg.iter().filter(|(_, a)| !a.epoch.is_empty());
    there
        .map(|(pane, a)| (a.epoch.clone(), pane.clone(), a.tracker.session_id.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn count(agent: &Agent, later: Duration) -> (usize, usize, usize) {
        let mut all = Agents::default();
        all.add(agent, Instant::now() + later);
        (all.active, all.waiting, all.stalled)
    }

    #[test]
    fn only_silence_without_a_reason_is_a_stall() {
        let long = STALLED + Duration::from_secs(1);
        let mut agent = Agent::default();
        assert_eq!(count(&agent, long), (0, 0, 0));
        agent.epoch = "1-1".into();
        agent.host_connected = true;
        agent.heard = Some(Instant::now());
        assert_eq!(count(&agent, long), (0, 0, 0), "it is idle");

        let prompt = json!({ "type": "user", "message": { "content": "do it" } });
        agent.tracker.observe(&prompt);
        assert_eq!(count(&agent, STALLED / 2), (1, 0, 0));
        assert_eq!(count(&agent, long), (1, 0, 1));
        // A long tool is none, and neither is a HOLD.
        let calls = json!({ "type": "assistant", "message": { "content": [
            { "type": "tool_use", "id": "t", "name": "Bash" } ] } });
        agent.tracker.observe(&calls);
        assert_eq!(count(&agent, long), (1, 0, 0));
        let asks = json!({ "type": "control_request", "request_id": "r",
            "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": {} } });
        agent.tracker.observe(&asks);
        assert_eq!(count(&agent, long), (0, 1, 0));
        // It was answered, and the host has yet to say so.
        agent.answered.insert("r".into());
        assert_eq!(count(&agent, long), (1, 0, 0));
        // Without its host nobody knows.
        agent.host_connected = false;
        assert_eq!(count(&agent, long), (0, 0, 0));
    }
}
