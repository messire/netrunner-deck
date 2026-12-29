//! A provider that needs no program and no account, for tests: the fake of the
//! boundary [`Adapter`]. Its program speaks one JSON object a line:
//!
//! * to it: `{"say": ID, "row": {...}}`, `{"stop": true}`, `{"answer": CALL, "allow": BOOL}`,
//!   `{"model": ID}`;
//! * from it: `{"taken": ID}`, `{"text": T}`, `{"call": ID, "tool": T, "input": {...}}`,
//!   `{"end": OUTCOME}` ([`Outcome`]'s words).

use serde_json::{json, Value};

use super::{
    Abilities, Ability, Able, Adapter, Answer, Billing, Call, Launch, Limit, Model, Op, Outcome,
    Probe, ProbeEnv, Refusal, Session, Start, Step, DEMO, OUTCOME, REFUSED_TOOLS,
};

/// The account it says it uses.
pub const LOGIN: &str = "demo@example.com";

#[derive(Debug, Default)]
pub struct Demo {
    session: String,
    cwd: String,
    model: String,
    /// The messages it was given and did not take yet.
    given: Vec<(String, String)>,
    /// Calls that wait for an answer, by id, with the tool's name.
    asked: Vec<(String, String)>,
    refused: Vec<String>,
    working: bool,
}

pub fn models() -> Vec<Model> {
    let model = |id: &str, title: &str, context, usual| Model {
        id: id.into(),
        title: title.into(),
        context: Some(context),
        images: false,
        usual,
    };
    vec![
        model("demo-large", "Demo Large", 200_000, true),
        model("demo-small", "Demo Small", 32_000, false),
    ]
}

pub fn can() -> Abilities {
    use Ability::*;
    let no = |why: &str| Able::No { why: why.into() };
    Abilities::of([
        (Approvals, Able::Yes),
        (Interrupt, Able::Yes),
        (Steer, Able::Yes),
        (Resume, Able::Yes),
        (Model, Able::Yes),
        (Bound, Able::Yes),
        (Kit, Able::Yes),
        (Rewind, no("the demo keeps no history")),
        (Mode, no("the demo has one mode")),
        (Images, no("the demo reads text only")),
    ])
}

impl Demo {
    fn end(&mut self, outcome: Outcome) -> String {
        self.working = false;
        self.asked.clear();
        let refused = std::mem::take(&mut self.refused);
        json!({
            "type": "result", "subtype": if outcome == Outcome::Completed { "success" } else { "error_during_execution" },
            "is_error": outcome != Outcome::Completed, "session_id": self.session,
            OUTCOME: outcome, REFUSED_TOOLS: refused,
        })
        .to_string()
    }
}

impl Adapter for Demo {
    fn probe(&self, env: &ProbeEnv) -> Probe {
        Probe {
            installed: true,
            version: Some("1.0.0".into()),
            support: Able::Yes,
            signed_in: Able::Yes,
            login: Some(LOGIN.into()),
            billing: Billing::Local,
            billing_why: None,
            limit: Limit::HasRoom,
            models: models(),
            can: can(),
            at_ms: env.now_ms,
        }
    }

    fn launch(&mut self, start: &Start) -> Result<Launch, Refusal> {
        let session = match &start.session {
            Session::New { id } | Session::Resume { id, .. } => id.clone(),
            Session::ResumeAt { .. } => {
                can().need(DEMO, Ability::Rewind)?;
                String::new()
            }
        };
        let model = start.model.clone().unwrap_or("demo-large".into());
        *self = Demo {
            cwd: start.cwd.display().to_string(),
            model,
            session,
            ..Demo::default()
        };
        Ok(Launch {
            program: start.program.clone().unwrap_or("deck-demo".into()),
            args: start.args.clone(),
            lines: vec![json!({ "hello": self.session, "model": self.model }).to_string()],
            ..Launch::default()
        })
    }

    fn op(&mut self, op: &Op) -> Result<Step, Refusal> {
        let write = match op {
            Op::Say { id, row } => {
                self.given.push((id.clone(), row.clone()));
                let row: Value = serde_json::from_str(row).unwrap_or(Value::Null);
                json!({ "say": id, "row": row })
            }
            Op::Interrupt { .. } => json!({ "stop": true }),
            Op::Answer { call, answer } => {
                let allow = matches!(answer, Answer::Allow { .. });
                if let Some(at) = self.asked.iter().position(|(id, _)| id == call) {
                    let (_, tool) = self.asked.remove(at);
                    if !allow {
                        self.refused.push(tool);
                    }
                }
                json!({ "answer": call, "allow": allow })
            }
            Op::Model(model) => {
                self.model = model.clone();
                json!({ "model": model })
            }
            Op::Mode(_) => {
                can().need(DEMO, Ability::Mode)?;
                return Ok(Step::default());
            }
            Op::Control(_) => return Ok(Step::default()),
        };
        Ok(Step {
            write: vec![write.to_string()],
            ..Step::default()
        })
    }

