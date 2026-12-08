//! The subscription check: every documented source of a non-subscription
//! charge refuses, anything unconfirmed is unknown, and nothing secret
//! reaches the verdict.

mod common;

use common::temp_dir;
use deck_runtime::agent::billing::*;
use deck_runtime::agent::probe;
use serde_json::json;

const NOW: u64 = 1_800_000_000_000;

fn auth_ok() -> AuthStatus {
    AuthStatus::parse(&json!({
        "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
        "subscriptionType": "team", "email": "someone@example.com",
        "loginExpiresAt": "2030-01-01T00:00:00.000Z"
    }))
}

fn session_ok() -> SessionFacts {
    let mut s = SessionFacts::default();
    s.observe(&json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{
        "claude_code_version":"2.1.336",
        "account":{"email":"someone@example.com","organization":"Org","subscriptionType":"Claude Team","apiProvider":"firstParty"}
    }}}));
    s.observe(&json!({"type":"system","subtype":"init","apiKeySource":"none","claude_code_version":"2.1.336"}));
    s
}

fn facts() -> BillingFacts {
    let auth = auth_ok();
    BillingFacts {
        extra_usage_confirmed_for: auth.identity.clone(),
        auth: Some(auth),
        session: session_ok(),
        now_ms: NOW,
        ..Default::default()
    }
}

fn mode(f: &BillingFacts) -> BillingMode {
    classify(f).mode
}

#[test]
fn confirmed_subscription_allows_automation() {
    let state = classify(&facts());
    assert_eq!(state.mode, BillingMode::Subscription, "{state:?}");
    assert!(state.allows_automation());
    assert!(state.reasons.is_empty());
    assert_eq!(state.plan.as_deref(), Some("Claude Team"));
    assert_eq!(state.extra_usage, ExtraUsage::Off);
    // The identity is a hash, the address itself is nowhere.
    let text = serde_json::to_string(&state).unwrap();
    assert!(!text.contains("someone@example.com"), "{text}");
    assert!(state.identity.unwrap().starts_with("acct-"));
}

#[test]
fn conflicting_environment_refuses_and_names_only_the_variable() {
    let vars = [
        ("ANTHROPIC_API_KEY", "sk-secret-value"),
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("CLAUDE_CODE_USE_VERTEX", "0"),
        ("PATH", "/bin"),
        ("ANTHROPIC_BASE_URL", ""),
    ];
    let names = env_conflicts(vars);
    assert_eq!(names, vec!["ANTHROPIC_API_KEY", "CLAUDE_CODE_USE_BEDROCK"]);
    let mut f = facts();
    f.env_conflicts = names;
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Refused);
    let text = serde_json::to_string(&state).unwrap();
    assert!(text.contains("ANTHROPIC_API_KEY") && !text.contains("sk-secret-value"));
}

#[test]
fn settings_files_that_switch_billing_refuse() {
    let helper = settings_conflicts("user settings", &json!({"apiKeyHelper": "/bin/get-key"}));
    assert_eq!(helper, vec!["user settings: apiKeyHelper is configured"]);
    let env = settings_conflicts(
        "project settings",
        &json!({"env": {"ANTHROPIC_AUTH_TOKEN": "tok", "FOO": "bar"}}),
    );
    assert_eq!(env, vec!["project settings: env sets ANTHROPIC_AUTH_TOKEN"]);
    assert!(settings_conflicts("x", &json!({"env": {"FOO": "1"}})).is_empty());
    assert_eq!(
        global_config_conflicts(&json!({"primaryApiKey": "sk-1"})).len(),
        1
    );
    assert!(global_config_conflicts(&json!({"oauthAccount": {}})).is_empty());
    let mut f = facts();
    f.settings_conflicts = env;
    assert_eq!(mode(&f), BillingMode::Refused);
}

#[test]
fn sign_in_methods_other_than_the_subscription_refuse() {
    for method in ["api_key", "api_key_helper", "third_party"] {
        let mut f = facts();
        f.auth.as_mut().unwrap().auth_method = Some(method.into());
        assert_eq!(mode(&f), BillingMode::Refused, "{method}");
    }
    let mut f = facts();
    f.auth.as_mut().unwrap().api_provider = Some("bedrock".into());
    assert_eq!(mode(&f), BillingMode::Refused);
    let mut f = facts();
    f.session.init_api_key_source = Some("ANTHROPIC_API_KEY".into());
    assert_eq!(mode(&f), BillingMode::Refused);
    let mut f = facts();
    f.session.account_api_key_source = Some("apiKeyHelper".into());
    assert_eq!(mode(&f), BillingMode::Refused);
}

