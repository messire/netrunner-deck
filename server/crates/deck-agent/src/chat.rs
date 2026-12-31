//! The stream of the chat on screen (`deck.agent.chat`,
//! docs/adr/0017-node-sync.md): the host's events without what the chat does
//! not draw, a snapshot of the turn so far, and the bounded queue of one
//! watcher.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Map, Value};

use crate::tally::Tally;
use crate::{msg_type, subtype, Entry};

/// What may wait for a watcher; more, and it gets a new snapshot instead.
pub const QUEUE_BYTES: usize = 256 * 1024;
/// Finished messages in a snapshot are a courtesy (the transcript has them):
/// the oldest go beyond this.
const SNAPSHOT_BYTES: usize = 192 * 1024;
/// The task of a sub-agent, as far as the chat shows it.
const PROMPT_CHARS: usize = 8000;

fn pick(from: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| {
            Some((
                k.to_string(),
                from.get(*k).filter(|v| !v.is_null())?.clone(),
            ))
        })
        .collect()
}

fn kind(v: &Value) -> &str {
    v.get("type").and_then(Value::as_str).unwrap_or("")
}

/// A message's blocks: words as they are, of the others only that they are
/// there (their content is in the transcript).
fn blocks(content: &Value) -> Value {
    let Value::Array(blocks) = content else {
        return content.clone();
    };
    blocks
        .iter()
        .map(|b| match kind(b) {
            "text" => json!({ "type": "text", "text": b["text"] }),
            "tool_use" | "tool_result" => {
                let keys = ["type", "id", "name", "tool_use_id", "is_error"];
                Value::Object(pick(b, &keys))
            }
            other => json!({ "type": other }),
        })
        .collect()
}

/// What the chat draws of an event; `None`: nothing (or the node stream's
/// record says it).
pub fn strip(msg: &Value) -> Option<Value> {
    let mut out = pick(msg, &["type", "subtype", "uuid", "parent_tool_use_id"]);
    match (msg_type(msg), subtype(msg)) {
        ("system", kind) if kind.starts_with("task_") => {
            out.extend(pick(
                msg,
                &[
                    "task_id",
                    "tool_use_id",
                    "description",
                    "usage",
                    "subagent_type",
                    "workflow_name",
                    "task_type",
                    "is_backgrounded",
                    "spawn_depth",
                    "last_tool_name",
                    "summary",
                    "status",
                    "duration_ms",
                    "patch",
                ],
            ));
            if let Some(prompt) = msg.get("prompt").and_then(Value::as_str) {
                let short: String = prompt.chars().take(PROMPT_CHARS).collect();
                out.insert("prompt".into(), json!(short));
            }
        }
        ("stream_event", _) => {
            let event = msg.get("event")?;
            let event = match kind(event) {
                k @ ("message_start" | "message_stop") => json!({ "type": k }),
                k @ "content_block_start" => {
                    json!({ "type": k, "content_block": { "type": event["content_block"]["type"] } })
                }
                k @ "content_block_delta" if kind(&event["delta"]) == "text_delta" => {
                    json!({ "type": k, "delta": { "type": "text_delta", "text": event["delta"]["text"] } })
                }
                _ => return None,
            };
            out.insert("event".into(), event);
        }
        ("assistant" | "user", _) => {
            let message = msg.get("message")?;
            out.extend(pick(msg, &["error", "isReplay"]));
            let mut said = pick(message, &["id", "role"]);
            said.insert("content".into(), blocks(&message["content"]));
            out.insert("message".into(), Value::Object(said));
        }
        ("rate_limit_event", _) => out.extend(pick(msg, &["rate_limit_info"])),
        ("result", _) => {
            out.extend(pick(msg, &["is_error", "duration_ms", "deck_reply"]));
            if let Some(why) = crate::turn_error(msg) {
                out.insert("result".into(), json!(why));
            }
            let windows: Map<String, Value> = msg
                .get("modelUsage")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(model, usage)| (model.clone(), pick(usage, &["contextWindow"]).into()))
                .collect();
            if !windows.is_empty() {
                out.insert("modelUsage".into(), windows.into());
            }
        }
        ("deck_host", _) => out.extend(pick(msg, &["state", "detail", "session_id"])),
        _ => return None,
    }
    Some(Value::Object(out))
}

fn text_delta(msg: &Value) -> Option<&str> {
    msg.pointer("/event/delta/text").and_then(Value::as_str)
}

