//! What must not get into the ledger: the values the node knows, also where
//! they were encoded or broken over lines, and what has the shape of a
//! secret, whoever's it is.
//!
//! Best effort. Not caught: a value whose parts stand in two fields or two
//! records, one encoded in a way not listed in `forms` (compressed, encoded
//! twice, encrypted), one shorter than 8 characters that was encoded, and an
//! unknown password said in plain words. Nor is a password that looks like a
//! variable, as in `password=$UMMER2024`: a reference to a secret stays.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

const CUT: &str = "[secret]";
/// Shorter ones are told from ordinary text only as they are.
const KNOWN_MIN: usize = 12;
const FORM_MIN: usize = 8;

fn all(patterns: &[&str]) -> Vec<Regex> {
    patterns
        .iter()
        .map(|p| Regex::new(p).expect("a fixed pattern"))
        .collect()
}

/// What a token looks like.
static TOKENS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(-----END [A-Z ]*PRIVATE KEY-----|\z)",
        r"\bgh[pousr]_[A-Za-z0-9]{16,}",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}",
        r"\bglpat-[A-Za-z0-9_-]{16,}",
        r"\bsk-[A-Za-z0-9_-]{16,}",
        r"\b[sr]k_(live|test)_[A-Za-z0-9]{16,}",
        r"\bxox[a-z]-[A-Za-z0-9-]{10,}",
        r"\bxapp-[A-Za-z0-9-]{10,}",
        r"\b(AKIA|ASIA)[A-Z0-9]{16}\b",
        r"\bAIza[A-Za-z0-9_-]{30,}",
        r"\bya29\.[A-Za-z0-9_-]{20,}",
        r"\bGOCSPX-[A-Za-z0-9_-]{20,}",
        r"\bnpm_[A-Za-z0-9]{30,}",
        r"\bhf_[A-Za-z0-9]{30,}",
        r"\bshp(at|ca|pa|ss)_[A-Fa-f0-9]{24,}",
        r"\bdo[opr]_v1_[a-f0-9]{32,}",
        r"\bSG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
        r"\bAGE-SECRET-KEY-1[A-Z0-9]{20,}",
        r"\b\d{8,10}:[A-Za-z0-9_-]{35}\b",
        r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
    ])
});

/// Here what stands before it (group 1) stays, and the rest goes.
static AFTER: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r#"(?i)(\bauthorization["'\\]*\s*[:=]\s*["'\\]*(?:basic|bearer|token|digest|negotiate|apikey|key)\s+)[^\s"'\\,;]{4,}"#,
        r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/=-]{16,}",
        r#"(?i)(\b(?:set-)?cookie["'\\]*\s*[:=]\s*["'\\]*)[^\s=;"']+=[^\r\n"']+"#,
        r"(?i)(\bhooks\.slack\.com/(?:services|workflows|triggers)/)[A-Za-z0-9/_-]+",
        r"(?i)(\bdiscord(?:app)?\.com/api/webhooks/\d+/)[A-Za-z0-9_-]+",
        r#"(?i)([?&#](?:sig|key|auth|code|session|jwt|x-amz-(?:signature|credential|security-token))=)[^&\s"'\\]{6,}"#,
        r"(?i)(\b[a-z][a-z0-9+.-]*://[^\s/:@]*:)[^\s/@]+",
        r"(?i)(\b[a-z][a-z0-9+.-]*://)[^\s/:@]{16,}@",
    ])
});
/// The password of a URL ends at its `@`: without one it is a port.
const URL: usize = 6;
/// Several values, each with a name of its own.
const COOKIE: usize = 2;

/// `name: value` where the name says what it is; the value has to look like
/// one, or every sentence about a token would lose a word.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([\w.-]*(?:authorization|api[_-]?key|access[_-]?key|private[_-]?key|secret|passw(?:or)?d|passphrase|token|credentials?|signature)["'\\]*\s*[:=]\s*["'\\]*)([^\s"'\\,;&]{6,})"#,
    )
    .expect("a fixed pattern")
});