#[test]
fn a_login_alone_or_no_api_key_alone_does_not_prove_the_subscription() {
    // Signed in, no key anywhere, but the session never reported its plan.
    let mut f = facts();
    f.session = SessionFacts::default();
    assert_eq!(mode(&f), BillingMode::Unknown);
    // The session reports an account without a plan.
    let mut f = facts();
    f.session.account_subscription_type = None;
    assert_eq!(mode(&f), BillingMode::Unknown);
    // auth status unavailable.
    let mut f = facts();
    f.auth = None;
    f.auth_error = Some("could not run".into());
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Unknown);
    assert!(state.reasons.iter().any(|r| r.contains("could not run")));
    // A long-lived token without a reported plan.
    let mut f = facts();
    f.auth.as_mut().unwrap().auth_method = Some("oauth_token".into());
    f.session.account_subscription_type = None;
    assert_eq!(mode(&f), BillingMode::Unknown);
}

#[test]
fn expired_or_missing_login_refuses() {
    let mut f = facts();
    f.auth.as_mut().unwrap().login_expires_at_ms = Some(NOW - 1);
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Refused);
    assert!(state.reasons.iter().any(|r| r.contains("expired")));
    let mut f = facts();
    f.auth = Some(AuthStatus::parse(
        &json!({"loggedIn": false, "authMethod": "none"}),
    ));
    assert_eq!(mode(&f), BillingMode::Refused);
}

#[test]
fn unsupported_or_unknown_agent_version() {
    let mut f = facts();
    f.session.agent_version = Some("2.0.10".into());
    assert_eq!(mode(&f), BillingMode::Refused);
    f.session.agent_version = Some("next".into());
    assert_eq!(mode(&f), BillingMode::Unknown);
    f.session.agent_version = None;
    assert_eq!(mode(&f), BillingMode::Unknown);
    f.session.agent_version = Some("2.1.295".into());
    assert_eq!(mode(&f), BillingMode::Subscription);
}

#[test]
fn account_change_refuses() {
    let mut f = facts();
    f.expected_identity = Some(identity_of("other@example.com", None));
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Refused);
    assert!(state.reasons.iter().any(|r| r.contains("changed")));
    // The confirmation of usage credits belongs to the old account too.
    let mut f = facts();
    f.extra_usage_confirmed_for = Some(identity_of("other@example.com", None));
    assert_eq!(classify(&f).extra_usage, ExtraUsage::Unknown);
    assert_eq!(mode(&f), BillingMode::Unknown);
}

#[test]
fn usage_credits_unconfirmed_or_on_block_automation() {
    let mut f = facts();
    f.extra_usage_confirmed_for = None;
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Unknown);
    assert_eq!(state.extra_usage, ExtraUsage::Unknown);

    let mut f = facts();
    f.session.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.9,"overageEnabled":true}}));
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Refused);
    assert_eq!(state.extra_usage, ExtraUsage::On);

    let mut f = facts();
    f.session.observe(
        &json!({"type":"result","subtype":"success","usage":{"fallback_credit":{"amount":1}}}),
    );
    assert_eq!(mode(&f), BillingMode::Refused);
}

