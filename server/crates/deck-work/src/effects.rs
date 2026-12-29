//! What an attempt did outside its worktree. `begun` is on disk before the
//! call runs; no write, no call. An unclear end is `unknown`, never `done`.

pub mod once;

use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Push,
    Pr,
    Merge,
    Publish,
    Deploy,
    /// A tool of an MCP server that writes.
    Tool,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Push => "push",
            Kind::Pr => "pr",
            Kind::Merge => "merge",
            Kind::Publish => "publish",
            Kind::Deploy => "deploy",
            Kind::Tool => "tool",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    #[default]
    Begun,
    /// It did not run.
    Refused,
    Done,
    Unknown,
    /// Somebody looked at the target: it was not done.
    NotDone,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effect {
    /// `E<n>` in its task; the ledger's `op` is `<task>/effect/E<n>/<state>`.
    pub id: String,
    pub kind: Kind,
    /// What it acts on, taken before the call; effects are compared by it and
    /// never by words or folder. `None`: it could not be read.
    pub target: Option<Target>,
    pub state: State,
    /// `<task>/a<n>`
    pub attempt: String,
    pub tool: String,
    /// Of tool, folder and input: finds the end of the call again.
    pub digest: String,
    pub at_ms: u64,
    pub ended_ms: Option<u64>,
    /// What the target answered, by whoever looked.
    pub proof: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum Target {
    /// Of a push.
    Ref { remote: String, name: String },
    /// Of a pull request that is made.
    Head { repo: String, branch: String },
    /// Of a merge.
    Number { repo: String, number: u64 },
    /// Of a publish.
    Package { name: String, version: String },
    /// Of a deploy: the rule it came under; of a tool: its name and what it names.
    Named { name: String },
}

/// How a call ended, as the hook saw it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    pub refused: bool,
    /// `None`: no end was seen, or it said none.
    pub ok: Option<bool>,
    /// It went on in the background, or ran out of time.
    pub left: bool,
    /// The effect is the last part of the command, so that its end is the command's.
    pub last: bool,
}

pub fn settle(seen: Seen) -> State {
    match seen {
        Seen { refused: true, .. } => State::Refused,
        Seen {
            ok: Some(true),
            left: false,
            last: true,
            ..
        } => State::Done,
        _ => State::Unknown,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    Yes,
    /// It is there already: the answer names the first one.
    Exists,
    /// Only after `task effect E<n> --done|--not-done --proof TEXT`.
    AfterProof,
}

/// May the same kind of effect on the same target run, with this one there?
pub fn again(first: &Effect) -> Again {
    match (first.state, first.kind) {
        (State::Refused | State::NotDone, _) => Again::Yes,
        // There is one of it, and a second one is a mistake.
        (State::Done, Kind::Pr | Kind::Merge | Kind::Publish) => Again::Exists,
        // After a fix it is done again.
        (State::Done, Kind::Push | Kind::Deploy | Kind::Tool) => Again::Yes,
        (State::Begun | State::Unknown, _) => Again::AfterProof,
    }
}

/// The earlier effect a new one has to reckon with: that on its target, or,
/// if the target cannot be read, any open one of its kind.
pub fn before<'a>(all: &'a [Effect], kind: Kind, target: Option<&Target>) -> Option<&'a Effect> {
    let stands = |e: &&Effect| again(e) != Again::Yes;
    let open = |e: &Effect| again(e) == Again::AfterProof;
    all.iter().rev().filter(stands).find(|e| {
        e.kind == kind
            && match (&e.target, target) {
                (Some(a), Some(b)) => a == b,
                _ => open(e),
            }
    })
}

/// What a call says of an effect, before git is asked for the rest.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Named {
    pub kind: Kind,
    /// Remote or repository; branch, number or package.
    pub place: Option<String>,
    pub what: Option<String>,
    pub version: Option<String>,
    pub dir: String,
}

