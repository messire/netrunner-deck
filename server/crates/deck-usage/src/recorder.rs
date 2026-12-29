//! A run of `claude -p` that keeps no transcript: what it spent, from the
//! lines of its stream. (An assistant line has only a placeholder for the
//! output; `message_delta` of the partial messages has the figure. Calls of
//! subagents are not in the stream at all: they are in the run's rest.)

use std::collections::HashMap;

use serde_json::Value;

use crate::facts::{Line, Proc, Total};
use crate::figures::{model_name, usages_of, Usages};
use crate::record::{plan_of, Kind, Record, Who, CLAUDE, TIME_ON_REST};

#[derive(Debug)]
pub struct Recorder {
    key: String,
    prov: Option<String>,
    who: Who,
    at: u64,
    calls: Vec<Record>,
    /// The message that is being written, by the tool call it belongs to.
    now: HashMap<String, usize>,
    totals: Vec<Total>,
    sub: bool,
}

/// It is only a piece of a message: nothing but [`Recorder`] reads it, and it
/// is no sign of life.
pub fn is_partial(v: &Value) -> bool {
    v["type"] == "stream_event"
}

impl Recorder {
    /// `key`: a name of its own for this run.
    pub fn new(key: &str, who: Who, at: u64) -> Recorder {
        Recorder {
            key: format!("run/{key}"),
            prov: None,
            who,
            at,
            calls: Vec::new(),
            now: HashMap::new(),
            totals: Vec::new(),
            sub: false,
        }
    }

    /// Another provider's run; its host tells it in the same lines.
    pub fn of(mut self, provider: &str) -> Recorder {
        self.prov = Some(provider.to_string());
        self
    }

    pub fn hear(&mut self, v: &Value, at: u64) {
        let under = v["parent_tool_use_id"].as_str().unwrap_or("").to_string();
        match v["type"].as_str() {
            Some("stream_event") => {
                let e = &v["event"];
                match e["type"].as_str() {
                    Some("message_start") => {
                        if let Some(i) = self.call(&e["message"], &under, at) {
                            self.now.insert(under, i);
                        }
                    }
                    Some("message_delta") => {
                        if let Some(r) = self.now.get(&under).map(|i| &mut self.calls[*i]) {
                            r.out = r.out.max(e["usage"]["output_tokens"].as_u64());
                            r.end = at;
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                let blocks = v["message"]["content"].as_array();
                self.sub |= blocks.into_iter().flatten().any(|b| {
                    b["type"] == "tool_use" && (b["name"] == "Agent" || b["name"] == "Task")
                });
                if let Some(i) = self.call(&v["message"], &under, at) {
                    self.calls[i].end = at;
                }
            }
            Some("result") => {
                if let Some(usage) = usages_of(&v["modelUsage"]) {
                    self.totals.push(Total {
                        key: self.key.clone(),
                        seq: self.totals.len() as u64,
                        at,
                        usage,
                        ms: v["duration_api_ms"].as_u64(),
                        sub: false,
                    });
                }
            }
            _ => {}
        }
    }

    fn call(&mut self, message: &Value, under: &str, at: u64) -> Option<usize> {
        let id = message["id"].as_str()?;
        let model = message["model"].as_str().filter(|m| *m != "<synthetic>")?;
        let i = match self.calls.iter().position(|r| r.id == id) {
            Some(i) => i,
            None => {
                let mut r = Record::new(Kind::Call, id.to_string(), at);
                r.prov = self.prov.as_deref().unwrap_or(CLAUDE).into();
                r.model = model_name(model);
                r.plan = plan_of(&r.prov);
                r.run = Some(self.key.clone());
                r.who = self.who.clone();
                r.agent = (!under.is_empty()).then(|| "subagent".to_string());
                self.calls.push(r);
                self.calls.len() - 1
            }
        };
        let n = |name: &str| message["usage"][name].as_u64();
        let r = &mut self.calls[i];
        r.input = r.input.max(n("input_tokens"));
        r.cr = r.cr.max(n("cache_read_input_tokens"));
        r.cw = r.cw.max(n("cache_creation_input_tokens"));
        r.cw1h = r
            .cw1h
            .max(message["usage"]["cache_creation"]["ephemeral_1h_input_tokens"].as_u64());
        Some(i)
    }

    /// What is to be noted, once the run is over or was cut.
    pub fn over(mut self) -> Vec<Line> {
        if self.calls.is_empty() && self.totals.is_empty() {
            return Vec::new();
        }
        // The time of one call is the run's; of several only the sum is known.
        if let Some(ms) = self.totals.last().and_then(|t| t.ms) {
            if let ([call], false) = (&mut self.calls[..], self.sub) {
                call.ms = Some(ms);
                self.totals.iter_mut().for_each(|t| t.ms = None);
            } else {
                for r in &mut self.calls {
                    r.inc.push(TIME_ON_REST.into());
                }
            }
        }
        if let Some(t) = self.totals.last_mut() {
            t.sub = self.sub;
        }
        let proc = Proc {
            key: self.key,
            prov: self.prov,
            sess: None,
            at: self.at,
            who: self.who,
            base: Some(Usages::new()),
            settled: true,
        };
        let calls = self.calls.into_iter().map(|r| Line::Call(Box::new(r)));
        std::iter::once(Line::Proc(proc))
            .chain(calls)
            .chain(self.totals.into_iter().map(Line::Total))
            .collect()
    }
}
