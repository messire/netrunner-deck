//! `deck.role.*`: the roles of the catalogue (ADR 0018).
//! The methods are in `deck_work::api`, a sample of each reply in
//! `server/fixtures/orch`.

use serde_json::Value;

use super::opt_in::{unknown, Refused};

pub(crate) fn answer(method: &str, _params: &Value) -> Result<Value, Refused> {
    Err(unknown("deck.role.", method))
}
