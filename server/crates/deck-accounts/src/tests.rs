use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// Answers by URL; records every request.
#[derive(Default)]
struct Fake {
    answers: Mutex<HashMap<String, Vec<HttpResponse>>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl Fake {
    fn answer(&self, url: &str, status: u16, body: Value) {
        self.answers
            .lock()
            .unwrap()
            .entry(url.into())
            .or_default()
            .push(HttpResponse {
                status,
                body: body.to_string(),
                retry_after: None,
            });
    }
    fn seen(&self) -> Vec<HttpRequest> {
        self.seen.lock().unwrap().clone()
    }
}

impl Http for &Fake {
    fn request(&self, request: HttpRequest) -> std::result::Result<HttpResponse, String> {
        self.seen.lock().unwrap().push(request.clone());
        let mut answers = self.answers.lock().unwrap();
        let list = answers.get_mut(&request.url).ok_or("offline")?;
        if list.len() > 1 {
            Ok(list.remove(0))
        } else {
            list.first().cloned().ok_or_else(|| "offline".to_string())
        }
    }
}

fn temp_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "deck-accounts-test-{}-{}-{}",
        std::process::id(),
        now_ms(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn paths() -> Paths {
    let root = temp_dir();
    Paths {
        store: root.join("store"),
        claude_home: root.join(".claude"),
        global_config: root.join(".claude.json"),
    }
}

fn live_login(p: &Paths, uuid: &str, email: &str, access: &str) {
    write_json(
        &p.credentials(),
        &json!({
            "claudeAiOauth": { "accessToken": access, "refreshToken": format!("r-{access}"), "expiresAt": now_ms() + 3_600_000 },
            "mcpOAuth": { "keep": "me" },
        }),
        true,
    )
    .unwrap();
    let mut config = read_json(&p.global_config)
        .unwrap()
        .unwrap_or_else(|| json!({ "theme": "dark" }));
    config["oauthAccount"] =
        json!({ "accountUuid": uuid, "emailAddress": email, "organizationName": "Org" });
    write_json(&p.global_config, &config, false).unwrap();
}

fn usage_body(five: f64) -> Value {
    json!({
        "five_hour": { "utilization": five, "resets_at": "2099-01-01T00:00:00+00:00" },
        "seven_day": { "utilization": 25.0, "resets_at": null },
        "limits": [{ "scope": { "model": { "display_name": "Fable" } }, "percent": 3.0 }],
    })
}

#[test]
fn rfc3339_and_countdown() {
    assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_rfc3339("2026-12-01T00:59:59.749287+00:00"),
        Some(1_796_086_799)
    );
    assert_eq!(
        parse_rfc3339("2026-12-01T02:59:59+02:00"),
        Some(1_796_086_799)
    );
    assert_eq!(parse_rfc3339("nope"), None);
    let at = "1970-01-07T04:30:00Z";
    assert_eq!(countdown(at, 0).as_deref(), Some("6d 4h"));
    assert_eq!(countdown(at, 6 * 86400).as_deref(), Some("4h 30m"));
    assert_eq!(
        countdown(at, 6 * 86400 + 4 * 3600 + 20 * 60).as_deref(),
        Some("10m")
    );
    assert_eq!(countdown(at, i64::MAX / 2).as_deref(), Some("0m"));
}

#[test]
fn usage_has_cswap_shape() {
    let u = normalize_usage(&usage_body(12.5), 0).unwrap();
    assert_eq!(u["fiveHour"]["pct"], 12.5);
    assert!(u["fiveHour"]["countdown"].is_string());
    assert_eq!(u["sevenDay"]["pct"], 25.0);
    assert!(u["sevenDay"].get("countdown").is_none());
    assert_eq!(u["scoped"][0]["name"], "Fable");
    assert_eq!(normalize_usage(&json!({}), 0), None);
}

#[test]
fn pasted_codes() {
    assert_eq!(
        parse_pasted_code(" abc#st ").unwrap(),
        ("abc".into(), Some("st".into()))
    );
    assert_eq!(parse_pasted_code("abc").unwrap(), ("abc".into(), None));
    assert_eq!(
        parse_pasted_code("https://platform.claude.com/oauth/code/callback?code=a%2Bb&state=s1")
            .unwrap(),
        ("a+b".into(), Some("s1".into()))
    );
    assert!(parse_pasted_code("  ").is_err());
    assert!(parse_pasted_code("#st").is_err());
}

#[test]
fn authorize_url_is_claudes_manual_flow() {
    let url = authorize_url(&code_challenge("verifier"), "the-state");
    assert!(url.starts_with("https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c250a-"));
    assert!(
        url.contains("redirect_uri=https%3A%2F%2Fplatform.claude.com%2Foauth%2Fcode%2Fcallback")
    );
    assert!(url.contains("scope=org%3Acreate_api_key%20user%3Aprofile%20user%3Ainference"));
    assert!(url.contains("code_challenge_method=S256&state=the-state"));
    // RFC 7636 appendix B.
    assert_eq!(
        code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn curl_config_escapes_and_parses() {
    let req = HttpRequest::post_json("https://x.example/t", &json!({"a":"b\"c\\d"})).bearer("tok");
    let cfg = http::curl_config(&req);
    assert!(cfg.contains("url = \"https://x.example/t\"\n"));
    assert!(cfg.contains("header = \"Authorization: Bearer tok\"\n"));
    assert!(cfg.contains(r#"data-binary = "{\"a\":\"b\\\"c\\\\d\"}""#));
    assert!(cfg.contains("%header{retry-after}"));
    assert_eq!(
        http::parse_curl_output("{\"x\":1}\n\n200"),
        Some(HttpResponse {
            status: 200,
            body: "{\"x\":1}".into(),
            retry_after: None,
        })
    );
    assert_eq!(
        http::parse_curl_output("{}\n120\n429").unwrap().retry_after,
        Some(120)
    );
    assert_eq!(http::parse_curl_output("\n\n000"), None);
}

#[test]
fn a_live_login_is_adopted_with_usage() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(40.0));
    let accounts = Accounts::new(p.clone(), &fake);
    // Nothing yet.
    let empty = accounts.list().unwrap();
    assert_eq!(empty["signedIn"], false);
    assert_eq!(empty["accounts"], json!([]));
    live_login(&p, "u1", "one@example.com", "a1");
    let list = accounts.list().unwrap();
    assert_eq!(list["signedIn"], true);
    assert_eq!(list["activeAccountNumber"], 1);
    let a = &list["accounts"][0];
    assert_eq!(
        (a["email"].as_str(), a["active"].as_bool()),
        (Some("one@example.com"), Some(true))
    );
    assert_eq!(a["usageStatus"], "ok");
    assert_eq!(a["usage"]["fiveHour"]["pct"], 40.0);
    let usage_asks = || {
        fake.seen()
            .into_iter()
            .filter(|r| r.url == USAGE_URL)
            .count()
    };
    let seen: Vec<_> = fake
        .seen()
        .into_iter()
        .filter(|r| r.url == USAGE_URL)
        .collect();
    assert!(seen[0]
        .headers
        .contains(&("Authorization".into(), "Bearer a1".into())));
    // Cached: no second request.
    accounts.list().unwrap();
    assert_eq!(usage_asks(), 1);
}

#[test]
fn switching_saves_the_old_tokens_and_writes_the_new_login() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(1.0));
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    live_login(&p, "u2", "two@example.com", "a2");
    let list = accounts.list().unwrap();
    assert_eq!(list["activeAccountNumber"], 2);
    // Claude refreshed account 2's token in place.
    live_login(&p, "u2", "two@example.com", "a2-rotated");

    let changed = accounts.switch(1).unwrap();
    assert!(changed.live_changed);
    assert_eq!(changed.result["activeAccountNumber"], 1);
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(creds["claudeAiOauth"]["accessToken"], "a1");
    assert_eq!(creds["mcpOAuth"]["keep"], "me", "other credentials stay");
    let config = read_json(&p.global_config).unwrap().unwrap();
    assert_eq!(config["oauthAccount"]["accountUuid"], "u1");
    assert_eq!(config["theme"], "dark", "the rest of the config stays");
    let slot2 = read_json(&accounts.slot_path(2)).unwrap().unwrap();
    assert_eq!(slot2["claudeAiOauth"]["accessToken"], "a2-rotated");

    assert!(!accounts.switch(1).unwrap().live_changed);
    assert!(accounts.switch(9).is_err());
    assert!(accounts.remove(1).is_err(), "the active account stays");
    let after = accounts.remove(2).unwrap();
    assert_eq!(after["accounts"].as_array().unwrap().len(), 1);
}

#[test]
fn an_inactive_expired_token_is_refreshed_for_its_usage() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(5.0));
    fake.answer(USAGE_URL, 200, usage_body(5.0));
    fake.answer(USAGE_URL, 200, usage_body(20.0));
    fake.answer(
        TOKEN_URL,
        200,
        json!({ "access_token": "a1-new", "refresh_token": "r-a1-new", "expires_in": 28800 }),
    );
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    live_login(&p, "u2", "two@example.com", "a2");
    accounts.list().unwrap();
    // Account 1 is inactive now; make its stored token expired.
    let mut slot1 = read_json(&accounts.slot_path(1)).unwrap().unwrap();
    slot1["claudeAiOauth"]["expiresAt"] = json!(1);
    slot1["claudeAiOauth"]["subscriptionType"] = json!("max");
    write_json(&accounts.slot_path(1), &slot1, true).unwrap();
    for c in accounts.usage.lock().unwrap().values_mut() {
        c.asked_ms = None;
    }
    let list = accounts.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "ok");
    assert_eq!(list["accounts"][0]["usage"]["fiveHour"]["pct"], 20.0);
    let slot1 = read_json(&accounts.slot_path(1)).unwrap().unwrap();
    assert_eq!(slot1["claudeAiOauth"]["accessToken"], "a1-new");
    assert_eq!(slot1["claudeAiOauth"]["refreshToken"], "r-a1-new");
    assert_eq!(slot1["claudeAiOauth"]["subscriptionType"], "max", "kept");
    let refresh = fake
        .seen()
        .into_iter()
        .find(|r| r.url == TOKEN_URL)
        .unwrap();
    let body: Value = serde_json::from_str(refresh.body.as_deref().unwrap()).unwrap();
    assert_eq!(body["grant_type"], "refresh_token");
    assert_eq!(body["refresh_token"], "r-a1");
    assert!(fake.seen().iter().any(|r| r.url == USAGE_URL
        && r.headers
            .contains(&("Authorization".into(), "Bearer a1-new".into()))));
    // The live login (account 2) is untouched.
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(creds["claudeAiOauth"]["accessToken"], "a2");
}

