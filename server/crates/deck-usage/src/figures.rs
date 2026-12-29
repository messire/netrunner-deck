//! The four classes of tokens, and a process's totals by model.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `input` without what the cache gave; `cw1h`: the part of `cw` that was
/// written for an hour.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Figures {
    #[serde(rename = "in")]
    pub input: u64,
    pub out: u64,
    pub cr: u64,
    pub cw: u64,
    pub cw1h: u64,
}

impl Figures {
    pub fn list(&self) -> [u64; 5] {
        [self.input, self.out, self.cr, self.cw, self.cw1h]
    }

    pub fn from_list([input, out, cr, cw, cw1h]: [u64; 5]) -> Figures {
        Figures {
            input,
            out,
            cr,
            cw,
            cw1h,
        }
    }

    pub fn tokens(&self) -> u64 {
        self.input + self.out + self.cr + self.cw
    }
}

pub type Usages = BTreeMap<String, Figures>;

/// `claude-opus-5[1m]` in a total is `claude-opus-5` in a call.
pub fn model_name(name: &str) -> String {
    name.split('[').next().unwrap_or(name).to_string()
}

/// The `modelUsage` of a `result` or a `cost-state`.
pub fn usages_of(v: &Value) -> Option<Usages> {
    let mut all = Usages::new();
    for (model, u) in v.as_object()? {
        let n = |name: &str| u[name].as_u64().unwrap_or(0);
        let one = all.entry(model_name(model)).or_default();
        one.input += n("inputTokens");
        one.out += n("outputTokens");
        one.cr += n("cacheReadInputTokens");
        one.cw += n("cacheCreationInputTokens");
        one.cw1h += n("cacheCreationEphemeral1hInputTokens");
    }
    Some(all)
}