#[test]
fn limit_reached_reports_the_reset_time_only_when_given() {
    let mut f = facts();
    f.session.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1_800_003_600u64}}));
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::LimitReached);
    assert_eq!(state.resets_at_ms, Some(1_800_003_600_000));
    assert!(
        state.reasons[0].contains("2027-01-15T"),
        "{:?}",
        state.reasons
    );
    assert!(!state.allows_automation());

    let mut f = facts();
    f.session
        .observe(&json!({"type":"assistant","error":"rate_limit","message":{"content":[]}}));
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::LimitReached);
    assert_eq!(state.resets_at_ms, None);
    assert!(state.reasons[0].contains("reset time unknown"));

    // A purchase prompt is a reached limit, never a reason to buy.
    let mut f = facts();
    f.session.observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"rejected","errorCode":"credits_required"}}));
    assert_eq!(mode(&f), BillingMode::LimitReached);

    // The limit clears when the service says so again.
    f.session
        .observe(&json!({"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}));
    assert_eq!(mode(&f), BillingMode::Subscription);

    // A refusal outranks a reached limit.
    let mut f = facts();
    f.session.limit_reached = true;
    f.env_conflicts = vec!["ANTHROPIC_API_KEY".into()];
    assert_eq!(mode(&f), BillingMode::Refused);
}

#[test]
fn dates_and_versions() {
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_iso_ms("2026-12-22T04:30:01.113Z"),
        Some(1797913801113)
    );
    let t = parse_iso_ms("2026-12-22T04:30:01.113Z").unwrap();
    assert_eq!(format_iso(t), "2026-12-22T04:30:01Z");
    assert_eq!(
        parse_iso_ms("2024-02-29T23:59:59Z")
            .map(format_iso)
            .as_deref(),
        Some("2024-02-29T23:59:59Z")
    );
    assert_eq!(parse_iso_ms("not a date"), None);
    assert_eq!(parse_iso_ms("2026-13-01T00:00:00Z"), None);
    assert_eq!(parse_version("2.1.336 (Claude Code)"), Some((2, 1, 336)));
    assert_eq!(parse_version("2.1"), None);
}

#[test]
fn config_files_follow_the_config_dir_and_stop_at_the_repository_root() {
    let root = temp_dir("cfg-files");
    let home = root.join("home");
    let repo = home.join("repo");
    let project = repo.join("sub");
    std::fs::create_dir_all(project.join(".claude")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::create_dir_all(home.join(".claude")).unwrap();

    let files = probe::config_files(&home, None, &project);
    let paths: Vec<_> = files.iter().map(|f| f.path.clone()).collect();
    assert!(paths.contains(&home.join(".claude").join("settings.json")));
    assert!(paths.contains(&home.join(".claude.json")));
    assert!(paths.contains(&project.join(".claude").join("settings.local.json")));
    assert!(paths.contains(&repo.join(".claude").join("settings.json")));
    assert!(!paths
        .iter()
        .any(|p| p.starts_with(&root) && !p.starts_with(&home)));

    std::fs::write(
        repo.join(".claude").join("settings.json"),
        r#"{"env":{"ANTHROPIC_API_KEY":"x"}}"#,
    )
    .unwrap();
    std::fs::write(
        project.join(".claude").join("settings.local.json"),
        "{broken",
    )
    .unwrap();
    std::fs::write(home.join(".claude.json"), r#"{"primaryApiKey":"sk"}"#).unwrap();
    let (conflicts, unreadable) = probe::config_conflicts(&files);
    assert!(
        conflicts.contains(&"project settings: env sets ANTHROPIC_API_KEY".to_string()),
        "{conflicts:?}"
    );
    assert!(conflicts.iter().any(|c| c.contains("saved by /login")));
    assert_eq!(unreadable, vec!["local project settings is not valid JSON"]);
    assert!(!format!("{conflicts:?}").contains("\"sk\""));

    let custom = root.join("cfg");
    let files = probe::config_files(&home, Some(&custom), &project);
    assert!(files.iter().any(|f| f.path == custom.join("settings.json")));
    assert!(!files.iter().any(|f| f.path == home.join(".claude.json")));
}

// ---- the account ledger and the facts deck-server adds ----

use deck_runtime::agent::ledger::{Ledger, LedgerEntry, Standing};

#[test]
fn a_session_on_another_account_than_the_login_is_refused() {
    let mut f = facts();
    f.auth = Some(AuthStatus::parse(&json!({
        "loggedIn": true, "authMethod": "claude.ai", "apiProvider": "firstParty",
        "subscriptionType": "team", "email": "other@example.com",
        "loginExpiresAt": "2030-01-01T00:00:00.000Z"
    })));
    f.extra_usage_confirmed_for = f.auth.as_ref().unwrap().identity.clone();
    let state = classify(&f);
    assert_eq!(state.mode, BillingMode::Refused);
    assert!(
        state.reasons.iter().any(|r| r.contains("another account")),
        "{state:?}"
    );
}

#[test]
fn an_unknown_session_folder_is_unknown() {
    let mut f = facts();
    f.project_unknown = Some("the session's folder is not known".into());
    assert_eq!(mode(&f), BillingMode::Unknown);
}

#[test]
fn signals_are_read_from_single_events() {
    let ev = |info: serde_json::Value| json!({"type":"rate_limit_event","rate_limit_info": info});
    assert_eq!(
        signals_of(&ev(
            json!({"status":"allowed_warning","overageEnabled":true})
        )),
        vec![Signal::CreditsOn, Signal::Allowed]
    );
    assert_eq!(
        signals_of(&ev(
            json!({"status":"rejected","resetsAt":1_900_000_000u64})
        )),
        vec![Signal::Limit {
            resets_at_ms: Some(1_900_000_000_000)
        }]
    );
    assert_eq!(
        signals_of(
            &json!({"type":"result","subtype":"success","usage":{"fallback_credit":{"amount":1}}})
        ),
        vec![Signal::Paid {
            detail: "the agent reported a paid fallback for this turn".into()
        }]
    );
    assert!(signals_of(&json!({"type":"assistant","message":{}})).is_empty());
    let init = json!({"type":"control_response","response":{"subtype":"success","request_id":"deck-init","response":{"account":{"email":"Someone@Example.com"}}}});
    assert_eq!(
        account_of(&init),
        Some(identity_of("someone@example.com", None))
    );
}

fn standing_facts(st: Standing) -> BillingFacts {
    let mut f = facts();
    f.extra_usage_confirmed_for = None;
    f.standing = Some(st);
    f
}

#[test]
fn the_ledger_keeps_signals_per_account_and_across_reopen() {
    let dir = temp_dir("ledger");
    let me = identity_of("someone@example.com", None);
    let other = identity_of("other@example.com", None);
    {
        let mut l = Ledger::open(&dir).unwrap();
        assert!(!l.standing(&me, NOW).credits_confirmed_off);
        assert_eq!(
            mode(&standing_facts(l.standing(&me, NOW))),
            BillingMode::Unknown
        );

        l.append(LedgerEntry::Ack {
            identity: me.clone(),
            off: true,
        })
        .unwrap();
        assert_eq!(
            mode(&standing_facts(l.standing(&me, NOW))),
            BillingMode::Subscription
        );

        // Any session of the account reports credits on: refused, and the
        // confirmation no longer counts.
        l.signal(&me, "w1:p2", Signal::CreditsOn).unwrap();
        let st = l.standing(&me, NOW);
        assert!(!st.credits_confirmed_off);
        let state = classify(&standing_facts(st));
        assert_eq!(state.mode, BillingMode::Refused);
        assert_eq!(state.extra_usage, ExtraUsage::On);
        // Another account is not touched.
        assert!(l.standing(&other, NOW).refused.is_empty());
    }
    // Remembered after a restart, whatever the stream buffer holds now.
    let mut l = Ledger::open(&dir).unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Refused
    );
    // The user turns them off and confirms again.
    l.append(LedgerEntry::Ack {
        identity: me.clone(),
        off: true,
    })
    .unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Subscription
    );

    // A paid fallback refuses until confirmed again.
    l.signal(
        &me,
        "w1:p1",
        Signal::Paid {
            detail: "paid fallback".into(),
        },
    )
    .unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Refused
    );
    l.append(LedgerEntry::Ack {
        identity: me.clone(),
        off: true,
    })
    .unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Subscription
    );
}

