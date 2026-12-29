//! The boundaries of this crate in memory, for the tests of others.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::check::{Ran, Sandbox};
use crate::item::{Item, Kind, State, Version};
use crate::store::{Catalogue, Error, Put};

type Kept = BTreeMap<(Kind, String), (Item, Vec<Version>)>;

#[derive(Default)]
pub struct MemoryCatalogue(Mutex<Kept>);

impl MemoryCatalogue {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn at(item: &Item, revision: u64) -> Result<(), Error> {
    let now = item.revision;
    (now == revision)
        .then_some(())
        .ok_or(Error::Conflict { revision: now })
}

impl Catalogue for MemoryCatalogue {
    fn list(&self, kind: Kind) -> Result<Vec<Item>, Error> {
        let kept = self.kept();
        let of = kept.iter().filter(|((k, _), _)| *k == kind);
        Ok(of.map(|(_, (item, _))| item.clone()).collect())
    }
    fn get(&self, kind: Kind, id: &str) -> Result<Item, Error> {
        let kept = self.kept();
        let found = kept.get(&(kind, id.to_string())).ok_or(Error::Missing)?;
        Ok(found.0.clone())
    }
    fn version(&self, kind: Kind, id: &str, n: u32) -> Result<Version, Error> {
        let kept = self.kept();
        let (item, all) = kept.get(&(kind, id.to_string())).ok_or(Error::Missing)?;
        let n = if n == 0 { item.active } else { n };
        all.iter().find(|v| v.n == n).cloned().ok_or(Error::Missing)
    }
    fn put(&self, put: Put) -> Result<Item, Error> {
        if !crate::item::is_id(&put.id) {
            return Err(Error::Invalid(format!("{}: not an id", put.id)));
        }
        let mut kept = self.kept();
        let key = (put.kind, put.id.clone());
        match (kept.get(&key), put.revision) {
            (None, None) => {}
            (Some((item, _)), revision) => at(item, revision.unwrap_or(0))?,
            (None, Some(_)) => return Err(Error::Missing),
        }
        let (item, versions) = kept.entry(key).or_insert_with(|| {
            let item = Item {
                v: 1,
                id: put.id,
                kind: put.kind,
                state: match put.kind {
                    Kind::Role => State::Active,
                    Kind::Learned => State::Draft,
                },
                ..Default::default()
            };
            (item, Vec::new())
        });
        (item.title, item.last, item.revision) = (put.title, item.last + 1, item.revision + 1);
        if put.active {
            item.active = item.last;
        }
        versions.push(Version {
            n: item.last,
            hash: crate::hash(&put.version.body),
            ..put.version
        });
        Ok(item.clone())
    }
    fn set(&self, new: &Item) -> Result<Item, Error> {
        let mut kept = self.kept();
        let found = kept.get_mut(&(new.kind, new.id.clone()));
        let (item, _) = found.ok_or(Error::Missing)?;
        at(item, new.revision)?;
        *item = Item {
            revision: new.revision + 1,
            last: item.last,
            ..new.clone()
        };
        Ok(item.clone())
    }
    fn delete(&self, kind: Kind, id: &str, revision: u64) -> Result<(), Error> {
        let mut kept = self.kept();
        let key = (kind, id.to_string());
        at(&kept.get(&key).ok_or(Error::Missing)?.0, revision)?;
        kept.remove(&key);
        Ok(())
    }
}

/// Runs nothing and says what it was told to.
pub struct FakeSandbox(pub Ran);

impl Sandbox for FakeSandbox {
    fn run(&self, _script: &str, _input: &str, _within_ms: u64) -> Ran {
        self.0.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Body, Origin, Role};

    #[test]
    fn a_change_on_an_older_revision_is_a_conflict() {
        let all = MemoryCatalogue::default();
        let put = |revision, active| Put {
            kind: Kind::Role,
            id: "reviewer".into(),
            title: "Reviewer".into(),
            revision,
            version: Version {
                n: 0,
                at_ms: 1,
                origin: Origin::User,
                note: String::new(),
                from: None,
                hash: String::new(),
                parents: Vec::new(),
                body: Body::Role(Role::default()),
            },
            active,
        };
        assert_eq!(all.put(put(None, true)).unwrap().active, 1);
        assert_eq!(
            all.put(put(None, true)),
            Err(Error::Conflict { revision: 1 })
        );
        let second = all.put(put(Some(1), false)).unwrap();
        assert_eq!((second.active, second.last, second.revision), (1, 2, 2));
        assert_eq!(all.version(Kind::Role, "reviewer", 0).unwrap().n, 1);
        assert_eq!(
            all.delete(Kind::Role, "reviewer", 1),
            Err(Error::Conflict { revision: 2 })
        );
    }
}
