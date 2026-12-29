//! What a host asks the policy before its program is given a line (#133).
//!
//! What the disk says of the login may be wrong by the time the program
//! reads it. So where a message may not go to every account, the program is
//! started with nothing but its first question; its answer names the account
//! it uses itself, and only then the messages go out. No class and no rule
//! that asks for the account: nothing of this runs.

use crate::policy::bound::Bound;
use crate::policy::{strictest, Class, Decision, Policy, What, Who};

/// So long a program may take to name its account.
pub const NAMES_MS: u64 = 30_000;
/// So often the login on disk is compared with the program's.
pub const LOOK_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Says {
    Go,
    /// The program has not named its account yet.
    Wait,
    /// It is ended, and the messages are kept. Why, for a person.
    No(String),
}

#[derive(Debug, Clone, Default)]
pub struct Gate {
    /// `account`: the one the program itself named.
    who: Who,
    /// This program was started with nothing but its first question.
    bound: bool,
    named: bool,
    since_ms: u64,
    looked_ms: u64,
}

impl Gate {
    /// A program is to be started for `who`, whose `account` is the login on
    /// disk and whose `class` the session had before. `Go`: as ever; `Wait`:
    /// with its first question alone; `No`: not at all.
    pub fn begin(&mut self, policy: &dyn Policy, who: Who, now_ms: u64) -> Says {
        *self = Gate {
            who,
            since_ms: now_ms,
            looked_ms: now_ms,
            ..Gate::default()
        };
        self.classify(policy, &Bound::default());
        let (on_disk, nobody) = (
            self.who.account.take(),
            policy.decide(&self.who, &What::Send),
        );
        self.bound = self.who.class.is_some() || !nobody.allowed();
        if !self.bound {
            return Says::Go;
        }
        match self.may(policy, on_disk) {
            Says::Go => Says::Wait,
            no => no,
        }
    }

    pub fn class(&self) -> Option<Class> {
        self.who.class
    }

    /// The account the program named.
    pub fn account(&self) -> Option<String> {
        self.who.account.clone()
    }

    /// Whether what must hold under a class must hold here.
    pub fn is_bound(&self) -> bool {
        self.bound
    }

    /// The program named the account it uses; `None`: it named none.
    pub fn named(&mut self, policy: &dyn Policy, account: Option<String>) -> Says {
        (self.who.account, self.named) = (account, true);
        self.before(policy, &Bound::default())
    }

    /// Before a message is written. `raised`: what the session is bound by on
    /// disk, which grows with what it reads.
    pub fn before(&mut self, policy: &dyn Policy, raised: &Bound) -> Says {
        self.classify(policy, raised);
        if self.bound && !self.named {
            return Says::Wait;
        }
        if self.who.class.is_some() && self.who.account.is_none() {
            return Says::No("the program did not name the account it uses".into());
        }
        let account = self.who.account.clone();
        self.may(policy, account)
    }

    /// Whether what this program works on may go to `account`, too.
    pub fn may_go_to(&mut self, policy: &dyn Policy, account: &str) -> Says {
        match self.bound {
            true => self.may(policy, Some(account.into())),
            false => Says::Go,
        }
    }

    /// Now and then: is it still the account that was asked about? `login`:
    /// that on disk, which is only read when it is time.
    pub fn look(
        &mut self,
        policy: &dyn Policy,
        raised: &Bound,
        login: impl FnOnce() -> Option<String>,
        now_ms: u64,
    ) -> Says {
        self.classify(policy, raised);
        if self.bound && !self.named {
            return match now_ms >= self.since_ms + NAMES_MS {
                true => Says::No("the program did not name the account it uses".into()),
                false => Says::Wait,
            };
        }
        if now_ms < self.looked_ms + LOOK_MS {
            return Says::Go;
        }
        self.looked_ms = now_ms;
        if self.who.class.is_some() && login() != self.who.account {
            // It may take the other login up by itself: that is not known.
            return Says::No("this machine's login was changed".into());
        }
        self.before(policy, raised)
    }

    /// Nothing is lowered here: a new session has a gate of its own.
    fn classify(&mut self, policy: &dyn Policy, raised: &Bound) {
        let folder = self.who.cwd.as_deref().and_then(|c| policy.class_of(c));
        self.who.class = strictest([self.who.class, folder, raised.class]);
        self.who.seen.extend(raised.seen.iter().cloned());
        self.who.seen.sort();
        self.who.seen.dedup();
    }

