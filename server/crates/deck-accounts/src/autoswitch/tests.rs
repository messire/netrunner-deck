use super::*;
use crate::{HttpRequest, HttpResponse, Paths, USAGE_URL};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const T0: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// One window of a plan: this full until its reset, empty after it.
#[derive(Clone, Copy, Default)]
struct Window {
    pct: f64,
    reset: u64,
}

#[derive(Clone, Default)]
struct Plan {
    five: Window,
    week: Window,
    /// The endpoint answers with this status (and `Retry-After`) instead.
    fails: Option<(u16, Option<u64>)>,
    /// When it was asked for this account.
    asked: Vec<u64>,
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Net {
    now: AtomicU64,
    /// By access token.
    plans: Mutex<HashMap<String, Plan>>,
    /// Happens while the next usage answer is on its way.
    meanwhile: Mutex<Option<Hook>>,
}

/// The usage endpoint of invented accounts.
#[derive(Clone, Default)]
struct Fake(Arc<Net>);

impl Http for Fake {
    fn request(&self, r: HttpRequest) -> Result<HttpResponse, String> {
        if r.url != USAGE_URL {
            return Err("offline".into());
        }
        let hook = self.0.meanwhile.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
        let now = self.0.now.load(Ordering::SeqCst);
        let token = r
            .headers
            .iter()
            .find_map(|(_, v)| v.strip_prefix("Bearer "));
        let mut plans = self.0.plans.lock().unwrap();
        let plan = plans.get_mut(token.unwrap()).unwrap();
        plan.asked.push(now);
        let window = |w: Window| match now < w.reset {
            true => {
                json!({ "utilization": w.pct, "resets_at": format_rfc3339((w.reset / 1000) as i64) })
            }
            false => json!({ "utilization": 0.0, "resets_at": null }),
        };
        let (status, retry_after) = plan.fails.unwrap_or((200, None));
        Ok(HttpResponse {
            status,
            body: json!({ "five_hour": window(plan.five), "seven_day": window(plan.week) })
                .to_string(),
            retry_after,
        })
    }
}

/// A machine with accounts a, b, c (in this order), its login on `a`, a
/// clock the test moves, and what deck-server's loop does on it.
struct World {
    net: Fake,
    paths: Paths,
    accounts: Accounts<Fake>,
    auto: AutoSwitch,
    /// Every login since the start: `a`, then where AUTO-SWITCH went.
    path: String,
    events: Vec<Value>,
}

fn login(paths: &Paths, name: &str) {
    let oauth = json!({ "accessToken": format!("secret-{name}"), "refreshToken": "secret-r", "expiresAt": T0 * 2 });
    let creds = json!({ "claudeAiOauth": oauth });
    crate::write_json(&paths.credentials(), &creds, true).unwrap();
    let who = json!({ "accountUuid": name, "emailAddress": format!("{name}@x") });
    crate::write_json(&paths.global_config, &json!({ "oauthAccount": who }), false).unwrap();
}

impl World {
    fn new() -> World {
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "deck-autoswitch-{}-{}-{}",
            std::process::id(),
            crate::now_ms(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let paths = Paths {
            store: root.join("store"),
            claude_home: root.join(".claude"),
            global_config: root.join(".claude.json"),
        };
        let net = Fake::default();
        net.0.now.store(T0, Ordering::SeqCst);
        let accounts = Accounts::new(paths.clone(), net.clone());
        for name in ["a", "b", "c"] {
            let plan = Plan::default();
            (net.0.plans.lock().unwrap()).insert(format!("secret-{name}"), plan);
            login(&paths, name);
            accounts.list_at(T0 - HOUR).unwrap();
        }
        accounts.switch_if(1, T0 - HOUR, |_| true).unwrap();
        let world = World {
            auto: AutoSwitch::new(&paths.store),
            net,
            paths,
            accounts,
            path: "a".into(),
            events: Vec::new(),
        };
        world.settings(|_| {});
        world
    }

    fn settings(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = Settings {
            order: ["a@x", "b@x", "c@x"].map(String::from).to_vec(),
            ..Settings::default()
        };
        f(&mut s);
        save(&self.auto.settings_path(), &s).unwrap();
    }

    fn now(&self) -> u64 {
        self.net.0.now.load(Ordering::SeqCst)
    }

    fn sleep(&self, ms: u64) {
        self.net.0.now.fetch_add(ms, Ordering::SeqCst);
    }

    fn plan(&self, name: &str, f: impl FnOnce(&mut Plan)) {
        let mut plans = self.net.0.plans.lock().unwrap();
        f(plans.get_mut(&format!("secret-{name}")).unwrap());
    }

    /// The account used up its 5-hour window, which is over at `reset`.
    fn full(&self, name: &str, reset: u64) {
        self.plan(name, |p| p.five = Window { pct: 100.0, reset });
    }

    fn asked(&self, name: &str) -> Vec<u64> {
        let plans = self.net.0.plans.lock().unwrap();
        plans[&format!("secret-{name}")].asked.clone()
    }

    fn check(&mut self) -> Decision {
        let (decision, changed) = self.auto.check(&self.accounts, self.now()).unwrap();
        if let Decision::Move(m) = &decision {
            assert!(changed.unwrap().live_changed);
            self.path.push_str(m.to_email.trim_end_matches("@x"));
        }
        self.events.extend(decision.event(self.now(), 0));
        decision
    }

    /// The server's loop until `end`.
    fn run_to(&mut self, end: u64) {
        while self.now() < end {
            self.check();
            let wait = self.auto.next_check_in(self.now());
            assert!((1..=CHECK_EVERY_MS).contains(&wait));
            self.sleep(wait.min(end - self.now()));
        }
    }

    fn restart(&mut self) {
        self.accounts = Accounts::new(self.paths.clone(), self.net.clone());
        self.auto = AutoSwitch::new(&self.paths.store);
    }

    /// A and B are used up one after the other: the machine is on C.
    fn on_c(a_reset: u64, b_reset: u64) -> World {
        let mut w = World::new();
        w.full("a", a_reset);
        w.run_to(T0 + 5 * MIN);
        assert_eq!(w.path, "ab");
        w.full("b", b_reset);
        w.run_to(T0 + 10 * MIN);
        assert_eq!(w.path, "abc");
        w
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.paths.store.parent().unwrap());
    }
}

#[test]
fn a_restored_account_gets_the_machine_back_at_its_reset() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    assert_eq!(w.path, "abc", "not before");
    w.run_to(reset + 2_000);
    assert_eq!(w.path, "abca", "at once, though C is hardly used");
    let event = w.events.last().unwrap();
    assert_eq!(
        (&event["from"], &event["to"]),
        (&json!("c@x"), &json!("a@x"))
    );
    assert_eq!(event["returned"], true);
    assert_eq!(event["reason"], Reason::Return.text());
    assert_eq!(event["wait_until"], Value::Null);
    let first = w.events.first().unwrap();
    assert_eq!(
        (&first["returned"], &first["to"]),
        (&json!(false), &json!("b@x"))
    );
    assert!(!json!(w.events).to_string().contains("secret"));
    let state = std::fs::read_to_string(w.auto.state_path()).unwrap();
    assert!(!state.contains("secret"));
    // And there it stays, also when B is restored: no going round.
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn accounts_restored_one_after_the_other_are_climbed() {
    let mut w = World::on_c(T0 + 3 * HOUR, T0 + 2 * HOUR);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn accounts_restored_together_lead_straight_to_the_first() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 2 * HOUR);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn the_first_account_stays_while_it_has_room() {
    let mut w = World::new();
    let five = Window {
        pct: 99.0,
        reset: T0 + 4 * HOUR,
    };
    w.plan("a", |p| p.five = five);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "a");
    assert!(w.events.is_empty());
}

