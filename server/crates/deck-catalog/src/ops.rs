//! What `deck.role.*` does: the same operations for the user in Deck and for
//! an agent in its shell. They differ in what counts at once: a role that an
//! agent made is for the task that made it, and what the user or a build put
//! there is not an agent's to replace, archive or delete.

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::item::{Body, Item, Kind, Origin, Role, State, Version};
use crate::resolve::{allowed, diff, resolved, role_of};
use crate::store::{Catalogue, Error, Export, Put, RoleList, RoleShort, RoleShow, VersionShort};

pub const FORMAT: &str = "deck-role/1";

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    User,
    Agent(Agent),
}

/// What the server knows of an agent that asks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Agent {
    pub task: Option<String>,
    /// The key of its project.
    pub project: Option<String>,
    /// A policy hides the catalogue from it.
    pub hidden: bool,
}

impl By {
    fn origin(&self) -> Origin {
        match self {
            By::User => Origin::User,
            By::Agent(a) => Origin::Agent {
                task: a.task.clone().unwrap_or_default(),
            },
        }
    }

    /// Did the caller make it? An agent without a task is nobody in
    /// particular, so nothing is its own.
    fn made(&self, origin: &Origin) -> bool {
        *origin == self.origin()
            && *origin
                != Origin::Agent {
                    task: String::new(),
                }
    }
}

/// Tasks that are not over and work under this role.
pub type UsedBy<'a> = &'a dyn Fn(&str) -> Vec<String>;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Asked {
    id: String,
    title: Option<String>,
    note: String,
    revision: Option<u64>,
    version: u32,
    from: u32,
    to: u32,
    #[serde(rename = "as")]
    new: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
    role: Value,
}

fn read<T: DeserializeOwned>(what: &str, v: Value) -> Result<T, Error> {
    serde_json::from_value(v).map_err(|e| Error::Invalid(format!("{what}: {e}")))
}

/// The fields somebody gave of a role; a name that is none is a mistake of
/// theirs and not to be lost in silence.
fn fields(role: &Value) -> Result<serde_json::Map<String, Value>, Error> {
    let known = json!(Role::default());
    match role {
        Value::Null => Ok(Default::default()),
        Value::Object(new) => match new.keys().find(|k| known.get(k.as_str()).is_none()) {
            Some(k) => Err(Error::Invalid(format!("role: there is no field {k}"))),
            None => Ok(new.clone()),
        },
        _ => Err(Error::Invalid("role: not an object".into())),
    }
}

/// What a new version may not keep.
#[derive(Clone, Copy)]
pub struct Clean<'a> {
    /// A text without the secrets in it.
    pub text: &'a dyn Fn(&str) -> String,
    /// Has a name, which cannot do without a part of it, a secret in it?
    pub secret: &'a dyn Fn(&str) -> bool,
}

impl Clean<'_> {
    fn texts(&self, v: &mut Value) {
        match v {
            Value::String(s) => *s = (self.text)(s),
            Value::Array(all) => all.iter_mut().for_each(|v| self.texts(v)),
            _ => {}
        }
    }

    fn name(&self, field: &str, v: &Value) -> Result<(), Error> {
        match v {
            Value::String(s) if (self.secret)(s) => Err(Error::Invalid(format!(
                "{field}: there is a secret in it, and it would be kept: take it out"
            ))),
            Value::Array(all) => all.iter().try_for_each(|v| self.name(field, v)),
            _ => Ok(()),
        }
    }

    /// The fields of `v`, by what each of them is.
    fn fields(&self, v: &mut Value) -> Result<(), Error> {
        const TEXTS: [&str; 6] = [
            "title",
            "note",
            "purpose",
            "instructions",
            "result",
            "accept",
        ];
        for (k, v) in v.as_object_mut().into_iter().flatten() {
            match TEXTS.contains(&k.as_str()) {
                true => self.texts(v),
                false => self.name(k, v)?,
            }
        }
        Ok(())
    }

    /// The parameters of what makes a new version.
    fn asked(&self, method: &str, params: &mut Value) -> Result<(), Error> {
        for k in ["title", "note"] {
            params.get_mut(k).into_iter().for_each(|v| self.texts(v));
        }
        // (`id` names what is there already, or is new.)
        for k in [Some("as"), (method == "create").then_some("id")] {
            let k = k.unwrap_or_default();
            params.get(k).map_or(Ok(()), |v| self.name(k, v))?;
        }
        let Some(role) = params.get_mut("role") else {
            return Ok(());
        };
        self.fields(role)?;
        // Of a file: what else its version says of itself is not kept.
        let body = role.pointer_mut("/version/body");
        body.map_or(Ok(()), |b| self.fields(b))
    }
}

