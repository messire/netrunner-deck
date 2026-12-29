//! `deck-server harness ...`, in an agent's shell: what skills, tools, roles
//! and learned items there are for it, in short, and one of them in full (ADR 0018).

use deck_catalog::words;
use serde_json::json;

/// Returns the exit code.
pub(crate) fn run(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
        println!("{}", words::HARNESS);
        return 0;
    }
    let reply = words::harness(args).and_then(|(method, mut params)| {
        let cwd = std::env::current_dir().ok();
        if let (Some(cwd), Some(path)) = (&cwd, params["path"].as_str()) {
            params["path"] = json!(cwd.join(path).to_string_lossy());
        }
        params["cwd"] = json!(cwd.map(|d| d.to_string_lossy().into_owned()));
        super::role::send(method, params)
    });
    match reply {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
