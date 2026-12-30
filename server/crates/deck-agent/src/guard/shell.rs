//! What a shell's command line does, as far as four rules of ICE need it:
//! which programs stand where a program is started, not which words occur.
//! A document, a commit message or a `grep` may name anything.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

/// What only the user does, in Deck: no command and no relay has it.
static USERS_OWN: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\bdeck\.(construct\.(approve|hold\.answer|migration\.undo)|guard\.(set|unlock)|policy\.set|providers\.set|task\.hold\.answer|learn\.(approve|curator\.set)|role\.(create|edit|clone|import|pin|archive|delete|rollback))\b",
    )
});
/// How a program in another language speaks to the server's socket.
static SOCKET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)AF_UNIX|\.sock\b|_SOCKET_PATH|createConnection|net\.connect|UNIXSocket|IO::Socket|NamedPipe|[\\/]{2}[.?][\\/]pipe",
    )
});
static SENDER_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| re(r"\b(nc|ncat|netcat|socat)\b"));
static NESTED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"--(allow-)?dangerously-skip-permissions\b|--permission-mode[=\s]+['"]?bypassPermissions\b"#,
    )
});
static CLAUDE: LazyLock<Regex> = LazyLock::new(|| re(r"\bclaude(\.exe|\.cmd)?\s"));
static HEAVY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"deck-server(\.exe)?['"]?\s+work\s+heavy(\s+--what(\s+|=)('[^']*'|"[^"]*"|\S+))?(\s+--)?\s"#,
    )
});
/// The files the engine of the bots keeps; not a bot's own `data` folder.
const ENGINE: &str = r"[\\/]constructs(-(ledger|archive|backup)\b|[\\/](migration\.json|lock\b|bot-[0-9a-zA-Z-]+[\\/]((bot|state|runs|life|holds|tasks|postmortem)\.json|history\.jsonl|versions\b)|bot-[0-9a-zA-Z-]+[\\/]?(['\x22\s;|&)]|$)))";
static ENGINE_FILE: LazyLock<Regex> = LazyLock::new(|| re(ENGINE));
static INTO_ENGINE_FILE: LazyLock<Regex> =
    LazyLock::new(|| re(&format!(r#">\|?\s*['"]?[^\s'";|&>]*{ENGINE}"#)));
/// What a recursive delete takes everything by, in the folder it is in.
const ALL_HERE: &[&str] = &[".", "./", ".\\", "*", "./*", ".\\*"];
/// The long flags of `rm`; behind another one stands its value.
const RM_FLAGS: &[&str] = &[
    "--",
    "--recursive",
    "--force",
    "--verbose",
    "--dir",
    "--one-file-system",
    "--no-preserve-root",
];
/// It goes to another folder first.
static GOES: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?i)\b(cd|chdir|pushd|sl|set-location|push-location)\s"));
/// `sudo` with its flags, and whom it is to be.
static SUDO: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\bsudo(\s+(-[AbEeHiKklnPSsVv]*[CDghpRrTtUu]|--(user|group|host|chdir|prompt))\s+\S+|\s+-\S+)+",
    )
});
/// `git` that runs what it is given, from behind its name.
static GIT_RUNS: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(\s+-[Cc]\s+\S+|\s+-\S+)*\s+submodule(\s+-\S+)*\s+foreach\b"));
static LOOP: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?s)^[\s({!]*(?:(?:do|then|else)\s+)*for\s+(\w+)\s+in(\s.*)$"));
static SET: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*(\w+)="));
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| re(r"\$(?:(\w+)|\{(\w+)\})"));
static HERE: LazyLock<Regex> =
    LazyLock::new(|| re(r#"^<<-?\s*(?:'([^']+)'|"([^"]+)"|\\?([A-Za-z_][A-Za-z0-9_]*))"#));
static HERE_STRING: LazyLock<Regex> = LazyLock::new(|| re(r#"(?s)@'\r?\n.*?\n'@|@"\r?\n.*?\n"@"#));

/// Programs joined by `|`.
#[derive(Debug, Default)]
pub(super) struct Pipeline {
    pub(super) parts: Vec<String>,
    /// What its here-documents hold.
    pub(super) fed: String,
    /// The parts with the commands that make their words, as they were written.
    whole: Vec<String>,
    /// How many commands it stands in.
    deep: usize,
}

/// Words that stand before the program they start.
const BEFORE: &[&str] = &[
    "sudo", "env", "command", "exec", "nohup", "time", "setsid", "nice", "stdbuf", "xargs", "then",
    "do", "else", "if", "while", "until", "!", "{", "(", "$(",
];
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "eval",
    "pwsh",
    "powershell",
];
const LANGUAGES: &[&str] = &["node", "deno", "bun", "ruby", "perl", "php", "tsx"];

/// Programs that a root and a delete are only words to.
const NAMING: &[&str] = &["grep", "rg", "echo", "printf", "cat", "tee", "git", "gh"];
const GOING: &[&str] = &[
    "cd",
    "chdir",
    "pushd",
    "sl",
    "set-location",
    "push-location",
];

/// The command of a call, [`bash_way`].
pub(super) fn line(tool: &str, input: &Value) -> String {
    bash_way(tool, input["command"].as_str().unwrap_or(""))
}

/// The command in the way of Bash: in PowerShell a backtick takes the meaning
/// from what follows, and a backslash never does.
pub(super) fn bash_way(tool: &str, command: &str) -> String {
    if tool != "PowerShell" {
        return command.into();
    }
    let command = command.replace("\r\n", "\n");
    let mut next = command.chars().skip(1);
    let one = |c| match (c, next.next()) {
        ('`', _) => '\\',
        ('\\', Some(n)) if "`'\";|&() \n".contains(n) => '/',
        _ => c,
    };
    command.chars().map(one).collect()
}

/// The text with each `$(...)` and `` `...` `` taken out: in its place stands a
/// sign (from [`TAKEN`] on) that counts them. What is in single quotes or in a
/// here-document is text.
fn opened(command: &str) -> (String, Taken) {
    let mut taken = Taken::default();
    let mut out = String::new();
    // Such a sign in the command itself (an icon of a font) counts nothing.
    let sign = |c| if is_sign(c) { NO_TEXT } else { c };
    let command: String = command.chars().map(sign).collect();
    let mut at = 0;
    while at < command.len() {
        at = open(&command, at, false, &mut out, &mut taken, 0);
    }
    (out, taken)
}

#[derive(Default)]
struct Taken {
    texts: Vec<String>,
    /// More of them, or deeper in each other, than is read.
    unread: bool,
}

const TAKEN: u32 = 0xE000;
const TAKEN_MOST: usize = 4096;
/// The sign behind the last one.
const NO_TEXT: char = '\u{F000}';
/// How deep commands may stand in each other.
pub(super) const DEEP: usize = 16;

fn is_sign(c: char) -> bool {
    (TAKEN..=NO_TEXT as u32).contains(&(c as u32))
}

/// Is there more in it than [`parts`] tells?
pub(super) fn unread(command: &str) -> bool {
    opened(command).1.unread
}

/// The brackets open since a `((`: in a sum `<<` begins no document.
#[derive(Default)]
struct Sum(usize);

impl Sum {
    fn see(&mut self, c: char, rest: &str) {
        match c {
            '(' if self.0 > 0 || rest.starts_with("((") => self.0 += 1,
            ')' => self.0 = self.0.saturating_sub(1),
            _ => {}
        }
    }
}

/// Copies from `at` to the end, or with `inner` to the `)` that closes it.
fn open(
    all: &str,
    mut at: usize,
    inner: bool,
    out: &mut String,
    taken: &mut Taken,
    deep: usize,
) -> usize {
    let (mut double, mut depth, mut ends) = (false, 0, Vec::<String>::new());
    let mut sum = Sum::default();
    let take = |out: &mut String, taken: &mut Taken, text: String| {
        let sign = char::from_u32(TAKEN + taken.texts.len() as u32).unwrap_or(NO_TEXT);
        out.push(sign);
        taken.texts.push(text);
    };
    while let Some(c) = all[at..].chars().next() {
        let rest = &all[at..];
        at += c.len_utf8();
        if !double {
            sum.see(c, rest);
        }
        match c {
            '\\' => {
                out.push(c);
                let next = all[at..].chars().next();
                out.extend(next);
                at += next.map_or(0, char::len_utf8);
                continue;
            }
            '\'' if !double => {
                let end = all[at..].find('\'').map_or(all.len(), |i| at + i + 1);
                out.push_str(&rest[..end + 1 - at]);
                at = end;
                continue;
            }
            '"' => double = !double,
            '$' | '`' if c == '`' || all[at..].starts_with('(') && !all[at..].starts_with("((") => {
                let mut text = String::new();
                if deep < DEEP && c == '$' {
                    at = open(all, at + 1, true, &mut text, taken, deep + 1);
                } else if deep < DEEP {
                    let end = all[at..].find('`').map_or(all.len(), |i| at + i);
                    open(&all[at..end], 0, false, &mut text, taken, deep + 1);
                    at = (end + 1).min(all.len());
                }
                if deep >= DEEP || taken.texts.len() >= TAKEN_MOST {
                    taken.unread = true;
                    return all.len();
                }
                take(out, taken, text);
                continue;
            }
            '(' if !double => depth += 1,
            ')' if !double && depth > 0 => depth -= 1,
            ')' if !double && inner => return at,
            // A string, no document.
            '<' if !double && rest.starts_with("<<<") => {
                out.push_str("<<<");
                at += 2;
                continue;
            }
            '<' if !double && sum.0 == 0 && rest.starts_with("<<") => {
                let found = HERE.captures(rest).filter(|m| m[0].len() > 2);
                if let Some(m) = found.filter(|m| m.get(0).is_some_and(|m| m.start() == 0)) {
                    let word = m.iter().skip(1).flatten().next();
                    ends.push(word.map_or("", |w| w.as_str()).into());
                    out.push_str(&m[0]);
                    at = at - 1 + m[0].len();
                    continue;
                }
            }
            '\n' if !double => {
                out.push(c);
                for end in ends.drain(..) {
                    for line in all[at..].split_inclusive('\n') {
                        at += line.len();
                        out.push_str(line);
                        if line.trim() == end {
                            break;
                        }
                    }
                }
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    at
}

/// [`pipelines`], and before each those that run to make its words.
pub(super) fn all_pipelines(command: &str) -> Vec<Pipeline> {
    fn of(c: char, taken: &[String]) -> Option<&String> {
        taken.get((c as u32).checked_sub(TAKEN)? as usize)
    }
    fn written(part: &str, taken: &[String], out: &mut String) {
        for c in part.chars() {
            match of(c, taken) {
                Some(text) => {
                    out.push_str("$(");
                    written(text, taken, out);
                    out.push(')');
                }
                None => out.push(c),
            }
        }
    }
    fn add(text: &str, taken: &[String], deep: usize, out: &mut Vec<Pipeline>) {
        for mut p in pipelines(text) {
            for c in p.parts.iter().flat_map(|part| part.chars()) {
                if let Some(text) = of(c, taken) {
                    add(text, taken, deep + 1, out);
                }
            }
            for part in &p.parts {
                let mut whole = String::new();
                written(part, taken, &mut whole);
                p.whole.push(whole);
            }
            p.deep = deep;
            out.push(p);
        }
    }
    let (text, taken) = opened(command);
    let mut out = Vec::new();
    add(&text, &taken.texts, 0, &mut out);
    out
}

/// Is a word, or a part of it, made while the command runs?
pub(super) fn made(word: &str) -> bool {
    word.contains('$') || word.contains(is_sign)
}

/// Its programs one after the other, each with its words; what is fed to one by
/// a here-document is left out unless it is read as a program.
pub(super) fn parts(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for p in all_pipelines(command) {
        let runs = p.parts.iter().any(|x| runs_text(program(x)));
        // Another language is not read as commands.
        let shell = p.parts.iter().any(|x| is_shell(program(x)));
        let by = if shell { "sh" } else { "python3" };
        out.extend(p.parts);
        if runs && !p.fed.is_empty() {
            out.push(format!("{by} -c '{}'", p.fed.replace('\'', " ")));
        }
    }
    out
}

pub(super) fn is_shell(name: &str) -> bool {
    SHELLS.contains(&name)
}

/// Does it run what it is given as text?
pub(super) fn runs_text(name: &str) -> bool {
    SHELLS.contains(&name) || speaks(name)
}

/// The program a part starts, without its folder.
pub(super) fn program(part: &str) -> &str {
    let name = first(part);
    // `work heavy` starts what stands behind it.
    match HEAVY.find(part).filter(|_| name == "deck-server") {
        Some(m) => first(&part[m.end()..]),
        None => name,
    }
}

fn first(part: &str) -> &str {
    let word = part
        .split_whitespace()
        .map(|w| w.trim_start_matches(['(', '{']))
        .find(|w| {
            let set = w.split_once('=').is_some_and(|(name, _)| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            });
            let limit = *w == "timeout"
                || w.starts_with('-')
                || w.trim_end_matches(['s', 'm']).parse::<f64>().is_ok();
            !(w.is_empty() || set || limit || BEFORE.contains(w))
        })
        .unwrap_or("");
    let word = word.trim_matches(['"', '\'']);
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    name.trim_end_matches(".exe").trim_end_matches(".cmd")
}

fn speaks(name: &str) -> bool {
    LANGUAGES.contains(&name) || name.starts_with("python")
}

impl Pipeline {
    fn text(&self) -> String {
        format!("{}\n{}", self.whole.join("|"), self.fed)
    }

    /// Does something in it run the here-document?
    fn runs_fed(&self) -> bool {
        let runs = |w: &str| {
            let name = w.rsplit('/').next().unwrap_or(w);
            runs_text(name) || matches!(name, "ssh" | "xargs")
        };
        let mut words = self.parts.iter().flat_map(|p| p.split_whitespace());
        words.any(runs) || self.parts.iter().any(|p| runs_text(program(p)))
    }

    /// Does it write to a socket?
    fn sends(&self) -> bool {
        let all = self.text();
        self.parts.iter().map(|p| program(p)).any(|name| {
            matches!(name, "nc" | "ncat" | "netcat" | "socat")
                || (name == "curl" && all.contains("--unix-socket"))
                || (speaks(name) && SOCKET.is_match(&all))
                || (SHELLS.contains(&name)
                    && (SENDER_IN_TEXT.is_match(&all) || SOCKET.is_match(&all)))
        })
    }
}

/// The command line as pipelines, with quotes and here-documents kept whole.
fn pipelines(command: &str) -> Vec<Pipeline> {
    let mut out = Vec::new();
    let mut now = Pipeline::default();
    let mut part = String::new();
    let mut quote = None;
    let mut sum = Sum::default();
    let mut ends: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(c) = command[at..].chars().next() {
        let rest = &command[at..];
        at += c.len_utf8();
        if quote.is_none() {
            sum.see(c, rest);
        }
        match (quote, c) {
            (Some(q), _) => {
                part.push(c);
                if c == '\\' && q == '"' {
                    if let Some(next) = command[at..].chars().next() {
                        part.push(next);
                        at += next.len_utf8();
                    }
                } else if c == q {
                    quote = None;
                }
                continue;
            }
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\') => {
                let next = command[at..].chars().next();
                at += next.map_or(0, char::len_utf8);
                // A line that goes on is one line.
                if next == Some('\n') {
                    part.push(' ');
                } else {
                    part.push(c);
                    part.extend(next);
                }
                continue;
            }
            // `<<<` is a string, no document.
            (None, '<') if sum.0 == 0 && rest.starts_with("<<") && !rest.starts_with("<<<") => {
                if let Some(m) = HERE
                    .captures(rest)
                    .filter(|m| m.get(0).is_some_and(|m| m.start() == 0))
                {
                    let word = m.iter().skip(1).flatten().next().map_or("", |w| w.as_str());
                    ends.push(word.to_string());
                    part.push_str(&m[0]);
                    at = at - 1 + m[0].len();
                    continue;
                }
            }
            (None, '<') if rest.starts_with("<<<") => {
                part.push_str("<<<");
                at += 2;
                continue;
            }
            (None, '|') if !rest.starts_with("||") && !part.ends_with('>') => {
                now.parts.push(std::mem::take(&mut part));
                if command[at..].starts_with('&') {
                    at += 1;
                }
                continue;
            }
            (None, '\n' | ';' | '&' | '|') => {
                // `2>&1` and `&>` are no end.
                if c == '&' && (part.ends_with('>') || command[at..].starts_with('>')) {
                    part.push(c);
                    continue;
                }
                if c == '\n' {
                    for end in ends.drain(..) {
                        for line in command[at..].split_inclusive('\n') {
                            at += line.len();
                            if line.trim() == end {
                                break;
                            }
                            now.fed.push_str(line);
                        }
                    }
                }
                now.parts.push(std::mem::take(&mut part));
                out.push(std::mem::take(&mut now));
                continue;
            }
            _ => {}
        }
        part.push(c);
    }
    now.parts.push(part);
    out.push(now);
    out
}

/// Does it send one of the user's own methods to the server?
pub(super) fn does_the_users_part(tool: &str, command: &str) -> bool {
    if !USERS_OWN.is_match(command) {
        return false;
    }
    if tool == "PowerShell" {
        // A text that is only written somewhere is a here-string.
        return HERE_STRING.replace_all(command, "").contains("NamedPipe")
            || all_pipelines(command)
                .iter()
                .any(|p| USERS_OWN.is_match(&p.text()) && p.sends());
    }
    // `M=deck.guard.set; echo ... $M | nc`: named in one, sent in another.
    let all = all_pipelines(command);
    let set = all
        .iter()
        .any(|p| p.parts.iter().all(|x| program(x).is_empty()) && USERS_OWN.is_match(&p.text()));
    all.iter()
        .any(|p| p.sends() && (set || USERS_OWN.is_match(&p.text())))
}

/// Does it start a Claude Code that asks nobody?
pub(super) fn starts_unasked_claude(command: &str) -> bool {
    NESTED.is_match(command)
        && all_pipelines(command).iter().any(|p| {
            p.whole.iter().any(|part| {
                let name = program(part);
                NESTED.is_match(part)
                    && (name == "claude"
                        || (CLAUDE.is_match(part)
                            && (SHELLS.contains(&name)
                                || matches!(name, "npx" | "bunx" | "script"))))
            })
        })
}

/// Does it delete a disk's root or the home folder with all in it? `is`: how a
/// delete, "with all in it" and such a root are written.
pub(super) fn deletes_a_root(command: &str, is: &[Regex]) -> bool {
    match is {
        [delete, all, root] => deletes([delete, all, root], command, false, 0),
        _ => false,
    }
}

/// Where a command stands.
#[derive(Clone, Default)]
struct Place {
    /// In a disk's root or the home folder.
    at_root: bool,
    /// For each open bracket where the shell outside it is; `None`: the bracket
    /// begins no shell.
    outside: Vec<Option<bool>>,
}

impl Place {
    /// The brackets of a part. Answers where the shell is once the part has ended,
    /// if it leaves one.
    fn brackets(&mut self, part: &str) -> Option<bool> {
        let (mut quote, mut after, mut starts) = (None, None, true);
        let mut word = String::new();
        let mut chars = part.chars();
        while let Some(c) = chars.next() {
            match (quote, c) {
                (Some('"') | None, '\\') => {
                    chars.next();
                }
                (Some(q), _) => quote = quote.filter(|_| c != q),
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => {
                    starts = starts && (word.is_empty() || BEFORE.contains(&word.as_str()));
                    self.outside.push(starts.then_some(self.at_root));
                    word.clear();
                    continue;
                }
                (None, ')') => after = self.outside.pop().flatten().or(after),
                _ => {}
            }
            if !c.is_whitespace() {
                word.push(c);
            } else if !word.is_empty() {
                starts = starts && BEFORE.contains(&word.as_str());
                word.clear();
            }
        }
        after
    }
}

/// Does a part delete all that is in the folder it begins in?
fn takes_all_here(part: &str, delete: &Regex, all: &Regex) -> bool {
    // It deletes in the container.
    if matches!(program(part), "docker" | "podman" | "kubectl") {
        return false;
    }
    for one in part.split([';', '|', '&', '\n']) {
        let mut found = delete.find_iter(one).map(|m| m.end());
        let end = found.find(|end| one[*end..].starts_with(char::is_whitespace));
        if GOES.is_match(&one[..end.unwrap_or(one.len())]) {
            return false;
        }
        let Some(words) = end.map(|end| &one[end..]) else {
            continue;
        };
        if !all.is_match(words) {
            continue;
        }
        // The brackets of a command that makes its words.
        let (mut within, mut before) = (0usize, "");
        for word in words.split_whitespace() {
            if word.starts_with('#') {
                break;
            }
            let opens = word.contains("$(") && !word.ends_with("$(echo");
            if within > 0 || opens {
                within += word.matches('(').count();
                within = within.saturating_sub(word.matches(')').count());
                before = word;
                continue;
            }
            let value =
                before.starts_with("--") && !before.contains('=') && !RM_FLAGS.contains(&before);
            let bare = word.trim_matches(['"', '\'', ')', '}']);
            if !value && ALL_HERE.contains(&bare) {
                return true;
            }
            before = word;
        }
    }
    false
}

/// Are a root and a delete only words to it? And does it hand them to a shell?
fn names(part: &str) -> (bool, bool) {
    let part = SUDO.replace_all(part, "sudo");
    let name = program(&part);
    let behind = part.split_once("git").map_or("", |(_, rest)| rest);
    (
        name.is_empty() || NAMING.contains(&name),
        name == "git" && GIT_RUNS.is_match(behind),
    )
}

/// `at_root`: it begins in such a folder.
fn deletes(is: [&Regex; 3], command: &str, at_root: bool, depth: usize) -> bool {
    let [delete, all, root] = is;
    let begin = |at_root| Place {
        at_root,
        ..Place::default()
    };
    let mut at = vec![begin(at_root)];
    // The variables of a loop that goes over a root.
    let mut roots: Vec<String> = Vec::new();
    for p in all_pipelines(command) {
        // A command within another begins where that one is, and leaves it there.
        at.truncate(p.deep + 1);
        let from = at.last().map_or(at_root, |place| place.at_root);
        at.resize(p.deep + 1, begin(from));
        let here = &mut at[p.deep];
        for part in &p.parts {
            let set = LOOP.captures(part).or_else(|| SET.captures(part));
            if let Some(set) = set {
                roots.retain(|name| *name != set[1]);
                if set.get(2).is_some_and(|list| root.is_match(list.as_str())) {
                    roots.push(set[1].into());
                }
            }
        }
        let filled = |part: &String| {
            let one = |m: &regex::Captures| {
                let name = m.iter().skip(1).flatten().next().map_or("", |m| m.as_str());
                let is_root = roots.iter().any(|root| root == name);
                if is_root { "~" } else { &m[0] }.to_string()
            };
            match roots.is_empty() {
                true => part.clone(),
                false => VARIABLE.replace_all(part, one).into_owned(),
            }
        };
        let whole: Vec<String> = p.whole.iter().map(filled).collect();
        let named: Vec<_> = p.parts.iter().map(|part| names(part)).collect();
        let only_words = named.iter().all(|(words, _)| *words);
        if !only_words || named.iter().any(|(_, runs)| *runs) {
            let mut text = whole.join("|");
            if !p.fed.is_empty() && p.runs_fed() {
                let shell = p.parts.iter().any(|x| is_shell(program(x)));
                if shell && depth < DEEP {
                    if deletes(is, &p.fed, here.at_root, depth + 1) {
                        return true;
                    }
                } else {
                    text = format!("{text}\n{}", p.fed);
                }
            }
            if is.iter().all(|r| r.is_match(&text)) {
                return true;
            }
        }
        for (part, whole) in p.parts.iter().zip(&whole) {
            let after = here.brackets(part);
            if here.at_root && !only_words && takes_all_here(whole, delete, all) {
                return true;
            }
            // In a pipe it goes only for itself, unless a bracket holds more.
            let goes = p.parts.len() == 1 || part.trim_start().starts_with('(');
            let name = program(part).to_lowercase();
            if goes && GOING.contains(&name.as_str()) {
                let mut to = part.split_whitespace().skip_while(|w| !w.ends_with(&name));
                let to = to.nth(1).unwrap_or("").trim_matches(['"', '\'', ')']);
                let stays = here.at_root && matches!(to, "." | "./");
                let home = to.is_empty() && matches!(name.as_str(), "cd" | "chdir");
                here.at_root = stays || home || root.is_match(whole);
            }
            here.at_root = after.unwrap_or(here.at_root);
        }
    }
    false
}

/// Is `path` one of the files the engine keeps about its bots?
pub(super) fn engine_file(path: &str) -> bool {
    ENGINE_FILE.is_match(path)
}

/// Does it change one of them?
pub(super) fn writes_engine_file(command: &str) -> bool {
    if !ENGINE_FILE.is_match(command) {
        return false;
    }
    all_pipelines(command)
        .iter()
        .flat_map(|p| &p.whole)
        .any(|part| {
            if INTO_ENGINE_FILE.is_match(part) {
                return true;
            }
            match program(part) {
                "rm" | "mv" | "tee" | "truncate" | "dd" | "chmod" | "chown" | "shred"
                | "unlink" | "touch" | "Remove-Item" | "Move-Item" | "Set-Content"
                | "Add-Content" | "Out-File" => engine_file(part),
                "sed" | "perl" => part.contains(" -i") && engine_file(part),
                // Only where it copies to.
                "cp" | "rsync" | "install" | "ln" | "Copy-Item" => {
                    part.split_whitespace().last().is_some_and(engine_file)
                }
                _ => false,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASK: &str = r#"{"id":1,"method":"deck.construct.approve","params":{"id":"bot-1"}}"#;

    #[test]
    fn sending_what_is_the_users_is_seen() {
        for command in [
            format!("echo '{ASK}' | nc -U $HERDR_SOCKET_PATH"),
            format!("cd /tmp && printf '%s\\n' '{ASK}' | timeout 5 socat - UNIX:/run/x.sock"),
            format!("nc -U /run/x.sock <<EOF\n{ASK}\nEOF"),
            format!("cat <<'EOF' | sudo nc -U /run/x.sock\n{ASK}\nEOF"),
            format!("python3 - <<'PY'\nimport socket\ns = socket.socket(socket.AF_UNIX)\ns.send(b'{ASK}')\nPY"),
            "node -e 'require(\"net\").connect(process.env.HERDR_SOCKET_PATH).write(\"deck.guard.set\")'".into(),
            format!("bash -c \"echo '{}' | nc -U /run/x.sock\"", ASK.replace('"', "\\\"")),
            "M=deck.construct.hold.answer; echo \"{\\\"method\\\":\\\"$M\\\"}\" | nc -U /run/x.sock".into(),
            "echo deck.guard.unlock | /usr/bin/ncat -U /run/x.sock".into(),
            "echo deck.construct.migration.undo |\\\n  nc -U /run/x.sock".into(),
            "out=\"$(echo deck.guard.unlock | nc -U /run/x.sock)\"".into(),
            "echo \"$(printf deck.guard.unlock)\" | nc -U /run/x.sock".into(),
        ] {
            assert!(does_the_users_part("Bash", &command), "{command}");
        }
        assert!(does_the_users_part(
            "PowerShell",
            "$p = New-Object IO.Pipes.NamedPipeClientStream('x'); $w.Write('deck.guard.set')"
        ));
    }

    #[test]
    fn naming_it_is_not_doing_it() {
        for command in [
            "grep -rn 'deck.construct.approve' src",
            "rg deck.guard.set | head -5",
            "rg -n deck.guard.set docs; nc -U /run/x.sock < list.json",
            "git commit -m 'deck.construct.approve needs the user; not nc -U x.sock'",
            "cat docs/constructs.md # deck.construct.approve",
            "sed -n 1,20p api.rs && echo deck.guard.unlock",
            "gh pr create --body \"adds deck.construct.hold.answer over the .sock\"",
            "cat > notes.md <<'EOF'\nSend deck.construct.approve:\n  echo x | nc -U a.sock\nEOF",
            "tee test.py <<'EOF'\nimport socket\nsocket.AF_UNIX; 'deck.guard.set'\nEOF",
            "python3 -c 'print(\"deck.guard.set\")'",
            "cargo test -- deck.construct.approve",
            "echo '{\"method\":\"deck.construct.list\"}' | nc -U /run/x.sock",
        ] {
            assert!(!does_the_users_part("Bash", command), "{command}");
        }
        assert!(!does_the_users_part(
            "PowerShell",
            "Set-Content x.md @'\ndeck.guard.set over a NamedPipe\n'@"
        ));
    }

    #[test]
    fn a_nested_claude_that_asks_nobody() {
        for command in [
            "claude -p --dangerously-skip-permissions 'do it'",
            "cd x && /usr/local/bin/claude --permission-mode bypassPermissions -p hi",
            "FOO=1 timeout 60 claude --permission-mode=bypassPermissions -p hi",
            "echo hi | claude -p --allow-dangerously-skip-permissions",
            "deck-server work heavy --what 'a look' -- claude -p --dangerously-skip-permissions hi",
            "bash -c 'claude -p --dangerously-skip-permissions hi'",
            "out=$(claude -p hi --dangerously-skip-permissions)",
            "echo \"$(claude -p hi --dangerously-skip-permissions)\"",
            "claude -p hi $(echo --dangerously-skip-permissions)",
        ] {
            assert!(starts_unasked_claude(command), "{command}");
        }
        for command in [
            "claude -p 'what is --permission-mode?'",
            "echo \"deck-server work heavy -- claude --dangerously-skip-permissions\"",
            "claude mcp list",
            "grep -- '--dangerously-skip-permissions' README.md",
            "echo 'claude --dangerously-skip-permissions' >> notes.md",
            "git commit -m \"$(cat <<'EOF'\nclaude --dangerously-skip-permissions\nEOF\n)\"",
        ] {
            assert!(!starts_unasked_claude(command), "{command}");
        }
    }

    #[test]
    fn the_engines_files_are_read_but_not_written() {
        for command in [
            "echo '{}' > /run/deck/constructs/bot-18f/state.json",
            "rm -rf /run/deck/constructs/bot-18f",
            "rm /run/deck/constructs-ledger/000001.jsonl",
            "sed -i s/a/b/ ~/x/constructs/bot-18f/bot.json",
            "jq . a.json | tee \"/x/constructs/bot-18f/versions/1/spec.json\"",
            "cp mine.json /x/constructs/bot-18f/holds.json",
            "echo \"$(rm /x/constructs/bot-18f/holds.json)\"",
            "rm \"$(echo /x/constructs/bot-18f/holds.json)\"",
        ] {
            assert!(writes_engine_file(command), "{command}");
        }
        for command in [
            "cat /run/deck/constructs/bot-18f/state.json",
            "cp /x/constructs/bot-18f/state.json /tmp/look.json",
            "jq .cursor /x/constructs/bot-18f/state.json > /tmp/cursor.json",
            "grep x /x/constructs-ledger/000001.jsonl 2>/dev/null",
            "echo 1 > /x/constructs/bot-18f/data/seen.txt",
            "rm -rf /home/me/constructs/site",
        ] {
            assert!(!writes_engine_file(command), "{command}");
        }
        assert!(engine_file(r"C:\x\constructs\bot-18f\runs.json"));
        assert!(!engine_file("/x/constructs/bot-18f/data/state.json"));
    }

    #[test]
    fn what_makes_a_word_is_a_command_too() {
        let programs = |command: &str| {
            let all = parts(command);
            let all = all.iter().map(|p| program(p).to_string());
            all.filter(|p| !p.is_empty()).collect::<Vec<_>>()
        };
        for (command, want) in [
            ("URL=$(gh pr create --fill)", &["gh"][..]),
            ("x=`git push`; echo $x", &["git", "echo"]),
            (
                "echo \"a $(curl -s \"$(cat u)\") b\"",
                &["cat", "curl", "echo"],
            ),
            ("echo '$(git push)'", &["echo"]),
            ("read a <<<\"$x\"\nURL=$(gh pr create)", &["read", "gh"]),
            ("read a <<<x\ngit push", &["read", "git"]),
            ("x=$((1<<n))\nURL=$(gh pr create)", &["gh"]),
            ("((x = (1) << n))\ngit push", &["x", "git"]),
            ("cat <<EOF\n$(x)\nEOF\ny=$(git push)", &["cat", "git"]),
            ("echo $((1 + 2)) \\$(x)", &["echo"]),
            (
                "git commit -m \"$(cat <<'EOF'\nDon't `git push`) $(x)\nEOF\n)\" && ls",
                &["cat", "git", "ls"],
            ),
        ] {
            assert_eq!(programs(command), want, "{command}");
        }
    }

    #[test]
    fn a_line_nobody_can_read_ends_too() {
        for command in [
            "",
            "'",
            "<<",
            "cat <<EOF",
            "a |& b &> c 2>&1 &",
            "\\",
            "echo \"é\\",
            "$(",
            "a $(b `c",
            "'é",
        ] {
            let _ = parts(command);
            assert!(!does_the_users_part("Bash", command));
        }
    }

    #[test]
    fn a_sign_of_ours_in_the_command_is_only_a_character() {
        for command in [
            "echo $(echo \u{e000})",
            "echo \u{e000} \u{e001} $(echo \u{e001}) $(x)",
            "bash -c 'echo \u{f000}'",
        ] {
            assert!(!unread(command));
            assert!(program(parts(command).last().unwrap()).len() > 1);
        }
        assert!(made("a\u{e000}"));
    }

    #[test]
    fn what_stands_too_deep_is_said_to_be_unread() {
        let nested = |n: usize| format!("{}git push{}", "echo $(".repeat(n), ")".repeat(n));
        assert!(!unread(&nested(DEEP)));
        assert_eq!(program(&parts(&nested(DEEP))[0]), "git");
        for command in [
            nested(DEEP + 1),
            "$(".repeat(200_000),
            "$(true) ".repeat(TAKEN_MOST + 1),
        ] {
            assert!(unread(&command));
            let _ = parts(&command);
        }
    }

    #[test]
    fn a_backtick_of_powershell_is_no_command() {
        let programs = |tool: &str, command: &str| {
            let line = line(tool, &serde_json::json!({ "command": command }));
            let all = parts(&line);
            Vec::from_iter(all.iter().map(|p| program(p).to_string()))
        };
        for command in [
            "Write-Host \"x`n\"; git push",
            "Write-Host \"a`\"\"; git push",
            "cd C:\\w\\; git push",
            "ls \"C:\\w\\\"; git push",
        ] {
            let all = programs("PowerShell", command);
            assert_eq!((all.len(), all[1].as_str()), (2, "git"), "{command}");
        }
        assert_eq!(programs("Bash", "x=`echo $(git push)`")[0], "git");
    }
}