/// The login, the host and the path of an address; the password and the port
/// are in none of them.
fn parts_of(address: &str) -> (&str, &str, &str) {
    let (net, rest) = match address.split_once("://") {
        Some((net, rest)) => (Some(net), rest),
        None => (None, address),
    };
    // The host ends at the first `/`; before it a password may have one too.
    let ends = |from: usize| rest[from..].find('/').map_or(rest.len(), |n| from + n);
    let first = &rest[..ends(0)];
    let port = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let at = match first.split_once(':') {
        _ if first.contains('@') => first.rfind('@'),
        Some((_, p)) if net.is_some() && !port(p) => rest.rfind('@'),
        _ => None,
    };
    if net.is_none() && at.is_none() {
        // `owner/name`, a folder, or `host:path`.
        return ("", "", rest);
    }
    let from = at.map_or(0, |n| n + 1);
    let login = rest[..from].split([':', '@']).next().unwrap_or("");
    // By http it may be a token, and the place is the same for everybody.
    let login = match net {
        Some(net) if net.starts_with("http") => "",
        _ => login,
    };
    // `login@host:path` is no port.
    let end = match net {
        Some(_) => ends(from),
        None => rest[from..]
            .find([':', '/'])
            .map_or(rest.len(), |n| from + n),
    };
    let (host, path) = (&rest[from..end], &rest[end..]);
    let host = match host.rsplit_once(':') {
        Some((host, p)) if port(p) => host,
        _ => host,
    };
    (login, host, path)
}

/// `owner/name` of a repository's address, or of what is one already.
fn repo_of(address: &str) -> Option<String> {
    let plain = address
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let (login, host, path) = parts_of(plain);
    let mut parts = path.rsplit(['/', ':', '\\']).filter(|p| !p.is_empty());
    let repo = match (parts.next(), parts.next()) {
        (Some(name), Some(owner)) => format!("{owner}/{name}"),
        _ if host.is_empty() => return None,
        (None, _) => host.to_string(),
        // By ssh the path begins in the folder of whoever logs in: two of them
        // are two places.
        (Some(name), None) if login.is_empty() => format!("{host}/{name}"),
        (Some(name), None) => {
            let who = deck_constructs::digest(login.as_bytes());
            format!("{host}/{name}#{}", &who[..8])
        }
    };
    Some(repo.to_lowercase())
}