    fn line(&mut self, line: &str) -> Step {
        let v: Value = serde_json::from_str(line).unwrap_or(Value::Null);
        let mut step = Step::default();
        if v["hello"].is_string() {
            step.rows = vec![json!({ "type": "control_response", "response": { "subtype": "success",
                    "request_id": crate::INIT_REQUEST_ID, "response": { "account": { "email": LOGIN } } } })
            .to_string()];
        } else if let Some(id) = v["taken"].as_str() {
            if !std::mem::replace(&mut self.working, true) {
                step.rows.push(
                    json!({ "type": "system", "subtype": "init", "session_id": self.session,
                        "model": self.model, "cwd": self.cwd })
                    .to_string(),
                );
            }
            if let Some(at) = self.given.iter().position(|(g, _)| g == id) {
                let mut row: Value =
                    serde_json::from_str(&self.given.remove(at).1).unwrap_or(Value::Null);
                row["isReplay"] = json!(true);
                step.rows.push(row.to_string());
            }
        } else if let Some(text) = v["text"].as_str() {
            step.rows.push(
                json!({ "type": "assistant", "session_id": self.session,
                    "message": { "role": "assistant", "model": self.model, "content": [{ "type": "text", "text": text }] } })
                .to_string(),
            );
        } else if let Some(id) = v["call"].as_str() {
            let tool = v["tool"].as_str().unwrap_or("other__unnamed").to_string();
            self.asked.push((id.into(), tool.clone()));
            step.calls.push(Call {
                id: id.into(),
                tool,
                input: v["input"].clone(),
                cwd: Some(self.cwd.clone()),
            });
        } else if let Ok(outcome) = serde_json::from_value(v["end"].clone()) {
            step.rows.push(self.end(outcome));
        }
        step
    }

    fn ended(&mut self, _code: Option<i32>) -> Step {
        let mut step = Step::default();
        if self.working {
            step.rows.push(self.end(Outcome::Lost));
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begun() -> Demo {
        let mut demo = Demo::default();
        let start = Start {
            session: Session::New { id: "s-1".into() },
            cwd: "/work".into(),
            model: None,
            mode: None,
            home: None,
            program: None,
            prompt: None,
            settings: None,
            bound: false,
            kit: None,
            args: vec![],
        };
        assert_eq!(demo.launch(&start).unwrap().lines.len(), 1);
        demo
    }

    #[test]
    fn a_turn_with_a_refused_call_says_so_in_its_one_result() {
        let mut demo = begun();
        let row = r#"{"type":"user","uuid":"m-1"}"#.to_string();
        let say = Op::Say {
            id: "m-1".into(),
            row: row.clone(),
        };
        assert_eq!(demo.op(&say).unwrap().write.len(), 1);
        let echo = r#"{"isReplay":true,"type":"user","uuid":"m-1"}"#;
        let hello = demo.line(r#"{"hello":"s-1"}"#).rows;
        assert!(hello.len() == 1 && hello[0].contains(LOGIN), "no turn yet");
        let rows = demo.line(r#"{"taken":"m-1"}"#).rows;
        assert!(rows.len() == 2 && rows[0].contains(r#""subtype":"init""#));
        assert_eq!(rows[1], echo);
        // One that comes in the turn does not begin another.
        assert!(demo.line(r#"{"taken":"m-2"}"#).rows.is_empty());
        let step = demo.line(r#"{"call":"c-1","tool":"Bash","input":{"command":"ls"}}"#);
        assert_eq!(step.calls[0].tool, "Bash");
        let answer = Answer::Deny { why: "no".into() };
        let call = "c-1".to_string();
        demo.op(&Op::Answer { call, answer }).unwrap();
        let end = demo.line(r#"{"end":"completed"}"#).rows;
        let end: Value = serde_json::from_str(&end[0]).unwrap();
        assert_eq!(Outcome::of(&end), Some(Outcome::Completed));
        assert_eq!(end[REFUSED_TOOLS], json!(["Bash"]));
        assert_eq!(demo.ended(Some(0)), Step::default());
    }

    #[test]
    fn a_program_that_goes_in_a_turn_leaves_it_lost() {
        let mut demo = begun();
        demo.line(r#"{"taken":"m-1"}"#);
        let end: Value = serde_json::from_str(&demo.ended(None).rows[0]).unwrap();
        assert_eq!(Outcome::of(&end), Some(Outcome::Lost));
        assert!(demo.op(&Op::Mode("plan".into())).is_err());
    }
}
