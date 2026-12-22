//! What a tool call's input says so far, read from its half-written JSON while it streams: the file
//! path or command as soon as it's complete, how much has come, and the end of a long text (the
//! content of a file being written). For display only: the call runs from the finished input.
use super::Delta;
use serde_json::{Map, Value};
use std::time::{Duration, Instant};

/// Between two reports of the same call (a field that's complete is reported at once).
const EVERY: Duration = Duration::from_millis(150);
/// Longer values aren't sent along: they're the content, which `preview` shows the end of.
const MAX_FIELD: usize = 2000;
/// The end of the text being written that goes along, in bytes and lines.
const PREVIEW: usize = 1500;
const PREVIEW_LINES: usize = 12;
/// Fields that hold a long text: shown as a preview while they stream.
const LONG: [&str; 4] = ["content", "new_string", "plan", "body"];

/// Reads one call's arguments as they grow. Each byte is looked at once.
#[derive(Default)]
pub(crate) struct Progress {
    /// Read up to here.
    at: usize,
    depth: usize,
    in_string: bool,
    escaped: bool,
    /// Where the open string starts (after its quote).
    start: usize,
    /// The last string at the top level, until a `:` makes it the key or the next one replaces it.
    word: String,
    key: String,
    after_colon: bool,
    /// The top-level strings that are complete and short.
    fields: Map<String, Value>,
    /// The long text: where it starts, and where it ends once it's complete.
    long: Option<(usize, Option<usize>)>,
    sent: Option<Instant>,
}

impl Progress {
    /// `json` is all of the call's arguments so far; reports through `on` when there's news.
    pub(crate) fn feed(&mut self, id: &str, json: &str, on: &mut (dyn FnMut(Delta) + Send)) {
        // (a server that gives calls no ids: the chat couldn't tell which one this is)
        if id.is_empty() || json.len() <= self.at {
            return;
        }
        let complete = self.scan(json);
        if complete || self.sent.is_none_or(|t| t.elapsed() >= EVERY) {
            self.sent = Some(Instant::now());
            on(Delta::ToolInput { id: id.to_string(), input: self.fields.clone(), bytes: json.len(), preview: self.preview(json) });
        }
    }

