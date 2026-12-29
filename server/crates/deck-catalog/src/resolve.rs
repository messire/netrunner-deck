//! A role with its parents worked in, what an assignment gets, and the
//! comparison of two versions. No disk here: whoever asks hands in the roles.

use crate::item::{Body, Resolved, Role, State, Version, PARENTS};
use crate::store::{Catalogue, Diff, Error, FieldDiff};
use crate::Kind;

/// `(version, role)` of a role's id.
pub type Of<'a> = &'a dyn Fn(&str) -> Result<(u32, Role), Error>;

fn joined(outer: &[String], own: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for one in outer.iter().chain(own) {
        if !all.contains(one) {
            all.push(one.clone());
        }
    }
    all
}

/// `own` within `outer`: lists add, limits and rights narrow, a text of its
/// own counts, instructions stand after those of the parent.
fn within(own: Role, outer: Role) -> Result<Role, Error> {
    let text = |own: String, outer: String| if own.is_empty() { outer } else { own };
    let both = |outer: String, own: String| match (outer.is_empty(), own.is_empty()) {
        (false, false) => format!("{outer}\n\n{own}"),
        (true, _) => own,
        _ => outer,
    };
    let scope = match (own.scope, outer.scope) {
        (Some(a), Some(b)) if a != b => {
            let why = format!("its project is {a}, that of its parent {b}");
            return Err(Error::Invalid(why));
        }
        (a, b) => a.or(b),
    };
    Ok(Role {
        purpose: text(own.purpose, outer.purpose),
        instructions: both(outer.instructions, own.instructions),
        result: text(own.result, outer.result),
        accept: joined(&outer.accept, &own.accept),
        needs: joined(&outer.needs, &own.needs),
        limits: own.limits.within(outer.limits),
        may_delegate: own.may_delegate && outer.may_delegate,
        // The first is the best, and the nearer one knows better.
        prefer: joined(&own.prefer, &outer.prefer),
        parent: own.parent,
        scope,
    })
}

/// Works the parents in. Refused: a circle, more than [`PARENTS`] of them, one
/// that is not there.
pub fn resolve(id: &str, version: u32, role: &Role, of: Of) -> Result<Resolved, Error> {
    let mut seen = vec![id.to_string()];
    let mut parents = Vec::new();
    let mut chain = vec![role.clone()];
    while let Some(up) = chain.last().and_then(|r| r.parent.clone()) {
        if seen.contains(&up) {
            let round = format!("{} -> {up}", seen.join(" -> "));
            return Err(Error::Invalid(format!("a circle of parents: {round}")));
        }
        if parents.len() == PARENTS {
            let why = format!("{id}: more than {PARENTS} parents, one above the other");
            return Err(Error::Invalid(why));
        }
        let (n, role) = of(&up).map_err(|e| match e {
            Error::Missing => Error::Invalid(format!("the parent {up} is not there")),
            e => e,
        })?;
        parents.push(format!("{up}@{n}"));
        seen.push(up);
        chain.push(role);
    }
    let mut whole = chain.pop().unwrap_or_default();
    while let Some(own) = chain.pop() {
        whole = within(own, whole)?;
    }
    Ok(Resolved {
        id: id.into(),
        version,
        parents,
        hash: crate::hash(&whole),
        role: whole,
    })
}

pub fn role_of(version: &Version) -> Result<&Role, Error> {
    match &version.body {
        Body::Role(role) => Ok(role),
        Body::Learned(_) => Err(Error::Invalid("not a role".into())),
    }
}

/// The version of a role that counts.
fn active(all: &dyn Catalogue, id: &str) -> Result<(u32, Role), Error> {
    let version = all.version(Kind::Role, id, 0)?;
    Ok((version.n, role_of(&version)?.clone()))
}

/// Version `n` (0: the active one) with the parents as they are now.
pub fn resolved(all: &dyn Catalogue, id: &str, n: u32) -> Result<Resolved, Error> {
    let version = all.version(Kind::Role, id, n)?;
    resolve(id, version.n, role_of(&version)?, &|up| active(all, up))
}

/// What a task gets for a role it is given: the resolved one, to be kept with
/// the attempt. Refused here, and only here: an archived role, one of another
/// project, and one an agent or an import made that nobody has taken yet.
pub fn assign(
    all: &dyn Catalogue,
    id: &str,
    task: Option<&str>,
    project: Option<&str>,
) -> Result<Resolved, Error> {
    let item = all.get(Kind::Role, id)?;
    if item.state == State::Archived {
        return Err(Error::Invalid(format!("the role {id} is archived")));
    }
    // While none counts, the last one is there for the task it was made in.
    let own = item.active == 0
        && item.last > 0
        && all
            .version(Kind::Role, id, item.last)?
            .origin
            .usable_in(task);
    let n = if own { item.last } else { item.active };
    allowed(all, id, n, task, project).map_err(|e| match e {
        Error::Missing => Error::Invalid(format!("no version of the role {id} counts yet")),
        e => e,
    })
}