/// The answer to `deck.role.<method>`; `None`: there is no such method. What a
/// new version says is kept as `clean` leaves it.
pub fn call(
    all: &dyn Catalogue,
    method: &str,
    params: &Value,
    by: &By,
    used_by: UsedBy,
    clean: Clean,
    now_ms: u64,
) -> Option<Result<Value, Error>> {
    let known = [
        "list", "show", "create", "edit", "clone", "diff", "import", "export", "pin", "archive",
        "delete", "rollback",
    ];
    known.contains(&method).then(|| {
        let mut params = params.clone();
        if matches!(method, "create" | "edit" | "clone" | "import") {
            clean.asked(method, &mut params)?;
        }
        let asked = read("the parameters", params)?;
        let ops = Ops {
            all,
            by,
            now_ms,
            asked,
        };
        let reply = match method {
            "list" => json!(ops.list()?),
            "show" => json!(ops.seen(&ops.asked.id, ops.asked.version)?),
            "create" => json!(ops.create()?),
            "edit" => json!(ops.edit()?),
            "clone" => json!(ops.copy()?),
            "diff" => {
                ops.may(&ops.asked.id, ops.asked.from)?;
                ops.may(&ops.asked.id, ops.asked.to)?;
                json!(diff(all, &ops.asked.id, ops.asked.from, ops.asked.to)?)
            }
            "import" => json!(ops.import()?),
            "export" => json!(ops.export()?),
            "pin" => json!(ops.pin()?),
            "archive" => json!(ops.archive()?),
            "delete" => json!(ops.delete(used_by)?),
            _ => json!(ops.rollback()?),
        };
        Ok(reply)
    })
}

struct Ops<'a> {
    all: &'a dyn Catalogue,
    by: &'a By,
    now_ms: u64,
    asked: Asked,
}