/// The turn so far, from what the host keeps: the words being written in one
/// piece, and nothing of a message that a later one replaced on screen.
pub fn snapshot(entries: &[Entry]) -> Vec<Value> {
    let mut events: VecDeque<(u64, Value)> = VecDeque::new();
    for entry in entries {
        let Ok(msg) = serde_json::from_str::<Value>(&entry.msg) else {
            continue;
        };
        let Some(msg) = strip(&msg) else {
            continue;
        };
        if msg.pointer("/event/type").and_then(Value::as_str) == Some("message_start") {
            events.retain(|(_, m)| msg_type(m) != "stream_event");
        }
        if let (Some(more), Some((seq, last))) = (text_delta(&msg), events.back_mut()) {
            if let Some(Value::String(text)) = last.pointer_mut("/event/delta/text") {
                *seq = entry.seq;
                text.push_str(more);
                continue;
            }
        }
        events.push_back((entry.seq, msg));
    }
    let ended = events
        .iter()
        .rposition(|(_, m)| msg_type(m) == "result")
        .unwrap_or(0);
    let mut lines: Vec<(Weight, usize, Value)> = events
        .into_iter()
        .enumerate()
        .map(|(i, (seq, msg))| {
            let weight = match msg_type(&msg) {
                "user" if i >= ended && is_echo(&msg) => Weight::Echo,
                "assistant" | "user" => Weight::Finished,
                _ => Weight::Other,
            };
            let event = json!({ "seq": seq, "msg": msg });
            (weight, event.to_string().len(), event)
        })
        .collect();
    let mut bytes: usize = lines.iter().map(|(_, n, _)| n).sum();
    lines.retain(|(weight, n, _)| {
        let drop = *weight == Weight::Finished && bytes > SNAPSHOT_BYTES;
        if drop {
            bytes -= n;
        }
        !drop
    });
    lines.into_iter().map(|(_, _, event)| event).collect()
}

/// What a snapshot may do without.
#[derive(PartialEq)]
enum Weight {
    /// The transcript has it.
    Finished,
    /// What the user wrote since the last turn ended: the client waits for it
    /// to know that it arrived.
    Echo,
    Other,
}

/// The user's own words, not what a tool gave back.
fn is_echo(msg: &Value) -> bool {
    let blocks = msg.pointer("/message/content").and_then(Value::as_array);
    msg.get("parent_tool_use_id").is_none()
        && !blocks.is_some_and(|b| b.iter().any(|b| kind(b) == "tool_result"))
}

/// The line of one live event.
pub fn event_line(seq: u64, msg: &Value) -> Option<Arc<str>> {
    let data = json!({ "seq": seq, "msg": strip(msg)? });
    Some(
        json!({ "event": "deck.chat.event", "data": data })
            .to_string()
            .into(),
    )
}

/// What waits for one watcher of a chat.
#[derive(Debug, Default)]
pub struct Queue {
    /// With the time each came.
    lines: VecDeque<(Instant, Arc<str>)>,
    bytes: usize,
    /// What became of its lines, for whoever adds them up.
    pub tally: Tally,
    /// It needs a snapshot: it has none yet, fell behind, or another host
    /// took the pane.
    pub stale: bool,
}

impl Queue {
    pub fn push(&mut self, line: Arc<str>) {
        self.tally.came += 1;
        if self.stale {
            self.tally.merged += 1;
            return;
        }
        self.bytes += line.len();
        self.lines.push_back((Instant::now(), line));
        if self.bytes > QUEUE_BYTES {
            self.tally.lost += self.lines.len() as u64;
            self.lines.clear();
            self.renew();
        }
    }

    /// Drops what waits: a snapshot says it all.
    pub fn renew(&mut self) {
        self.tally.merged += self.lines.len() as u64;
        self.lines.clear();
        self.bytes = 0;
        self.stale = true;
    }