/// The target as it is before the call runs. `git`: its answer in a folder,
/// one line. `None`: it cannot be read.
pub fn target(said: &Named, git: &dyn Fn(&str, &[&str]) -> Option<String>) -> Option<Target> {
    let ask = |args: &[&str]| git(&said.dir, args).filter(|a| !a.is_empty());
    let branch = || ask(&["symbolic-ref", "--short", "HEAD"]);
    let remote = || {
        let of = |key: String| ask(&["config", "--get", &key]);
        let own = branch().and_then(|b| {
            of(format!("branch.{b}.pushRemote"))
                .or_else(|| of("remote.pushDefault".into()))
                .or_else(|| of(format!("branch.{b}.remote")))
        });
        own.unwrap_or("origin".into())
    };
    let address = |name: &str| ask(&["remote", "get-url", "--push", name]);
    let repo = || match &said.place {
        Some(p) => repo_of(p),
        None => repo_of(&address("origin")?),
    };
    match said.kind {
        Kind::Push => {
            let name = match said.what.as_deref() {
                Some("*") => return None,
                Some(w) => w.to_string(),
                None => branch()?,
            };
            let to = said.place.clone().unwrap_or_else(remote);
            // The same place under another name, or from another worktree.
            let to = address(&to).unwrap_or(to);
            let remote = repo_of(&to).unwrap_or(to);
            Some(Target::Ref { remote, name })
        }
        Kind::Pr => Some(Target::Head {
            branch: said.what.clone().or_else(branch)?,
            repo: repo()?,
        }),
        Kind::Merge => Some(Target::Number {
            number: said.what.as_ref()?.parse().ok()?,
            repo: repo()?,
        }),
        Kind::Publish => {
            let name = match said.what.as_deref()? {
                "release" => format!("release {}", repo()?),
                name => name.to_lowercase(),
            };
            let version = said.version.clone()?;
            Some(Target::Package { name, version })
        }
        Kind::Deploy | Kind::Tool => Some(Target::Named {
            name: said.what.clone()?,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_is_the_same_from_any_folder_and_in_any_words() {
        let git = |dir: &str, args: &[&str]| -> Option<String> {
            if dir == "/none" {
                return None;
            }
            Some(match args {
                ["symbolic-ref", ..] => "work/a".into(),
                ["remote", _, _, "origin"] if dir == "/w/b" => {
                    "https://github.com/Acme/App.git".into()
                }
                ["remote", _, _, "origin"] => "git@github.com:acme/app.git".into(),
                _ => return None,
            })
        };
        let of = |kind, place: Option<&str>, what: Option<&str>, dir: &str| {
            let said = Named {
                kind,
                place: place.map(Into::into),
                what: what.map(Into::into),
                version: None,
                dir: dir.into(),
            };
            target(&said, &git)
        };
        let push = of(Kind::Push, None, None, "/w/a");
        assert_eq!(push, of(Kind::Push, Some("origin"), Some("work/a"), "/w/b"));
        assert_eq!(
            push,
            of(
                Kind::Push,
                Some("https://github.com/acme/app"),
                Some("work/a"),
                "/w/a"
            )
        );
        assert_ne!(push, of(Kind::Push, None, Some("main"), "/w/a"));
        let pr = of(Kind::Pr, None, None, "/w/a");
        assert!(pr.is_some());
        assert_eq!(pr, of(Kind::Pr, Some("acme/app"), Some("work/a"), "/none"));
        assert_eq!(
            of(Kind::Merge, None, Some("12"), "/w/a"),
            of(Kind::Merge, Some("acme/app"), Some("12"), "/none")
        );
        for none in [
            of(Kind::Push, None, None, "/none"),
            of(Kind::Push, None, Some("*"), "/w/a"),
            of(Kind::Merge, None, None, "/w/a"),
            of(Kind::Publish, None, Some("thing"), "/w/a"),
        ] {
            assert_eq!(none, None);
        }
    }

    #[test]
    fn a_repository_in_the_folder_of_a_login_is_that_logins() {
        let of = |a: &str| repo_of(a).unwrap();
        assert_ne!(of("alice@host:shop"), of("bob@host:shop"));
        assert_eq!(of("alice@host:shop.git"), of("ssh://alice:pw1@host/shop"));
        assert_eq!(of("https://x:pw1@host/shop"), of("https://x:pw2@host/shop"));
        assert_eq!(of("https://x:pw1@host/shop"), "host/shop");
        assert!(!of("alice@host:shop").contains("alice"));
        assert_eq!(of("git@github.com:acme/app.git"), "acme/app");
        let port = "ssh://alice@host:2222/shop";
        assert_ne!(of(port), of("ssh://bob@host:2222/shop"));
        assert_ne!(of(port), of("ssh://alice@other:2222/shop"));
        assert_eq!(of(port), of("ssh://alice:pw1@host/shop"));
        assert_ne!(of("ssh://one:2222/shop"), of("ssh://two:2222/shop"));
        assert_eq!(of("ssh://git@host:2222/acme/app.git"), "acme/app");
        assert_eq!(of("https://host:8443/shop.git"), "host/shop");
        assert_eq!(of("https://host:8443/@acme/app"), "@acme/app");
        for secret in ["https://x:pw1@host", "https://x:p/pw1@host/shop"] {
            assert!(!of(secret).contains("pw1"), "{}", of(secret));
        }
        assert_eq!(of("acme/app"), "acme/app");
        assert_eq!(of("host:shop"), "host/shop");
        assert_eq!(of("file:///srv/git/app.git"), "git/app");
        assert_eq!(repo_of("origin"), None);
    }

    fn effect(kind: Kind, state: State, branch: Option<&str>) -> Effect {
        let head = |b: &str| Target::Head {
            repo: "acme/app".into(),
            branch: b.into(),
        };
        Effect {
            kind,
            state,
            target: branch.map(head),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_clear_success_is_done() {
        let ok = Seen {
            ok: Some(true),
            last: true,
            ..Default::default()
        };
        assert_eq!(settle(ok), State::Done);
        assert_eq!(settle(Seen { last: false, ..ok }), State::Unknown);
        assert_eq!(settle(Seen { left: true, ..ok }), State::Unknown);
        let failed = Seen {
            ok: Some(false),
            ..ok
        };
        assert_eq!(settle(failed), State::Unknown);
        assert_eq!(settle(Seen::default()), State::Unknown);
    }

    #[test]
    fn a_second_pr_waits_for_the_fate_of_the_first() {
        let first = [effect(Kind::Pr, State::Unknown, Some("work/a"))];
        let same = first[0].target.clone();
        let other = effect(Kind::Pr, State::Begun, Some("work/b")).target;
        assert!(before(&first, Kind::Pr, same.as_ref()).is_some());
        assert!(before(&first, Kind::Pr, None).is_some());
        assert!(before(&first, Kind::Pr, other.as_ref()).is_none());
        assert!(before(&first, Kind::Merge, None).is_none());
        let done = [effect(Kind::Pr, State::Done, Some("work/a"))];
        assert_eq!(again(&done[0]), Again::Exists);
        assert!(before(&done, Kind::Pr, None).is_none());
        let pushed = [effect(Kind::Push, State::Done, Some("work/a"))];
        assert!(before(&pushed, Kind::Push, same.as_ref()).is_none());
    }
}
