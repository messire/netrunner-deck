//! `deck.health.*`, answered in the thread of the connection:
//!
//! * `pulse {iface?}` → `{b}`: the brief; `iface` is the address of this node
//!   the client came to;
//! * `read` (`wire::Ask`) → `wire::Page`, or `{wait_ms}` when all clients
//!   together have read enough for now, or the files are still being read;
//! * `detail {on}` → `{until}`: UTC, `null` when it is off.
//!
//! A server that does not measure (`health.json`) says what is so: a brief of
//! `null`s, pages without a row and with `every_ms` 0, and no detail.

use std::net::IpAddr;

use deck_health::engine::{mono_ms, utc_ms};
use deck_health::history::page_max;
use deck_health::wire::{Ask, Brief, Wait};
use serde_json::{json, Value};

use super::lock;
use super::measure::{health, Health};

const PREFIX: &str = "deck.health.";
/// What stands around a page in its line.
const AROUND: usize = 64;
/// There are not half as many: a row of so many is no page's.
const COLS: usize = 256;
/// Until the files of before are read.
const SOON: Wait = Wait { wait_ms: 500 };

type Refused = (&'static str, String);

fn invalid(why: impl ToString) -> Refused {
    ("invalid_params", why.to_string())
}

fn pulse(h: Option<&Health>, params: &Value) -> Result<Value, Refused> {
    let iface: Option<IpAddr> = match &params["iface"] {
        Value::Null => None,
        Value::String(ip) => Some(ip.parse().map_err(|_| invalid("`iface` is no address"))?),
        _ => return Err(invalid("`iface` is no address")),
    };
    let brief = h.map_or_else(Brief::default, |h| h.brief(iface));
    Ok(json!({ "b": brief.to_wire() }))
}

fn detail(h: Option<&Health>, params: &Value) -> Result<Value, Refused> {
    let on = params["on"].as_bool();
    let on = on.ok_or_else(|| invalid("`on` is true or false"))?;
    Ok(json!({ "until": h.and_then(|h| h.set_detail(on)) }))
}

/// The whole line, as it is counted.
fn read(h: Option<&Health>, id: &Value, params: Value) -> Result<String, Refused> {
    let ask: Ask = serde_json::from_value(params).map_err(invalid)?;
    if ask.cols.len() > COLS {
        return Err(invalid("too many `cols`"));
    }
    let Some((h, series)) = h.and_then(|h| Some((h, h.series.get()?))) else {
        return Ok(line(id, &SOON));
    };
    let most = page_max(&ask) + AROUND;
    let taken = lock(&h.limiter).take(most, mono_ms(), h.in_detail());
    if let Err(wait) = taken {
        return Ok(line(id, &wait));
    }
    let page = {
        let (every, until) = h.pace();
        let mut series = lock(series);
        series.history.set_pace(every, until);
        series.history.read(&ask, utc_ms())
    };
    let line = line(id, &page);
    lock(&h.limiter).give_back(most.saturating_sub(line.len() + 1));
    Ok(line)
}

fn line(id: &Value, result: &impl serde::Serialize) -> String {
    #[derive(serde::Serialize)]
    struct Line<'a, T> {
        id: &'a Value,
        result: &'a T,
    }
    serde_json::to_string(&Line { id, result }).unwrap_or_default()
}

fn answer(h: Option<&Health>, line_: &str) -> Option<String> {
    let mut request: Value = serde_json::from_str(line_).ok()?;
    let id = request["id"].take();
    let params = match request["params"].take() {
        Value::Null => json!({}),
        params => params,
    };
    let method = request.get("method")?.as_str()?.strip_prefix(PREFIX)?;
    let reply = match method {
        _ if !params.is_object() => Err(invalid("`params` is no object")),
        "pulse" => pulse(h, &params).map(|r| line(&id, &r)),
        "read" => read(h, &id, params),
        "detail" => detail(h, &params).map(|r| line(&id, &r)),
        other => Err(("unknown_method", format!("unknown method {PREFIX}{other}"))),
    };
    Some(reply.unwrap_or_else(|(code, message)| {
        json!({ "id": id, "error": { "code": code, "message": message } }).to_string()
    }))
}

/// The reply line for a `deck.health.*` request; `None` for any other line.
pub(crate) fn handle(line: &str) -> Option<String> {
    // (Most lines are none, and some are megabytes.)
    line.contains(PREFIX).then(|| answer(health(), line))?
}