    /// The next line, and since when it waited.
    pub fn pop(&mut self) -> Option<(Instant, Arc<str>)> {
        let (since, line) = self.lines.pop_front()?;
        self.bytes -= line.len();
        self.tally.went += 1;
        Some((since, line))
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Backlog;

    fn event(event: Value) -> Value {
        json!({ "type": "stream_event", "session_id": "s", "event": event })
    }

    fn words(text: &str) -> Value {
        event(
            json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } }),
        )
    }

    #[test]
    fn no_inputs_pictures_or_thoughts() {
        let secret = "not drawn";
        let msgs = [
            event(
                json!({ "type": "content_block_delta", "delta": { "type": "thinking_delta", "thinking": secret } }),
            ),
            event(
                json!({ "type": "content_block_delta", "delta": { "type": "input_json_delta", "partial_json": secret } }),
            ),
            json!({ "type": "assistant", "message": { "id": "m", "content": [
                { "type": "thinking", "thinking": secret },
                { "type": "tool_use", "id": "t", "name": "Bash", "input": { "command": secret } } ] } }),
            json!({ "type": "user", "message": { "content": [
                { "type": "image", "source": { "data": secret } },
                { "type": "tool_result", "tool_use_id": "t", "content": secret } ] } }),
            json!({ "type": "system", "subtype": "commands_changed", "commands": [{ "name": secret }] }),
            json!({ "type": "result", "subtype": "success", "result": secret }),
        ];
        let kept: Vec<Value> = msgs.iter().filter_map(strip).collect();
        assert!(!json!(kept).to_string().contains(secret), "{kept:?}");
        assert_eq!(kept.len(), 3);
        assert_eq!(kept[0]["message"]["id"], "m");
        assert_eq!(kept[0]["message"]["content"][1]["name"], "Bash");
    }

    #[test]
    fn a_snapshot_has_the_words_being_written_in_one_piece() {
        let mut b = Backlog::default();
        let start = event(json!({ "type": "message_start", "message": {} }));
        let said = json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "text", "text": "first" }] } });
        for (i, msg) in [start.clone(), words("fir"), words("st"), said, start]
            .iter()
            .enumerate()
        {
            b.push(i as u64, msg);
        }
        for i in 0..500 {
            b.push(10 + i, &words("ab"));
        }
        let events = snapshot(&b.since(None));
        let kinds: Vec<&str> = events.iter().map(|e| msg_type(&e["msg"])).collect();
        assert_eq!(kinds, ["assistant", "stream_event", "stream_event"]);
        assert_eq!(events[2]["seq"], 509);
        assert_eq!(text_delta(&events[2]["msg"]).unwrap().len(), 1000);
    }

    #[test]
    fn a_long_turn_keeps_what_the_user_wrote_in_it() {
        let user =
            |id: &str| json!({ "type": "user", "uuid": id, "message": { "content": "go on" } });
        let long = |id: &str| {
            json!({ "type": "assistant", "message": { "id": id, "content": [
                { "type": "text", "text": "x".repeat(SNAPSHOT_BYTES / 4) } ] } })
        };
        let mut b = Backlog::default();
        let mut events = vec![user("first")];
        events.extend((0..6).map(|i| long(&format!("m{i}"))));
        events.insert(3, user("second"));
        for (i, msg) in events.iter().enumerate() {
            b.push(i as u64 + 1, msg);
        }
        let kept = snapshot(&b.since(None));
        let echoes: Vec<&Value> = kept.iter().map(|e| &e["msg"]["uuid"]).collect();
        assert!(echoes.contains(&&json!("first")) && echoes.contains(&&json!("second")));
        assert_eq!(kept.last().unwrap()["msg"]["message"]["id"], "m5");
        assert!(kept.len() < events.len());
        assert!(json!(kept).to_string().len() < SNAPSHOT_BYTES + 1000);
    }

    #[test]
    fn a_helpers_task_is_as_long_as_the_chat_shows() {
        let msg =
            json!({ "type": "system", "subtype": "task_started", "prompt": "é".repeat(9000) });
        let prompt = strip(&msg).unwrap()["prompt"]
            .as_str()
            .unwrap()
            .chars()
            .count();
        assert_eq!(prompt, 8000);
    }

    #[test]
    fn a_watcher_that_falls_behind_gets_a_new_snapshot_and_no_queue() {
        let mut q = Queue::default();
        let line: Arc<str> = "x".repeat(100_000).into();
        q.push(line.clone());
        q.push(line.clone());
        assert!(!q.stale);
        q.push(line.clone());
        assert!(q.stale);
        q.push(line);
        assert_eq!((q.bytes(), q.pop()), (0, None));
        // Three were too many; the one after them is in the snapshot.
        let (came, went, merged, lost) = (4, 0, 1, 3);
        assert_eq!(
            q.tally,
            Tally {
                came,
                went,
                merged,
                lost
            }
        );
    }

    #[test]
    fn a_line_knows_since_when_it_waits() {
        let mut q = Queue::default();
        let before = Instant::now();
        q.push("one".into());
        let between = Instant::now();
        q.push("two".into());
        assert_eq!(q.len(), 2);
        let (since, line) = q.pop().unwrap();
        assert!(&*line == "one" && since >= before && since <= between);
        q.renew();
        assert!(q.is_empty());
        assert_eq!((q.tally.went, q.tally.merged, q.tally.lost), (1, 1, 0));
    }
}