    /// Read what's new; true when a top-level text got complete.
    fn scan(&mut self, json: &str) -> bool {
        let mut complete = false;
        for (i, b) in json.bytes().enumerate().skip(self.at) {
            if self.in_string {
                match b {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => {
                        self.in_string = false;
                        if self.depth == 1 {
                            complete |= self.string(&json[self.start..i], i);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            match b {
                b'"' => {
                    self.in_string = true;
                    self.start = i + 1;
                    if self.depth == 1 && self.after_colon && LONG.contains(&self.key.as_str()) {
                        self.long = Some((i + 1, None));
                    }
                }
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                b':' if self.depth == 1 => {
                    self.key = std::mem::take(&mut self.word);
                    self.after_colon = true;
                }
                b',' if self.depth == 1 => self.after_colon = false,
                _ => {}
            }
        }
        self.at = json.len();
        complete
    }

    /// A top-level string ended at `end`: a key, or a value (true).
    fn string(&mut self, raw: &str, end: usize) -> bool {
        if !self.after_colon {
            self.word = if raw.len() <= 200 { unescape(raw) } else { String::new() };
            return false;
        }
        if let Some((_, e @ None)) = &mut self.long {
            *e = Some(end);
        } else if raw.len() <= MAX_FIELD {
            self.fields.insert(self.key.clone(), Value::String(unescape(raw)));
        }
        true
    }

    /// The last lines of the long text so far.
    fn preview(&self, json: &str) -> String {
        let Some((start, end)) = self.long else { return String::new() };
        let raw = &json[start..end.unwrap_or(json.len())];
        let mut from = raw.len().saturating_sub(PREVIEW);
        while !raw.is_char_boundary(from) {
            from += 1;
        }
        // not from the middle of an escape
        if raw[..from].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1 {
            from += 1;
        }
        let text = unescape(&raw[from..]);
        // (cut at the front: from the first whole line on)
        let text = if from > 0 { text.split_once('\n').map_or(text.as_str(), |(_, rest)| rest) } else { &text };
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(PREVIEW_LINES)..].join("\n")
    }
}

/// A JSON string's text, from between its quotes; an escape that's cut at the end is left out.
fn unescape(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    if let Ok(whole) = serde_json::from_str::<String>(&format!("\"{raw}\"")) {
        return whole;
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r' | 'b' | 'f') | None => {}
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                // (half of a pair says nothing by itself)
                out.extend(u32::from_str_radix(&hex, 16).ok().filter(|_| hex.len() == 4).and_then(char::from_u32));
            }
            Some(other) => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed `json` in pieces of `n` bytes (at character boundaries); what was reported.
    fn feed(json: &str, n: usize) -> Vec<(Map<String, Value>, usize, String)> {
        let (mut p, mut out) = (Progress::default(), Vec::new());
        let mut end = 0;
        while end < json.len() {
            end = (end + n).min(json.len());
            while !json.is_char_boundary(end) {
                end += 1;
            }
            p.feed("c1", &json[..end], &mut |d| {
                if let Delta::ToolInput { input, bytes, preview, .. } = d {
                    out.push((input, bytes, preview));
                }
            });
        }
        out
    }

    #[test]
    fn a_field_counts_once_its_whole_whatever_the_pieces() {
        let json = r#"{"path":"src/a \"b\" é.ts","n":{"path":"not this"},"list":["x","y"],"command":"echo \\ \u00e9"}"#;
        for n in [1, 2, 3, 7, 1000] {
            let last = feed(json, n).pop().unwrap();
            assert_eq!(Value::Object(last.0), serde_json::json!({ "path": "src/a \"b\" é.ts", "command": "echo \\ é" }), "{n}");
        }
        // never half of one: with every byte its own piece, `path` shows up whole or not at all
        for (input, _, _) in feed(json, 1) {
            assert!(input.get("path").is_none_or(|p| p == "src/a \"b\" é.ts"), "{input:?}");
        }
    }

    #[test]
    fn a_long_write_shows_its_path_then_grows() {
        let content: String = (1..=2000).map(|i| format!("line \"{i}\"\n")).collect();
        let json = serde_json::json!({ "content": content }).to_string();
        let json = format!("{{\"path\":\"src/foo.ts\",{}", &json[1..]);
        let mut p = Progress::default();
        let mut got = Vec::new();
        let mut on = |d| {
            if let Delta::ToolInput { input, bytes, preview, .. } = d {
                got.push((input, bytes, preview));
            }
        };
        p.feed("c1", &json[..24], &mut on);
        p.feed("c1", &json[..json.len() / 2], &mut on); // too soon after the first: not reported
        p.sent = None;
        p.feed("c1", &json[..json.len() - 40], &mut on);
        p.feed("c1", &json, &mut on);
        assert_eq!(got.len(), 3, "the path, the size a while later, and the end");
        assert!(got.iter().all(|g| g.0["path"] == "src/foo.ts" && !g.0.contains_key("content")));
        assert_eq!((got[0].1, got[0].2.as_str()), (24, ""));
        assert!(got[1].1 > 20_000 && got[1].1 < got[2].1);
        assert!(got[2].2.ends_with("line \"1999\"\nline \"2000\"") && got[2].2.lines().count() == PREVIEW_LINES, "{}", got[2].2);
        assert!(got[1].2.starts_with("line \"19"), "{}", got[1].2);
    }

    #[test]
    fn a_text_cut_in_an_escape_is_left_readable() {
        for (raw, text) in [("a\\", "a"), ("a\\n\\", "a\n"), ("a\\u00", "a"), ("a\\ud83d", "a"), ("\\\\n\\tb\\", "\\n\tb")] {
            assert_eq!(unescape(raw), text, "{raw}");
        }
        // cut at the front, in the middle of an escaped backslash or a character of several bytes
        for filler in ["\\\\", "\\n", "é", "\\\"", "\\u00e9"] {
            for shift in 0..7 {
                let json = format!("{{\"content\":\"{}{}", "x".repeat(shift), filler.repeat(2000));
                assert!(!feed(&json, 100_000).is_empty());
            }
        }
    }
}
