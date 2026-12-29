//! Claude Code: the identity, its stream-json is the vocabulary of all.
//!
//! What the program says goes on byte for byte, and so does what is written to
//! it. It is asked for no version: a new one starts as the one before did.

use std::path::Path;

use serde_json::Value;

use super::{
    Abilities, Ability, Able, Adapter, Answer, Ask, Launch, Model, Op, Probe, ProbeEnv, Ran,
    Refusal, RefusalCode, Session, Start, Step, CLAUDE,
};
use crate::{meter, proto};

/// How long the program may take to say what it is.
const PROBE_MS: u64 = 30_000;

#[derive(Debug, Default)]
pub struct Claude {
    /// Numbers its control requests.
    asked: u64,
}

pub fn can() -> Abilities {
    use Ability::*;
    // (Whether it takes a kit is not measured yet.)
    let yes = [
        Approvals, Interrupt, Steer, Resume, Rewind, Model, Mode, Images, Usage, Limits, Bound,
    ];
    Abilities::of(yes.map(|a| (a, Able::Yes)))
}

/// What a client asked for, as the adapter takes it. `n` makes the ids of the
/// control requests unique; those of a model or a mode are in
/// [`crate::Op::settings_requests`].
pub fn ops(op: &crate::Op, n: u64) -> Result<Vec<Op>, String> {
    let lines = op.stdin_lines(n)?.into_iter();
    Ok(match op {
        crate::Op::Send { .. } => lines.map(say).collect(),
        crate::Op::Interrupt => vec![Op::Interrupt {
            id: format!("deck-interrupt-{n}"),
        }],
        _ => lines.map(Op::Control).collect(),
    })
}

/// A message by its line.
pub fn say(row: String) -> Op {
    let msg: Value = serde_json::from_str(&row).unwrap_or_default();
    let id = msg["uuid"].as_str().unwrap_or_default().to_string();
    Op::Say { id, row }
}

impl Claude {
    fn id(&mut self, what: &str) -> String {
        self.asked += 1;
        format!("deck-adapter-{what}-{}", self.asked)
    }
}