#[test]
fn a_window_still_full_keeps_the_account_out() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 30 * DAY);
    let week = Window {
        pct: LIMIT_PCT,
        reset: T0 + 2 * DAY,
    };
    w.plan("a", |p| p.week = week);
    w.run_to(T0 + 2 * DAY);
    assert_eq!(w.path, "abc", "5 hours are free, the week is not");
    w.run_to(T0 + 2 * DAY + 2_000);
    assert_eq!(w.path, "abca");
}

#[test]
fn with_no_account_left_it_waits_for_the_first_reset() {
    let mut w = World::on_c(T0 + 3 * HOUR, T0 + 2 * HOUR);
    w.full("c", T0 + 4 * HOUR);
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "abc");
    let event = w.events.last().unwrap();
    assert_eq!(
        (&event["to"], &event["from"]),
        (&Value::Null, &json!("c@x"))
    );
    let until = event["wait_until"].as_str().and_then(crate::parse_rfc3339);
    assert_eq!(until, Some(((T0 + 2 * HOUR) / 1000) as i64 + 1));
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn an_account_taken_out_is_no_goal() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 3 * HOUR);
    w.settings(|s| s.excluded = vec!["a@x".into()]);
    w.run_to(T0 + 6 * HOUR);
    assert_eq!(w.path, "abcb");
    // Put in again, it is.
    w.settings(|_| {});
    w.run_to(T0 + 7 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn switched_off_nothing_moves_and_nothing_is_asked() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 3 * HOUR);
    w.settings(|s| s.enabled = false);
    let asked = w.asked("a").len();
    w.auto.limit(w.now(), None);
    w.run_to(T0 + 6 * HOUR);
    assert_eq!((w.path.as_str(), w.asked("a").len()), ("abc", asked));
}

