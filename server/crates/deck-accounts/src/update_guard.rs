//! Whether a deck-server loses anything when it is updated, asked before the
//! update (#160).
//!
//! What a server does with waiting messages, open questions and running turns
//! when it goes is in its own code, and that of an older one cannot be changed
//! any more. So whoever asks it to update (Deck, `deck-server update`, the
//! installer on Windows) asks this first, by what the running server says:
//!
//! * `ping` says `live_handoff`: its hosts stay, with all they have. Only a
//!   host that is not linked is unknown, and orders for it wait in the server.
//! * Else it stops, and its panes with it. Since ADR 0017 the hosts leave what
//!   they have to the next ones; such a server knows `deck.agent.left`. It
//!   takes no orders meanwhile, so nothing comes in between either.
//! * One that stops and does not know that is never updated from here, also
//!   when it is idle: it downloads for minutes and takes messages until its
//!   end, and nothing keeps them out. A person makes sure that nobody writes.
//! * What cannot be asked is unknown, and that postpones too.
//!
//! Nothing is changed or cleared: a postponed update leaves all as it was.

use serde::Serialize;
use serde_json::{json, Value};

/// How `deck.agent.left` refuses while the server is not being stopped. (Deck
/// gets the message of an error without its code.)
pub const NOT_LEAVING: &str = "this server is not being stopped";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Why {
    /// It stops for the update and hands nothing over.
    Stops,
    /// It would hand over, but the older release does not take that.
    Older,
    /// It did not say, or a host is not linked.
    Unknown,
}

/// Why an update was not begun, and the panes with something unfinished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Postponed {
    pub why: Why,
    /// Turns that run, with the messages that wait for them: an older server
    /// does not say how many.
    pub turns: Vec<String>,
    /// Open questions.
    pub holds: Vec<String>,
    /// Hosts that are not linked.
    pub away: Vec<String>,
    /// What could not be asked.
    pub error: Option<String>,
}

/// Looks before an update. `ask`: one call to the server that runs, with its
/// result or the message of its error.
pub fn look(ask: impl Fn(&str, Value) -> Result<Value, String>) -> Result<(), Postponed> {
    let unknown = |error: String| Postponed {
        why: Why::Unknown,
        turns: Vec::new(),
        holds: Vec::new(),
        away: Vec::new(),
        error: Some(error),
    };
    let agents = ask("deck.agent.list", json!({})).map_err(unknown)?;
    let mut open = unfinished(&agents).map_err(unknown)?;
    let ping = ask("ping", json!({})).map_err(unknown)?;
    let live = ping["capabilities"]["live_handoff"].as_bool();
    let live = live.ok_or_else(|| unknown("ping says no live_handoff".into()))?;
    open.why = if live {
        Why::Unknown
    } else {
        // (There is no such pane: this only asks whether it knows the method.)
        match ask("deck.agent.left", json!({ "pane_id": "-", "epoch": "-" })) {
            Err(e) if e.contains(NOT_LEAVING) => {
                let info = ask("deck.server.info", json!({})).map_err(unknown)?;
                if info["update"]["available"]["older"] == true {
                    Why::Older
                } else {
                    Why::Unknown
                }
            }
            Err(e) if e.contains("unknown method") => Why::Stops,
            Err(e) => return Err(unknown(e)),
            Ok(_) => return Err(unknown("it is being stopped".into())),
        }
    };
    let begins = match open.why {
        Why::Stops => false,
        // What runs goes into files that the older release does not read.
        Why::Older => open.turns.is_empty() && open.holds.is_empty() && open.away.is_empty(),
        Why::Unknown => open.away.is_empty(),
    };
    if begins {
        Ok(())
    } else {
        Err(open)
    }
}

/// What `deck.agent.list` says is unfinished; an error when it cannot be read.
fn unfinished(list: &Value) -> Result<Postponed, String> {
    let agents = list["agents"].as_array().ok_or("no list of its chats")?;
    let mut open = Postponed {
        why: Why::Unknown,
        turns: Vec::new(),
        holds: Vec::new(),
        away: Vec::new(),
        error: None,
    };
    for agent in agents {
        let pane = agent["pane_id"].as_str().ok_or("a chat without a pane")?;
        let asks = agent["open_requests"].as_array();
        let to = if agent["connected"] != true {
            &mut open.away
        } else if asks.is_none_or(|a| !a.is_empty()) {
            &mut open.holds
        } else if agent["status"] != "idle" || agent["helpers"].as_u64().unwrap_or(0) > 0 {
            &mut open.turns
        } else {
            continue;
        };
        to.push(pane.to_string());
    }
    for panes in [&mut open.turns, &mut open.holds, &mut open.away] {
        panes.sort();
    }
    Ok(open)
}

