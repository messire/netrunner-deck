//! The catalogue on disk: `<config>/catalog/<kind>/<id>/item.json` and
//! `versions/<n>.json`. A change holds a lock of the file system, writes a new
//! version first and `item.json` last: what was cut short in between was never
//! there, and the next change writes over it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::item::{is_id, Body, Item, Kind, Origin, Role, State, Version, USES_KEPT};
use crate::resolve::{resolve, role_of};
use crate::store::{Catalogue, Error, Put};

pub struct Disk {
    root: PathBuf,
}

fn failed(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error::Disk(format!("{}: {e}", path.display()))
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T, Error> {
    let text = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Error::Missing),
        text => text.map_err(failed(path))?,
    };
    serde_json::from_slice(&text).map_err(|e| Error::Disk(format!("{}: {e}", path.display())))
}

fn write(path: &Path, of: &impl Serialize) -> Result<(), Error> {
    let text = serde_json::to_vec_pretty(of).map_err(|e| Error::Disk(e.to_string()))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed(dir))?;
    }
    let tmp = path.with_extension("tmp");
    let written = File::create(&tmp)
        .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        failed(path)(e)
    })
}

impl Disk {
    /// `root`: `<config>/catalog`. Nothing is made there before the first change.
    pub fn new(root: PathBuf) -> Disk {
        Disk { root }
    }
    fn dir(&self, kind: Kind, id: &str) -> Result<PathBuf, Error> {
        // An id becomes a path here and nowhere else.
        if !is_id(id) {
            return Err(Error::Invalid(format!("{id}: not an id")));
        }
        Ok(self.root.join(kind.word()).join(id))
    }
    fn version_file(&self, kind: Kind, id: &str, n: u32) -> Result<PathBuf, Error> {
        Ok(self
            .dir(kind, id)?
            .join("versions")
            .join(format!("{n}.json")))
    }
    /// Against other threads and the other servers of this user.
    fn lock(&self) -> Result<File, Error> {
        self.lock_of("lock")
    }
    fn lock_of(&self, name: &str) -> Result<File, Error> {
        let path = self.root.join(name);
        std::fs::create_dir_all(&self.root).map_err(failed(&self.root))?;
        let mut options = File::options();
        let file = options.create(true).truncate(false).write(true).open(&path);
        let file = file.map_err(failed(&path))?;
        loop {
            match file.lock() {
                Ok(()) => return Ok(file),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(failed(&path)(e)),
            }
        }
    }
    /// Reads and changes `<name>.json` beside the kinds, alone among the
    /// servers of this user. Its lock is its own, so `change` may use the
    /// catalogue; it must not wait for anything long. A file that cannot be
    /// read is an error, never an empty one.
    pub fn shared<T, R>(&self, name: &str, change: impl FnOnce(&mut T) -> R) -> Result<R, Error>
    where
        T: DeserializeOwned + Serialize + Default + Clone + PartialEq,
    {
        let _one = self.lock_of(&format!("{name}.lock"))?;
        let path = self.root.join(format!("{name}.json"));
        let old: T = match read(&path) {
            Err(Error::Missing) => T::default(),
            old => old?,
        };
        let mut new = old.clone();
        let out = change(&mut new);
        if new != old {
            write(&path, &new)?;
        }
        Ok(out)
    }
    /// The roles whose version counts.
    fn roles(&self) -> Result<BTreeMap<String, (u32, Role)>, Error> {
        let mut all = BTreeMap::new();
        for item in self.list(Kind::Role)? {
            if item.active > 0 {
                let v = self.version(Kind::Role, &item.id, item.active)?;
                all.insert(item.id, (v.n, role_of(&v)?.clone()));
            }
        }
        Ok(all)
    }
    /// May `id` have this role? If it is to count, those below it must still
    /// be whole with it. Returns its parents, `<id>@<version>`.
    fn fits(&self, id: &str, n: u32, role: &Role, counts: bool) -> Result<Vec<String>, Error> {
        let mut all = self.roles()?;
        let whole = |all: &BTreeMap<String, (u32, Role)>, id: &str, n: u32, role: &Role| {
            resolve(id, n, role, &|up| {
                all.get(up).cloned().ok_or(Error::Missing)
            })
        };
        let parents = whole(&all, id, n, role)?.parents;
        if counts {
            all.insert(id.into(), (n, role.clone()));
            for (other, (n, role)) in &all {
                // Only what this change breaks: something else may be broken already.
                if other != id && above(&all, other).iter().any(|up| up == id) {
                    whole(&all, other, *n, role)?;
                }
            }
        }
        Ok(parents)
    }
}

/// Those above `id`, as far as a circle lets one go.
fn above(all: &BTreeMap<String, (u32, Role)>, id: &str) -> Vec<String> {
    let mut up: Vec<String> = Vec::new();
    let mut at = id;
    while let Some(parent) = all.get(at).and_then(|(_, r)| r.parent.as_deref()) {
        if up.iter().any(|u| u == parent) {
            break;
        }
        up.push(parent.into());
        at = parent;
    }
    up
}