#[test]
fn an_active_expired_token_is_left_to_claude_code() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(5.0));
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    let mut creds = read_json(&p.credentials()).unwrap().unwrap();
    creds["claudeAiOauth"]["expiresAt"] = json!(1);
    write_json(&p.credentials(), &creds, true).unwrap();
    let list = accounts.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "expired");
    assert!(fake.seen().iter().all(|r| r.url != TOKEN_URL));
}

#[test]
fn too_many_requests_backs_off_and_keeps_the_last_figures() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(40.0));
    fake.answers
        .lock()
        .unwrap()
        .get_mut(USAGE_URL)
        .unwrap()
        .push(HttpResponse {
            status: 429,
            body: String::new(),
            retry_after: Some(600),
        });
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    assert_eq!(accounts.list().unwrap()["accounts"][0]["usageStatus"], "ok");
    let asked = || fake.seen().iter().filter(|r| r.url == USAGE_URL).count();
    let expire = || {
        for c in accounts.usage.lock().unwrap().values_mut() {
            c.asked_ms = None;
        }
    };
    expire();
    let list = accounts.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "stale");
    assert_eq!(list["accounts"][0]["usage"]["fiveHour"]["pct"], 40.0);
    assert_eq!(asked(), 2);
    // Within Retry-After the endpoint is not asked, whatever the TTL says.
    expire();
    let list = accounts.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "stale");
    assert_eq!(asked(), 2);
    // A restarted server shows the saved figures while the endpoint refuses.
    let restarted = Accounts::new(p.clone(), &fake);
    let list = restarted.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "stale");
    assert_eq!(list["accounts"][0]["usage"]["fiveHour"]["pct"], 40.0);
}

