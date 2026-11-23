//! A pure screen for text that looks like a key value: an API key, a token, a
//! private key block or a secret assigned to a secret-named variable.
//!
//! The screen reads bytes by hand and keeps no text: a refusal names the rule
//! that matched, never the text, its place or its length.
//!
//! A `None` means "no configured shape matched". It never means "holds no
//! secret". The lengths below are local heuristics, not provider
//! specifications. By design these pass: a secret with no known prefix under 40
//! bytes outside an assignment; an all-hex secret; a base64 value that holds a
//! `/`; a short password.

use std::fmt;

/// The shape a key-like text matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRule {
    /// A known provider prefix followed by a long enough tail.
    KnownPrefix,
    /// A line that opens a private key block.
    PrivateKey,
    /// Three dot-joined segments in the shape of a signed web token.
    Jwt,
    /// A long mixed value assigned to a name that ends in a secret word.
    Assignment,
    /// A long run of mixed letters and digits.
    LongRun,
}

impl fmt::Display for KeyRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::KnownPrefix => "a known key prefix",
            Self::PrivateKey => "a private key block",
            Self::Jwt => "a signed web token",
            Self::Assignment => "a secret-named variable set to a key-like value",
            Self::LongRun => "a long run of mixed letters and digits",
        })
    }
}

/// The bytes a prefix's tail may hold.
#[derive(Clone, Copy)]
enum Tail {
    /// `[A-Za-z0-9]`
    Alnum,
    /// `[A-Za-z0-9_]`
    Word,
    /// `[A-Za-z0-9_-]`
    UrlSafe,
    /// `[A-Z0-9]`
    UpperDigit,
}

impl Tail {
    fn holds(self, b: u8) -> bool {
        match self {
            Self::Alnum => b.is_ascii_alphanumeric(),
            Self::Word => is_word(b),
            Self::UrlSafe => is_url_safe(b),
            Self::UpperDigit => b.is_ascii_uppercase() || b.is_ascii_digit(),
        }
    }
}

/// Prefixes that share a tail alphabet and a minimum tail length.
struct PrefixRow {
    prefixes: &'static [&'static str],
    tail: Tail,
    minimum: usize,
}

