//! One contract for the subscription programs and for the test adapter, on
//! lines in the shape each of them writes. That the programs of today still
//! write them so is seen only with a real one.

use deck_agent::provider::{catalog, Adapter, Answer, Op, Outcome, Session, Start};
use serde_json::{json, Value};

const CLAUDE: &str = include_str!("../../../deck-agent/fixtures/ask-then-write.jsonl");
const CODEX: &str = include_str!("../../../deck-agent/fixtures/codex/turn.jsonl");
const GEMINI: &str = include_str!("../../../deck-agent/fixtures/gemini/turn.jsonl");

/// Until its thread is open, and the answer to the turn that then begins.
fn codex() -> String {
    let answers = [
        json!({ "userAgent": "t/0.180.0", "codexHome": "/slot", "platformFamily": "unix", "platformOs": "linux" }),
        json!({ "account": { "type": "chatgpt", "email": "two@example.com", "planType": "plus" }, "requiresOpenaiAuth": true }),
        json!({ "data": [], "nextCursor": null }),
        json!({ "thread": { "id": "th-1", "turns": [] }, "model": "gpt-x", "modelProvider": "openai",
            "cwd": "/work/sample", "approvalPolicy": "untrusted", "approvalsReviewer": "user",
            "sandbox": { "type": "workspaceWrite", "writableRoots": [], "networkAccess": false } }),
        json!({ "turn": { "id": "tu-1", "status": "inProgress" } }),
    ];
    let line = |(n, r): (usize, &Value)| json!({ "id": n + 1, "result": r }).to_string() + "\n";
    answers.iter().enumerate().map(line).collect::<String>() + CODEX
}

fn demo() -> String {
    let lines = [
        json!({ "hello": "s-1" }),
        json!({ "taken": "m-1" }),
        json!({ "call": "c-1", "tool": "Bash", "input": { "command": "cargo test" } }),
        json!({ "text": "All green." }),
        json!({ "end": "completed" }),
    ];
    lines.map(|l| l.to_string()).join("\n")
}

/// And all it was told so far: its arguments and lines.
fn begun(name: &str, session: Session) -> (Box<dyn Adapter>, String) {
    let mut adapter = catalog::adapter(name).unwrap();
    let start = Start {
        session,
        cwd: "/work/sample".into(),
        model: None,
        mode: None,
        home: Some("/slot".into()),
        program: None,
        prompt: None,
        settings: Some("/data/.ice-hook.json".into()),
        bound: false,
        kit: None,
        args: vec![],
    };
    let launch = adapter.launch(&start).unwrap();
    assert!(!json!(launch.lines).to_string().contains("Run the tests"));
    let row = json!({ "type": "user", "uuid": "m-1", "message": { "role": "user", "content": "Run the tests" } });
    let say = Op::Say {
        id: "m-1".into(),
        row: row.to_string(),
    };
    let said = adapter.op(&say).unwrap();
    let told = [launch.args, launch.lines, said.write].concat().join("\n");
    (adapter, told)
}

fn is(row: &Value, kind: &str) -> bool {
    row["type"] == kind
}

/// The rows of a turn; whatever is asked is let through.
fn rows(adapter: &mut dyn Adapter, lines: &str) -> Vec<Value> {
    let mut rows = Vec::new();
    for line in lines.lines() {
        let step = adapter.line(line);
        rows.extend(step.rows);
        for call in step.calls {
            assert_eq!(call.tool, "Bash");
            let (call, answer) = (call.id, Answer::Allow { input: None });
            let told = adapter.op(&Op::Answer { call, answer }).unwrap();
            assert_eq!(told.write.len(), 1, "each question gets one answer");
        }
    }
    let rows = rows.iter().map(|r| serde_json::from_str(r).unwrap());
    rows.collect()
}

pub fn holds() {
    let all = [
        ("claude", CLAUDE.to_string()),
        ("codex", codex()),
        ("gemini", GEMINI.to_string()),
        ("demo", demo()),
    ];
    for (name, lines) in all {
        let new = || Session::New { id: "s-1".into() };
        let (mut adapter, _) = begun(name, new());
        let rows = rows(&mut *adapter, &lines);
        let ends: Vec<&Value> = rows.iter().filter(|r| is(r, "result")).collect();
        assert_eq!(ends.len(), 1, "{name}: a turn has one end");
        assert_eq!(ends[0]["is_error"], false, "{name}");
        let text = |r: &&Value| is(r, "assistant") && r["message"]["content"].is_array();
        assert!(rows.iter().filter(text).count() > 0, "{name}");
        // Claude's rows go on byte for byte, and have no word of Deck's.
        let word = (name != "claude").then_some(Outcome::Completed);
        assert_eq!(Outcome::of(ends[0]), word, "{name}");

        // Gone in the middle: nobody says that it was done.
        let (mut adapter, _) = begun(name, new());
        let most = lines.lines().count() - 1;
        let part: Vec<&str> = lines.lines().take(most).collect();
        self::rows(&mut *adapter, &part.join("\n"));
        let last = adapter.ended(None).rows;
        let last: Vec<Value> = last
            .iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        let ends = last.iter().filter(|r| is(r, "result"));
        let ends: Vec<_> = ends.map(Outcome::of).collect();
        let lost = (name != "claude").then_some(Some(Outcome::Lost));
        assert_eq!(ends, Vec::from_iter(lost), "{name}");

        // A conversation of before is opened again: by its own name, or for
        // the demo, which has none, by Deck's.
        let opens = |session| {
            let (mut adapter, mut told) = begun(name, session);
            for line in lines.lines().take(3) {
                told += &adapter.line(line).write.join("\n");
            }
            told
        };
        let (id, native) = ("s-0".to_string(), "old-1".to_string());
        let old = if name == "demo" { "s-0" } else { "old-1" };
        assert!(
            opens(Session::Resume { id, native }).contains(old),
            "{name}"
        );
        assert!(!opens(new()).contains(old), "{name}");
    }
}