#[test]
fn usage_backoff_doubles_and_honours_retry_after() {
    let s = Duration::from_secs;
    assert_eq!(usage_backoff(1, None, true), s(60));
    assert_eq!(usage_backoff(2, None, true), s(120));
    assert_eq!(usage_backoff(3, None, false), s(240));
    assert_eq!(usage_backoff(1, None, false), s(180), "never below the TTL");
    assert_eq!(usage_backoff(30, None, true), s(1800));
    assert_eq!(usage_backoff(1, Some(400), true), s(400));
    assert_eq!(usage_backoff(1, Some(5), true), s(30));
    assert_eq!(usage_backoff(1, Some(3600), true), s(3600));
    assert_eq!(usage_backoff(1, Some(99_999), true), s(7200));
}

#[test]
fn sign_in_exchanges_the_pasted_code_and_becomes_the_login() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(
        TOKEN_URL,
        200,
        json!({ "access_token": "acc", "refresh_token": "ref", "expires_in": 28800, "scope": "user:inference user:profile" }),
    );
    fake.answer(
        PROFILE_URL,
        200,
        json!({ "account": { "uuid": "u9", "email": "nine@example.com" }, "organization": { "uuid": "o9", "name": "Nine", "organization_type": "claude_max" } }),
    );
    fake.answer(USAGE_URL, 200, usage_body(0.0));
    let accounts = Accounts::new(p.clone(), &fake);
    let start = accounts.login_start().unwrap();
    let id = start["login_id"].as_str().unwrap().to_string();
    let url = start["url"].as_str().unwrap();
    let state = url.split("state=").nth(1).unwrap().to_string();
    assert!(accounts
        .login_finish(&id, "code#other-state", false)
        .is_err());
    let done = accounts
        .login_finish(&id, &format!("the-code#{state}"), false)
        .unwrap();
    assert!(done.live_changed, "the first account becomes the login");
    assert_eq!(done.result["added"], 1);
    assert_eq!(done.result["signedIn"], true);
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(creds["claudeAiOauth"]["accessToken"], "acc");
    assert_eq!(creds["claudeAiOauth"]["subscriptionType"], "max");
    assert_eq!(
        creds["claudeAiOauth"]["scopes"],
        json!(["user:inference", "user:profile"])
    );
    let config = read_json(&p.global_config).unwrap().unwrap();
    assert_eq!(config["oauthAccount"]["emailAddress"], "nine@example.com");
    assert_eq!(config["oauthAccount"]["organizationName"], "Nine");
    let exchange = fake
        .seen()
        .into_iter()
        .find(|r| r.url == TOKEN_URL)
        .unwrap()
        .body
        .unwrap();
    let exchange: Value = serde_json::from_str(&exchange).unwrap();
    assert_eq!(exchange["grant_type"], "authorization_code");
    assert_eq!(exchange["code"], "the-code");
    assert_eq!(exchange["redirect_uri"], MANUAL_REDIRECT_URL);
    assert_eq!(exchange["state"], state.as_str());
    assert!(exchange["code_verifier"].as_str().unwrap().len() >= 43);
    // A sign-in is used once.
    assert!(accounts
        .login_finish(&id, &format!("the-code#{state}"), false)
        .is_err());
}