#[cfg(test)]
mod tests {
    use deck_health::history::MINUTE_MS;
    use deck_health::wire::{Page, BRIEF_MAX, PAGE_MAX};

    use super::*;

    fn ask(h: &Health, method: &str, params: Value) -> Value {
        let line = json!({ "id": 7, "method": format!("{PREFIX}{method}"), "params": params });
        let reply = answer(Some(h), &line.to_string()).unwrap();
        let mut reply: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(reply["id"], 7);
        match reply["error"].is_null() {
            true => reply["result"].take(),
            false => reply["error"]["code"].take(),
        }
    }

    fn silent() -> Health {
        let h = Health::new();
        h.has_nothing();
        h
    }

    #[test]
    fn only_its_own_methods_are_answered_and_odd_ones_get_an_error() {
        assert!(
            handle(r#"{"id":1,"method":"deck.ask","params":{"a":"deck.health.read"}}"#).is_none()
        );
        assert!(handle("deck.health.read").is_none());
        let h = silent();
        for (method, params) in [
            ("pulse", json!({ "iface": "eth0" })),
            ("pulse", json!({ "iface": 7 })),
            ("pulse", json!([1])),
            ("detail", json!({})),
            ("detail", json!({ "on": 1 })),
            ("read", json!({ "after": -1 })),
            ("read", json!({ "step": "minute" })),
            ("read", json!({ "cols": vec!["cpu_pm"; COLS + 1] })),
        ] {
            let said = ask(&h, method, params.clone());
            assert_eq!(said, "invalid_params", "{method} {params}");
        }
        assert_eq!(ask(&h, "write", json!({})), "unknown_method");
    }

    #[test]
    fn a_server_that_does_not_measure_knows_nothing_and_says_so() {
        let h = silent();
        let brief = ask(&h, "pulse", json!({ "iface": "198.51.100.4" }));
        assert_eq!(brief, json!({ "b": vec![Value::Null; 9] }));
        assert_eq!(
            ask(&h, "detail", json!({ "on": true })),
            json!({ "until": null })
        );
        let page = ask(&h, "read", json!({}));
        assert_eq!(page["kept_from"], Value::Null);
        let page: Page = serde_json::from_value(page).unwrap();
        assert_eq!((page.seq, page.every_ms, page.rows.len()), (0, 0, 0));
        assert!(page.about.is_some());
    }

    #[test]
    fn until_the_files_are_read_a_reader_is_told_to_wait() {
        let h = Health::new();
        assert_eq!(ask(&h, "read", json!({})), json!({ "wait_ms": 500 }));
        assert_eq!(
            ask(&h, "pulse", json!({})),
            json!({ "b": vec![Value::Null; 9] })
        );
    }

    #[test]
    fn all_readers_share_one_rate_and_pay_for_what_they_got() {
        let h = silent();
        // (Small pages: many of them, each less than the most it may be.)
        let mut bytes = 0;
        let wait = (0..1000).find_map(|_| {
            let page = ask(&h, "read", json!({ "max": PAGE_MAX }));
            bytes += page.to_string().len();
            page["wait_ms"].as_u64()
        });
        let wait = wait.expect("somebody has to wait");
        assert!((1..=60_000).contains(&wait), "{wait}");
        assert!((24 * 1024..56 * 1024).contains(&bytes), "{bytes}");
    }

    #[test]
    fn a_page_is_no_larger_than_asked_and_a_brief_no_larger_than_agreed() {
        let h = silent();
        let v = vec![Some(1_234_567); deck_health::wire::node_header().len()];
        for _ in 0..40 {
            // (Rows of one millisecond stay together.)
            std::thread::sleep(std::time::Duration::from_millis(2));
            let row = v.clone();
            lock(h.series.get().unwrap()).put(row, 5000, Vec::new(), &[], None);
        }
        let ask_ = json!({ "step": 0, "max": 5000 });
        let page = ask(&h, "read", ask_).to_string();
        assert!((2000..=5000).contains(&page.len()), "{}", page.len());
        let steps = ask(&h, "read", json!({ "step": MINUTE_MS, "cols": ["cpu_pm"] }));
        assert_eq!(steps["aggs"][0]["v"][0][0], 1_234_567);
        assert!(ask(&h, "pulse", json!({})).to_string().len() <= BRIEF_MAX);
    }
}
