//! A program that speaks as `codex app-server` and keeps its login as a file.

use super::*;
use std::collections::VecDeque;

/// Who signs in next, and how it ends; and whether the account cannot be read.
#[derive(Clone, Default)]
struct Plan(Arc<Mutex<VecDeque<Option<&'static str>>>>, Arc<AtomicBool>);

struct Fake {
    home: PathBuf,
    plan: Plan,
    out: VecDeque<String>,
}

impl Program for Plan {
    fn open(&self, home: &Path) -> Result<Box<dyn Talk>> {
        assert!(!home.ends_with(".codex"), "never the user's own");
        Ok(Box::new(Fake {
            home: home.into(),
            plan: self.clone(),
            out: VecDeque::new(),
        }))
    }
}

impl Talk for Fake {
    fn send(&mut self, line: &str) -> Result<()> {
        let v: Value = serde_json::from_str(line).unwrap();
        let auth = self.home.join("auth.json");
        let result = match v["method"].as_str().unwrap() {
            "initialized" => return Ok(()),
            "account/login/start" => {
                assert_eq!(v["params"], json!({ "type": "chatgptDeviceCode" }));
                let next = self.plan.0.lock().unwrap().pop_front();
                if let Some(who) = next {
                    let ok = who.is_some();
                    if let Some(who) = who {
                        let login = json!({ "email": who, "tokens": "secret-token" });
                        std::fs::write(&auth, login.to_string()).unwrap();
                    }
                    let params = json!({ "loginId": "l-1", "success": ok, "error": if ok { None } else { Some("refused") } });
                    self.out.push_back(
                        json!({ "method": "account/login/completed", "params": params })
                            .to_string(),
                    );
                }
                json!({ "type": "chatgptDeviceCode", "loginId": "l-1", "verificationUrl": "https://example.com/device", "userCode": "ABCD-1234" })
            }
            "account/read" if self.plan.1.load(Ordering::Relaxed) => {
                let error = json!({ "code": 1, "message": "not now" });
                let line = json!({ "id": v["id"], "error": error }).to_string();
                self.out.push_front(line);
                return Ok(());
            }
            "account/read" => {
                let login: Value =
                    serde_json::from_str(&std::fs::read_to_string(&auth).unwrap()).unwrap();
                json!({ "account": { "type": "chatgpt", "email": login["email"], "planType": "plus", "workspaceName": null } })
            }
            "account/logout" => {
                let _ = std::fs::remove_file(&auth);
                json!({})
            }
            _ => json!({}),
        };
        self.out
            .push_front(json!({ "id": v["id"], "result": result }).to_string());
        Ok(())
    }
    fn next(&mut self, _: Duration) -> Result<Option<String>> {
        if self.out.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(self.out.pop_front())
    }
}

struct World {
    root: PathBuf,
    plan: Plan,
    slots: Slots,
}

impl World {
    fn new() -> World {
        let root = std::env::temp_dir().join(format!("deck-slots-{}", crate::random_id().unwrap()));
        let plan = Plan::default();
        World {
            slots: Slots::codex(&root.join("accounts"), Box::new(plan.clone())),
            root,
            plan,
        }
    }
    /// Signs in as `who` and waits for the end.
    fn sign_in(&self, account: Option<&str>, who: Option<&'static str>) -> SignIn {
        self.plan.0.lock().unwrap().push_back(who);
        let job = self.slots.sign_in(account).unwrap().job;
        self.wait(&job, |at| !matches!(at.state, At::Starting | At::Open))
    }
    fn wait(&self, job: &str, until: impl Fn(&SignIn) -> bool) -> SignIn {
        for _ in 0..1000 {
            let at = self.slots.signing_in(job).unwrap();
            if until(&at) {
                return at;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the sign-in does not end");
    }
    /// Whose login is in the slot's folder.
    fn login(&self, account: &str) -> String {
        let file = self.slots.home(account).unwrap().join("auth.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        v["email"].as_str().unwrap().into()
    }
    fn homes(&self) -> usize {
        let all = std::fs::read_dir(self.root.join("accounts/codex"))
            .unwrap()
            .flatten();
        all.filter(|e| e.path().is_dir()).count()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn two_slots_stand_apart_and_signing_out_of_one_leaves_the_other() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    let two = w.sign_in(None, Some("two@example.com")).account.unwrap();
    assert!(one.starts_with("codex:") && one != two && !one.contains('@'));
    let (h1, h2) = (w.slots.home(&one).unwrap(), w.slots.home(&two).unwrap());
    assert_ne!(h1, h2);
    assert_eq!(w.slots.active().as_ref(), Some(&one));
    assert_eq!(w.slots.id_of("TWO@example.com").as_ref(), Some(&two));
    // Nothing was looked at yet: no automation, and not used up.
    let all = w.slots.list().unwrap();
    assert!(all
        .iter()
        .all(|a| a.signed_in && a.billing == Billing::Unknown && a.limit == Limit::NotKnown));

    w.slots.sign_out(&one).unwrap();
    let all = w.slots.list().unwrap();
    assert_eq!(
        all.iter().map(|a| a.signed_in).collect::<Vec<_>>(),
        [false, true]
    );
    assert!(!h1.join("auth.json").exists() && h2.join("auth.json").exists());
    // Not changed to the other by itself.
    assert_eq!(w.slots.active(), None);
    // Again in the same slot: the same id.
    let again = w.sign_in(Some(&one), Some("one@example.com"));
    assert_eq!((again.state, again.account), (At::Done, Some(one.clone())));
    assert_eq!(w.slots.active(), Some(one));
}

#[test]
fn another_identity_never_gets_into_a_slot() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    let wrong = w.sign_in(Some(&one), Some("two@example.com"));
    assert_eq!(wrong.state, At::Failed);
    // The slot is as it was, with its own login.
    assert_eq!(w.login(&one), "one@example.com");
    let all = w.slots.list().unwrap();
    assert_eq!(
        (all[0].title.as_str(), all[0].signed_in),
        ("one@example.com", true)
    );
    // Nor the same one into two.
    w.sign_in(Some(&one), Some("one@example.com"));
    assert_eq!(w.sign_in(None, Some("one@example.com")).state, At::Failed);
    assert_eq!((w.slots.list().unwrap().len(), w.homes()), (1, 1));
}

#[test]
fn a_sign_in_shows_its_code_and_can_be_refused_or_cancelled() {
    let w = World::new();
    let job = w.slots.sign_in(None).unwrap();
    assert_eq!(job.state, At::Starting);
    let open = w.wait(&job.job, |at| at.state == At::Open);
    assert_eq!(
        (open.code.as_deref(), open.url.as_deref()),
        (Some("ABCD-1234"), Some("https://example.com/device"))
    );
    w.slots.cancel(&job.job).unwrap();
    let over = w.wait(&job.job, |at| at.state == At::Failed);
    assert_eq!(
        (over.why.as_deref(), over.account),
        (Some("cancelled"), None)
    );
    assert_eq!(w.sign_in(None, None).why.as_deref(), Some("refused"));
    assert!(w.slots.list().unwrap().is_empty() && w.homes() == 0);
    assert!(w.slots.signing_in("none").is_err());
}

#[test]
fn figures_are_kept_over_a_restart_and_an_old_limit_is_not_known() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    let seen = |until| Seen {
        signed_in: true,
        billing: Billing::Confirmed,
        limit: Limit::UsedUp {
            until_ms: Some(until),
        },
        ..Seen::default()
    };
    let limit = |slots: &Slots| slots.list().unwrap()[0].limit.clone();
    let later = now_ms() + 60_000;
    w.slots.seen(&one, seen(later)).unwrap();
    let again = Slots::codex(&w.root.join("accounts"), Box::new(w.plan.clone()));
    assert_eq!(
        limit(&again),
        Limit::UsedUp {
            until_ms: Some(later)
        }
    );
    w.slots.used_up(&one, None).unwrap();
    assert_eq!(limit(&again), Limit::UsedUp { until_ms: None });
    w.slots.seen(&one, seen(1)).unwrap();
    assert_eq!(limit(&again), Limit::NotKnown);
}

#[test]
fn the_login_is_for_the_user_alone_and_goes_with_nothing() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    let home = w.slots.home(&one).unwrap();
    let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
    assert!(config.contains("cli_auth_credentials_store = \"file\""));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&home).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    #[cfg(windows)]
    {
        let out = std::process::Command::new("icacls")
            .arg(&home)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        // Nothing inherited, nobody but the user and the system.
        assert!(!text.contains("(I)"), "{text}");
        assert_eq!(text.matches("(F)").count(), 2, "{text}");
    }
    // What Deck keeps for itself has no token.
    let index = std::fs::read_to_string(home.parent().unwrap().join("slots.json")).unwrap();
    assert!(!index.contains("secret-token"));

    // SYNC sees the user's own clients, not the slots.
    let places = crate::harness_sync::Places {
        claude_home: w.root.join(".claude"),
        global_config: w.root.join(".claude.json"),
        home: w.root.clone(),
        data: w.root.join("harness-sync"),
    };
    std::fs::create_dir_all(w.root.join(".codex")).unwrap();
    std::fs::write(w.root.join(".codex/AGENTS.md"), "mine").unwrap();
    let all =
        crate::harness_sync::objects(&[crate::harness_sync::Scope::personal(&places)]).unwrap();
    let text = format!("{all:?}");
    assert!(
        text.contains("codex-instructions") && !text.contains("secret-token"),
        "{text}"
    );
    // Neither does a transfer.
    let rel = home.join("auth.json");
    let rel = rel
        .strip_prefix(&w.root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    assert!(!crate::transfer::harness_item_ok(&rel));
    assert!(!crate::transfer::harness_item_ok("codex/auth.json"));
}

#[test]
fn a_sign_in_that_breaks_off_leaves_the_slot_as_it_was() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    // Somebody else signed in, and then nobody could say who.
    w.plan.1.store(true, Ordering::Relaxed);
    let failed = w.sign_in(Some(&one), Some("two@example.com"));
    assert_eq!(
        (failed.state, failed.why.as_deref()),
        (At::Failed, Some("not now"))
    );
    assert_eq!(w.sign_in(None, Some("two@example.com")).state, At::Failed);
    w.plan.1.store(false, Ordering::Relaxed);
    assert_eq!(w.login(&one), "one@example.com");
    assert_eq!(w.slots.active(), Some(one.clone()));
    assert_eq!((w.slots.list().unwrap().len(), w.homes()), (1, 1));

    // Killed in the middle: the next start removes what is left, and nothing
    // that goes on.
    let root = w.root.join("accounts/codex");
    let (dead, alive) = (root.join(".new-dead"), root.join(".new-alive"));
    for dir in [&dead, &alive] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("auth.json"), "secret-token").unwrap();
        std::fs::write(dir.join(HELD), "").unwrap();
    }
    let held = lock_file(&alive.join(HELD)).unwrap();
    let start = || Slots::codex(&w.root.join("accounts"), Box::new(w.plan.clone()));
    start();
    assert!(!dead.exists() && alive.exists());
    drop(held);
    assert_eq!(start().list().unwrap().len(), 1);
    assert_eq!(w.homes(), 1);
}