#[test]
fn a_reached_limit_holds_the_account_until_reset_or_allowed() {
    let dir = temp_dir("ledger-limit");
    let me = identity_of("someone@example.com", None);
    let mut l = Ledger::open(&dir).unwrap();
    l.append(LedgerEntry::Ack {
        identity: me.clone(),
        off: true,
    })
    .unwrap();

    l.signal(
        &me,
        "w1:p1",
        Signal::Limit {
            resets_at_ms: Some(NOW + 60_000),
        },
    )
    .unwrap();
    let state = classify(&standing_facts(l.standing(&me, NOW)));
    assert_eq!(state.mode, BillingMode::LimitReached);
    assert_eq!(state.resets_at_ms, Some(NOW + 60_000));
    // After the reset time the next turn may go (the agent says if not).
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW + 60_000))),
        BillingMode::Subscription
    );

    // A new episode with no reset time: held until a session says allowed
    // or the user clears it.
    l.signal(&me, "w1:p1", Signal::Allowed).unwrap();
    l.signal(&me, "w1:p1", Signal::Limit { resets_at_ms: None })
        .unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW + 10_000_000))),
        BillingMode::LimitReached
    );
    l.signal(&me, "w1:p2", Signal::Allowed).unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Subscription
    );
    l.signal(&me, "w1:p1", Signal::Limit { resets_at_ms: None })
        .unwrap();
    l.append(LedgerEntry::LimitCleared {
        identity: me.clone(),
    })
    .unwrap();
    assert_eq!(
        mode(&standing_facts(l.standing(&me, NOW))),
        BillingMode::Subscription
    );

    // A repeated "allowed" changes nothing and is not written.
    let before = std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap()
        .lines()
        .count();
    l.signal(&me, "w1:p1", Signal::Allowed).unwrap();
    let after = std::fs::read_to_string(dir.join("journal.jsonl"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(before, after);
}