/// Tried in order, and the first prefix that starts at a place decides it, so
/// a longer prefix stands before a shorter one it starts with.
const PREFIXES: &[PrefixRow] = &[
    PrefixRow {
        prefixes: &["sk-ant-", "sk-proj-", "sk-svcacct-", "sk-admin-"],
        tail: Tail::UrlSafe,
        minimum: 20,
    },
    PrefixRow {
        prefixes: &["sk-"],
        tail: Tail::Alnum,
        minimum: 32,
    },
    PrefixRow {
        prefixes: &["sk_live_", "sk_test_", "rk_live_", "rk_test_"],
        tail: Tail::Alnum,
        minimum: 16,
    },
    PrefixRow {
        prefixes: &["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "npm_"],
        tail: Tail::Alnum,
        minimum: 30,
    },
    PrefixRow {
        prefixes: &["github_pat_"],
        tail: Tail::Word,
        minimum: 40,
    },
    PrefixRow {
        prefixes: &[
            "xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxe-", "xoxs-", "xapp-", "glpat-",
        ],
        tail: Tail::UrlSafe,
        minimum: 20,
    },
    PrefixRow {
        prefixes: &["AIza", "ya29."],
        tail: Tail::UrlSafe,
        minimum: 30,
    },
    PrefixRow {
        prefixes: &["hf_"],
        tail: Tail::Alnum,
        minimum: 30,
    },
    PrefixRow {
        prefixes: &["AKIA", "ASIA"],
        tail: Tail::UpperDigit,
        minimum: 16,
    },
];

const PRIVATE_KEY_OPEN: &str = "-----BEGIN";
const PRIVATE_KEY_KIND: &str = "PRIVATE KEY";

const JWT_HEAD: &[u8] = b"eyJ";
/// The fewest bytes a token segment holds after its head, and in its signature.
const JWT_MINIMUM: usize = 8;

/// The last name segments that mark an assignment as a secret.
const SECRET_WORDS: &[&str] = &[
    "key",
    "apikey",
    "token",
    "secret",
    "password",
    "passwd",
    "pat",
    "credential",
    "credentials",
];
const ASSIGNED_MINIMUM: usize = 16;

const LONG_RUN_MINIMUM: usize = 40;

const LOWER: u8 = 1;
const UPPER: u8 = 2;
const DIGIT: u8 = 4;
const EVERY_CLASS: u8 = LOWER | UPPER | DIGIT;

/// Names the first rule, in a fixed order, that `text` matches.
pub(crate) fn key_like(text: &str) -> Option<KeyRule> {
    let bytes = text.as_bytes();
    if known_prefix(bytes) {
        Some(KeyRule::KnownPrefix)
    } else if private_key(text) {
        Some(KeyRule::PrivateKey)
    } else if jwt(bytes) {
        Some(KeyRule::Jwt)
    } else if assignment(bytes) {
        Some(KeyRule::Assignment)
    } else if long_run(bytes) {
        Some(KeyRule::LongRun)
    } else {
        None
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_url_safe(b: u8) -> bool {
    is_word(b) || b == b'-'
}

/// A shape starts only at the start of the text or after a byte that is no
/// word byte, so a prefix inside a longer word does not count.
fn boundary(bytes: &[u8], at: usize) -> bool {
    at == 0 || !is_word(bytes[at - 1])
}

fn run_len(bytes: &[u8], holds: fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|b| holds(**b)).count()
}

/// Reads only the first `minimum` bytes of each tail, so the scan stays
/// linear in the text.
fn known_prefix(bytes: &[u8]) -> bool {
    (0..bytes.len())
        .filter(|&at| boundary(bytes, at))
        .any(|at| {
            let rest = &bytes[at..];
            PREFIXES
                .iter()
                .flat_map(|row| row.prefixes.iter().map(move |prefix| (row, prefix)))
                .find(|(_, prefix)| rest.starts_with(prefix.as_bytes()))
                .is_some_and(|(row, prefix)| {
                    rest[prefix.len()..]
                        .get(..row.minimum)
                        .is_some_and(|tail| tail.iter().all(|b| row.tail.holds(*b)))
                })
        })
}

fn private_key(text: &str) -> bool {
    text.split('\n').any(|line| {
        line.find(PRIVATE_KEY_OPEN)
            .is_some_and(|at| line[at + PRIVATE_KEY_OPEN.len()..].contains(PRIVATE_KEY_KIND))
    })
}

/// Walks the maximal runs of `[A-Za-z0-9_-]`. A first segment is the part of
/// a run from its first head at a boundary to the run's end; the earliest head
/// gives the longest segment.
fn jwt(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        let end = at + run_len(&bytes[at..], is_url_safe);
        if end == at {
            at += 1;
            continue;
        }
        let head = (at..end).find(|&p| boundary(bytes, p) && bytes[p..end].starts_with(JWT_HEAD));
        let long_enough = head.is_some_and(|p| end - p >= JWT_HEAD.len() + JWT_MINIMUM);
        if long_enough && jwt_rest(&bytes[end..]) {
            return true;
        }
        at = end;
    }
    false
}

/// What follows a first segment: a dot, a second segment, a dot, a signature.
fn jwt_rest(rest: &[u8]) -> bool {
    let Some(rest) = rest.strip_prefix(b".") else {
        return false;
    };
    let second = run_len(rest, is_url_safe);
    second >= JWT_HEAD.len() + JWT_MINIMUM
        && rest.starts_with(JWT_HEAD)
        && rest.get(second) == Some(&b'.')
        && run_len(&rest[second + 1..], is_url_safe) >= JWT_MINIMUM
}

/// The letter and digit classes a value holds, its length, and whether it
/// holds a byte that marks a path, a variable or a template.
#[derive(Clone, Copy, Default)]
struct Classes {
    len: usize,
    marks: u8,
    barred: bool,
}

impl Classes {
    fn of(bytes: &[u8]) -> Self {
        let mut classes = Self::default();
        for b in bytes {
            classes.add(*b);
        }
        classes
    }

    fn add(&mut self, b: u8) {
        self.len += 1;
        self.marks |= match b {
            b'a'..=b'z' => LOWER,
            b'A'..=b'Z' => UPPER,
            b'0'..=b'9' => DIGIT,
            _ => 0,
        };
        self.barred |= matches!(b, b'/' | b'$' | b'{' | b'.');
    }

    fn assigned_secret(self) -> bool {
        self.len >= ASSIGNED_MINIMUM && !self.barred && self.marks.count_ones() >= 2
    }
}

fn is_quote(b: u8) -> bool {
    b == b'"' || b == b'\''
}

fn ends_value(b: u8) -> bool {
    b.is_ascii_whitespace() || is_quote(b)
}

/// The leading bytes of `bytes` up to the first byte that ends a value.
fn piece(bytes: &[u8]) -> &[u8] {
    let len = bytes
        .iter()
        .position(|b| ends_value(*b))
        .unwrap_or(bytes.len());
    &bytes[..len]
}

/// Walks the text piece by piece, each piece a maximal run of bytes that end
/// no value, so each byte is read a fixed number of times.
fn assignment(bytes: &[u8]) -> bool {
    let mut start = 0;
    while start < bytes.len() {
        let end = start + piece(&bytes[start..]).len();
        if assignment_in(bytes, start, end) {
            return true;
        }
        start = end + 1;
    }
    false
}

/// Checks every `=` in the piece `start..end`, last first, carrying the
/// classes of what follows it to the piece's end. An `=` that ends the piece
/// right before a quote takes the next piece as its value.
fn assignment_in(bytes: &[u8], start: usize, end: usize) -> bool {
    let mut after = Classes::default();
    for at in (start..end).rev() {
        if bytes[at] == b'=' && secret_name(&bytes[start..at]) {
            let quoted = at + 1 == end && bytes.get(end).is_some_and(|b| is_quote(*b));
            let value = if quoted {
                Classes::of(piece(&bytes[end + 1..]))
            } else {
                after
            };
            if value.assigned_secret() {
                return true;
            }
        }
        after.add(bytes[at]);
    }
    false
}

/// Whether the name right before an `=` (the maximal run of
/// `[A-Za-z0-9_-]` that ends `before`) ends in a secret word.
fn secret_name(before: &[u8]) -> bool {
    let name = &before[before.len() - run_len_back(before)..];
    name.split(|b| matches!(*b, b'_' | b'-'))
        .rfind(|segment| !segment.is_empty())
        .is_some_and(|last| {
            SECRET_WORDS
                .iter()
                .any(|word| last.eq_ignore_ascii_case(word.as_bytes()))
        })
}

fn run_len_back(bytes: &[u8]) -> usize {
    bytes.iter().rev().take_while(|b| is_url_safe(**b)).count()
}

fn is_long_run_byte(b: u8) -> bool {
    is_word(b) || b == b'+'
}

fn long_run(bytes: &[u8]) -> bool {
    bytes.split(|b| !is_long_run_byte(*b)).any(|run| {
        run.len() >= LONG_RUN_MINIMUM
            && !run.iter().all(u8::is_ascii_hexdigit)
            && Classes::of(run).marks == EVERY_CLASS
    })
}

#[cfg(test)]
mod tests {
    use super::{KeyRule, key_like};

    /// `len` bytes of an obviously made-up text, cycling `FAKEfake0`.
    fn fake(len: usize) -> String {
        "FAKEfake0".chars().cycle().take(len).collect()
    }

    const BEGIN: &str = "-----BEGIN";

    fn refused(rule: KeyRule, texts: &[String]) {
        for text in texts {
            assert_eq!(key_like(text), Some(rule), "{text:?}");
        }
    }

    fn passes(texts: &[String]) {
        for text in texts {
            assert_eq!(key_like(text), None, "{text:?}");
        }
    }

    /// A prefix counts at a boundary with a long enough tail of its alphabet.
    #[test]
    fn a_known_prefix_with_its_tail_is_refused() {
        refused(
            KeyRule::KnownPrefix,
            &[
                format!("sk-ant-{}", fake(20)),
                format!("--key=sk-proj-{}", fake(24)),
                format!("export X=ghp_{}", fake(30)),
                format!("sk-{}", fake(32)),
                ["AKIA", "FAKE0FAKE0FAKE00"].concat(),
                format!("github_pat_{}", fake(40)),
                format!("--token=xoxb-{}", fake(20)),
            ],
        );
        passes(&[
            format!("sk-ant-{}", fake(19)),
            format!("Xsk_live_{}", fake(20)),
            "AKIAfakefakefakefake".to_owned(),
            format!("ghp_{}", fake(29)),
            format!("sk-{}", "FAKE-fake-".repeat(4)),
        ]);
    }

    /// A private key block opens on one line.
    #[test]
    fn a_private_key_block_is_refused() {
        refused(
            KeyRule::PrivateKey,
            &[
                format!("{BEGIN} RSA PRIVATE KEY-----"),
                format!("echo x\n{BEGIN} OPENSSH PRIVATE KEY-----\nFAKE"),
            ],
        );
        passes(&[
            format!("{BEGIN} PUBLIC KEY-----"),
            format!("{BEGIN}\nPRIVATE KEY"),
            format!("PRIVATE KEY {BEGIN}"),
        ]);
    }

    /// Three dot-joined segments, the first two opening with `eyJ`.
    #[test]
    fn a_web_token_shape_is_refused() {
        let (a, b) = (fake(8), fake(12));
        refused(
            KeyRule::Jwt,
            &[
                format!("eyJ{a}.eyJ{a}.{a}"),
                format!("--auth=eyJ{b}.eyJ{b}.{}", fake(20)),
            ],
        );
        passes(&[
            format!("xeyJ{a}.eyJ{a}.{a}"),
            format!("eyJ{a}.eyJ{a}.{}", fake(7)),
            format!("eyJ{}.eyJ{a}.{a}", fake(7)),
            format!("eyJ{a}.{}.{a}", fake(11)),
        ]);
    }

    /// A secret-named variable set to a long mixed value with no path,
    /// variable or template mark.
    #[test]
    fn a_secret_assignment_is_refused() {
        refused(
            KeyRule::Assignment,
            &[
                format!("API_KEY={}", fake(18)),
                format!("export MY_TOKEN=\"{}\"", fake(20)),
                "--db-password='FAKEfakeFAKEfake'".to_owned(),
            ],
        );
        passes(&[
            format!("API_KEY={}", fake(15)),
            format!("MODE={}", fake(18)),
            format!("API_KEY=FAKE.{}", fake(16)),
            "API_KEY=fakefakefakefakefake".to_owned(),
            format!("monkey={}", fake(18)),
        ]);
    }

    /// A long run that mixes all three classes and is not all hex.
    #[test]
    fn a_long_mixed_run_is_refused() {
        refused(
            KeyRule::LongRun,
            &[
                fake(40),
                format!("export BLOB={}", fake(48)),
                format!("{}+{}", fake(20), fake(20)),
            ],
        );
        passes(&[
            fake(39),
            "FAKEfake".repeat(5),
            "0123456789abcdefABCDEF0123456789abcdefAB".to_owned(),
            format!("{}/{}", fake(30), fake(30)),
        ]);
    }

    /// Ordinary start-line text passes every rule.
    #[test]
    fn ordinary_start_line_text_passes() {
        let hex = "0123456789abcdef".repeat(4);
        let path = [
            "/Users/example/Developer/SomeProject",
            "Sub0Folder/AnotherFolder1/deeper/Level2/file_Name3.txt",
        ]
        .join("/");
        passes(&[
            "export A=1".to_owned(),
            "export FOO=bar".to_owned(),
            "ollama serve &".to_owned(),
            "source ./env.sh".to_owned(),
            "--token=$TOKEN".to_owned(),
            "KEY_FILE=./k.pem".to_owned(),
            "export HYLLA_MADE_UP_MODE=1".to_owned(),
            hex[..40].to_owned(),
            hex.clone(),
            "123e4567-e89b-12d3-a456-426614174000".to_owned(),
            format!("sha256:{hex}"),
            path,
            "--allow-something-very-long-flag-name-here".to_owned(),
            "claude-opus-4-5-20251101".to_owned(),
            "https://example.com/a/very/long/path/With/Mixed/Case/And/Digits/0123456789".to_owned(),
        ]);
    }

    /// The rule's words hold no text.
    #[test]
    fn a_rule_shows_only_its_own_words() {
        assert_eq!(KeyRule::KnownPrefix.to_string(), "a known key prefix");
    }
}
