//! What of the harness is there, may be used by this task, and works now:
//! three questions, three answers (ADR 0018). In memory, over
//! `harness_sync::objects` and `harness_clients::objects`, and over what the
//! server hands in ([`Item`]): this crate knows neither catalogue nor policy.

use serde::{Deserialize, Serialize};

/// So many a brief names at most.
pub const IN_BRIEF: usize = 8;

/// One thing the index knows. A body is read only by `get` and `use`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// `<scope>/<kind>/<name>`
    pub id: String,
    /// `skill`, `agent`, `command`, `mcp`, `role`, `learned`, ...
    pub kind: String,
    /// `user`, a project's key, or `task/<id>`.
    pub scope: String,
    pub name: String,
    pub about: String,
    /// More words to find it by: signs of a learned item, tools of a server.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// Of its content: what a kit keeps.
    pub hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Works {
    Yes,
    No {
        why: String,
    },
    #[default]
    NotTried,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    #[serde(flatten)]
    pub item: Item,
    pub works: Works,
    /// Higher is nearer to the words that were asked for.
    pub score: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Find {
    pub words: String,
    pub kind: Option<String>,
    pub limit: Option<usize>,
}

/// The reply of `deck.harness.find`. What a policy hides is left out before
/// ranking, and nothing says that there was more.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub items: Vec<Found>,
}

/// The reply of `deck.harness.get` and `.use`. `use` notes that the task took it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Whole {
    pub item: Item,
    pub works: Works,
    /// Material to read, never a system prompt.
    pub text: String,
    /// Files beside it, by their path in its folder.
    pub files: Vec<String>,
}

/// May this caller see the item?
pub type May<'a> = &'a dyn Fn(&Item) -> bool;

/// The boundary to the index.
pub trait Index: Send + Sync {
    fn find(&self, find: &Find, may: May) -> Vec<Found>;
    /// `None`: not there, or not for this caller; it does not say which.
    fn get(&self, id: &str, may: May) -> Option<Whole>;
}

/// A few items in memory, found by a word of their name or description.
#[derive(Debug, Default)]
pub struct FakeIndex(pub Vec<Whole>);

impl Index for FakeIndex {
    fn find(&self, find: &Find, may: May) -> Vec<Found> {
        let has = |i: &Item| {
            let text = format!("{} {}", i.name, i.about).to_lowercase();
            let mut words = find.words.split_whitespace();
            words.any(|w| text.contains(&w.to_lowercase()))
        };
        let all = self.0.iter().filter(|w| may(&w.item) && has(&w.item));
        all.filter(|w| find.kind.as_ref().is_none_or(|k| *k == w.item.kind))
            .take(find.limit.unwrap_or(IN_BRIEF))
            .map(|w| Found {
                item: w.item.clone(),
                works: w.works.clone(),
                score: 1.0,
            })
            .collect()
    }
    fn get(&self, id: &str, may: May) -> Option<Whole> {
        let whole = self.0.iter().find(|w| w.item.id == id)?;
        may(&whole.item).then(|| whole.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_samples_are_what_the_types_say() {
        let v = |text: &str| -> serde_json::Value { serde_json::from_str(text).unwrap() };
        let find = v(include_str!(
            "../../../fixtures/orch/deck.harness.find.json"
        ));
        let read: List = serde_json::from_value(find["result"].clone()).unwrap();
        assert_eq!(serde_json::to_value(&read).unwrap(), find["result"]);
        for text in [
            include_str!("../../../fixtures/orch/deck.harness.get.json"),
            include_str!("../../../fixtures/orch/deck.harness.use.json"),
        ] {
            let get = v(text);
            let read: Whole = serde_json::from_value(get["result"].clone()).unwrap();
            assert_eq!(serde_json::to_value(&read).unwrap(), get["result"]);
        }
    }

    #[test]
    fn what_is_hidden_is_not_there() {
        let item = Item {
            id: "user/skill/deploy".into(),
            name: "deploy".into(),
            ..Default::default()
        };
        let index = FakeIndex(vec![Whole {
            item,
            ..Default::default()
        }]);
        let find = Find {
            words: "deploy".into(),
            ..Default::default()
        };
        assert_eq!(index.find(&find, &|_| true).len(), 1);
        assert!(index.find(&find, &|_| false).is_empty());
        assert!(index.get("user/skill/deploy", &|_| false).is_none());
    }
}
