//! OSC 7501: the status an agent CLI writes into its own terminal (Codex by itself, Antigravity's
//! `agy` with `AGY_CLI_OSC7501=on`, `claude::pty`), for the CLIs that have no hooks:
//!
//! ```text
//! ESC ] 7501;state=blocked:kind=permission:app=antigravity:title=<b64>:msg=<b64> BEL
//! ```
//!
//! A status may carry an `id` (Codex's startup questions): it stands until `state=clear:id=…` takes
//! it back, or the program reports without one (`Records`).
//!
//! The text comes from the terminal, so from whatever the program prints: it is bounded, its control
//! characters are removed, and only the app the terminal runs is believed. It ends up as the status
//! the hooks give (`hooks::report`).
use base64::Engine;

/// The longest sequence read; a longer one is dropped.
const MAX_BODY: usize = 8 * 1024;
/// The longest `msg` kept, in characters.
const MAX_MESSAGE: usize = 200;
const PREFIX: &[u8] = b"7501;";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
    /// Takes back the status of its `id`.
    Clear,
}

/// One status the program wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub state: State,
    /// What it's blocked on: "permission", "question", "auth".
    pub kind: Option<String>,
    /// What it asks or answered, safe to show.
    pub message: Option<String>,
    /// Which of the program's statuses it is, when it keeps several.
    pub id: Option<String>,
}

/// The longest `id` read, and the most statuses kept under one.
const MAX_ID: usize = 64;
const MAX_KEPT: usize = 16;

/// The statuses a program keeps, as the one that holds now.
#[derive(Default)]
pub struct Records {
    main: Option<Report>,
    /// Those with an `id`, oldest first.
    keyed: Vec<Report>,
}

impl Records {
    /// Take one report in; the status now.
    pub fn apply(&mut self, r: Report) -> Report {
        match (&r.id, r.state) {
            (Some(id), state) => {
                self.keyed.retain(|k| k.id.as_ref() != Some(id));
                if state != State::Clear {
                    self.keyed.push(r);
                    if self.keyed.len() > MAX_KEPT {
                        self.keyed.remove(0);
                    }
                }
            }
            (None, State::Clear) => (self.main, self.keyed) = (None, vec![]),
            (None, _) => {
                self.main = Some(r);
                self.keyed.clear();
            }
        }
        let idle = Report { state: State::Idle, kind: None, message: None, id: None };
        self.keyed.iter().rev().find(|k| k.state == State::Blocked).or(self.main.as_ref()).cloned().unwrap_or(idle)
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum At {
    #[default]
    Text,
    Escape,
    /// Inside an OSC that may be ours.
    Osc,
    OscEscape,
    /// Inside one that isn't (another number, or too long).
    Skip,
    SkipEscape,
}

/// Finds the sequences in a terminal's output, which comes in pieces cut anywhere.
#[derive(Default)]
pub struct Scanner {
    at: At,
    body: Vec<u8>,
}

impl Scanner {
    /// The statuses `data` completes, in order. `app`: the only `app=` believed.
    pub fn feed(&mut self, data: &[u8], app: &str) -> Vec<Report> {
        let mut found = vec![];
        let mut rest = data;
        while let Some(&b) = rest.first() {
            if self.at == At::Text {
                // most of the output: straight to the next escape
                let Some(i) = rest.iter().position(|&b| b == 0x1b) else { break };
                self.at = At::Escape;
                rest = &rest[i + 1..];
                continue;
            }
            rest = &rest[1..];
            self.at = match (self.at, b) {
                (At::Escape, b']') => {
                    self.body.clear();
                    At::Osc
                }
                (At::Escape, 0x1b) => At::Escape,
                (At::Escape, _) => At::Text,
                (At::Osc, 0x07) => {
                    found.extend(self.done(app));
                    At::Text
                }
                (At::Osc, 0x1b) => At::OscEscape,
                // CAN / SUB cancel a sequence
                (At::Osc | At::Skip, 0x18 | 0x1a) => At::Text,
                (At::Osc, _) => {
                    self.body.push(b);
                    let n = self.body.len().min(PREFIX.len());
                    if self.body[..n] != PREFIX[..n] || self.body.len() > MAX_BODY { At::Skip } else { At::Osc }
                }
                (At::OscEscape, b'\\') => {
                    found.extend(self.done(app));
                    At::Text
                }
                (At::Skip, 0x07) => At::Text,
                (At::Skip, 0x1b) => At::SkipEscape,
                (At::Skip, _) => At::Skip,
                (At::SkipEscape, b'\\') => At::Text,
                // an escape that doesn't end the sequence aborts it and starts another
                (At::OscEscape | At::SkipEscape, b']') => {
                    self.body.clear();
                    At::Osc
                }
                (At::OscEscape | At::SkipEscape, 0x1b) => At::Escape,
                (At::OscEscape | At::SkipEscape, _) => At::Text,
                (At::Text, _) => At::Text,
            };
        }
        found
    }

    fn done(&mut self, app: &str) -> Option<Report> {
        let body = std::mem::take(&mut self.body);
        parse(std::str::from_utf8(body.strip_prefix(PREFIX)?).ok()?, app)
    }
}

/// `state=…:kind=…:app=…:msg=<base64>`. None: a question (`?`), a state DevCat doesn't know, or
/// another app's.
fn parse(body: &str, app: &str) -> Option<Report> {
    let field = |name: &str| body.split(':').find_map(|f| f.split_once('=').filter(|(k, _)| *k == name).map(|(_, v)| v));
    let state = match field("state")? {
        "idle" => State::Idle,
        "working" => State::Working,
        "blocked" => State::Blocked,
        "done" => State::Done,
        "error" => State::Error,
        "clear" => State::Clear,
        _ => return None,
    };
    // (Codex takes a status back without saying who it is)
    match field("app") {
        Some(a) if a == app => {}
        None if state == State::Clear => {}
        _ => return None,
    }
    let word = |name: &str, max: usize| field(name).filter(|k| k.len() <= max && k.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))).map(str::to_string);
    Some(Report { state, kind: word("kind", 32), message: field("msg").and_then(message), id: word("id", MAX_ID) })
}

