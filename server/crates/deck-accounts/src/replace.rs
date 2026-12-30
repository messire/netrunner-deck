//! The one way this crate puts a file of the user in place: a new file next
//! to it, on the disk before it takes the old one's name, with the rights the
//! old one had.

use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Result;

/// Who may read and run the file afterwards (Unix; elsewhere the folder says).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    /// The owner alone, whatever it was before: the file holds keys.
    Owner,
    /// As before; a new file as any other program would make it.
    Kept,
    /// As [`Access::Kept`]; a new file that names its interpreter (`#!`) can be run.
    KeptOrScript,
}

/// Replaces `path` (its folder is made too), whole or not at all.
pub(crate) fn replace_file(path: &Path, bytes: &[u8], access: Access) -> Result<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    let n = N.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp-{}-{n}", std::process::id()));
    // Left by a process that had this number before.
    let _ = std::fs::remove_file(&tmp);
    write_new(&tmp, path, bytes, access)
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))
        .and_then(|()| {
            std::fs::rename(&tmp, path)
                .map_err(|e| format!("cannot replace {}: {e}", path.display()))
        })
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

fn write_new(tmp: &Path, path: &Path, bytes: &[u8], access: Access) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let rights = {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let old = match access {
            Access::Owner => Some(0o600),
            _ => std::fs::metadata(path)
                .ok()
                .map(|m| m.permissions().mode() & 0o777),
        };
        options.mode(match old {
            Some(_) => 0o600,
            // What the umask leaves of these, as for any new file.
            None if access == Access::KeptOrScript && bytes.starts_with(b"#!") => 0o777,
            None => 0o666,
        });
        old.map(std::fs::Permissions::from_mode)
    };
    #[cfg(not(unix))]
    let _ = (path, access);
    let mut file = options.open(tmp)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    if let Some(rights) = rights {
        file.set_permissions(rights)?;
    }
    file.sync_all()
}
