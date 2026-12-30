//! The accounts of a provider whose program keeps its login in a folder of its
//! own (Codex: `CODEX_HOME`): one folder a slot, never the user's `~/.codex`.
//!
//! `<accounts>/codex/<uuid>/` is that folder, for the user alone, since the
//! program puts its tokens there as a file. `<accounts>/codex/slots.json` has
//! what is shown of each; no token is ever read here. The program signs in and
//! out itself ([`Program`]), by a code the user types at the provider's page,
//! so it works on a machine without a browser.
//!
//! The id of a slot stands in policies and in the ledger. So another identity
//! never gets into it: a sign-in that ends as somebody else is undone.

use std::collections::HashMap;
use std::fs::TryLockError;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::provider_accounts::{Account, At, Billing, Limit, ProviderAccounts, SignIn, Window};
use crate::{lock_file, now_ms, read_json, write_json, Result};

/// A code at the provider's page is good for this long.
const SIGN_IN_MS: u64 = 15 * 60_000;
/// How long one answer of the program may take.
const ANSWER: Duration = Duration::from_secs(20);

/// The folder of a sign-in that is not over begins so, and holds this lock.
const NEW: &str = ".new-";
const HELD: &str = "held.lock";

/// A running program, spoken to by lines.
pub trait Talk: Send {
    fn send(&mut self, line: &str) -> Result<()>;
    /// `None`: nothing within that time. An error: it has ended.
    fn next(&mut self, within: Duration) -> Result<Option<String>>;
}

/// Starts the provider's program on the login in `home`.
pub trait Program: Send + Sync {
    fn open(&self, home: &Path) -> Result<Box<dyn Talk>>;
}