/// What names a value and is none: a variable of a shell, of a program or of
/// Windows, a command that prints it, or a place to fill in. A name in small letters has no digit and
/// none mixes them with capitals, or `$ecretPass99` would be one.
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"^(?:\$(?i:env):[A-Za-z_]\w*|\$(?:[A-Z_][A-Z0-9_]*|[a-z_]+)\b|\$\{(?:process\.env\.)?[A-Za-z_]\w*\}|\$\([^()\r\n]+\)|\{(?:[A-Z][A-Z0-9_]*|[A-Za-z][A-Za-z_ -]*)\}|%(?:[A-Z_][A-Z0-9_]*|[a-z_]+)%|<(?:[A-Z][A-Z0-9_]*|[A-Za-z][A-Za-z_ -]*)>|process\.env\.[A-Za-z_]\w*|os\.environ\[["'\\]*[A-Za-z_]\w*["'\\]*\])"#,
    )
    .expect("a fixed pattern")
});

/// Is the value of `len` bytes that `text` begins with a reference and nothing
/// more? It may go on where the value seemed to end, at a quote in it.
fn is_reference(text: &str, len: usize) -> bool {
    let Some(end) = REFERENCE.find(text).map(|m| m.end()) else {
        return false;
    };
    let rest = &text[end..end.max(len)];
    let after = text[end.max(len)..].chars().next();
    rest.chars().all(|c| ".,:;!?)]}`".contains(c))
        && after.is_none_or(|c| c.is_whitespace() || "\"'`\\,;&@.:!?)]}".contains(c))
}

fn looks_secret(v: &str) -> bool {
    let digit = v.bytes().any(|b| b.is_ascii_digit());
    let other = v.bytes().any(|b| !b.is_ascii_digit());
    // `[...]`: it was cut already.
    !v.starts_with('[') && other && (digit || v.len() >= 20)
}