#[test]
fn a_second_sign_in_is_added_without_taking_over() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(
        TOKEN_URL,
        200,
        json!({ "access_token": "acc2", "refresh_token": "ref2" }),
    );
    fake.answer(
        PROFILE_URL,
        200,
        json!({ "account": { "uuid": "u2", "email": "two@example.com" } }),
    );
    fake.answer(USAGE_URL, 200, usage_body(0.0));
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    let start = accounts.login_start().unwrap();
    let done = accounts
        .login_finish(start["login_id"].as_str().unwrap(), "just-a-code", false)
        .unwrap();
    assert!(!done.live_changed);
    assert_eq!(done.result["activeAccountNumber"], 1);
    assert_eq!(done.result["accounts"].as_array().unwrap().len(), 2);
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(creds["claudeAiOauth"]["accessToken"], "a1");
}

#[test]
fn typed_folders_stay_in_the_home() {
    let home = temp_dir().join("home").join("me");
    std::fs::create_dir_all(&home).unwrap();
    let r = |s: &str| resolve_in_home(s, &home);
    let want = home.join("repos");
    for typed in [
        "repos",
        "/repos",
        "~/repos",
        " repos/ ",
        "./repos",
        "a/../repos",
    ] {
        assert_eq!(r(typed).unwrap(), want, "{typed}");
    }
    // Already under the home: as it is, never home/home/...
    assert_eq!(r(&want.to_string_lossy()).unwrap(), want);
    assert_eq!(
        r(&home.join("x").join("y").to_string_lossy()).unwrap(),
        home.join("x").join("y")
    );
    assert_eq!(r("~").unwrap(), home);
    assert!(r("../other").is_err());
    assert!(r("repos/../../x").is_err());
    #[cfg(unix)]
    {
        let outside = temp_dir();
        std::os::unix::fs::symlink(&outside, home.join("link")).unwrap();
        assert!(r("link/x").is_err());
    }
}