/// What was last seen of an account, by a look at its program.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub signed_in: bool,
    pub plan: Option<String>,
    pub billing: Billing,
    pub billing_why: Option<String>,
    pub limit: Limit,
    pub windows: Vec<Window>,
    pub at_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Slot {
    uuid: String,
    email: String,
    /// The provider's workspace: one e-mail may have several.
    workspace: Option<String>,
    #[serde(flatten)]
    seen: Seen,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct File {
    v: u32,
    /// The one new sessions take.
    active: Option<String>,
    slots: Vec<Slot>,
}

struct Job {
    /// The slot it is for, new or not.
    slot: String,
    at: Mutex<SignIn>,
    cancelled: AtomicBool,
}

impl Job {
    fn set(&self, f: impl FnOnce(&mut SignIn)) {
        f(&mut self.at.lock().unwrap_or_else(PoisonError::into_inner));
    }
    fn get(&self) -> SignIn {
        self.at
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct Inner {
    provider: &'static str,
    root: PathBuf,
    program: Box<dyn Program>,
}

pub struct Slots {
    inner: Arc<Inner>,
    jobs: Mutex<HashMap<String, Arc<Job>>>,
}

impl Slots {
    /// Codex' accounts in the accounts store.
    pub fn codex(store: &Path, program: Box<dyn Program>) -> Slots {
        let inner = Inner {
            provider: "codex",
            root: store.join("codex"),
            program,
        };
        inner.sweep();
        Slots {
            inner: Arc::new(inner),
            jobs: Mutex::new(HashMap::new()),
        }
    }

    /// The folder with the login of an account, for its program's environment.
    pub fn home(&self, account: &str) -> Option<PathBuf> {
        let file = self.inner.load().ok()?;
        let slot = file.slots.iter().find(|s| self.inner.id(s) == account)?;
        Some(self.inner.root.join(&slot.uuid))
    }

    /// The account new sessions take, if it is signed in.
    pub fn active(&self) -> Option<String> {
        let file = self.inner.load().ok()?;
        let of = |s: &&Slot| Some(&s.uuid) == file.active.as_ref() && self.inner.signed(s);
        file.slots.iter().find(of).map(|s| self.inner.id(s))
    }

    /// The account a program names by its e-mail; `None` also when two have it.
    pub fn id_of(&self, email: &str) -> Option<String> {
        let file = self.inner.load().ok()?;
        let has = |s: &&Slot| !email.is_empty() && s.email.eq_ignore_ascii_case(email);
        let mut of = file.slots.iter().filter(has);
        let one = of.next().filter(|_| of.next().is_none())?;
        Some(self.inner.id(one))
    }

    /// Keeps what a look at the account's program showed.
    pub fn seen(&self, account: &str, seen: Seen) -> Result<()> {
        self.inner.change(|inner, file| {
            let slot = file.slots.iter_mut().find(|s| inner.id(s) == account);
            slot.ok_or_else(|| format!("no account {account}"))?.seen = seen;
            Ok(())
        })
    }

    /// A look that found who is signed in, and nothing of the limits: what was
    /// known of them stands.
    pub fn seen_login(&self, account: &str, signed_in: bool, at_ms: u64) -> Result<()> {
        self.inner.change(|inner, file| {
            let slot = file.slots.iter_mut().find(|s| inner.id(s) == account);
            let slot = slot.ok_or_else(|| format!("no account {account}"))?;
            (slot.seen.signed_in, slot.seen.at_ms) = (signed_in, Some(at_ms));
            Ok(())
        })
    }

    /// A session was refused at the account's limit.
    pub fn used_up(&self, account: &str, until_ms: Option<u64>) -> Result<()> {
        self.inner.change(|inner, file| {
            let slot = file.slots.iter_mut().find(|s| inner.id(s) == account);
            let slot = slot.ok_or_else(|| format!("no account {account}"))?;
            slot.seen.limit = Limit::UsedUp { until_ms };
            Ok(())
        })
    }

    fn job(&self, job: &str) -> Result<Arc<Job>> {
        let jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
        jobs.get(job)
            .cloned()
            .ok_or_else(|| "no such sign-in".into())
    }
}

impl ProviderAccounts for Slots {
    fn list(&self) -> Result<Vec<Account>> {
        let (inner, now) = (&self.inner, now_ms());
        let file = inner.load()?;
        let shown = |s: &Slot| Account {
            id: inner.id(s),
            provider: inner.provider.into(),
            title: s.email.clone(),
            plan: s.seen.plan.clone(),
            active: file.active.as_ref() == Some(&s.uuid),
            signed_in: inner.signed(s),
            billing: s.seen.billing,
            billing_why: s.seen.billing_why.clone(),
            limit: match s.seen.limit {
                // The reset has come, and nobody has looked since.
                Limit::UsedUp { until_ms: Some(at) } if at <= now => Limit::NotKnown,
                ref limit => limit.clone(),
            },
            windows: s.seen.windows.clone(),
            at_ms: s.seen.at_ms,
        };
        Ok(file.slots.iter().map(shown).collect())
    }

    fn sign_in(&self, account: Option<&str>) -> Result<SignIn> {
        let again = match account {
            Some(id) => {
                let file = self.inner.load()?;
                let slot = file.slots.into_iter().find(|s| self.inner.id(s) == id);
                Some(slot.ok_or_else(|| format!("no account {id}"))?)
            }
            None => None,
        };
        let uuid = match &again {
            Some(slot) => slot.uuid.clone(),
            None => uuid()?,
        };
        let job = Arc::new(Job {
            at: Mutex::new(SignIn {
                job: crate::random_id()?,
                provider: self.inner.provider.into(),
                until_ms: Some(now_ms() + SIGN_IN_MS),
                ..SignIn::default()
            }),
            slot: uuid.clone(),
            cancelled: AtomicBool::new(false),
        });
        let shown = job.get();
        {
            let mut jobs = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
            // One at a time for a slot, and none that is long over.
            jobs.retain(|_, j| {
                let at = j.get();
                let going = matches!(at.state, At::Starting | At::Open);
                if going && j.slot == uuid {
                    j.cancelled.store(true, Ordering::Relaxed);
                }
                at.until_ms
                    .is_some_and(|until| until + SIGN_IN_MS > now_ms())
            });
            jobs.insert(shown.job.clone(), job.clone());
        }
        let inner = self.inner.clone();
        std::thread::Builder::new()
            .name("deck-sign-in".into())
            .spawn(move || inner.sign_in(&job, &uuid, again))
            .map_err(|e| e.to_string())?;
        Ok(shown)
    }

    fn signing_in(&self, job: &str) -> Result<SignIn> {
        Ok(self.job(job)?.get())
    }

    fn cancel(&self, job: &str) -> Result<()> {
        self.job(job)?.cancelled.store(true, Ordering::Relaxed);
        Ok(())
    }

    fn sign_out(&self, account: &str) -> Result<()> {
        let home = self
            .home(account)
            .ok_or_else(|| format!("no account {account}"))?;
        // The provider is told if it can be; the login goes in any case.
        let told = self.inner.program.open(&home).and_then(|mut talk| {
            hello(talk.as_mut())?;
            ask(talk.as_mut(), 2, "account/logout", Value::Null).map(drop)
        });
        match std::fs::remove_file(home.join("auth.json")) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("the login could not be removed: {e}"));
            }
            _ => {}
        }
        self.seen(account, Seen::default())?;
        told.map_err(|e| format!("signed out here, but the provider was not told: {e}"))
    }
}