#[test]
fn a_new_order_counts_from_the_next_check() {
    let mut w = World::new();
    w.run_to(T0 + 5 * MIN);
    assert_eq!(w.path, "a");
    w.settings(|s| s.order = vec!["c@x".into(), "a@x".into()]);
    w.run_to(T0 + 6 * MIN);
    assert_eq!(w.path, "ac");
    // Not listed: after the listed ones, so no reason to go there.
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ac");
}

#[test]
fn without_a_set_order_the_list_is_the_order() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 4 * HOUR);
    w.settings(|s| s.order.clear());
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn a_refusal_moves_the_machine_whatever_the_figures_say() {
    let mut w = World::new();
    let five = Window {
        pct: 60.0,
        reset: T0 + 2 * HOUR,
    };
    w.plan("a", |p| p.five = five);
    w.run_to(T0 + 5 * MIN);
    w.auto.limit(w.now(), None);
    w.check();
    assert_eq!(w.path, "ab");
    assert_eq!(w.events.last().unwrap()["reason"], Reason::Reported.text());
    // Fresh figures still show room, as they did when it refused: no proof.
    w.run_to(T0 + 2 * HOUR);
    assert_eq!(w.path, "ab");
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "aba", "after the reset they are");
}

#[test]
fn a_refusal_holds_until_the_reset_the_session_named() {
    let mut w = World::new();
    w.check();
    w.auto.limit(w.now(), Some(T0 + 3 * HOUR));
    // The same refusal, said again without the time.
    w.auto.limit(w.now(), None);
    w.run_to(T0 + 3 * HOUR);
    assert_eq!(w.path, "ab");
    w.run_to(T0 + 3 * HOUR + MIN);
    assert_eq!(w.path, "aba");
}

#[test]
fn a_refusal_ends_when_the_figures_were_full_and_are_not_any_more() {
    let mut w = World::new();
    w.check();
    w.auto.limit(w.now(), Some(T0 + 6 * DAY));
    w.full("a", T0 + HOUR);
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ab");
    w.run_to(T0 + 2 * HOUR);
    assert_eq!(w.path, "aba");
}