/// Version `n` of a role with its parents, if it is for this task and project
/// at all: what an agent is given, and also what it may read.
pub fn allowed(
    all: &dyn Catalogue,
    id: &str,
    n: u32,
    task: Option<&str>,
    project: Option<&str>,
) -> Result<Resolved, Error> {
    let resolved = resolved(all, id, n)?;
    if let Some(of) = resolved.role.scope.as_deref() {
        if project != Some(of) {
            return Err(Error::Invalid(format!("the role {id} is for {of} alone")));
        }
    }
    let names = resolved.parents.iter().filter_map(|p| p.split_once('@'));
    for name in std::iter::once(id).chain(names.map(|(up, _)| up)) {
        let item = all.get(Kind::Role, name)?;
        let version = all.version(
            Kind::Role,
            name,
            if name == id { resolved.version } else { 0 },
        )?;
        if !item.taken.contains(&version.n) && !version.origin.usable_in(task) {
            return Err(Error::Invalid(format!(
                "the role {name} was not made by the user: until they take it, it is for the task that made it"
            )));
        }
    }
    Ok(resolved)
}

/// The same for a version that is on trial beside the one that counts: this
/// one has to be given to the task, and that one differs from it in neither
/// parent nor project.
pub fn on_trial(
    all: &dyn Catalogue,
    id: &str,
    n: u32,
    task: Option<&str>,
    project: Option<&str>,
) -> Result<Resolved, Error> {
    let now = assign(all, id, task, project)?;
    let new = resolved(all, id, n)?;
    if new.role.scope != now.role.scope || new.role.parent != now.role.parent {
        return Err(Error::Invalid(format!(
            "the trial of {id} is of another place"
        )));
    }
    Ok(new)
}

/// As the version was when it was made: with the parents' versions of then.
fn as_made(all: &dyn Catalogue, id: &str, version: &Version) -> Result<Resolved, Error> {
    resolve(id, version.n, role_of(version)?, &|up| {
        let then = version.parents.iter().filter_map(|p| p.split_once('@'));
        let then = then.filter(|(name, _)| *name == up).next_back();
        match then.and_then(|(_, n)| n.parse().ok()) {
            Some(n) => {
                let v = all.version(Kind::Role, up, n)?;
                Ok((n, role_of(&v)?.clone()))
            }
            None => active(all, up),
        }
    })
}

/// Field by field, parents worked in. The active version is shown with its
/// parents as they are now, any other with those it was made on: so a change
/// of a parent is seen too, also from the active version to itself.
pub fn diff(all: &dyn Catalogue, id: &str, from: u32, to: u32) -> Result<Diff, Error> {
    let item = all.get(Kind::Role, id)?;
    let (a, b) = (
        all.version(Kind::Role, id, from)?,
        all.version(Kind::Role, id, to)?,
    );
    let before = as_made(all, id, &a)?;
    let after = if b.n == item.active {
        resolved(all, id, b.n)?
    } else {
        as_made(all, id, &b)?
    };
    let fields = fields(&before)
        .into_iter()
        .zip(fields(&after))
        .filter(|(a, b)| a.1 != b.1)
        .map(|((field, before), (_, after))| FieldDiff {
            field: field.into(),
            before,
            after,
        })
        .collect();
    Ok(Diff {
        from: a.n,
        to: b.n,
        fields,
    })
}

fn fields(of: &Resolved) -> Vec<(&'static str, String)> {
    let r = &of.role;
    let limit = |name: &str, n: Option<u64>| n.map(|n| format!("{name} {n}"));
    let limits = [
        limit("minutes", r.limits.minutes.map(u64::from)),
        limit("attempts", r.limits.attempts.map(u64::from)),
        limit("workers", r.limits.workers.map(u64::from)),
        limit("tokens", r.limits.tokens),
    ];
    vec![
        ("purpose", r.purpose.clone()),
        ("instructions", r.instructions.clone()),
        ("result", r.result.clone()),
        ("accept", r.accept.join("\n")),
        ("needs", r.needs.join("\n")),
        (
            "limits",
            limits.into_iter().flatten().collect::<Vec<_>>().join("\n"),
        ),
        ("may_delegate", r.may_delegate.to_string()),
        ("prefer", r.prefer.join("\n")),
        ("parent", of.parents.join("\n")),
        ("scope", r.scope.clone().unwrap_or_default()),
    ]
}