impl Inner {
    fn id(&self, slot: &Slot) -> String {
        format!("{}:{}", self.provider, slot.uuid)
    }

    /// Noted so, and the login is there: a server may have been killed between
    /// the two.
    fn signed(&self, slot: &Slot) -> bool {
        slot.seen.signed_in && self.root.join(&slot.uuid).join("auth.json").is_file()
    }

    fn load(&self) -> Result<File> {
        let Some(value) = read_json(&self.root.join("slots.json"))? else {
            return Ok(File::default());
        };
        serde_json::from_value(value).map_err(|e| format!("the accounts of {}: {e}", self.provider))
    }

    fn change<T>(&self, f: impl FnOnce(&Inner, &mut File) -> Result<T>) -> Result<T> {
        let _lock = lock_file(&self.root.join("slots.lock"))?;
        let mut file = self.load()?;
        let out = f(self, &mut file)?;
        file.v = 1;
        let value = serde_json::to_value(&file).map_err(|e| e.to_string())?;
        write_json(&self.root.join("slots.json"), &value, true)?;
        Ok(out)
    }

    /// Removes what a server that was killed left of a sign-in. One that goes
    /// on, also at another server of this user, holds its lock.
    fn sweep(&self) {
        if !self.root.is_dir() {
            return;
        }
        let Ok(_lock) = lock_file(&self.root.join("slots.lock")) else {
            return;
        };
        for entry in std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
        {
            let dir = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with(NEW) || !dir.is_dir() {
                continue;
            }
            let lock = std::fs::File::options().write(true).open(dir.join(HELD));
            let held = lock.is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)));
            if !held {
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    fn sign_in(&self, job: &Job, uuid: &str, again: Option<Slot>) {
        let done = self.signed_in(job, uuid, again.as_ref());
        job.set(|at| match done {
            Ok(()) => {
                at.state = At::Done;
                at.account = Some(format!("{}:{uuid}", self.provider));
            }
            Err(why) => {
                let late = at.until_ms.is_some_and(|until| until <= now_ms());
                at.state = if late { At::Expired } else { At::Failed };
                at.why = Some(why);
            }
        });
    }

    /// The login is made in a folder of its own and goes into the slot's only
    /// when it is known whose it is: whatever fails before, the slot is as it was.
    fn signed_in(&self, job: &Job, uuid: &str, again: Option<&Slot>) -> Result<()> {
        let new = self.root.join(format!("{NEW}{}", crate::random_id()?));
        let held = {
            let _lock = lock_file(&self.root.join("slots.lock"))?;
            lock_file(&new.join(HELD))?
        };
        let done = self.login_in(&new, job, uuid, again).and_then(|()| {
            let home = self.root.join(uuid);
            let moved = own_folder(&home).and_then(|()| {
                let to = home.join("auth.json");
                std::fs::rename(new.join("auth.json"), to).map_err(|e| e.to_string())
            });
            moved.map_err(|e| {
                // Listed, and without a login that is its own.
                let _ = self.change(|_, file| {
                    let slot = file.slots.iter_mut().find(|s| s.uuid == uuid);
                    slot.into_iter().for_each(|s| s.seen = Seen::default());
                    Ok(())
                });
                format!("the login could not be kept: {e}")
            })
        });
        drop(held);
        let _ = std::fs::remove_dir_all(&new);
        done
    }

    /// Signs in there and notes the slot. The program has ended when this is over.
    fn login_in(&self, new: &Path, job: &Job, uuid: &str, again: Option<&Slot>) -> Result<()> {
        own_folder(new)?;
        let mut talk = self.program.open(new)?;
        let talk = talk.as_mut();
        hello(talk)?;
        let kind = json!({ "type": "chatgptDeviceCode" });
        let begun = ask(talk, 2, "account/login/start", kind)?;
        let login = begun["loginId"].clone();
        job.set(|at| {
            at.state = At::Open;
            at.url = begun["verificationUrl"].as_str().map(str::to_string);
            at.code = begun["userCode"].as_str().map(str::to_string);
        });
        let until = job.get().until_ms.unwrap_or_default();
        let stopped = || match job.cancelled.load(Ordering::Relaxed) {
            true => Some("cancelled"),
            false if now_ms() >= until => Some("the code has expired"),
            false => None,
        };
        loop {
            if let Some(why) = stopped() {
                let _ = ask(talk, 3, "account/login/cancel", json!({ "loginId": login }));
                return Err(why.into());
            }
            let Some(line) = talk.next(Duration::from_millis(500))? else {
                continue;
            };
            let v: Value = serde_json::from_str(&line).unwrap_or_default();
            if v["method"] == "account/login/completed" && v["params"]["loginId"] == login {
                if v["params"]["success"] == true {
                    break;
                }
                let why = v["params"]["error"].as_str();
                return Err(why.unwrap_or("the sign-in was refused").into());
            }
        }
        let account = ask(talk, 4, "account/read", json!({ "refreshToken": false }));
        let kept = account.and_then(|reply| match job.cancelled.load(Ordering::Relaxed) {
            true => Err("cancelled".into()),
            false => self.keep(uuid, &reply["account"], again),
        });
        if kept.is_err() {
            let _ = ask(talk, 5, "account/logout", Value::Null);
        }
        kept
    }

    fn keep(&self, uuid: &str, account: &Value, again: Option<&Slot>) -> Result<()> {
        let email = account["email"].as_str().unwrap_or_default().to_string();
        if account["type"] != "chatgpt" || email.is_empty() {
            return Err("this is no sign-in with a ChatGPT plan".into());
        }
        let workspace = account["workspaceName"].as_str().map(str::to_string);
        let same = |s: &Slot| s.email.eq_ignore_ascii_case(&email) && s.workspace == workspace;
        if again.is_some_and(|s| !same(s)) {
            return Err("this is another account: add it as a new one".into());
        }
        self.change(|_, file| {
            if file.slots.iter().any(|s| s.uuid != uuid && same(s)) {
                return Err("this account is here already: sign in to it again there".into());
            }
            // Its limits and billing are not known before the first look.
            let seen = Seen {
                signed_in: true,
                plan: account["planType"].as_str().map(str::to_string),
                ..Seen::default()
            };
            let slot = Slot {
                uuid: uuid.into(),
                email: email.clone(),
                workspace: workspace.clone(),
                seen,
            };
            match file.slots.iter_mut().find(|s| s.uuid == uuid) {
                Some(old) => *old = slot,
                None => file.slots.push(slot),
            }
            // The user's choice is kept as long as it can work.
            let works = |s: &Slot| Some(&s.uuid) == file.active.as_ref() && self.signed(s);
            if !file.slots.iter().any(works) {
                file.active = Some(uuid.into());
            }
            Ok(())
        })
    }
}