#[test]
fn accounts_that_all_refuse_are_not_gone_round() {
    let mut w = World::new();
    for name in ["a", "b", "c"] {
        let five = Window {
            pct: 50.0,
            reset: T0 + 4 * HOUR,
        };
        w.plan(name, |p| p.five = five);
    }
    w.check();
    while w.now() < T0 + 4 * HOUR {
        w.auto.limit(w.now(), None);
        w.run_to(w.now() + 3 * MIN);
    }
    assert_eq!(w.path, "abc");
    let until = &w.events.last().unwrap()["wait_until"];
    assert_eq!(
        crate::parse_rfc3339(until.as_str().unwrap()),
        Some(((T0 + 4 * HOUR) / 1000) as i64 + 1)
    );
}

#[test]
fn one_switch_for_reports_that_come_together() {
    let mut w = World::new();
    w.check();
    let now = w.now();
    let moves = std::thread::scope(|s| {
        let one = || {
            w.auto.limit(now, None);
            w.auto.check(&w.accounts, now).unwrap().1.is_some()
        };
        let threads: Vec<_> = (0..8).map(|_| s.spawn(one)).collect();
        let done = threads.into_iter().map(|t| t.join().unwrap());
        done.filter(|moved| *moved).count()
    });
    assert_eq!(moves, 1);
    // One said after the switch counts for B, but only after the pause.
    let list = w.accounts.list_at(now).unwrap();
    assert_eq!(active_email(&list).as_deref(), Some("b@x"));
}

#[test]
fn a_login_changed_meanwhile_is_not_undone() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    w.sleep(1_000);
    // The user signs in as B while the figures for the move to A come.
    let paths = w.paths.clone();
    *w.net.0.meanwhile.lock().unwrap() = Some(Box::new(move || login(&paths, "b")));
    assert_eq!(w.check(), Decision::Stay);
    let list = w.accounts.list_at(w.now()).unwrap();
    assert_eq!(active_email(&list).as_deref(), Some("b@x"));
}

#[test]
fn settings_changed_meanwhile_are_heeded() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    w.sleep(1_000);
    let path = w.auto.settings_path();
    let off = Settings {
        enabled: false,
        ..Settings::default()
    };
    *w.net.0.meanwhile.lock().unwrap() = Some(Box::new(move || save(&path, &off).unwrap()));
    assert_eq!(w.check(), Decision::Stay);
    assert_eq!(w.path, "abc");
}

#[test]
fn a_choice_of_the_user_holds_for_the_pause() {
    let mut w = World::new();
    w.run_to(T0 + 5 * MIN);
    let chosen = w.now();
    w.accounts.switch_if(3, chosen, |_| true).unwrap();
    w.check();
    assert_eq!(w.auto.paused_until(chosen), Some(chosen + PAUSE_MS));
    // Not even a refusal moves it before that.
    w.auto.limit(w.now(), Some(chosen + HOUR));
    w.run_to(chosen + PAUSE_MS);
    assert_eq!(w.path, "a");
    w.check();
    assert_eq!(w.path, "aa", "then the order counts");
}

#[test]
fn the_user_may_go_back_to_an_account_that_refused() {
    let mut w = World::new();
    w.check();
    w.auto.limit(w.now(), Some(T0 + 6 * DAY));
    w.check();
    assert_eq!(w.path, "ab");
    w.accounts.switch_if(1, w.now(), |_| true).unwrap();
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ab", "it stays on A");
}

#[test]
fn a_reset_time_that_passed_is_no_proof() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    // The endpoint does not answer well when the time comes.
    for status in [500, 404] {
        w.plan("a", |p| p.fails = Some((status, None)));
        w.run_to(w.now() + 4 * HOUR);
        assert_eq!(w.path, "abc", "{status}");
    }
    // Or it says that the window goes on after all.
    w.plan("a", |p| p.fails = None);
    w.full("a", T0 + 10 * HOUR);
    w.run_to(T0 + 10 * HOUR);
    assert_eq!(w.path, "abc");
    w.run_to(T0 + 11 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn a_login_that_no_longer_works_is_no_goal() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 30 * DAY);
    w.plan("a", |p| p.fails = Some((401, None)));
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abc");
}