    fn may(&mut self, policy: &dyn Policy, account: Option<String>) -> Says {
        let who = Who {
            account,
            ..self.who.clone()
        };
        match policy.decide(&who, &What::Send) {
            Decision::Allowed { raise } => {
                self.who.class = strictest([self.who.class, raise]);
                Says::Go
            }
            Decision::Denied { why, .. } => Says::No(why),
            Decision::Ask { risk, .. } => Says::No(risk),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::fake::{Allows, Denies};
    use crate::policy::Questions;

    /// `/closed` is private and for one account alone.
    struct One(Mutex<&'static str>);

    impl Policy for One {
        fn decide(&self, who: &Who, _: &What) -> Decision {
            let allowed = who.account.as_deref() == Some(*self.0.lock().unwrap());
            if who.class.is_none() || allowed {
                return Decision::ALLOWED;
            }
            Decision::Denied {
                why: "not this account".into(),
                instead: None,
            }
        }
        fn class_of(&self, path: &str) -> Option<Class> {
            path.starts_with("/closed").then_some(Class::Private)
        }
        fn questions(&self, _: &Who) -> Questions {
            Questions::Card
        }
    }

    fn who(cwd: &str, account: &str) -> Who {
        Who {
            cwd: Some(cwd.into()),
            account: Some(account.into()),
            ..Who::default()
        }
    }

    fn account(id: &str) -> Option<String> {
        Some(id.into())
    }

    fn unread() -> Option<String> {
        panic!("the login is not read")
    }

    #[test]
    fn without_a_policy_nothing_is_waited_for() {
        let free = Bound::default();
        let mut g = Gate::default();
        assert_eq!(g.begin(&Allows, who("/x", "a"), 0), Says::Go);
        assert!(!g.is_bound());
        assert_eq!(g.before(&Allows, &free), Says::Go);
        assert_eq!(g.look(&Allows, &free, unread, 1), Says::Go);
        // Not even for a program that names no account.
        assert_eq!(g.named(&Allows, None), Says::Go);
        let no = Denies("closed".into());
        assert_eq!(g.begin(&no, who("/x", "a"), 0), Says::No("closed".into()));
    }

    #[test]
    fn the_account_is_the_one_the_program_names() {
        let (one, free) = (One(Mutex::new("a")), Bound::default());
        let not = Says::No("not this account".into());
        let mut g = Gate::default();
        assert_eq!(g.begin(&one, who("/closed", "b"), 0), not, "not started");
        // The login was changed between the look and the start.
        assert_eq!(g.begin(&one, who("/closed", "a"), 0), Says::Wait);
        assert_eq!(g.before(&one, &free), Says::Wait);
        assert_eq!(g.named(&one, account("b")), not);
        assert_eq!(g.begin(&one, who("/closed", "a"), 0), Says::Wait);
        assert!(matches!(g.named(&one, None), Says::No(_)));
        assert_eq!(g.begin(&one, who("/closed", "a"), 0), Says::Wait);
        assert_eq!(g.look(&one, &free, unread, NAMES_MS - 1), Says::Wait);
        assert!(matches!(g.look(&one, &free, unread, NAMES_MS), Says::No(_)));
        assert_eq!(g.named(&one, account("a")), Says::Go);
        assert_eq!(g.before(&one, &free), Says::Go);
        // Changed between the check and the next message, and seen in time.
        let changed = || account("b");
        assert_eq!(g.look(&one, &free, unread, LOOK_MS - 1), Says::Go);
        assert!(matches!(g.look(&one, &free, changed, LOOK_MS), Says::No(_)));
        // The login is about to change.
        assert_eq!(g.may_go_to(&one, "a"), Says::Go);
        assert_eq!(g.may_go_to(&one, "b"), not);
        // Access is withdrawn.
        *one.0.lock().unwrap() = "c";
        assert_eq!(g.before(&one, &free), not);
    }

    #[test]
    fn a_session_that_read_something_closed_stays_closed() {
        let (one, free) = (One(Mutex::new("a")), Bound::default());
        let private = Bound {
            class: Some(Class::Private),
            seen: vec!["/closed".into()],
        };
        let mut g = Gate::default();
        assert_eq!(g.begin(&one, who("/open", "b"), 0), Says::Go);
        g.named(&one, account("b"));
        assert_eq!(g.before(&one, &free), Says::Go);
        assert!(matches!(g.before(&one, &private), Says::No(_)));
        assert!(matches!(g.before(&one, &free), Says::No(_)), "not lowered");
        assert_eq!(g.class(), Some(Class::Private));
        // The next program of the session, with what is on disk.
        let again = Who {
            class: Some(Class::Private),
            ..who("/open", "a")
        };
        assert_eq!(g.begin(&one, again, 0), Says::Wait);
        assert!(g.is_bound());
    }
}
