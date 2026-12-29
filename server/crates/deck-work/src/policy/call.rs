//! A call of an agent before it runs: what the policy says of all it does.

use super::{Class, Decision, Policy, Rulebook, What, Who};
use crate::effects::{Kind, Target};

/// A path the call names, real.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    pub path: String,
    /// It may go through everything below it.
    pub deep: bool,
}

/// What the call does, as the hook reads it.
#[derive(Debug, Clone, Default)]
pub struct Call {
    pub tool: String,
    pub paths: Vec<Path>,
    /// With the folder each is done in.
    pub effects: Vec<(Kind, Option<Target>, String)>,
    /// It goes to the network; to that host, where it is said.
    pub network: Option<Option<String>>,
    /// It starts another program that speaks to a model.
    pub model: bool,
    /// It names a place on the disk that nobody here can tell.
    pub strange: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Judged {
    pub decision: Decision,
    /// Projects whose data the session has from now on, and had not before.
    pub seen: Vec<String>,
    /// Those it works in and that are not written down yet: they hold for it
    /// also after it went elsewhere.
    pub stays: Vec<String>,
}

impl Rulebook {
    pub fn judge(&self, who: &Who, call: &Call) -> Judged {
        let mut out = Judged {
            decision: Decision::ALLOWED,
            seen: Vec::new(),
            stays: Vec::new(),
        };
        if self.off() {
            return out;
        }
        let limits = self.read().is_some_and(|f| !f.projects.is_empty());
        if call.strange && limits {
            out.decision = Decision::denied(
                "a path of this call names a device or a share, or it holds too many paths or commands to look at each, and nobody can tell what it reads: write it simpler, a path from its drive on".into(),
            );
        }
        for root in who.cwd.iter().flat_map(|c| self.projects(c, false)) {
            if !who.seen.iter().any(|s| s == root) {
                out.stays.push(root.into());
            }
        }
        let own = self.of(who);
        for p in &call.paths {
            for root in self.projects(&p.path, p.deep) {
                if own.contains(&root) || out.seen.iter().any(|s| s == root) {
                    continue;
                }
                let path = root.to_string();
                let said = self.decide(who, &What::Read { path: path.clone() });
                out.decision = out.decision.stricter(said);
                out.seen.push(path);
            }
        }
        // From here on it is a session that has seen them, and works there.
        let mut then = who.clone();
        then.seen.extend(out.seen.iter().cloned());
        let name = call.tool.clone();
        out.decision = out
            .decision
            .stricter(self.decide(&then, &What::Tool { name }));
        for (kind, target, dir) in &call.effects {
            let mut there = then.clone();
            there.seen.push(dir.clone());
            let (kind, target) = (*kind, target.clone());
            let said = self.decide(&there, &What::Effect { kind, target });
            out.decision = out.decision.stricter(said);
        }
        if let Some(host) = &call.network {
            let host = host.clone();
            let said = self.decide(&then, &What::Network { host });
            out.decision = out.decision.stricter(said);
        }
        let whom =
            |r: &super::Rules| r.providers.is_some() || r.accounts.is_some() || r.models.is_some();
        let limited = self.levels(&then, &[]).iter().any(|l| whom(l.rules));
        if call.model && (limited || self.class(&then).is_some()) {
            out.decision = out.decision.stricter(Decision::denied(
                "the policy says who gets what this session has, and another program would send it on without knowing that".into(),
            ));
        }
        if !matches!(
            out.decision,
            Decision::Allowed { .. } | Decision::Ask { .. }
        ) {
            out.seen.clear();
            out.stays.clear();
        }
        out
    }

    /// The class of the session once it has seen these too.
    pub fn class_with(&self, who: &Who, seen: &[String]) -> Option<Class> {
        let mut who = who.clone();
        who.seen.extend(seen.iter().cloned());
        self.class(&who)
    }

