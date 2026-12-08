#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh, empty directory under the system temp dir.
pub fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir()
        .join("deck-runtime-tests")
        .join(format!(
            "{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A command that runs for about `secs` seconds.
pub fn long_command(secs: u32) -> String {
    if cfg!(windows) {
        format!("ping -n {} 127.0.0.1 >nul", secs + 1)
    } else {
        format!("sleep {secs}")
    }
}

/// The fake agent example (`cargo build --examples` first).
pub fn fake_agent() -> PathBuf {
    let name = if cfg!(windows) {
        "fake_agent.exe"
    } else {
        "fake_agent"
    };
    // `<target>/<profile>/examples/`: the test binary sits in `deps/` below
    // the profile folder, deeper with cargo's separate build directory.
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .map(|dir| dir.join("examples").join(name))
        .find(|path| path.exists())
        .unwrap_or_else(|| panic!("build the example first (next to {})", exe.display()))
}