#[test]
fn the_reset_is_asked_about_once_and_not_against_a_refusal() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    // Refused just before the reset, for 10 minutes.
    w.run_to(reset - 5 * MIN);
    w.plan("a", |p| p.fails = Some((429, Some(600))));
    w.run_to(reset - MIN);
    w.plan("a", |p| p.fails = None);
    let refused = *w.asked("a").last().unwrap();
    w.run_to(refused + 600_000);
    assert_eq!(w.asked("a").last(), Some(&refused), "left alone");
    assert_eq!(w.path, "abc");
    w.run_to(refused + 600_000 + CHECK_EVERY_MS + 1);
    assert_eq!(w.path, "abca");

    // With no refusal: at the reset, long before the figures are due.
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    w.run_to(reset + 2_000);
    let mut asked = w.asked("a");
    // The switch itself reads the new login's figures once more.
    asked.dedup();
    assert_eq!(asked.iter().filter(|at| **at >= reset).count(), 1);
    // Otherwise no more than every 3 minutes.
    let idle: Vec<_> = asked.iter().filter(|at| **at < reset).collect();
    assert!(idle.windows(2).skip(4).all(|w| w[1] - w[0] >= 3 * MIN));
}

#[test]
fn after_a_sleep_the_first_check_asks_again() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 4 * HOUR);
    w.check();
    w.sleep(9 * HOUR);
    w.check();
    assert_eq!(w.path, "abca");
    assert_eq!(w.asked("a").last(), Some(&w.now()));
}

#[test]
fn a_restarted_server_goes_on_where_it_was() {
    let mut w = World::new();
    w.check();
    w.auto.limit(w.now(), Some(T0 + 3 * HOUR));
    w.check();
    let pause = w.auto.paused_until(w.now());
    assert!(pause.is_some());
    w.restart();
    assert_eq!(w.auto.paused_until(w.now()), pause);
    w.run_to(T0 + 3 * HOUR);
    assert_eq!(w.path, "ab", "it knows that A refused");
    // Down at the reset: the first check finds it.
    w.sleep(HOUR);
    w.restart();
    w.check();
    assert_eq!(w.path, "aba");
}

#[test]
fn a_clock_set_back_blocks_nothing() {
    let mut w = World::new();
    w.check();
    w.auto.limit(w.now(), Some(T0 + 3 * HOUR));
    w.check();
    w.net.0.now.store(T0 - 30 * DAY, Ordering::SeqCst);
    assert_eq!(w.auto.paused_until(w.now()), None);
    w.run_to(T0 - 30 * DAY + 6 * HOUR);
    assert_eq!(w.path, "aba");
}

#[test]
fn a_list_somebody_asked_for_calls_for_a_check() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 4 * HOUR);
    w.run_to(T0 + 2 * HOUR - MIN);
    let before = w.accounts.list_at(w.now()).unwrap();
    assert!(!w.auto.due(&before, w.now()));
    w.sleep(MIN + 1_000);
    let list = w.accounts.list_at(w.now()).unwrap();
    assert!(w.auto.due(&list, w.now()));
    assert_eq!(w.path, "abc", "it only calls for it");
    w.check();
    // A list from before the switch does not undo what is known since.
    assert!(!w.auto.due(&before, w.now()));
    assert_eq!(w.auto.active().as_deref(), Some("a@x"));
}

/// One entry of `Accounts::list`, figures read at T0.
fn acc(number: u32, email: &str, active: bool, five: f64, week: f64) -> Value {
    json!({ "number": number, "email": email, "active": active, "usageStatus": "ok", "usageAt": T0,
        "usage": { "fiveHour": { "pct": five }, "sevenDay": { "pct": week } } })
}

