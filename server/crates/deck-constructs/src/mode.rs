//! With how much a bot works once there is work (#227): a program alone, a
//! question to the model without tools, or a Claude Code with some or all of
//! the harness. Pure, like `wakes`: it describes any bot and changes none.

use serde::{Deserialize, Serialize};

use crate::spec::{AgentStep, Spec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// No model at all.
    Program,
    /// The model without tools, files or anybody's harness.
    Ask,
    /// A whole Claude Code with what `work.agent.harness` names.
    Limited,
    /// A whole Claude Code with all the user has.
    Whole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub is: Is,
    pub why: String,
    /// What it cannot do without: `mcp/NAME`, `skill/NAME`, `tool/NAME`, `connector/NAME`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The stages of the model in their order, when there is more than one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageOf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageOf {
    /// `first` or `main`.
    pub stage: String,
    /// As the bot names it; `None`: what the account has by default.
    #[serde(default)]
    pub model: Option<String>,
}

/// None for a bot of one stage: its model is `work.agent.model`.
fn stages(agent: &AgentStep) -> Vec<StageOf> {
    let Some(first) = &agent.first else {
        return Vec::new();
    };
    [("first", &first.model), ("main", &agent.model)]
        .map(|(stage, model)| StageOf {
            stage: stage.into(),
            model: model.clone(),
        })
        .into()
}

pub fn mode(spec: &Spec) -> Mode {
    let Some(agent) = &spec.work.agent else {
        return Mode {
            is: Is::Program,
            why: "Its programs do the work: no step of it asks a model.".into(),
            needs: Vec::new(),
            stages: Vec::new(),
        };
    };
    if agent.workspace.is_none() {
        return Mode {
            is: Is::Ask,
            why: "The model judges what the programs give it: one question, no tools, no files, nothing of the user's harness.".into(),
            needs: Vec::new(),
            stages: stages(agent),
        };
    }
    let mut needs: Vec<String> = Vec::new();
    needs.extend(agent.command().map(|c| format!("command/{c}")));
    needs.extend(agent.connectors.iter().map(|c| format!("connector/{c}")));
    let (is, why) = match &agent.harness {
        Some(h) => {
            let tools = h.tools.iter().flatten().map(|t| format!("tool/{t}"));
            needs.extend(tools);
            needs.extend(h.needs.iter().cloned());
            let tools = match &h.tools {
                None => "all of its own tools".into(),
                Some(t) if t.is_empty() => "none of its own tools".into(),
                Some(t) => format!("the tools {}", t.join(", ")),
            };
            (
                Is::Limited,
                format!(
                    "It works with tools: a Claude Code with {tools} and, of the harness, only what the bot names."
                ),
            )
        }
        None => (
            Is::Whole,
            "It works with tools: a Claude Code with all instructions, memory, Skills and servers the user has there, in every \
session. `work.agent.harness` names only those it needs."
                .into(),
        ),
    };
    Mode {
        is,
        why,
        needs,
        stages: stages(agent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn of(work: Value) -> Mode {
        let mut v = json!({ "contract": 2, "name": "Atlas", "trigger": { "kind": "interval", "every_s": 60 }, "work": work });
        if v["work"]["act"].is_array() {
            v["permissions"] = json!({ "actions": [{ "kind": "demo", "target": "acme" }] });
        }
        if v["work"]["check"].is_array() && v["work"]["agent"]["workspace"].is_string() {
            v["queue"] = json!({});
        }
        mode(&Spec::parse(v).unwrap())
    }

    #[test]
    fn a_rule_asks_nobody_a_text_is_judged_without_tools_and_a_repository_needs_them() {
        let check = json!(["sh", "c"]);
        let dir = std::env::temp_dir();
        let rule = of(json!({ "check": check, "act": check }));
        let text =
            of(json!({ "check": check, "act": check, "agent": { "prompt": "Which kind?" } }));
        let repo = json!({ "prompt": "/fix it", "workspace": dir, "connectors": ["docs"] });
        let whole = of(json!({ "check": check, "agent": repo }));
        let mut named = repo.clone();
        named["harness"] = json!({ "tools": ["Read", "Skill"], "needs": ["skill/fix"] });
        let limited = of(json!({ "check": check, "agent": named }));
        let all = [&rule, &text, &whole, &limited];
        assert_eq!(
            all.map(|m| m.is),
            [Is::Program, Is::Ask, Is::Whole, Is::Limited]
        );
        assert!(rule.needs.is_empty() && text.needs.is_empty());
        assert!(all.iter().all(|m| m.stages.is_empty()));
        assert!(json!(text).get("stages").is_none());
        let mut two = repo.clone();
        two["first"] = json!({ "prompt": "Simple?", "model": "haiku" });
        let two = of(json!({ "check": check, "agent": two }));
        assert_eq!(two.is, Is::Whole);
        assert_eq!(
            json!(two)["stages"],
            json!([{ "stage": "first", "model": "haiku" }, { "stage": "main", "model": null }])
        );
        assert_eq!(whole.needs, ["command/fix", "connector/docs"]);
        assert_eq!(
            limited.needs,
            [
                "command/fix",
                "connector/docs",
                "tool/Read",
                "tool/Skill",
                "skill/fix"
            ]
        );
        assert!(whole.why.contains("work.agent.harness"), "{}", whole.why);
    }
}