fn wrong(message: String) -> Refusal {
    Refusal {
        code: RefusalCode::Protocol,
        message,
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl Adapter for Claude {
    /// Its version, and what it answers to `initialize`: the login and the
    /// models. That is no turn. Who pays is the accounts' to say.
    fn probe(&self, env: &ProbeEnv) -> Probe {
        let mut probe = Probe {
            can: can(),
            at_ms: env.now_ms,
            ..Probe::default()
        };
        let version = Ask {
            args: vec!["--version".into()],
            within_ms: PROBE_MS,
            ..Ask::default()
        };
        let Ok(Ran {
            code: Some(0), out, ..
        }) = (env.run)(&version)
        else {
            return probe;
        };
        (probe.installed, probe.support) = (true, Able::Yes);
        probe.version = out.split_whitespace().next().map(str::to_string);
        let mut args = proto::claude_args(proto::Session::New(""), None, None);
        args.truncate(args.len() - 2);
        args.push("--no-session-persistence".into());
        let hello = Ask {
            args,
            lines: vec![proto::initialize()],
            until: 1,
            within_ms: PROBE_MS,
        };
        let said = (env.run)(&hello).map(|r| r.out).unwrap_or_default();
        let answer = said
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|m| crate::control_success_id(m) == Some(crate::INIT_REQUEST_ID));
        let Some(answer) = answer else {
            return probe;
        };
        let answer = &answer["response"]["response"];
        let word = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        probe.login = word(&answer["account"]["email"]);
        if probe.login.is_some() {
            probe.signed_in = Able::Yes;
        }
        let models = answer["models"].as_array().into_iter().flatten();
        probe.models = models
            .filter_map(|m| {
                let id = word(&m["value"])?;
                Some(Model {
                    title: word(&m["displayName"]).unwrap_or(id.clone()),
                    context: None,
                    images: true,
                    usual: id == "default",
                    id,
                })
            })
            .collect();
        probe
    }

    fn launch(&mut self, start: &Start) -> Result<Launch, Refusal> {
        if start.bound && start.settings.is_none() {
            // Nobody would be asked about what it does.
            return Err(Refusal {
                code: RefusalCode::Policy,
                message: "the ICE hook could not be written".into(),
            });
        }
        if start.kit.is_some() {
            can().need(CLAUDE, Ability::Kit)?;
        }
        let session = match &start.session {
            Session::New { id } => proto::Session::New(id),
            Session::Resume { native, .. } => proto::Session::Resume(native),
            Session::ResumeAt { native, at, .. } => proto::Session::ResumeAt(native, at),
        };
        let mut args = proto::claude_args(session, start.model.as_deref(), start.mode.as_deref());
        args.extend(start.args.iter().cloned());
        if let Some(prompt) = &start.prompt {
            args.extend(["--append-system-prompt".into(), prompt.clone()]);
        }
        if let Some(settings) = &start.settings {
            args.extend(["--settings".into(), text(settings)]);
        }
        // Subscription only: no API key or other provider to fall back to.
        let none = |var: &&str| (var.to_string(), None);
        Ok(Launch {
            program: start.program.clone().unwrap_or(CLAUDE.into()),
            args,
            env: meter::PROVIDER_ENV.iter().map(none).collect(),
            files: Vec::new(),
            lines: vec![proto::initialize()],
        })
    }

    fn op(&mut self, op: &Op) -> Result<Step, Refusal> {
        let line = match op {
            Op::Say { row, .. } => row.clone(),
            Op::Control(line) => line.clone(),
            Op::Interrupt { id } => proto::interrupt(id),
            Op::Model(model) => {
                let model = Some(model.as_str()).filter(|m| !m.is_empty());
                proto::set_model(&self.id("model"), model)
            }
            Op::Mode(mode) => proto::set_permission_mode(&self.id("mode"), mode).map_err(wrong)?,
            Op::Answer { call, answer } => {
                let answer = match answer {
                    Answer::Allow { input } => {
                        serde_json::json!({ "behavior": "allow", "updatedInput": input })
                    }
                    Answer::Deny { why } => {
                        serde_json::json!({ "behavior": "deny", "message": why })
                    }
                };
                proto::permission_response(call, &answer).map_err(wrong)?
            }
        };
        Ok(Step {
            write: vec![line],
            ..Step::default()
        })
    }

    fn line(&mut self, line: &str) -> Step {
        Step {
            rows: vec![line.to_string()],
            ..Step::default()
        }
    }

    /// Nothing: how the turn stood is what the next `claude` goes by.
    fn ended(&mut self, _code: Option<i32>) -> Step {
        Step::default()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn start(session: Session) -> Start {
        Start {
            session,
            cwd: "/work".into(),
            model: Some("opus".into()),
            mode: Some("plan".into()),
            home: None,
            program: None,
            prompt: Some("Told so.".into()),
            settings: Some("/data/.ice-hook.json".into()),
            bound: false,
            kit: None,
            args: vec!["--add-dir".into(), "/data".into()],
        }
    }

    /// Word for word what the host of before gave it.
    #[test]
    fn it_is_started_as_before_there_was_an_adapter() {
        let (id, native) = ("s".to_string(), "s".to_string());
        let resume = Session::Resume {
            id: id.clone(),
            native: native.clone(),
        };
        let at = "m".to_string();
        let all = [
            (Session::New { id: id.clone() }, vec!["--session-id", "s"]),
            (resume, vec!["--resume", "s"]),
            (
                Session::ResumeAt { id, native, at },
                vec!["--resume", "s", "--resume-session-at", "m"],
            ),
        ];
        for (session, opens) in all {
            let launch = Claude::default().launch(&start(session)).unwrap();
            let before = "-p --input-format stream-json --output-format stream-json --verbose \
                --include-partial-messages --replay-user-messages --permission-prompt-tool stdio \
                --allow-dangerously-skip-permissions";
            let mut args: Vec<&str> = before.split_whitespace().collect();
            args.extend(opens);
            args.extend(["--model", "opus", "--permission-mode", "plan"]);
            args.extend(["--add-dir", "/data", "--append-system-prompt", "Told so."]);
            args.extend(["--settings", "/data/.ice-hook.json"]);
            assert_eq!(launch.args, args);
            assert_eq!(launch.program, Path::new("claude"));
            assert_eq!(launch.lines, [proto::initialize()]);
            assert!(launch.files.is_empty());
            let gone: Vec<&str> = launch.env.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(gone, meter::PROVIDER_ENV);
            assert!(launch.env.iter().all(|(_, v)| v.is_none()));
        }
    }

    #[test]
    fn closed_work_never_runs_without_ice() {
        let bound = |settings: Option<&str>| {
            let mut start = start(Session::New { id: "s".into() });
            (start.bound, start.settings) = (true, settings.map(Into::into));
            Claude::default().launch(&start)
        };
        assert_eq!(bound(None).unwrap_err().code, RefusalCode::Policy);
        assert!(bound(Some("/data/x")).is_ok());
    }

    #[test]
    fn every_byte_goes_through_as_it_is() {
        let mut claude = Claude::default();
        for line in [
            r#"{ "type":"assistant",  "b":1.0, "a":"\u00e9" }"#,
            "Error: Session ID s is already in use.",
            "",
        ] {
            let step = claude.line(line);
            assert_eq!(step.rows, [line]);
            assert!(step.write.is_empty() && step.calls.is_empty());
        }
        assert_eq!(claude.ended(Some(1)), Step::default());
        let allow = json!({ "behavior": "allow", "updatedInput": { "a": 1 }, "more": [1] });
        let asked = [
            ("send", json!({ "text": "hi", "uuid": "u" })),
            ("respond", json!({ "request_id": "r", "response": allow })),
            ("interrupt", json!({})),
            ("set", json!({ "model": "opus", "permission_mode": "plan" })),
            ("set", json!({ "model": null })),
        ];
        for (method, params) in asked {
            let op = crate::Op::from_request(method, &params).unwrap();
            let ops = ops(&op, 7).unwrap();
            let steps = ops.iter().map(|op| claude.op(op).unwrap().write);
            let lines: Vec<String> = steps.flatten().collect();
            assert_eq!(lines, op.stdin_lines(7).unwrap(), "{method}");
        }
        let said = say(r#"{"type":"user","uuid":"u"}"#.into());
        assert!(matches!(said, Op::Say { id, .. } if id == "u"));
    }

    #[test]
    fn it_is_looked_at_without_a_turn_and_any_version_will_do() {
        let run = |ask: &Ask| {
            let out = if ask.args == ["--version"] {
                "99.0.0 (Claude Code)".to_string()
            } else {
                assert_eq!(ask.lines, [proto::initialize()]);
                let reply = json!({ "account": { "email": "a@example.com" }, "models": [
                    { "value": "default", "displayName": "Default" }, { "value": "new-one" }] });
                let reply = json!({ "type": "control_response", "response": {
                    "subtype": "success", "request_id": "deck-init", "response": reply } });
                format!("a line\n{reply}\n")
            };
            Ok(Ran {
                code: Some(0),
                out,
                ..Ran::default()
            })
        };
        let env = |run| ProbeEnv {
            program: "claude".into(),
            home: None,
            now_ms: 5,
            run,
        };
        let probe = Claude::default().probe(&env(&run));
        assert!(probe.installed && probe.support == Able::Yes && probe.signed_in == Able::Yes);
        assert_eq!(probe.version.as_deref(), Some("99.0.0"));
        assert_eq!(probe.login.as_deref(), Some("a@example.com"));
        let ids: Vec<&str> = probe.models.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(ids, ["Default", "new-one"]);
        let none = Claude::default().probe(&env(&|_| Err("no such program".into())));
        assert!(!none.installed && none.signed_in == Able::Unknown);
    }
}