#[test]
fn folders_are_checked_and_created() {
    let base = temp_dir();
    // On Windows paths are taken as they are; on Unix they land in HOME,
    // which a test must not write to, so only the Windows behaviour is
    // exercised end to end here (resolve_in_home covers Unix).
    if cfg!(windows) {
        let missing = base.join("a").join("b");
        let state = folder_state(&missing.to_string_lossy()).unwrap();
        assert_eq!(
            (state["exists"].as_bool(), state["dir"].as_bool()),
            (Some(false), Some(false))
        );
        let made = make_folder(&missing.to_string_lossy()).unwrap();
        assert_eq!(
            (made["exists"].as_bool(), made["dir"].as_bool()),
            (Some(true), Some(true))
        );
        assert!(missing.is_dir());
        let file = base.join("f.txt");
        std::fs::write(&file, "x").unwrap();
        let state = folder_state(&file.to_string_lossy()).unwrap();
        assert_eq!(
            (state["exists"].as_bool(), state["dir"].as_bool()),
            (Some(true), Some(false))
        );
        assert!(make_folder("relative/path").is_err());
    }
    assert!(folder_state("  ").is_err());
    assert_eq!(expand_home("/x"), PathBuf::from("/x"));
    assert_ne!(expand_home("~/x"), PathBuf::from("~/x"));
}

#[test]
fn known_folders_are_claudes_projects_that_exist() {
    let p = paths();
    let root = p.store.parent().unwrap().to_path_buf();
    let repo = root.join("work").join("repo");
    let plain = root.join("work").join("notes");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    let gone = root.join("gone");
    let mut projects = serde_json::Map::new();
    for d in [&plain, &repo, &gone] {
        projects.insert(d.to_string_lossy().into_owned(), json!({}));
    }
    write_json(&p.global_config, &json!({ "projects": projects }), false).unwrap();
    let list = known_folders(&p);
    let names: Vec<&str> = list.iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["repo", "notes"]);
    assert_eq!(list[0]["git"], true);
    assert_eq!(list[1]["git"], false);
    assert!(known_folders(&paths()).is_empty());
}

fn profile_of(uuid: &str) -> Value {
    json!({ "account": { "uuid": uuid, "email": "x@example.com" } })
}

#[test]
fn another_accounts_tokens_written_live_go_to_their_own_slot() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(1.0));
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    live_login(&p, "u2", "two@example.com", "a2");
    accounts.list().unwrap();
    assert!(accounts.switch(1).unwrap().live_changed);
    // A `claude` still running as account 2 refreshes its login and writes
    // it into Claude Code's credentials, under account 1's identity.
    fake.answer(PROFILE_URL, 200, profile_of("u2"));
    let mut creds = read_json(&p.credentials()).unwrap().unwrap();
    creds["claudeAiOauth"]["accessToken"] = json!("a2-stray");
    creds["claudeAiOauth"]["refreshToken"] = json!("r-a2-stray");
    write_json(&p.credentials(), &creds, true).unwrap();

    let list = accounts.list().unwrap();
    assert_eq!(list["activeAccountNumber"], 1);
    let slot1 = read_json(&accounts.slot_path(1)).unwrap().unwrap();
    let slot2 = read_json(&accounts.slot_path(2)).unwrap().unwrap();
    assert_eq!(
        slot1["claudeAiOauth"]["accessToken"], "a1",
        "account 1 keeps its own"
    );
    assert_eq!(
        slot2["claudeAiOauth"]["accessToken"], "a2-stray",
        "the fresh tokens are account 2's"
    );
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(
        creds["claudeAiOauth"]["accessToken"], "a1",
        "the chosen login is back"
    );
}