fn hello(talk: &mut dyn Talk) -> Result<()> {
    let client = json!({ "name": "deck_server", "title": "Netrunner Deck", "version": env!("CARGO_PKG_VERSION") });
    ask(talk, 1, "initialize", json!({ "clientInfo": client }))?;
    talk.send(&json!({ "method": "initialized" }).to_string())
}

fn ask(talk: &mut dyn Talk, id: u64, method: &str, params: Value) -> Result<Value> {
    let mut line = json!({ "id": id, "method": method });
    if !params.is_null() {
        line["params"] = params;
    }
    talk.send(&line.to_string())?;
    let end = Instant::now() + ANSWER;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let line = talk.next(left)?.ok_or("the program does not answer")?;
        let mut v: Value = serde_json::from_str(&line).unwrap_or_default();
        if v["id"] == id && v["method"].is_null() {
            return match v["error"]["message"].as_str() {
                Some(why) => Err(why.into()),
                None => Ok(v["result"].take()),
            };
        }
    }
}

fn uuid() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| format!("no randomness: {e}"))?;
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h = crate::hex(&b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// A folder for the program with a login in it: in this folder and in no
/// keyring, which all slots would share; and a ChatGPT plan, never a key.
fn own_folder(home: &Path) -> Result<()> {
    private_dir(home)?;
    let config = home.join("config.toml");
    if config.exists() {
        return Ok(());
    }
    let text = "cli_auth_credentials_store = \"file\"\nforced_login_method = \"chatgpt\"\n";
    std::fs::write(&config, text).map_err(|e| e.to_string())
}

/// A folder that only this user (and the system) opens.
fn private_dir(dir: &Path) -> Result<()> {
    let at = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(at)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(at)?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let name = |key| std::env::var(key).unwrap_or_default();
        let user = format!("{}\\{}", name("USERDOMAIN"), name("USERNAME"));
        let mut c = std::process::Command::new("icacls");
        // S-1-5-18: the system.
        c.arg(dir).args(["/inheritance:r", "/grant:r"]);
        c.arg(format!("{user}:(OI)(CI)F"))
            .arg("*S-1-5-18:(OI)(CI)F");
        // An elevated process gives the administrators a right of their own.
        c.args(["/remove:g", "*S-1-5-32-544"]);
        c.creation_flags(0x0800_0000);
        let out = c.output().map_err(at)?;
        if !out.status.success() {
            return Err(format!("{}: its rights could not be set", dir.display()));
        }
    }
    Ok(())
}

