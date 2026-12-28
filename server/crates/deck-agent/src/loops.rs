//! Chats that wake themselves (`/loop`, CronCreate): bots that are a chat.
//! They need what only a chat has (claude.ai connectors, tools), so they are
//! no constructs, and Deck shows them beside those (ADR 0013).
//!
//! What repeats is read from the chat's transcript: Claude Code restores the
//! jobs itself on `--resume` and tells nobody, while the transcript holds
//! every CronCreate and CronDelete with its result, and marks each turn a job
//! began (`turnOrigin: "scheduled"`). Seen in Claude Code 2.1.329.

use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};

use serde_json::{json, Value};

/// Claude Code ends a repeated job this long after it was made.
pub const JOB_LIVES_MS: u64 = 7 * 24 * 3600 * 1000;

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub cron: String,
    pub prompt: String,
    pub created_ms: u64,
}

/// One chat's repeated jobs, as its transcript goes by.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Loops {
    jobs: BTreeMap<String, Job>,
    /// CronCreate / CronDelete calls without their result yet.
    asked: BTreeMap<String, Option<Job>>,
    /// When a job last began a turn.
    last_ms: Option<u64>,
    /// How much of the file was read: whole lines only.
    read: u64,
}

impl Loops {
    /// Reads what the file got since the last time.
    pub fn follow<F: Read + Seek>(&mut self, file: &mut F, len: u64) -> io::Result<()> {
        if len < self.read {
            *self = Loops::default(); // Another file under this name.
        }
        if len == self.read {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.read))?;
        let mut lines = BufReader::with_capacity(256 * 1024, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = lines.read_until(b'\n', &mut line)?;
            if n == 0 || line.last() != Some(&b'\n') {
                return Ok(()); // A line still being written: next time.
            }
            self.read += n as u64;
            self.line(&line);
        }
    }

    fn line(&mut self, line: &[u8]) {
        // Copies of whole requests repeat the calls, and are long.
        if line.starts_with(b"{\"type\":\"api-request") {
            return;
        }
        let Ok(text) = std::str::from_utf8(line) else {
            return;
        };
        let answers = |id: &String| text.contains(id.as_str());
        if !text.contains("\"CronCreate\"")
            && !text.contains("\"CronDelete\"")
            && !text.contains("\"turnOrigin\":\"scheduled\"")
            && !self.asked.keys().any(answers)
        {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(text) {
            self.observe(&v);
        }
    }

    fn observe(&mut self, v: &Value) {
        if v["isSidechain"].as_bool() == Some(true) {
            return;
        }
        let at = v["timestamp"].as_str().and_then(unix_ms).unwrap_or(0);
        let blocks = v.pointer("/message/content").and_then(Value::as_array);
        match v["type"].as_str() {
            Some("assistant") => {
                for b in blocks.into_iter().flatten() {
                    let (Some(id), input) = (b["id"].as_str(), &b["input"]) else {
                        continue;
                    };
                    match b["name"].as_str() {
                        // (A job that runs once is a reminder, no bot.)
                        Some("CronCreate") if input["recurring"].as_bool() != Some(false) => {
                            let word = |k: &str| input[k].as_str().unwrap_or("").to_string();
                            let job = Job {
                                cron: word("cron"),
                                prompt: word("prompt"),
                                created_ms: at,
                            };
                            self.asked.insert(id.into(), Some(job));
                        }
                        Some("CronDelete") => {
                            self.asked.insert(id.into(), None);
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                if v["turnOrigin"].as_str() == Some("scheduled")
                    && v["isCompactSummary"].as_bool() != Some(true)
                {
                    self.last_ms = Some(at);
                }
                for b in blocks.into_iter().flatten() {
                    let Some(asked) = b["tool_use_id"].as_str().and_then(|i| self.asked.remove(i))
                    else {
                        continue;
                    };
                    // A refused call has a text here, no id.
                    let Some(id) = v.pointer("/toolUseResult/id").and_then(Value::as_str) else {
                        continue;
                    };
                    match asked {
                        Some(job) => {
                            self.jobs.insert(id.into(), job);
                        }
                        None => {
                            self.jobs.remove(id);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// What still repeats; `None` when nothing does.
    pub fn to_json(&self, now_ms: u64) -> Option<Value> {
        let jobs: Vec<Value> = self
            .jobs
            .iter()
            .filter(|(_, j)| now_ms < j.created_ms + JOB_LIVES_MS)
            .map(|(id, j)| {
                json!({
                    "id": id,
                    "cron": j.cron,
                    "prompt": j.prompt.chars().take(300).collect::<String>(),
                    "created_ms": j.created_ms,
                    "ends_ms": j.created_ms + JOB_LIVES_MS,
                })
            })
            .collect();
        (!jobs.is_empty()).then(|| json!({ "jobs": jobs, "last_ms": self.last_ms }))
    }
}

/// `2026-12-24T10:42:54.123Z` in unix ms.
pub(crate) fn unix_ms(s: &str) -> Option<u64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    if !s.ends_with('Z') {
        return None;
    }
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    // Days since 1970 (the civil calendar, years from March).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * 86_400 + n(11, 13)? * 3600 + n(14, 16)? * 60 + n(17, 19)?;
    let ms = s
        .get(20..23)
        .and_then(|f| f.parse::<i64>().ok())
        .unwrap_or(0);
    u64::try_from(secs * 1000 + ms).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn call(id: &str, name: &str, input: Value) -> String {
        json!({"parentUuid":null,"type":"assistant","timestamp":"2026-12-24T10:42:54.000Z",
            "message":{"content":[{"type":"tool_use","id":id,"name":name,"input":input}]}})
        .to_string()
            + "\n"
    }
    fn result(id: &str, result: Value) -> String {
        json!({"parentUuid":null,"type":"user","timestamp":"2026-12-24T10:42:55.000Z",
            "message":{"content":[{"type":"tool_result","tool_use_id":id,"content":"x"}]},"toolUseResult":result})
        .to_string()
            + "\n"
    }
    fn every(cron: &str) -> Value {
        json!({"cron":cron,"prompt":"/review","recurring":true})
    }
    fn read(l: &mut Loops, text: &str) {
        l.follow(&mut Cursor::new(text.as_bytes()), text.len() as u64)
            .unwrap();
    }
    const CREATED: u64 = 1_798_108_974_000;

    #[test]
    fn times() {
        assert_eq!(unix_ms("2026-12-24T10:42:54.000Z"), Some(CREATED));
        assert_eq!(unix_ms("2024-02-29T00:00:00Z"), Some(1_709_164_800_000));
        assert_eq!(unix_ms("yesterday"), None);
    }

    #[test]
    fn a_job_lives_until_it_is_deleted_or_a_week_old() {
        let mut l = Loops::default();
        let mut text = call("t1", "CronCreate", every("*/5 * * * *"));
        read(&mut l, &text);
        assert_eq!(l.to_json(CREATED), None, "not made yet");
        text += &result("t1", json!({"id":"9db93bb8","recurring":true}));
        read(&mut l, &text);
        assert_eq!(
            l.to_json(CREATED).unwrap()["jobs"][0]["cron"],
            "*/5 * * * *"
        );
        // Another period: the old one goes, a new one comes.
        text += &call("t2", "CronDelete", json!({"id":"9db93bb8"}));
        text += &result("t2", json!({"id":"9db93bb8"}));
        text += &call("t3", "CronCreate", every("* * * * *"));
        text += &result("t3", json!({"id":"1a2b3c4d"}));
        read(&mut l, &text);
        let now = l.to_json(CREATED).unwrap();
        assert_eq!(now["jobs"].as_array().unwrap().len(), 1);
        assert_eq!(now["jobs"][0]["id"], "1a2b3c4d");
        assert_eq!(now["jobs"][0]["ends_ms"], CREATED + JOB_LIVES_MS);
        assert_eq!(l.to_json(CREATED + JOB_LIVES_MS), None);
    }

    #[test]
    fn refused_calls_reminders_and_copies_do_not_count() {
        let mut l = Loops::default();
        let mut text = call("t1", "CronCreate", every("* * * * *"));
        text += &result("t1", json!("Error: too many jobs"));
        text += &call(
            "t2",
            "CronCreate",
            json!({"cron":"0 9 24 12 *","prompt":"x","recurring":false}),
        );
        text += &result("t2", json!({"id":"aaaaaaaa"}));
        text += "{\"type\":\"api-request-blob\",\"message\":{\"content\":[{\"id\":\"t9\",\"name\":\"CronCreate\",\"input\":{}}]}}\n";
        read(&mut l, &text);
        assert_eq!(l.to_json(CREATED), None);
        assert!(l.asked.is_empty());
    }

    #[test]
    fn the_last_run_is_the_last_turn_a_job_began() {
        let mut l = Loops::default();
        let mut text = call("t1", "CronCreate", every("* * * * *"));
        text += &result("t1", json!({"id":"1a2b3c4d"}));
        let turn = |at: &str, more: &str| {
            format!("{{\"type\":\"user\",\"timestamp\":\"{at}\",\"turnOrigin\":\"scheduled\"{more},\"message\":{{\"content\":\"x\"}}}}\n")
        };
        text += &turn("2026-12-24T10:43:54.000Z", "");
        text += &turn("2026-12-24T10:50:00.000Z", ",\"isCompactSummary\":true");
        read(&mut l, &text);
        assert_eq!(l.to_json(CREATED).unwrap()["last_ms"], CREATED + 60_000);
    }

    #[test]
    fn a_line_still_being_written_is_read_later() {
        let mut l = Loops::default();
        let text =
            call("t1", "CronCreate", every("* * * * *")) + &result("t1", json!({"id":"1a2b3c4d"}));
        for cut in [10, 200, text.len() - 1, text.len()] {
            read(&mut l, &text[..cut]);
        }
        assert!(l.to_json(CREATED).is_some());
        // A shorter file is another one.
        read(&mut l, "{}\n");
        assert_eq!(l.to_json(CREATED), None);
    }
}
