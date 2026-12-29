//! `<config>/catalog/`: one folder an item, versions never rewritten, a lock
//! of the file system because servers share it. Here is its boundary and what
//! `deck.role.*` answers.

use serde::{Deserialize, Serialize};

use crate::item::{Item, Kind, Origin, Resolved, State, Version};

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Missing => f.write_str("not there"),
            Error::Conflict { revision } => write!(
                f,
                "it was changed meanwhile and is at revision {revision} now: look at it again"
            ),
            Error::Used(by) => write!(f, "it is used by {}", by.join(", ")),
            Error::Invalid(why) | Error::UsersOwn(why) | Error::Disk(why) => f.write_str(why),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Missing,
    /// Another change came first; the item is at this revision now.
    Conflict {
        revision: u64,
    },
    /// It is used: by these.
    Used(Vec<String>),
    Invalid(String),
    /// An agent asked for what only the user decides.
    UsersOwn(String),
    Disk(String),
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::Missing => "not_found",
            Error::Conflict { .. } => "conflict",
            Error::Used(_) => "in_use",
            Error::Invalid(_) => "invalid_params",
            Error::UsersOwn(_) => "users_own",
            Error::Disk(_) => "catalog_error",
        }
    }
}

/// The boundary to the catalogue. Every change names the revision it was made
/// on and is on disk when it returns.
pub trait Catalogue: Send + Sync {
    fn list(&self, kind: Kind) -> Result<Vec<Item>, Error>;
    fn get(&self, kind: Kind, id: &str) -> Result<Item, Error>;
    /// `n` 0: the active one.
    fn version(&self, kind: Kind, id: &str, n: u32) -> Result<Version, Error>;
    /// Keeps a new version (its `n` is given here) and makes it the active
    /// one if `active`. `revision` `None`: a new item.
    fn put(&self, put: Put) -> Result<Item, Error>;
    /// Changes `item.json` alone: title, active, state, why, pinned, uses.
    fn set(&self, item: &Item) -> Result<Item, Error>;
    /// Not while something refers to it.
    fn delete(&self, kind: Kind, id: &str, revision: u64) -> Result<(), Error>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Put {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub revision: Option<u64>,
    pub version: Version,
    pub active: bool,
}

/// One role of `deck.role.list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleShort {
    pub id: String,
    pub title: String,
    pub purpose: String,
    pub active: u32,
    pub last: u32,
    pub revision: u64,
    pub state: State,
    pub pinned: bool,
    /// Of the active version.
    pub origin: Origin,
    pub parent: Option<String>,
}

/// The reply of `deck.role.list` and `.delete`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RoleList {
    pub roles: Vec<RoleShort>,
}

/// The reply of `deck.role.show` and of every method that changes one role:
/// `create`, `edit`, `clone`, `import`, `pin`, `archive`, `rollback`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleShow {
    pub item: Item,
    /// The version asked for, else the active one.
    pub version: Version,
    pub resolved: Resolved,
    /// All there are, the newest first, without their bodies.
    pub versions: Vec<VersionShort>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VersionShort {
    pub n: u32,
    pub at_ms: u64,
    pub origin: Origin,
    pub note: String,
    pub hash: String,
}

impl From<&Version> for VersionShort {
    fn from(v: &Version) -> Self {
        VersionShort {
            n: v.n,
            at_ms: v.at_ms,
            origin: v.origin.clone(),
            note: v.note.clone(),
            hash: v.hash.clone(),
        }
    }
}

/// The reply of `deck.role.diff`: field by field, those that differ.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub from: u32,
    pub to: u32,
    pub fields: Vec<FieldDiff>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FieldDiff {
    pub field: String,
    pub before: String,
    pub after: String,
}

/// The reply of `deck.role.export`, and what `deck.role.import` takes: an item
/// with the version that counts, without its uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Export {
    /// Always `deck-role/1`.
    pub format: String,
    pub id: String,
    pub title: String,
    pub version: Version,
}