fn at(item: &Item, revision: u64) -> Result<(), Error> {
    let now = item.revision;
    (now == revision)
        .then_some(())
        .ok_or(Error::Conflict { revision: now })
}

/// Does this origin change things without the user? A pin keeps it out.
fn automatic(origin: &Origin) -> bool {
    !matches!(origin, Origin::User)
}

impl Catalogue for Disk {
    fn list(&self, kind: Kind) -> Result<Vec<Item>, Error> {
        let dir = self.root.join(kind.word());
        let entries = match std::fs::read_dir(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries.map_err(failed(&dir))?,
        };
        let names = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok());
        let mut names: Vec<String> = names.filter(|n| is_id(n)).collect();
        names.sort_unstable();
        let mut all = Vec::new();
        for name in names {
            match self.get(kind, &name) {
                // Being made, or being deleted.
                Err(Error::Missing) => {}
                item => all.push(item?),
            }
        }
        Ok(all)
    }

    fn get(&self, kind: Kind, id: &str) -> Result<Item, Error> {
        read(&self.dir(kind, id)?.join("item.json"))
    }

    fn version(&self, kind: Kind, id: &str, n: u32) -> Result<Version, Error> {
        let item = self.get(kind, id)?;
        let n = if n == 0 { item.active } else { n };
        if n == 0 || n > item.last {
            return Err(Error::Missing);
        }
        read(&self.version_file(kind, id, n)?)
    }

    fn put(&self, put: Put) -> Result<Item, Error> {
        let dir = self.dir(put.kind, &put.id)?;
        let _one = self.lock()?;
        let mut item = match (self.get(put.kind, &put.id), put.revision) {
            (Err(Error::Missing), None) => Item {
                v: 1,
                id: put.id.clone(),
                kind: put.kind,
                state: match put.kind {
                    Kind::Role => State::Active,
                    Kind::Learned => State::Draft,
                },
                ..Default::default()
            },
            (item, revision) => {
                let item = item?;
                at(&item, revision.unwrap_or(0))?;
                item
            }
        };
        if item.pinned && automatic(&put.version.origin) && put.version.origin != Origin::Builtin {
            return Err(Error::Invalid(format!("{} is pinned", put.id)));
        }
        if put.active && item.active > 0 && automatic(&put.version.origin) {
            // Only a trial or the user puts such a version there, by `set`.
            let now = self.version(put.kind, &put.id, item.active)?;
            let own = now.origin == put.version.origin && !item.taken.contains(&now.n);
            if !own {
                return Err(Error::Invalid(format!(
                    "{}: the version that counts is not this one's to replace",
                    put.id
                )));
            }
        }
        let n = item.last + 1;
        let parents = match (put.kind, &put.version.body) {
            (Kind::Role, Body::Role(role)) => self.fits(&put.id, n, role, put.active)?,
            (Kind::Learned, Body::Learned(_)) => Vec::new(),
            _ => return Err(Error::Invalid("the content is of another kind".into())),
        };
        let version = Version {
            n,
            hash: crate::hash(&put.version.body),
            parents,
            ..put.version
        };
        write(&self.version_file(put.kind, &put.id, n)?, &version)?;
        (item.title, item.last, item.revision) = (put.title, n, item.revision + 1);
        if put.active {
            item.active = n;
        }
        write(&dir.join("item.json"), &item)?;
        Ok(item)
    }

    fn set(&self, new: &Item) -> Result<Item, Error> {
        let dir = self.dir(new.kind, &new.id)?;
        let _one = self.lock()?;
        let old = self.get(new.kind, &new.id)?;
        at(&old, new.revision)?;
        if new.active > old.last {
            return Err(Error::Missing);
        }
        if new.kind == Kind::Role && new.active != old.active && new.active > 0 {
            let version = self.version(new.kind, &new.id, new.active)?;
            self.fits(&new.id, version.n, role_of(&version)?, true)?;
        }
        let mut item = Item {
            v: old.v,
            last: old.last,
            revision: old.revision + 1,
            ..new.clone()
        };
        let extra = item.uses.len().saturating_sub(USES_KEPT);
        item.uses.drain(..extra);
        write(&dir.join("item.json"), &item)?;
        Ok(item)
    }

    fn delete(&self, kind: Kind, id: &str, revision: u64) -> Result<(), Error> {
        let dir = self.dir(kind, id)?;
        let _one = self.lock()?;
        at(&self.get(kind, id)?, revision)?;
        if kind == Kind::Role {
            // Also a version that does not count now: a way back leads to it.
            let mut used = Vec::new();
            for other in self.list(kind)?.into_iter().filter(|o| o.id != id) {
                for n in 1..=other.last {
                    let version = self.version(kind, &other.id, n)?;
                    if role_of(&version)?.parent.as_deref() == Some(id) {
                        used.push(other.id.clone());
                        break;
                    }
                }
            }
            if !used.is_empty() {
                return Err(Error::Used(used));
            }
        }
        // Without its item.json it is gone; what is left after a cut is written over.
        let item = dir.join("item.json");
        std::fs::remove_file(&item).map_err(failed(&item))?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