fn target(accounts: Vec<Value>, s: &Settings) -> Option<u32> {
    match decide(&json!({ "accounts": accounts }), s, &Auto::default(), T0) {
        Decision::Move(m) => Some(m.to),
        _ => None,
    }
}

#[test]
fn only_fresh_and_whole_figures_lead_back() {
    let to = |change: &dyn Fn(&mut Value)| {
        let mut a = acc(1, "a@x", false, 10.0, 10.0);
        change(&mut a);
        target(vec![a, acc(2, "b@x", true, 5.0, 5.0)], &Settings::default())
    };
    let oldest = 210_000;
    assert_eq!(to(&|_| {}), Some(1));
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 - oldest)), Some(1));
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 - oldest - 1)), None);
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 + 1)), None);
    assert_eq!(to(&|a| a["usageAt"] = Value::Null), None);
    for status in ["stale", "error", "relogin", "expired", "http-403"] {
        assert_eq!(to(&|a| a["usageStatus"] = json!(status)), None, "{status}");
    }
    for window in ["fiveHour", "sevenDay"] {
        let full = |a: &mut Value| a["usage"][window]["pct"] = json!(LIMIT_PCT);
        assert_eq!(to(&full), None, "{window}");
        let gone = |a: &mut Value| a["usage"][window] = Value::Null;
        assert_eq!(to(&gone), None, "{window}");
    }
    // Only last known figures: not from now.
    let last = |a: &mut Value| {
        a["lastGoodUsage"] = a["usage"].take();
    };
    assert_eq!(to(&last), None);
}

#[test]
fn at_the_limit_it_takes_the_next_account_not_known_to_be_full() {
    let mut broken = acc(4, "d@x", false, 0.0, 0.0);
    broken["usageStatus"] = json!("relogin");
    let mut unknown = acc(3, "c@x", false, 0.0, 0.0);
    unknown["usage"] = Value::Null;
    unknown["usageStatus"] = json!("error");
    let l = vec![
        acc(1, "a@x", true, 10.0, 100.0),
        acc(2, "b@x", false, 0.0, 0.0),
        unknown,
        broken,
    ];
    let to = |order: &[&str], excluded: &[&str]| {
        let s = Settings {
            enabled: true,
            order: order.iter().map(|e| e.to_string()).collect(),
            excluded: excluded.iter().map(|e| e.to_string()).collect(),
        };
        target(l.clone(), &s)
    };
    assert_eq!(to(&[], &[]), Some(2));
    assert_eq!(to(&["d@x", "c@x", "b@x"], &[]), Some(3));
    assert_eq!(to(&["c@x", "b@x"], &["c@x"]), Some(2));
    assert_eq!(to(&[], &["b@x", "c@x"]), None);
}

#[test]
fn the_active_account_is_checked_within_30_s() {
    assert_eq!(crate::usage_ttl(true), std::time::Duration::from_secs(30));
    assert!(crate::usage_ttl(false) >= crate::usage_ttl(true));
}

#[test]
fn settings_round_trip_and_normalize() {
    let dir = std::env::temp_dir().join(format!(
        "deck-autoswitch-set-{}-{}",
        std::process::id(),
        crate::now_ms()
    ));
    let path = dir.join("auto-switch.json");
    assert_eq!(load(&path), (Settings::default(), false));
    let s = Settings {
        enabled: false,
        order: vec![" B@X ".into(), "b@x".into(), "a@x".into()],
        excluded: vec!["".into()],
    };
    save(&path, &s.normalized()).unwrap();
    let (back, exists) = load(&path);
    assert!(exists);
    assert_eq!(
        back,
        Settings {
            enabled: false,
            order: vec!["b@x".into(), "a@x".into()],
            excluded: vec![]
        }
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