/// Two accounts, the first one active, and tokens in Claude Code's file that
/// this server did not write there.
fn with_new_live_tokens(fake: &Fake, access: &str) -> (Paths, impl Fn(&str) -> Value) {
    let p = paths();
    let accounts = Accounts::new(p.clone(), fake);
    live_login(&p, "u2", "two@example.com", "a2");
    accounts.list().unwrap();
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    let mut creds = read_json(&p.credentials()).unwrap().unwrap();
    creds["claudeAiOauth"]["accessToken"] = json!(access);
    creds["claudeAiOauth"]["refreshToken"] = json!(format!("r-{access}"));
    write_json(&p.credentials(), &creds, true).unwrap();
    // `one` is slot 2: the account that was seen last.
    let at = p.clone();
    let token = move |of: &str| {
        let path = match of {
            "live" => at.credentials(),
            "one" => at.store.join("slot-2.json"),
            _ => at.store.join("slot-1.json"),
        };
        read_json(&path).unwrap().unwrap()["claudeAiOauth"]["accessToken"].clone()
    };
    (p, token)
}

fn asked(fake: &Fake, access: &str) -> usize {
    let bearer = ("Authorization".to_string(), format!("Bearer {access}"));
    let seen = fake.seen();
    let of = seen.iter().filter(|r| r.url == PROFILE_URL);
    of.filter(|r| r.headers.contains(&bearer)).count()
}

#[test]
fn tokens_of_an_unknown_owner_wait_until_the_profile_tells() {
    let fake = Fake::default();
    let (p, token) = with_new_live_tokens(&fake, "a2-stray");
    fake.answer(PROFILE_URL, 503, json!({}));
    fake.answer(PROFILE_URL, 200, profile_of("u2"));
    let accounts = Accounts::new(p, &fake);
    let now = now_ms();
    for later in [0, 1, OWNER_RETRY_MS - 1] {
        let list = accounts.list_at(now + later).unwrap();
        assert_eq!(list["activeAccountNumber"], 2);
        assert_eq!(token("one"), "a1");
        assert_eq!(token("two"), "a2");
        assert_eq!(token("live"), "a2-stray");
        assert_eq!(asked(&fake, "a2-stray"), 1);
    }
    let list = accounts.list_at(now + OWNER_RETRY_MS).unwrap();
    assert_eq!(list["activeAccountNumber"], 2);
    assert_eq!(asked(&fake, "a2-stray"), 2);
    assert_eq!(token("one"), "a1");
    assert_eq!(token("two"), "a2-stray");
    assert_eq!(token("live"), "a1");
}

#[test]
fn a_switch_keeps_live_tokens_nobody_could_tell_the_owner_of() {
    // Offline all the time.
    let fake = Fake::default();
    let (p, token) = with_new_live_tokens(&fake, "a1-new");
    let accounts = Accounts::new(p.clone(), &fake);
    assert!(accounts
        .switch_if(1, now_ms(), |_| false)
        .unwrap()
        .is_none());
    assert_eq!(token("one"), "a1", "no switch, no change");
    assert!(accounts.switch(1).unwrap().live_changed);
    assert_eq!(token("one"), "a1-new");
    assert_eq!(token("live"), "a2");

    // The same when a sign-in becomes the login, and not for a new sign-in
    // to the active account itself.
    let sign_in = |uuid: &str| {
        let account = json!({ "accountUuid": uuid, "emailAddress": "x@example.com" });
        accounts.store_login(
            json!({ "accessToken": format!("{uuid}-new") }),
            account,
            true,
        )
    };
    let refreshed = |access: &str| {
        let mut creds = read_json(&p.credentials()).unwrap().unwrap();
        creds["claudeAiOauth"]["accessToken"] = json!(access);
        write_json(&p.credentials(), &creds, true).unwrap();
    };
    refreshed("a2-new");
    sign_in("u1").unwrap();
    assert_eq!(token("two"), "a2-new");
    assert_eq!(token("live"), "u1-new");
    refreshed("a1-old");
    sign_in("u1").unwrap();
    assert_eq!(token("one"), "u1-new");
    assert_eq!(token("live"), "u1-new");
}