    /// The same without the server, by the hook alone: it knows neither the
    /// account nor what is held. `attempt`: the call is one of a task's.
    /// `None`: the call goes on as without a policy.
    pub fn away(&self, who: &Who, call: &Call, attempt: bool) -> Option<String> {
        const AWAY: &str = "This machine's deck-server is away, and this call needs it. It did not run: make the same call again in a minute.";
        if attempt && !call.effects.is_empty() {
            return Some(AWAY.into());
        }
        if self.off() {
            return None;
        }
        let judged = self.judge(who, call);
        let limited = !self.levels(who, &[]).is_empty() || !judged.seen.is_empty();
        match judged.decision {
            Decision::Allowed { .. }
                if judged.seen.is_empty() && (!limited || call.effects.is_empty()) =>
            {
                None
            }
            // Whom a project is for depends on the account.
            Decision::Denied { why, .. } if who.account.is_some() || !self.reads_new(who, call) => {
                Some(why)
            }
            _ => Some(AWAY.into()),
        }
    }

    fn reads_new(&self, who: &Who, call: &Call) -> bool {
        let own = self.of(who);
        let mut all = call
            .paths
            .iter()
            .flat_map(|p| self.projects(&p.path, p.deep));
        all.any(|p| !own.contains(&p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{Loaded, Rulebook};
    use serde_json::json;

    fn book() -> Rulebook {
        let file = json!({ "projects": { "/w/acme": {
            "data": "private", "accounts": ["claude:a"], "effects": { "push": "allow" }, "network": "deny",
        }}});
        Rulebook::new(Loaded::of(Ok(Some(file.to_string()))))
    }

    fn who(cwd: &str) -> Who {
        Who {
            cwd: Some(cwd.into()),
            account: Some("claude:a".into()),
            ..Default::default()
        }
    }

    fn reads(path: &str, deep: bool) -> Call {
        Call {
            tool: "Bash".into(),
            paths: vec![Path {
                path: path.into(),
                deep,
            }],
            ..Default::default()
        }
    }

    fn pushes(dir: &str) -> Call {
        Call {
            tool: "Bash".into(),
            effects: vec![(Kind::Push, None, dir.into())],
            ..Default::default()
        }
    }

    #[test]
    fn reading_a_stricter_project_raises_the_session_or_is_denied() {
        for call in [reads("/w/acme/key", false), reads("/w", true)] {
            let j = book().judge(&who("/x"), &call);
            assert_eq!(
                j.decision,
                Decision::Allowed {
                    raise: Some(Class::Private)
                }
            );
            assert_eq!(j.seen, ["/w/acme"]);
            let other = Who {
                account: Some("claude:b".into()),
                ..who("/x")
            };
            let j = book().judge(&other, &call);
            assert!(!j.decision.allowed() && j.seen.is_empty(), "{j:?}");
        }
        assert_eq!(
            book().judge(&who("/x"), &reads("/w", false)).seen,
            Vec::<String>::new()
        );
    }

    #[test]
    fn what_was_read_goes_nowhere_in_the_same_call() {
        let both = Call {
            network: Some(None),
            ..reads("/w/acme/key", false)
        };
        assert!(!book().judge(&who("/x"), &both).decision.allowed());
        let model = Call {
            model: true,
            ..reads("/w/acme/key", false)
        };
        assert!(!book().judge(&who("/x"), &model).decision.allowed());
        let model = Call {
            model: true,
            ..reads("/x/a", false)
        };
        assert!(book().judge(&who("/x"), &model).decision.allowed());
    }

    #[test]
    fn another_model_is_no_way_round_the_accounts() {
        let file = json!({ "projects": { "/w/acme": { "providers": ["claude"] }, "/w/open": {} }});
        let book = Rulebook::new(Loaded::of(Ok(Some(file.to_string()))));
        let model = Call {
            model: true,
            ..Default::default()
        };
        assert!(!book.judge(&who("/w/acme"), &model).decision.allowed());
        assert!(book.judge(&who("/w/open"), &model).decision.allowed());
    }

    #[test]
    fn a_worktree_is_the_project() {
        let mut b = book();
        b.trees = crate::policy::Trees {
            main: |p| {
                p.strip_prefix("/trees/a")
                    .map(|rest| format!("/w/acme{rest}"))
            },
            of: |root| Vec::from_iter((root == "/w/acme").then(|| "/trees/a".into())),
        };
        let other = Who {
            account: Some("claude:b".into()),
            ..who("/x")
        };
        for call in [reads("/trees/a/key", false), reads("/trees", true)] {
            assert_eq!(b.judge(&who("/x"), &call).seen, ["/w/acme"]);
            assert!(!b.judge(&other, &call).decision.allowed());
        }
        assert!(b.judge(&other, &reads("/trees", false)).decision.allowed());
        assert_eq!(b.class(&who("/trees/a/src")), Some(Class::Private));
        assert!(matches!(
            b.judge(
                &who("/x"),
                &Call {
                    effects: vec![(Kind::Pr, None, "/trees/a".into())],
                    ..Default::default()
                }
            )
            .decision,
            Decision::Ask { .. }
        ));
    }

    #[test]
    fn a_project_below_the_repository_is_found_from_a_worktree() {
        let file = r#"{"projects":{"/w/acme/sub":{"data":"private"}}}"#;
        let mut b = Rulebook::new(Loaded::of(Ok(Some(file.into()))));
        b.trees.main = |p| {
            p.strip_prefix("/trees/a")
                .map(|rest| format!("/w/acme{rest}"))
        };
        assert_eq!(b.projects("/trees/a", true), ["/w/acme/sub"]);
        assert!(b.projects("/trees/a", false).is_empty());
        assert!(b.projects("/trees/a/other", true).is_empty());
    }

    #[test]
    fn the_project_it_works_in_goes_with_the_session() {
        let j = book().judge(&who("/w/acme/src"), &reads("/w/acme/a", false));
        assert_eq!((j.seen.len(), j.stays), (0, vec!["/w/acme".to_string()]));
        let after = Who {
            seen: vec!["/w/acme".into()],
            ..who("/w/acme")
        };
        assert!(book()
            .judge(&after, &reads("/w/acme/a", false))
            .stays
            .is_empty());
    }

    #[test]
    fn a_tool_is_judged_with_what_the_call_reads() {
        let file = json!({ "projects": { "/w/acme": { "tools": ["Read"] } }});
        let book = Rulebook::new(Loaded::of(Ok(Some(file.to_string()))));
        assert!(!book
            .judge(&who("/x"), &reads("/w/acme/a", false))
            .decision
            .allowed());
        assert!(book
            .judge(&who("/x"), &reads("/x/a", false))
            .decision
            .allowed());
    }

    #[test]
    fn a_place_nobody_can_tell_is_refused_where_projects_are_limited() {
        let call = Call {
            strange: true,
            ..Default::default()
        };
        assert!(!book().judge(&who("/x"), &call).decision.allowed());
        let node = Rulebook::new(Loaded::of(Ok(Some(r#"{"node":{}}"#.into()))));
        assert!(node.judge(&who("/x"), &call).decision.allowed());
    }

    #[test]
    fn an_effect_counts_where_it_is_done() {
        let pr = Call {
            effects: vec![(Kind::Pr, None, "/w/acme".into())],
            ..Default::default()
        };
        assert!(matches!(
            book().judge(&who("/x"), &pr).decision,
            Decision::Ask { .. }
        ));
        assert!(book().judge(&who("/x"), &pushes("/x")).decision.allowed());
    }

    #[test]
    fn without_the_server_only_what_needs_it_is_refused() {
        let b = book();
        let away = |cwd: &str, call: &Call, attempt: bool| {
            let me = Who {
                account: None,
                ..who(cwd)
            };
            b.away(&me, call, attempt)
                .map(|w| w.contains("again in a minute"))
        };
        assert_eq!(away("/x", &reads("/x/a", false), false), None);
        assert_eq!(
            away("/x", &pushes("/x"), false),
            None,
            "another chat: as today"
        );
        assert_eq!(away("/x", &pushes("/x"), true), Some(true), "an attempt's");
        assert_eq!(away("/w/acme", &reads("/w/acme/a", false), false), None);
        assert_eq!(away("/w/acme", &pushes("/w/acme"), false), Some(true));
        assert_eq!(away("/x", &reads("/w/acme/a", false), false), Some(true));
        assert_eq!(
            away(
                "/w/acme",
                &Call {
                    network: Some(None),
                    ..Default::default()
                },
                false
            ),
            Some(false)
        );
        let none = Rulebook::new(Loaded::None);
        assert_eq!(none.away(&who("/x"), &pushes("/x"), false), None);
        assert!(none.away(&who("/x"), &pushes("/x"), true).is_some());
        let broken = Rulebook::new(Loaded::Broken("x".into()));
        assert!(broken
            .away(&who("/x"), &reads("/x/a", false), false)
            .is_some());
    }
}
