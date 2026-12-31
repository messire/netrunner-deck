//! What a node's model calls cost (`deck.usage.*`, answered by its
//! deck-server). Asked only by the open screen, never on a timer; the screen
//! ends a call it no longer waits for by the ticket it gave it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use serde_json::Value;
use tauri::AppHandle;

use crate::bridge::Cancel;
use crate::herdr::How;

fn full(method: &str) -> Result<&'static str, String> {
    match method {
        "report" => Ok("deck.usage.report"),
        "detail" => Ok("deck.usage.detail"),
        "calls" => Ok("deck.usage.calls"),
        "bot" => Ok("deck.usage.bot"),
        "bots" => Ok("deck.usage.bots"),
        _ => Err(format!("unknown usage method {method}")),
    }
}

/// The calls under way, by ticket.
fn running() -> MutexGuard<'static, HashMap<String, Cancel>> {
    static R: OnceLock<Mutex<HashMap<String, Cancel>>> = OnceLock::new();
    R.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Runs `work` with what ends it under `ticket`.
fn ticketed<T>(ticket: String, work: impl FnOnce(&Cancel) -> T) -> T {
    let cancel = Cancel::default();
    running().insert(ticket.clone(), cancel.clone());
    let done = work(&cancel);
    running().remove(&ticket);
    done
}

pub fn call(
    app: &AppHandle,
    server: &str,
    method: &str,
    params: Value,
    ticket: String,
) -> Result<Value, String> {
    let method = full(method)?;
    let rt = crate::servers::runtime_for(app, Some(server))?;
    ticketed(ticket, |cancel| {
        let how = How {
            cancel: Some(cancel),
            ..How::default()
        };
        rt.call_with(method, params, how).map_err(|e| e.to_string())
    })
}

/// One that is over is no error.
pub fn cancel(ticket: &str) {
    let found = running().remove(ticket);
    if let Some(cancel) = found {
        cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_ends_its_own_call_and_is_forgotten() {
        let (a, b) = ticketed("a".into(), |a| {
            ticketed("b".into(), |b| {
                cancel("b");
                cancel("nobody");
                (a.is_cancelled(), b.is_cancelled())
            })
        });
        assert_eq!((a, b), (false, true));
        assert!(!running().contains_key("a") && !running().contains_key("b"));
        assert!(
            full("report").is_ok()
                && full("bot").is_ok()
                && full("bots").is_ok()
                && full("import").is_err()
        );
    }
}