impl Ops<'_> {
    /// Is version `n` one the caller may read? For an agent the same holds as
    /// for a role it is given; anything else is as if it were not there.
    fn may(&self, id: &str, n: u32) -> Result<(), Error> {
        let By::Agent(a) = self.by else {
            return Ok(());
        };
        if a.hidden {
            return Err(Error::Missing);
        }
        match allowed(self.all, id, n, a.task.as_deref(), a.project.as_deref()) {
            Err(Error::Disk(why)) => Err(Error::Disk(why)),
            role => role.map(drop).map_err(|_| Error::Missing),
        }
    }

    fn list(&self) -> Result<RoleList, Error> {
        let mut roles = Vec::new();
        for item in self.all.list(Kind::Role)? {
            let n = if item.active == 0 {
                item.last
            } else {
                item.active
            };
            match self.may(&item.id, n) {
                Err(Error::Missing) => continue,
                may => may?,
            }
            let version = self.all.version(Kind::Role, &item.id, n)?;
            let role = role_of(&version)?;
            roles.push(RoleShort {
                purpose: role.purpose.clone(),
                parent: role.parent.clone(),
                id: item.id,
                title: item.title,
                active: item.active,
                last: item.last,
                revision: item.revision,
                state: item.state,
                pinned: item.pinned,
                origin: version.origin,
            });
        }
        Ok(RoleList { roles })
    }

    fn seen(&self, id: &str, n: u32) -> Result<RoleShow, Error> {
        let show = self.show(id, n)?;
        self.may(id, show.version.n)?;
        Ok(show)
    }

    /// `n` 0: the active version, or the last one while none counts.
    fn show(&self, id: &str, n: u32) -> Result<RoleShow, Error> {
        let item = self.all.get(Kind::Role, id)?;
        let n = match n {
            0 if item.active == 0 => item.last,
            0 => item.active,
            n => n,
        };
        let mut versions = Vec::new();
        for n in (1..=item.last).rev() {
            match self.may(id, n) {
                Err(Error::Missing) => continue,
                may => may?,
            }
            versions.push(VersionShort::from(&self.all.version(Kind::Role, id, n)?));
        }
        Ok(RoleShow {
            version: self.all.version(Kind::Role, id, n)?,
            resolved: resolved(self.all, id, n)?,
            item,
            versions,
        })
    }

    fn put(&self, new: New) -> Result<RoleShow, Error> {
        let put = Put {
            kind: Kind::Role,
            id: new.id.clone(),
            title: new.title,
            revision: new.revision,
            version: Version {
                n: 0,
                at_ms: self.now_ms,
                origin: new.origin,
                note: self.asked.note.clone(),
                from: new.from,
                hash: String::new(),
                parents: Vec::new(),
                body: Body::Role(new.role),
            },
            active: new.active,
        };
        let item = self.all.put(put)?;
        // The one just made, also when it does not count.
        self.show(&new.id, item.last)
    }

    fn create(&self) -> Result<RoleShow, Error> {
        let role: Role = read("role", Value::Object(fields(&self.asked.role)?))?;
        let has_parent = role.parent.is_some();
        if role.purpose.trim().is_empty() && !has_parent {
            return Err(Error::Invalid("a role needs a purpose".into()));
        }
        let title = self.asked.title.clone();
        self.put(New {
            id: self.asked.id.clone(),
            title: title.unwrap_or_else(|| self.asked.id.clone()),
            revision: None,
            origin: self.by.origin(),
            from: None,
            role,
            active: true,
        })
    }

    /// `role` holds the fields that change; the others stay as they are in
    /// `version`, the one the caller had open, or in the one that counts.
    fn edit(&self) -> Result<RoleShow, Error> {
        let a = &self.asked;
        let item = self.at()?;
        let n = match a.version {
            0 if item.active == 0 => item.last,
            0 => item.active,
            n => n,
        };
        self.may(&a.id, n)?;
        let old = self.all.version(Kind::Role, &a.id, n)?;
        let mut role = serde_json::to_value(role_of(&old)?).unwrap_or_default();
        let new = fields(&a.role)?;
        if let Some(role) = role.as_object_mut() {
            role.extend(new);
        }
        let origin = self.by.origin();
        // An agent's edit of what is not its own waits for the user or a trial.
        let own = item.active > 0 && {
            let now = self.all.version(Kind::Role, &a.id, item.active)?;
            self.by.made(&now.origin) && !item.taken.contains(&now.n)
        };
        self.put(New {
            id: a.id.clone(),
            title: a.title.clone().unwrap_or(item.title),
            revision: Some(item.revision),
            active: *self.by == By::User || own,
            origin,
            from: Some(old.n),
            role: read("role", role)?,
        })
    }

    fn copy(&self) -> Result<RoleShow, Error> {
        let new = self.new_id()?;
        let show = self.seen(&self.asked.id, self.asked.version)?;
        self.put(New {
            title: self.asked.title.clone().unwrap_or(show.item.title),
            id: new,
            revision: None,
            origin: self.by.origin(),
            from: None,
            role: role_of(&show.version)?.clone(),
            active: true,
        })
    }

    fn new_id(&self) -> Result<String, Error> {
        let new = self.asked.new.clone();
        new.ok_or_else(|| Error::Invalid("as: the id of the new role".into()))
    }

    /// It counts for nobody until the user takes it, whatever the file says of
    /// where it is from; what an agent brings in is there for its own task.
    fn import(&self) -> Result<RoleShow, Error> {
        let export: Export = read("role", self.asked.role.clone())?;
        if export.format != FORMAT {
            let why = format!("{}: not {FORMAT}", export.format);
            return Err(Error::Invalid(why));
        }
        let role = role_of(&export.version)?.clone();
        let task = match self.by {
            By::User => None,
            By::Agent(a) => a.task.clone(),
        };
        self.put(New {
            id: self.asked.new.clone().unwrap_or(export.id),
            title: self.asked.title.clone().unwrap_or(export.title),
            revision: None,
            active: false,
            origin: Origin::Import { task },
            from: None,
            role,
        })
    }

    fn export(&self) -> Result<Export, Error> {
        let show = self.seen(&self.asked.id, self.asked.version)?;
        Ok(Export {
            format: FORMAT.into(),
            id: show.item.id,
            title: show.item.title,
            version: show.version,
        })
    }

    /// The item, if the change was made on what it is now.
    fn at(&self) -> Result<Item, Error> {
        let item = self.all.get(Kind::Role, &self.asked.id)?;
        self.may(
            &item.id,
            if item.active == 0 {
                item.last
            } else {
                item.active
            },
        )?;
        let asked = self.asked.revision;
        let asked = asked.ok_or_else(|| Error::Invalid("revision: which one you saw".into()))?;
        if asked != item.revision {
            return Err(Error::Conflict {
                revision: item.revision,
            });
        }
        Ok(item)
    }

    /// The same, if it is the caller's to decide about.
    fn own(&self) -> Result<Item, Error> {
        let item = self.at()?;
        if *self.by == By::User {
            return Ok(item);
        }
        for n in 1..=item.last {
            let theirs = !self
                .by
                .made(&self.all.version(Kind::Role, &item.id, n)?.origin);
            if theirs || !item.taken.is_empty() || item.pinned {
                return Err(Error::UsersOwn(format!(
                    "{}: only the user does that, in Deck; make a new version or a clone instead",
                    item.id
                )));
            }
        }
        Ok(item)
    }

    fn pin(&self) -> Result<RoleShow, Error> {
        let pinned = self.asked.pinned.unwrap_or(true);
        // To pin takes nothing from anybody; to let go does.
        let item = if pinned { self.at()? } else { self.own()? };
        self.set(Item { pinned, ..item })
    }

    fn archive(&self) -> Result<RoleShow, Error> {
        let item = self.own()?;
        let who = match self.by {
            By::User => "the user archived it",
            By::Agent(_) => "the agent that made it archived it",
        };
        let (state, why) = match self.asked.archived.unwrap_or(true) {
            true => (State::Archived, Some(who.into())),
            false => (State::Active, None),
        };
        self.set(Item { state, why, ..item })
    }

    /// The version counts again as it was written; its parents are those that
    /// count now, so the resolved role may be another than it was then.
    fn rollback(&self) -> Result<RoleShow, Error> {
        let item = self.own()?;
        let n = self.asked.version;
        let version = self.all.version(Kind::Role, &item.id, n)?;
        if n == 0 {
            return Err(Error::Invalid("version: which one is to count".into()));
        }
        let mut taken = item.taken.clone();
        let foreign = !matches!(version.origin, Origin::User | Origin::Builtin);
        if *self.by == By::User && foreign && !taken.contains(&n) {
            taken.push(n);
        }
        self.set(Item {
            active: n,
            taken,
            ..item
        })
    }

    fn set(&self, item: Item) -> Result<RoleShow, Error> {
        let item = self.all.set(&item)?;
        self.show(&item.id, 0)
    }

    fn delete(&self, used_by: UsedBy) -> Result<RoleList, Error> {
        let item = self.own()?;
        if crate::builtin::IDS.contains(&item.id.as_str()) {
            let why = format!("{} comes with Deck: archive it instead", item.id);
            return Err(Error::Invalid(why));
        }
        let used = used_by(&item.id);
        if !used.is_empty() {
            return Err(Error::Used(used));
        }
        self.all.delete(Kind::Role, &item.id, item.revision)?;
        self.list()
    }
}

struct New {
    id: String,
    title: String,
    revision: Option<u64>,
    origin: Origin,
    from: Option<u32>,
    role: Role,
    active: bool,
}