#[cfg(unix)]
#[test]
fn a_switch_leaves_the_login_and_the_global_config_to_the_owner_alone() {
    use std::os::unix::fs::PermissionsExt;
    let p = paths();
    let fake = Fake::default();
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    live_login(&p, "u2", "two@example.com", "a2");
    accounts.list().unwrap();
    for path in [&p.credentials(), &p.global_config] {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    accounts.switch(1).unwrap();
    for path in [&p.credentials(), &p.global_config] {
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{}", path.display());
    }
}

#[test]
fn a_slot_holding_another_accounts_login_is_not_switched_to() {
    let p = paths();
    let fake = Fake::default();
    fake.answer(USAGE_URL, 200, usage_body(1.0));
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    live_login(&p, "u2", "two@example.com", "a2");
    accounts.list().unwrap();
    // Slot 1 got account 2's tokens (as an older server could do).
    let mut slot1 = read_json(&accounts.slot_path(1)).unwrap().unwrap();
    slot1["claudeAiOauth"]["accessToken"] = json!("a2-copy");
    write_json(&accounts.slot_path(1), &slot1, true).unwrap();
    fake.answer(PROFILE_URL, 200, profile_of("u2"));
    for c in accounts.usage.lock().unwrap().values_mut() {
        c.asked_ms = None;
    }
    let list = accounts.list().unwrap();
    assert_eq!(list["accounts"][0]["usageStatus"], "relogin");
    let err = accounts.switch(1).unwrap_err();
    assert!(err.contains("one@example.com"), "{err}");
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(
        creds["claudeAiOauth"]["accessToken"], "a2",
        "login unchanged"
    );
}

#[test]
fn before_the_login_changes_the_old_one_still_stands_and_may_hold_it() {
    let p = paths();
    let fake = Fake::default();
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u-1", "one@example.com", "t1");
    accounts.list().unwrap();
    live_login(&p, "u-2", "two@example.com", "t2");
    accounts.list().unwrap();
    assert_eq!(
        accounts.id_of("One@example.com").as_deref(),
        Some("claude:u-1")
    );
    assert_eq!(accounts.id_of("three@example.com"), None);
    // Nobody waits for it while a request holds the accounts.
    {
        let _held = accounts.locked();
        assert!(accounts.id_of("one@example.com").is_some());
    }

    let seen = std::sync::Arc::new(Mutex::new(Vec::new()));
    let (log, creds) = (seen.clone(), p.credentials());
    accounts.before_login_changes(Box::new(move |to| {
        let mut log = log.lock().unwrap();
        log.push((
            to.to_string(),
            std::fs::read_to_string(&creds).unwrap().contains("\"t2\""),
        ));
        // The first time a program does not end.
        if log.len() == 1 {
            Err("a program is still there".into())
        } else {
            Ok(())
        }
    }));
    assert!(accounts.switch(1).is_err());
    assert_eq!(accounts.login_email().as_deref(), Some("two@example.com"));
    assert!(accounts.switch(1).unwrap().live_changed);
    assert_eq!(accounts.login_email().as_deref(), Some("one@example.com"));
    // Already the login: nothing changes, nobody ends.
    accounts.switch(1).unwrap();
    let to = || ("claude:u-1".to_string(), true);
    assert_eq!(*seen.lock().unwrap(), [to(), to()]);
}

#[test]
fn a_new_login_is_kept_when_the_old_one_cannot_be_left() {
    let p = paths();
    let fake = Fake::default();
    let token = json!({ "access_token": "acc2", "refresh_token": "ref2" });
    fake.answer(TOKEN_URL, 200, token);
    let profile = json!({ "account": { "uuid": "u2", "email": "two@example.com" } });
    fake.answer(PROFILE_URL, 200, profile);
    let accounts = Accounts::new(p.clone(), &fake);
    live_login(&p, "u1", "one@example.com", "a1");
    accounts.list().unwrap();
    accounts.before_login_changes(Box::new(|_| Err("a program is still there".into())));
    let start = accounts.login_start().unwrap();
    let id = start["login_id"].as_str().unwrap();
    assert!(accounts.login_finish(id, "just-a-code", true).is_err());
    let creds = read_json(&p.credentials()).unwrap().unwrap();
    assert_eq!(creds["claudeAiOauth"]["accessToken"], "a1");
    // The tokens are given once: they are in the store, and the old one is active.
    let list = accounts.list().unwrap();
    assert_eq!(list["activeAccountNumber"], 1);
    assert_eq!(list["accounts"].as_array().unwrap().len(), 2);
    assert_eq!(
        accounts.id_of("two@example.com").as_deref(),
        Some("claude:u2")
    );
}