/// A base64 `msg` as one line of plain text. None: not base64, or nothing to show.
fn message(b64: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(b64)).ok()?;
    clean(&String::from_utf8_lossy(&bytes))
}

/// Text an agent wrote, as one line safe to show. None: nothing left.
pub fn clean(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        // control characters, and those that turn or hide the text around them
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
        .take(MAX_MESSAGE)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }

    fn seq(body: &str) -> Vec<u8> {
        format!("\x1b]7501;{body}\x07").into_bytes()
    }

    fn one(body: &str) -> Option<Report> {
        Scanner::default().feed(&seq(body), "antigravity").pop()
    }

    #[test]
    fn reads_the_states_agy_writes() {
        let r = one(&format!("state=blocked:kind=permission:app=antigravity:title={}:msg={}", b64("Run it"), b64("Approve Bash: touch probe.txt"))).unwrap();
        assert_eq!(r, Report { state: State::Blocked, kind: Some("permission".into()), message: Some("Approve Bash: touch probe.txt".into()), id: None });
        for (word, state) in [("idle", State::Idle), ("working", State::Working), ("done", State::Done), ("error", State::Error)] {
            assert_eq!(one(&format!("state={word}:app=antigravity")).map(|r| r.state), Some(state), "{word}");
        }
    }

    #[test]
    fn a_sequence_cut_anywhere_is_read_once() {
        let mut text = b"hello \x1b[31mred\x1b[0m ".to_vec();
        text.extend(seq("state=working:app=antigravity"));
        text.extend_from_slice(b"\x1b]0;a title\x07\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\");
        // the other terminator (ESC \)
        text.extend(format!("\x1b]7501;state=blocked:kind=question:app=antigravity:msg={}\x1b\\ bye", b64("Which?")).into_bytes());
        let states = |found: Vec<Report>| found.into_iter().map(|r| (r.state, r.message)).collect::<Vec<_>>();
        let whole = states(Scanner::default().feed(&text, "antigravity"));
        assert_eq!(whole, [(State::Working, None), (State::Blocked, Some("Which?".into()))]);
        for cut in 0..=text.len() {
            let mut s = Scanner::default();
            let mut found = s.feed(&text[..cut], "antigravity");
            found.extend(s.feed(&text[cut..], "antigravity"));
            assert_eq!(states(found), whole, "cut at {cut}");
        }
        let mut s = Scanner::default();
        let found: Vec<Report> = text.iter().flat_map(|b| s.feed(&[*b], "antigravity")).collect();
        assert_eq!(states(found), whole, "byte by byte");
    }

    #[test]
    fn what_is_not_a_status_is_passed_by() {
        assert_eq!(one("?"), None, "a question whether DevCat supports it");
        assert_eq!(one("state=sleeping:app=antigravity"), None, "unknown state");
        assert_eq!(one("state=working"), None, "no app");
        assert_eq!(one("state=working:app=other"), None, "another app");
        assert_eq!(one("app=antigravity"), None, "no state");
        // bad base64: the state holds, without text
        assert_eq!(one("state=blocked:app=antigravity:msg=!!!"), Some(Report { state: State::Blocked, kind: None, message: None, id: None }));
    }

    #[test]
    fn untrusted_text_is_cleaned_and_bounded() {
        let r = one(&format!("state=blocked:app=antigravity:msg={}", b64("a\x1b]0;x\x07\u{202e}b\nc\0"))).unwrap();
        assert_eq!(r.message.as_deref(), Some("a]0;xb c"));
        let r = one(&format!("state=blocked:app=antigravity:msg={}", b64(&"x".repeat(1000)))).unwrap();
        assert_eq!(r.message.unwrap().len(), MAX_MESSAGE);
        assert_eq!(one(&format!("state=blocked:kind={}:app=antigravity", "k".repeat(100))).unwrap().kind, None);
    }

    #[test]
    fn an_endless_sequence_is_dropped_and_the_next_one_is_read() {
        let mut s = Scanner::default();
        assert!(s.feed(b"\x1b]7501;state=working:app=antigravity:x=", "antigravity").is_empty());
        for _ in 0..100 {
            assert!(s.feed(&[b'a'; 4096], "antigravity").is_empty());
            assert!(s.body.len() <= MAX_BODY + 1, "the buffer stays bounded");
        }
        assert!(s.feed(b"\x07", "antigravity").is_empty());
        assert_eq!(s.feed(&seq("state=idle:app=antigravity"), "antigravity").len(), 1);
        // a sequence that never ends is aborted by the next one
        let mut text = b"\x1b]7501;state=working".to_vec();
        text.extend(seq("state=idle:app=antigravity"));
        assert_eq!(Scanner::default().feed(&text, "antigravity").first().map(|r| r.state), Some(State::Idle));
    }

    /// As `codex` writes them at its start: questions under an id, taken back without an app.
    #[test]
    fn statuses_kept_under_an_id() {
        let mut s = Scanner::default();
        let mut records = Records::default();
        let mut now = |body: &str| {
            let r = s.feed(&seq(body), "codex").pop().expect(body);
            let held = records.apply(r);
            (held.state, held.kind)
        };
        let blocked = |k: &str| (State::Blocked, Some(k.to_string()));
        assert_eq!(now("state=blocked:app=codex:kind=question:id=startup/update"), blocked("question"));
        assert_eq!(now("state=clear:id=startup/update"), (State::Idle, None));
        assert_eq!(now("state=blocked:app=codex:kind=permission:id=startup/trust"), blocked("permission"));
        // one without an id is newer than any question kept
        assert_eq!(now("state=working:app=codex"), (State::Working, None));
        assert_eq!(now("state=blocked:app=codex:kind=question:id=side"), blocked("question"));
        assert_eq!(now("state=clear:id=side"), (State::Working, None));
        assert_eq!(Scanner::default().feed(&seq("state=working:id=x"), "codex"), [], "only clear goes without an app");
    }
}
