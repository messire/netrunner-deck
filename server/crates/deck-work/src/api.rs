//! The names of the methods, one list for the server, Deck and the samples in
//! `server/fixtures/orch`: `<method>.json` with `{request: {params}, result}`.
//!
//! A part that is not built or not switched on answers `unknown_method`.
//! Other codes: `invalid_params`, `not_found`, `conflict` (an older `rev` or
//! `revision`), `in_use`, `denied` (the policy, in its words), `not_open`
//! (the task is over), `users_own`, `disk`.

pub const PROVIDERS: [&str; 7] = [
    "deck.providers.list",
    "deck.providers.set",
    "deck.providers.accounts",
    "deck.providers.signin.start",
    "deck.providers.signin.status",
    "deck.providers.signin.cancel",
    "deck.providers.signout",
];
pub const POLICY: [&str; 3] = ["deck.policy.get", "deck.policy.set", "deck.policy.check"];
pub const TASK: [&str; 15] = [
    "deck.task.list",
    "deck.task.show",
    "deck.task.open",
    "deck.task.plan",
    "deck.task.note",
    "deck.task.effect",
    "deck.task.review",
    "deck.task.done",
    "deck.task.cancel",
    "deck.task.handover",
    "deck.task.route",
    "deck.task.kit",
    "deck.task.brief",
    "deck.task.holds",
    "deck.task.hold.answer",
];
pub const ROLE: [&str; 12] = [
    "deck.role.list",
    "deck.role.show",
    "deck.role.create",
    "deck.role.edit",
    "deck.role.clone",
    "deck.role.diff",
    "deck.role.import",
    "deck.role.export",
    "deck.role.pin",
    "deck.role.archive",
    "deck.role.delete",
    "deck.role.rollback",
];
pub const LEARN: [&str; 8] = [
    "deck.learn.list",
    "deck.learn.show",
    "deck.learn.from",
    "deck.learn.edit",
    "deck.learn.approve",
    "deck.learn.delete",
    "deck.learn.curator.get",
    "deck.learn.curator.set",
];
pub const HARNESS: [&str; 3] = ["deck.harness.find", "deck.harness.get", "deck.harness.use"];

/// Of the user in Deck and of agents alike: whoever names neither pane nor
/// mark counts as the user.
pub const SHARED: [&str; 3] = ["deck.role.", "deck.learn.", "deck.harness."];

/// A call of those that does not say which agent it is from. The server
/// refuses it to a process that an agent started, where it can see that.
pub fn nameless(method: &str, params: &serde_json::Value) -> bool {
    let shared = ROLE.contains(&method) || LEARN.contains(&method) || HARNESS.contains(&method);
    let named = |k: &str| params[k].is_string();
    shared && !named("pane") && !named("mark")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{curate, kit, learn, policy, route, task};
    use deck_catalog::store;
    use deck_constructs::book;
    use serde::de::DeserializeOwned;
    use serde::Serialize;
    use serde_json::Value;

    #[test]
    fn a_call_without_a_name_is_told_from_one_with() {
        let pane = serde_json::json!({ "pane": "p1" });
        let none = serde_json::json!({ "id": "critic" });
        assert!(nameless("deck.role.rollback", &none) && !nameless("deck.role.rollback", &pane));
        assert!(nameless("deck.learn.edit", &Value::Null));
        // The older methods of that name, and what Deck reads for the user.
        assert!(!nameless("deck.harness.sync.get", &none));
    }

    fn dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/orch")
    }

    fn sample(method: &str) -> Value {
        let path = dir().join(format!("{method}.json"));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{method}: {e}"));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["request"]["method"], method);
        v
    }

    /// The type reads the sample and writes the very same.
    fn same<T: Serialize + DeserializeOwned>(method: &str) {
        let sample = sample(method);
        let read: T = serde_json::from_value(sample["result"].clone())
            .unwrap_or_else(|e| panic!("{method}: {e}"));
        let wrote = serde_json::to_value(&read).unwrap();
        assert_eq!(wrote, sample["result"], "{method}");
    }

    #[test]
    fn every_method_has_a_sample_and_every_sample_a_method() {
        let all = PROVIDERS.iter().chain(&POLICY).chain(&TASK);
        let mut all: Vec<&str> = all
            .chain(&ROLE)
            .chain(&LEARN)
            .chain(&HARNESS)
            .copied()
            .collect();
        all.iter().for_each(|m| drop(sample(m)));
        let files = std::fs::read_dir(dir()).unwrap().flatten();
        let files = files.filter_map(|f| f.file_name().into_string().ok());
        let mut files: Vec<String> = files
            .filter_map(|f| Some(f.strip_suffix(".json")?.to_string()))
            .collect();
        all.sort_unstable();
        files.sort_unstable();
        assert_eq!(files, all);
    }

    #[test]
    fn the_samples_are_what_the_types_say() {
        same::<policy::Shown>("deck.policy.get");
        same::<policy::Shown>("deck.policy.set");
        same::<policy::Decision>("deck.policy.check");
        same::<task::List>("deck.task.list");
        for m in [
            "show", "open", "plan", "note", "effect", "review", "done", "cancel", "handover",
        ] {
            same::<task::Show>(&format!("deck.task.{m}"));
        }
        same::<route::Routed>("deck.task.route");
        same::<kit::Shown>("deck.task.kit");
        same::<book::List>("deck.task.holds");
        same::<store::RoleList>("deck.role.list");
        same::<store::RoleList>("deck.role.delete");
        for m in [
            "show", "create", "edit", "clone", "import", "pin", "archive", "rollback",
        ] {
            same::<store::RoleShow>(&format!("deck.role.{m}"));
        }
        same::<store::Diff>("deck.role.diff");
        same::<store::Export>("deck.role.export");
        same::<learn::List>("deck.learn.list");
        same::<learn::List>("deck.learn.delete");
        for m in ["show", "edit", "approve"] {
            same::<learn::Show>(&format!("deck.learn.{m}"));
        }
        same::<learn::Learnt>("deck.learn.from");
        same::<curate::Shown>("deck.learn.curator.get");
        same::<curate::Shown>("deck.learn.curator.set");
    }
}