fn base64(bytes: &[u8]) -> String {
    const OF: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three
            .iter()
            .chain(&[0, 0])
            .take(3)
            .fold(0u32, |n, b| n << 8 | u32::from(*b));
        for i in 0..=three.len() {
            out.push(OF[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

/// How a value may stand in a text besides as it is.
fn forms(value: &str) -> Vec<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    // Inside more text its three places in a group of base64 look different,
    // and the characters it shares with its neighbours are not its own.
    for shift in 0..3 {
        let mut b = vec![0; shift];
        b.extend_from_slice(bytes);
        let own = &base64(&b)[(shift * 8).div_ceil(6)..b.len() * 8 / 6];
        out.push(own.replace('+', "-").replace('/', "_"));
        out.push(own.to_string());
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    out.push(hex.to_uppercase());
    out.push(hex);
    for upper in [true, false] {
        let url = |b: &u8| match *b {
            b if b.is_ascii_alphanumeric() || b"-._~".contains(&b) => (b as char).to_string(),
            b if upper => format!("%{b:02X}"),
            b => format!("%{b:02x}"),
        };
        out.push(bytes.iter().map(url).collect());
    }
    out.push(value.replace('&', "&amp;").replace('<', "&lt;"));
    if let Ok(quoted) = serde_json::to_string(value) {
        out.push(quoted);
    }
    // A key of several lines, and one of them alone.
    out.extend(
        value
            .lines()
            .filter(|l| l.len() >= 16 && l.len() < value.len() && !l.contains("-----"))
            .map(str::to_string),
    );
    out
}

/// Without what a line break, a quotation or an escape puts in between; with
/// the place in `text` of every byte that is left.
fn bare(text: &str) -> (String, Vec<usize>) {
    let (mut out, mut at) = (String::with_capacity(text.len()), Vec::new());
    for (i, c) in text.char_indices() {
        if c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '`' | '\\' | '\u{200b}')
        {
            continue;
        }
        out.push(c);
        at.resize(out.len(), i);
    }
    (out, at)
}

fn without(text: &str, secrets: &[(String, String)]) -> String {
    let out = crate::run::redact(text, secrets);
    let (plain, at) = bare(&out);
    let mut cuts: Vec<(usize, usize, &str)> = Vec::new();
    for (name, value) in secrets.iter().filter(|(_, v)| v.len() >= 4) {
        let mut wanted: Vec<String> = Vec::new();
        wanted.push(bare(value).0);
        wanted.retain(|w| w.len() >= KNOWN_MIN);
        wanted.extend(
            forms(value)
                .iter()
                .map(|f| bare(f).0)
                .filter(|f| f.len() >= FORM_MIN && *f != value.as_str()),
        );
        for w in wanted {
            for (from, _) in plain.match_indices(w.as_str()) {
                let last = at[from + w.len() - 1];
                let end = last + out[last..].chars().next().map_or(1, char::len_utf8);
                cuts.push((at[from], end, name));
            }
        }
    }
    if cuts.is_empty() {
        return out;
    }
    // The longest of those that begin together; what overlaps is one cut.
    cuts.sort_by_key(|(from, to, _)| (*from, std::cmp::Reverse(*to)));
    let (mut cut, mut done) = (String::new(), 0);
    for (from, to, name) in cuts {
        if from >= done {
            cut.push_str(&out[done..from]);
            cut.push_str(&format!("[{name}]"));
        }
        done = done.max(to);
    }
    cut.push_str(&out[done..]);
    cut
}

/// `text` without the values of `secrets` (name, value) and without anything
/// that has the shape of a secret.
pub fn clean(text: &str, secrets: &[(String, String)]) -> String {
    let mut out = without(text, secrets);
    for re in TOKENS.iter() {
        out = re.replace_all(&out, CUT).into_owned();
    }
    for (n, re) in AFTER.iter().enumerate() {
        let from = out.clone();
        out = re
            .replace_all(&from, |c: &Captures| {
                let (whole, end) = (&c[0], c.get(0).map_or(0, |m| m.end()));
                let begin = c.get(1).map_or(0, |m| m.end());
                let only_references = |all: &str| {
                    all.split(';').all(|one| {
                        let value = one.split_once('=').map_or("", |(_, v)| v.trim_end());
                        is_reference(value, value.len())
                    })
                };
                match n {
                    COOKIE if only_references(&whole[c[1].len()..]) => whole.to_string(),
                    _ if is_reference(
                        &from[begin..],
                        whole.trim_end_matches('@').len() - c[1].len(),
                    ) =>
                    {
                        whole.to_string()
                    }
                    URL if !from[end..].starts_with('@') => whole.to_string(),
                    _ if whole.ends_with('@') => format!("{}{CUT}@", &c[1]),
                    _ => format!("{}{CUT}", &c[1]),
                }
            })
            .into_owned();
    }
    NAMED
        .replace_all(&out, |c: &Captures| {
            let begin = c.get(2).map_or(0, |m| m.start());
            if looks_secret(&c[2]) && !is_reference(&out[begin..], c[2].len()) {
                format!("{}{CUT}", &c[1])
            } else {
                c[0].to_string()
            }
        })
        .into_owned()
}

/// Does a field of this name hold a secret, whatever it looks like?
pub fn secret_name(name: &str) -> bool {
    let n = name.to_lowercase().replace(['-', '_'], "");
    [
        "authorization",
        "apikey",
        "accesskey",
        "privatekey",
        "secret",
        "password",
        "passwd",
        "passphrase",
        "token",
        "cookie",
    ]
    .iter()
    .any(|s| n.ends_with(s))
}

/// Is there a secret in a name, which is refused then and not cut? A value may
/// be an ordinary word as well, so it counts only as a whole one, and a short
/// one of letters alone does not.
pub fn in_name(name: &str, secrets: &[(String, String)]) -> bool {
    let word = |v: &str| v.len() < 12 && v.chars().all(char::is_alphabetic);
    let part = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let known = |v: &str| {
        let mut all = name.match_indices(v);
        all.any(|(at, _)| {
            let (before, after) = (&name[..at], &name[at + v.len()..]);
            !part(before.chars().next_back()) && !part(after.chars().next())
        })
    };
    let mut values = secrets.iter().map(|(_, v)| v.as_str());
    values.any(|v| v.len() >= 4 && !word(v) && known(v)) || clean(name, &[]) != name
}

pub fn clean_value(v: &mut Value, secrets: &[(String, String)]) {
    match v {
        Value::String(s) => *s = clean(s, secrets),
        Value::Array(all) => all.iter_mut().for_each(|v| clean_value(v, secrets)),
        Value::Object(all) => {
            *all = std::mem::take(all)
                .into_iter()
                .map(|(k, mut v)| {
                    clean_value(&mut v, secrets);
                    let value = |s: &str| !s.is_empty() && !is_reference(s, s.len());
                    if secret_name(&k) && v.as_str().is_some_and(value) {
                        v = CUT.into();
                    }
                    (clean(&k, secrets), v)
                })
                .collect();
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const VALUE: &str = "Zq7/pa+ss=w0rd&Long";

    fn known() -> Vec<(String, String)> {
        vec![("vault:ROOM".into(), VALUE.into())]
    }

    /// Nothing of eight characters in a row of the value is left.
    fn gone(text: &str) {
        let left = clean(text, &known());
        assert!(left.contains("[vault:ROOM]"), "{text} gave {left}");
        for part in VALUE.as_bytes().windows(8) {
            let part = std::str::from_utf8(part).unwrap();
            assert!(!left.contains(part), "{part} of {text} is in {left}");
        }
    }

    #[test]
    fn a_known_value_is_found_encoded_or_broken_up() {
        gone(&format!("it is {VALUE}."));
        gone("it is Zq7/pa+ss\n   =w0rd&Long.");
        gone("[\"Zq7/pa+\", x] and Zq7/pa+\"\n\"ss=w0rd&Long");
        gone("a URL: ?x=Zq7%2Fpa%2Bss%3Dw0rd%26Long&y=1");
        gone("a URL: ?x=Zq7%2fpa%2bss%3dw0rd%26Long&y=1");
        gone(r#"{\"x\": \"Zq7\/pa+ss=w0rd&Long\"}"#);
        for before in ["", "u", "me", "you", "user:"] {
            let whole = base64(format!("{before}{VALUE} and more").as_bytes());
            let left = clean(&format!("x {whole} y"), &known());
            assert!(left.contains("[vault:ROOM]"), "{before}: {left}");
            let url = whole.replace('+', "-").replace('/', "_");
            assert!(clean(&url, &known()).contains("[vault:ROOM]"), "{url}");
        }
        let hex: String = VALUE.bytes().map(|b| format!("{b:02x}")).collect();
        assert_eq!(clean(&hex, &known()), "[vault:ROOM]");
    }

    #[test]
    fn a_key_of_several_lines_is_found_escaped_and_line_by_line() {
        let key = "first-line-of-the-key-0001\nsecond-line-of-the-key-0002\n";
        let known = vec![("vault:KEY".to_string(), key.to_string())];
        assert_eq!(
            clean(&json!({ "k": key }).to_string(), &known),
            r#"{"k":"[vault:KEY]"}"#
        );
        assert_eq!(
            clean("only second-line-of-the-key-0002 here", &known),
            "only [vault:KEY] here"
        );
    }

    #[test]
    fn a_secret_nobody_told_us_of_is_known_by_where_it_stands() {
        for (text, left) in [
            (
                "curl -H 'Authorization: Basic dXNlcjpwYXNz' x",
                "curl -H 'Authorization: Basic [secret]' x",
            ),
            (
                r#"{"Authorization": "token 0a1b2c3d"}"#,
                r#"{"Authorization": "token [secret]"}"#,
            ),
            ("authorization: 0a1b2c3d4e", "authorization: [secret]"),
            ("X-Api-Key: 0a1b2c3d4e", "X-Api-Key: [secret]"),
            ("Cookie: sid=0a1b; b=2", "Cookie: [secret]"),
            (
                "https://acme.example/x?access_token=0a1b2c3d&n=1",
                "https://acme.example/x?access_token=[secret]&n=1",
            ),
            (
                "https://acme.example/x?n=1&sig=abcdefgh",
                "https://acme.example/x?n=1&sig=[secret]",
            ),
            (
                "git clone https://0a1b2c3d4e5f6a7b8c9d@acme.example/r",
                "git clone https://[secret]@acme.example/r",
            ),
            (
                "postgres://app:hunter22@db/x",
                "postgres://app:[secret]@db/x",
            ),
            (
                "https://hooks.slack.com/services/T0/B0/abc",
                "https://hooks.slack.com/services/[secret]",
            ),
            ("DB_PASSWORD=hunter22 run", "DB_PASSWORD=[secret] run"),
            (
                "bot 123456789:AAabcdefghijklmnopqrstuvwxyz0123456 x",
                "bot [secret] x",
            ),
        ] {
            assert_eq!(clean(text, &[]), left);
            assert_eq!(clean(left, &[]), left, "cut twice");
        }
        let mut v = json!({ "apiKey": "short", "tokens": 12, "note": "a token: none", "n": [{ "password": "abc" }] });
        clean_value(&mut v, &[]);
        assert_eq!(
            v,
            json!({ "apiKey": "[secret]", "tokens": 12, "note": "a token: none", "n": [{ "password": "[secret]" }] })
        );
    }

    #[test]
    fn ordinary_text_stays() {
        for text in [
            "ask-me-anything-you-like-now",
            "http://host:80/path",
            "https://acme.example:8443/a@b",
            "bearer of news",
            "the token: it expired; the secret: nobody knows",
            "input_tokens: 1234567",
            "acme/app#12@9f3c1a2b3c4d5e6f: merged at 2027-01-31T18:00:00Z",
            "secret [vault:ROOM2] is missing",
            "[github]",
            "curl -H 'Authorization: Bearer $GITHUB_TOKEN' x",
            "Authorization: Bearer <token>",
            "Authorization: Bearer <your token>.",
            "apiKey: process.env.ANTHROPIC_API_KEY,",
            "Bearer process.env.ANTHROPIC_API_KEY",
            "token=$TOKEN_V2",
            "password=${DB_PASSWORD_1}",
            "password: $env:DB_PASSWORD_1",
            "set TOKEN=%TOKEN_V2%",
            "api_key = os.environ[\"ANTHROPIC_API_KEY_2\"]",
            "{\"api_key\": \"os.environ['ANTHROPIC_API_KEY_2']\"}",
            "postgres://app:$DB_PASSWORD@host/db",
            "https://${GITHUB_TOKEN_OF_APP}@host/db",
            "https://host/x?key=$API_KEY_2&y=1",
            "curl -H \"Authorization: Bearer $(gh auth token)\" x",
            "Authorization: Bearer ${process.env.GITHUB_TOKEN}",
            "token=${process.env.GITHUB_TOKEN_2}",
            "Authorization: Bearer {token}",
            "Cookie: session=$SESSION",
            "curl -H 'Cookie: session=$SESSION; id=${ID_2}' x",
        ] {
            assert_eq!(clean(text, &known()), text);
        }
        let mut v = json!({ "token": "$TOKEN_V2", "password": "swordfish" });
        clean_value(&mut v, &known());
        assert_eq!(v, json!({ "token": "$TOKEN_V2", "password": "[secret]" }));
    }

    #[test]
    fn a_secret_beside_a_reference_is_cut() {
        for (text, left) in [
            (
                "token=$TOKEN_V2 password=0a1b2c3d4e",
                "token=$TOKEN_V2 password=[secret]",
            ),
            ("token=$TOKEN_V2-0a1b2c3d4e", "token=[secret]"),
            ("token=${A}0a1b2c3d4e", "token=[secret]"),
            ("Cookie: a=$SESSION; b=0a1b2c", "Cookie: [secret]"),
            (
                "Authorization: Bearer $(gh auth token)0a1b2c",
                "Authorization: Bearer [secret] auth token)0a1b2c",
            ),
            ("password=$ecretPass99", "password=[secret]"),
            ("password=${A:-0a1b2c3d4e}", "password=[secret]"),
            ("api_key=process.env.A-0a1b2c3d4e", "api_key=[secret]"),
            (
                "postgres://app:$A:0a1b2c@host",
                "postgres://app:[secret]@host",
            ),
            (
                "Authorization: Bearer <token>0a1b2c3d",
                "Authorization: Bearer [secret]",
            ),
        ] {
            assert_eq!(clean(text, &known()), left);
        }
    }

    #[test]
    fn a_name_has_a_secret_only_as_a_whole_word() {
        let of = |v: &str| vec![("vault:X".to_string(), v.to_string())];
        assert!(!in_name("postgres-expert", &of("postgres")));
        assert!(!in_name("one/large20", &of("large2")));
        assert!(in_name("one/ab12cd", &of("ab12cd")));
        assert!(in_name("swordfishswordfish", &of("swordfishswordfish")));
        let shaped = format!("ghp_{}", "Ab3".repeat(12));
        assert!(in_name(&shaped, &[]) && !in_name("shop", &of("")));
    }

    /// What the page says is not caught: should one of these ever be, say so there.
    #[test]
    fn the_limits_are_the_ones_we_name() {
        let twice = base64(base64(VALUE.as_bytes()).as_bytes());
        assert_eq!(clean(&twice, &known()), twice);
        let mut halves = json!(["Zq7/pa+ss", "=w0rd&Long"]);
        clean_value(&mut halves, &known());
        assert_eq!(halves, json!(["Zq7/pa+ss", "=w0rd&Long"]));
        let said = "the password is swordfish";
        assert_eq!(clean(said, &known()), said);
        let variable = "password=$UMMER2024";
        assert_eq!(clean(variable, &known()), variable);
    }
}
