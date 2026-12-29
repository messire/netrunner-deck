//! The roles every build brings along; a new build adds a version, a user's
//! edit stays active.

use crate::item::{Body, Kind, Origin, Role, Version};
use crate::store::{Catalogue, Error, Put};

pub const IDS: [&str; 9] = [
    "orchestrator",
    "analyst",
    "architect",
    "executor",
    "critic",
    "reviewer",
    "tester",
    "reporter",
    "curator",
];

/// `(id, title, role)` of this build.
pub fn roles() -> Vec<(&'static str, &'static str, Role)> {
    let role = |purpose: &str, instructions: &str, result: &str, accept: &[&str]| Role {
        purpose: purpose.into(),
        instructions: instructions.into(),
        result: result.into(),
        accept: accept.iter().map(|a| a.to_string()).collect(),
        ..Default::default()
    };
    vec![
        (
            "orchestrator",
            "Orchestrator",
            Role {
                may_delegate: true,
                ..role(
                    "Leads a task to its end and answers for the result",
                    "Settle what the goal is and how one will see that it is reached. Do it yourself with one worker or none when that is enough; split only what is independent. Give each worker its goal, its limits and what it hands over. Read what they hand over, not only that they are done. Decide, and write down what you decided and why.",
                    "The finished task: what was done, what shows it, what stays open",
                    &["every point of the goal is met or named as open"],
                )
            },
        ),
        (
            "analyst",
            "Analyst",
            role(
                "Finds out what is asked and what is so",
                "Read the sources before you conclude. Keep facts, each with where it is from, apart from guesses. Name what contradicts and what is missing. Change nothing.",
                "Requirements, facts with their sources, open questions",
                &["every fact names its source", "guesses are called guesses"],
            ),
        ),
        (
            "architect",
            "Architect",
            role(
                "Decides how it is to be built",
                "Start from the code that is there and what already solves a part of it. Prefer the smallest change that meets the goal. Name the boundaries, the order of the work, what can fail and the way back. Weigh real alternatives in a sentence each.",
                "A plan: boundaries, steps, risks, the way back",
                &["every step can be checked by itself"],
            ),
        ),
        (
            "executor",
            "Executor",
            role(
                "Makes the change",
                "Read what you are about to change and who calls it. Follow the ways of the project. Make the change that was asked for and nothing beside it. Check it with the smallest test that shows it works.",
                "The change, and what was run to check it",
                &["the check was run and its outcome is given as it was"],
            ),
        ),
        (
            "critic",
            "Critic",
            role(
                "Looks for what is wrong with a plan or a decision",
                "Take the plan at its best, then look for what breaks it: a wrong assumption, a case left out, a cheaper way. Say for each objection what would show that it holds. No objection for its own sake: none is an answer too.",
                "Objections, the gravest first, each with what would show it",
                &["every objection names a case in which it matters"],
            ),
        ),
        (
            "reviewer",
            "Reviewer",
            role(
                "Judges a finished change against its goal",
                "Read the goal, then the whole change, then the code around it. Look for mistakes in behaviour first, for style last. A finding needs a place in a file, a command with its output, or an artefact. Do not mend it yourself.",
                "A verdict, with findings",
                &["every finding has a proof", "the verdict names what was not looked at"],
            ),
        ),
        (
            "tester",
            "Tester",
            role(
                "Shows whether it works",
                "Take the points of acceptance one by one and find for each what would show that it fails. Run it. Test behaviour, not how it is built. Tell a failure of the environment from one of the change.",
                "For each point: what was run, what came out, passed or not",
                &["nothing that was not run is called passed"],
            ),
        ),
        (
            "reporter",
            "Reporter",
            role(
                "Tells others what came out",
                "Say the outcome first, then what it rests on, then what stays open. Write for somebody who was not there. Take over figures and names as they are and add none.",
                "A short report",
                &["every claim can be found in the material"],
            ),
        ),
        (
            "curator",
            "Curator",
            role(
                "Mends the instructions of the other roles",
                "You read what reviews sent back in several tasks and the role those tasks worked under. Find what the remarks have in common and change the least that would have prevented it. Tell a gap in the role from a mistake of one model. Write so that it holds for any project. Drop what the role says twice.",
                "The changed fields of the role, and why",
                &["every change answers a remark of more than one task"],
            ),
        ),
    ]
}

/// Brings the roles of this build into the catalogue: one that is missing, or
/// a new version of one. It counts at once only where the newest of ours
/// counted: an edit, a way back and a pin of the user's stay.
pub fn install(all: &dyn Catalogue, now_ms: u64) -> Result<(), Error> {
    for (id, title, role) in roles() {
        let body = Body::Role(role);
        let hash = crate::hash(&body);
        let item = match all.get(Kind::Role, id) {
            Err(Error::Missing) => None,
            item => Some(item?),
        };
        let (mut ours, mut known) = (None, false);
        for n in 1..=item.as_ref().map_or(0, |i| i.last) {
            let v = all.version(Kind::Role, id, n)?;
            if v.origin == Origin::Builtin {
                // Also an older one: the servers that share this may differ in age.
                known |= v.hash == hash;
                ours = Some(n);
            }
        }
        if known {
            continue;
        }
        let counts = item
            .as_ref()
            .is_none_or(|i| !i.pinned && ours == Some(i.active));
        let put = all.put(Put {
            kind: Kind::Role,
            id: id.into(),
            title: item.as_ref().map_or(title, |i| &i.title).into(),
            revision: item.as_ref().map(|i| i.revision),
            version: Version {
                n: 0,
                at_ms: now_ms,
                origin: Origin::Builtin,
                note: String::new(),
                from: ours,
                hash: String::new(),
                parents: Vec::new(),
                body,
            },
            active: counts,
        });
        match put {
            // Another server of this user was first.
            Ok(_) | Err(Error::Conflict { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