// ---- the real program --------------------------------------------------------

/// `codex app-server`, found when it is needed: the user may have named one.
pub struct Codex {
    pub program: Box<dyn Fn() -> PathBuf + Send + Sync>,
}

struct Running {
    child: std::process::Child,
    input: Option<std::process::ChildStdin>,
    lines: std::sync::mpsc::Receiver<String>,
}

impl Program for Codex {
    fn open(&self, home: &Path) -> Result<Box<dyn Talk>> {
        use std::process::{Command, Stdio};
        let program = (self.program)();
        let mut c = Command::new(&program);
        c.arg("app-server")
            .env("CODEX_HOME", home)
            .current_dir(home);
        for key in ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"] {
            c.env_remove(key);
        }
        c.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let mut child = c
            .spawn()
            .map_err(|e| format!("{} does not start: {e}", program.display()))?;
        let input = child.stdin.take();
        let out = child.stdout.take().ok_or("no output")?;
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(out)
                .lines()
                .map_while(std::io::Result::ok)
            {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Box::new(Running {
            child,
            input,
            lines,
        }))
    }
}

impl Talk for Running {
    fn send(&mut self, line: &str) -> Result<()> {
        use std::io::Write;
        let input = self.input.as_mut().ok_or("the program has ended")?;
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .map_err(|e| e.to_string())
    }
    fn next(&mut self, within: Duration) -> Result<Option<String>> {
        use std::sync::mpsc::RecvTimeoutError;
        match self.lines.recv_timeout(within) {
            Ok(line) => Ok(Some(line)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("the program has ended".into()),
        }
    }
}

impl Drop for Running {
    /// The end of its input ends it; what stays is killed.
    fn drop(&mut self) {
        self.input = None;
        for _ in 0..40 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "slots_tests.rs"]
mod tests;