#[test]
fn a_second_sign_in_for_a_slot_ends_the_first() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    let first = w.slots.sign_in(Some(&one)).unwrap().job;
    let other = w.slots.sign_in(None).unwrap().job;
    w.wait(&first, |at| at.state == At::Open);
    w.wait(&other, |at| at.state == At::Open);
    let second = w.sign_in(Some(&one), Some("one@example.com"));
    assert_eq!(second.state, At::Done);
    let ended = w.wait(&first, |at| at.state != At::Open);
    assert_eq!(ended.why.as_deref(), Some("cancelled"));
    // That for a new account goes on.
    assert_eq!(w.slots.signing_in(&other).unwrap().state, At::Open);
    w.slots.cancel(&other).unwrap();
    w.wait(&other, |at| at.state == At::Failed);
}

#[test]
fn a_slot_without_its_login_is_not_signed_in() {
    let w = World::new();
    let one = w.sign_in(None, Some("one@example.com")).account.unwrap();
    // Killed after the slot was noted and before the login came into it.
    std::fs::remove_file(w.slots.home(&one).unwrap().join("auth.json")).unwrap();
    assert!(!w.slots.list().unwrap()[0].signed_in);
    assert_eq!(w.slots.active(), None);
    let again = w.sign_in(Some(&one), Some("one@example.com"));
    assert_eq!((again.state, w.slots.active()), (At::Done, Some(one)));
}