impl Postponed {
    /// For a terminal: why, what is open, and what to do.
    pub fn words(&self) -> String {
        let mut lines = vec!["update postponed, nothing was stopped or changed.".to_string()];
        lines.push(
            match self.why {
                Why::Stops => "The running deck-server is an older one that stops for its update: messages that wait, open questions and running turns would be lost, and so would a message that comes meanwhile.",
                Why::Older => "The older release does not take over messages that wait, open questions and running turns.",
                Why::Unknown => "The running deck-server does not say for every chat what is unfinished.",
            }
            .to_string(),
        );
        for (what, panes) in [
            ("running turns", &self.turns),
            ("open questions", &self.holds),
            ("not linked", &self.away),
        ] {
            if !panes.is_empty() {
                lines.push(format!("  {what}: {}", panes.join(", ")));
            }
        }
        lines.extend(self.error.iter().map(|e| format!("  {e}")));
        lines.push(match self.why {
            Why::Stops => "Let the turns end, answer the questions, let nobody write to its chats. Then on that machine: deck-server stop, deck-server update, deck-server start.",
            Why::Older => "Let the turns end and answer the questions, then try again.",
            Why::Unknown => "Try again in a moment. A chat that stays without a link can be closed.",
        }.to_string());
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(pane: &str, more: Value) -> Value {
        let mut a = json!({ "pane_id": pane, "connected": true, "status": "idle", "open_requests": [], "helpers": 0 });
        a.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        a
    }

    /// A server that lists `agents`; `live`, `left`: its answers to `ping` and to
    /// `deck.agent.left`; `older`: what it is offered.
    fn asked(
        agents: Value,
        live: Value,
        left: Result<Value, String>,
        older: bool,
    ) -> Result<(), Postponed> {
        look(|method, _| match method {
            "deck.agent.list" => Ok(json!({ "agents": agents })),
            "ping" => Ok(json!({ "type": "pong", "capabilities": { "live_handoff": live } })),
            "deck.agent.left" => left.clone(),
            "deck.server.info" => {
                Ok(json!({ "update": { "available": { "version": "1.0.0", "older": older } } }))
            }
            other => panic!("{other} is no question"),
        })
    }

    fn old() -> Result<Value, String> {
        Err("the server refused deck.agent.left: unknown method deck.agent.left".into())
    }

    fn knows() -> Result<Value, String> {
        Err(format!("not_leaving: {NOT_LEAVING}"))
    }

    fn busy() -> Value {
        json!([
            agent("w:run", json!({ "status": "working" })),
            agent("w:idle", json!({})),
            agent(
                "w:hold",
                json!({ "status": "blocked", "open_requests": ["r1"] })
            ),
            agent("w:help", json!({ "helpers": 1 })),
        ])
    }

    #[test]
    fn hosts_that_stay_are_not_waited_for() {
        assert_eq!(asked(busy(), json!(true), old(), false), Ok(()));
        // Orders for a host that is not linked are only in the server.
        let away = json!([agent("w:gone", json!({ "connected": false }))]);
        let no = asked(away, json!(true), old(), false).unwrap_err();
        assert_eq!((no.why, no.away), (Why::Unknown, vec!["w:gone".into()]));
    }

    #[test]
    fn an_old_server_that_stops_is_never_updated() {
        let no = asked(busy(), json!(false), old(), false).unwrap_err();
        assert_eq!(no.why, Why::Stops);
        assert_eq!(no.turns, ["w:help", "w:run"]);
        assert_eq!(no.holds, ["w:hold"]);
        let words = no.words();
        assert!(words.contains("w:hold") && words.contains("deck-server stop"));
        // Idle too: a message may come before it is gone.
        let no = asked(json!([]), json!(false), old(), false).unwrap_err();
        assert_eq!(no.why, Why::Stops);
    }

    #[test]
    fn one_that_hands_over_is_updated_and_goes_back_only_at_rest() {
        assert_eq!(asked(busy(), json!(false), knows(), false), Ok(()));
        let no = asked(busy(), json!(false), knows(), true).unwrap_err();
        assert_eq!(no.why, Why::Older);
        let rest = json!([agent("w:idle", json!({}))]);
        assert_eq!(asked(rest, json!(false), knows(), true), Ok(()));
    }

    #[test]
    fn what_is_not_known_postpones() {
        let error = |r: Result<(), Postponed>| {
            let no = r.unwrap_err();
            assert_eq!(no.why, Why::Unknown);
            no.error.unwrap()
        };
        assert_eq!(error(look(|_, _| Err("no answer".into()))), "no answer");
        error(asked(json!(null), json!(true), old(), false));
        error(asked(json!([{}]), json!(true), old(), false));
        error(asked(json!([]), json!(null), old(), false));
        error(asked(
            json!([]),
            json!(false),
            Err("timed out".into()),
            false,
        ));
        error(asked(json!([]), json!(false), Ok(json!({})), false));
        // A state this build does not know is not "at rest".
        let odd = json!([agent("w:odd", json!({ "status": "dreaming" }))]);
        assert_eq!(
            asked(odd, json!(false), old(), false).unwrap_err().turns,
            ["w:odd"]
        );
        let none = json!([{ "pane_id": "w:none", "connected": true, "status": "idle" }]);
        assert_eq!(
            asked(none, json!(false), old(), false).unwrap_err().holds,
            ["w:none"]
        );
    }
}
