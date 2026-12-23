//! What the reviewed page logged and requested: the last console entries and requests of each
//! review, for `review_console` / `review_network` and the tab's Console · Network drawer. The
//! inspector's hooks send them in batches (`telemetry` messages).
//!
//! In memory only, gone when the review closes. Everything is untrusted page data: capped here,
//! and rid of credentials (`redact`, sensitive headers, the review's own secret) before it's kept,
//! so the user sees in the drawer exactly what an agent can read.

use super::intake::clean;
use super::redact;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// The entries and requests kept per review.
pub const MAX_CONSOLE: usize = 500;
pub const MAX_NETWORK: usize = 300;
/// The most one batch brings.
const MAX_BATCH: usize = 200;
/// The most of one response body that is kept, and of all of a review's together.
pub const MAX_BODY: usize = 32 * 1024;
const MAX_BODIES: usize = 4 * 1024 * 1024;

/// A batch as the inspector sends it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Batch {
    /// Names the page load: another one starts a new section.
    pub doc: String,
    pub console: Vec<RawEntry>,
    pub network: Vec<RawRequest>,
    /// Entries the page made faster than they could be sent.
    pub lost: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RawEntry {
    pub level: String,
    pub text: String,
    pub at: Option<String>,
    pub time: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct RawRequest {
    #[serde(rename = "type")]
    pub kind: String,
    pub method: String,
    pub url: String,
    pub status: Option<f64>,
    pub ms: Option<f64>,
    pub size: Option<f64>,
    pub mime: Option<String>,
    pub time: f64,
    pub error: Option<String>,
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub body_cut: bool,
}

/// One console entry.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    pub section: u32,
    /// `error`, `warn`, `info`, `log` or `debug`.
    pub level: &'static str,
    pub text: String,
    /// `src/auth.ts:42:7`: without the address when it's the review's own site.
    pub at: Option<String>,
    /// Milliseconds since 1970 (the page's clock, kept near ours).
    pub time: i64,
}

/// One request.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub id: u64,
    pub section: u32,
    pub kind: String,
    pub method: String,
    pub url: String,
    /// 0: no answer, or the webview doesn't say (a resource of another site).
    pub status: u16,
    pub ms: Option<u32>,
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub time: i64,
    pub error: Option<String>,
    pub failed: bool,
    #[serde(skip)]
    pub detail: Detail,
}

/// What only one request's own view shows.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub body_cut: bool,
}

#[derive(Default, Debug)]
pub struct Log {
    pub console: VecDeque<Entry>,
    pub network: VecDeque<Request>,
    next: u64,
    /// The page loads seen, newest last: their number is the section.
    docs: Vec<String>,
    dropped: u32,
    bodies: usize,
}

/// How much there is, for the drawer's button.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    /// Errors since the last load: console errors and failed requests.
    pub errors: usize,
    pub console: usize,
    pub network: usize,
    pub section: u32,
    /// The newest one's id: it moves on also when the buffers are full.
    pub last: u64,
}

fn cut(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Headers whose value is never kept, whatever the page sent.
fn sensitive_header(name: &str) -> bool {
    redact::secret_name(name)
}

/// `body` within [`MAX_BODY`]; a cut one ends at a whole value, so half a token can't slip past
/// `redact`.
fn body_text(body: &str, already_cut: bool) -> (String, bool) {
    let s = clean(body, true);
    let mut end = s.len().min(MAX_BODY);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let is_cut = already_cut || end < s.len();
    let mut s = &s[..end];
    if is_cut {
        if let Some(i) = s.rfind([',', '\n', ';', '&', '>']) {
            s = &s[..i];
        }
    }
    (redact::text(s), is_cut)
}

impl Log {
    /// The section of a page load; a new load starts one.
    pub fn section_of(&mut self, doc: &str) -> u32 {
        if let Some(i) = self.docs.iter().position(|d| d == doc) {
            return i as u32 + 1;
        }
        // (a page can make up as many as it likes: from there on they share the last one)
        if self.docs.len() < 10_000 {
            self.docs.push(cut(doc, 40));
        }
        self.docs.len() as u32
    }

    pub fn section(&self) -> u32 {
        self.docs.len() as u32
    }

    /// Takes a batch in; `own` are origins to leave out of source addresses, `secret` the review's.
    pub fn take(&mut self, batch: Batch, own: &str, secret: &str, now: i64) {
        let section = self.section_of(&batch.doc);
        let safe = |s: &str, max: usize, nl: bool| redact::text(&cut(&clean(s, nl), max).replace(secret, redact::HIDDEN));
        // the page's clock can say anything
        let when = |t: f64| if (t - now as f64).abs() < 86_400_000.0 { t as i64 } else { now };
        self.dropped = self.dropped.saturating_add(batch.lost.min(1_000_000));
        for e in batch.console.into_iter().take(MAX_BATCH) {
            self.next += 1;
            let level = match e.level.as_str() {
                "error" => "error",
                "warn" => "warn",
                "info" => "info",
                "debug" => "debug",
                _ => "log",
            };
            let at = e.at.map(|a| safe(&short_source(&a, own), 300, false)).filter(|a| !a.is_empty());
            self.console.push_back(Entry { id: self.next, section, level, text: safe(&e.text, 4000, true), at, time: when(e.time) });
            if self.console.len() > MAX_CONSOLE {
                self.console.pop_front();
                self.dropped = self.dropped.saturating_add(1);
            }
        }
        for r in batch.network.into_iter().take(MAX_BATCH) {
            self.next += 1;
            let headers = |list: Vec<(String, String)>| {
                list.into_iter()
                    .take(60)
                    .map(|(k, v)| {
                        let v = if sensitive_header(&k) { redact::HIDDEN.to_string() } else { safe(&v, 1000, false) };
                        (cut(&clean(&k, false), 100), v)
                    })
                    .collect::<Vec<_>>()
            };
            let status = r.status.filter(|s| (100.0..600.0).contains(s)).unwrap_or(0.0) as u16;
            let error = r.error.map(|e| safe(&e, 300, false)).filter(|e| !e.is_empty());
            let (body, body_cut) = match &r.body {
                Some(b) => {
                    let (b, c) = body_text(&b.replace(secret, redact::HIDDEN), r.body_cut);
                    (Some(b), c)
                }
                None => (None, false),
            };
            self.bodies += body.as_ref().map_or(0, String::len);
            self.network.push_back(Request {
                id: self.next,
                section,
                kind: cut(&clean(&r.kind, false), 20),
                method: cut(&clean(&r.method, false), 20),
                url: safe(&r.url, 2000, false),
                status,
                ms: r.ms.filter(|m| *m >= 0.0).map(|m| m as u32),
                size: r.size.filter(|s| *s >= 0.0).map(|s| s as u64),
                mime: r.mime.map(|m| cut(&clean(&m, false), 100)).filter(|m| !m.is_empty()),
                time: when(r.time),
                failed: status >= 400 || error.as_deref().is_some_and(|e| e != "canceled"),
                error,
                detail: Detail { request_headers: headers(r.request_headers), response_headers: headers(r.response_headers), body, body_cut },
            });
            if self.network.len() > MAX_NETWORK {
                if let Some(old) = self.network.pop_front() {
                    self.bodies -= old.detail.body.as_ref().map_or(0, String::len);
                }
            }
        }
        // the oldest bodies go first
        for r in self.network.iter_mut() {
            if self.bodies <= MAX_BODIES {
                break;
            }
            if let Some(b) = r.detail.body.take() {
                self.bodies -= b.len();
                r.detail.body_cut = true;
            }
        }
    }

    pub fn counts(&self) -> Counts {
        let s = self.section();
        Counts {
            errors: self.console.iter().filter(|e| e.section == s && e.level == "error").count() + self.network.iter().filter(|r| r.section == s && r.failed).count(),
            console: self.console.len(),
            network: self.network.len(),
            section: s,
            last: self.next,
        }
    }

    /// The last entry's id, console and network together.
    pub fn last_id(&self) -> u64 {
        self.next
    }
}

/// `http://localhost:5173/src/auth.ts?t=17:42:7` → `src/auth.ts:42:7` on the review's own site.
fn short_source(at: &str, own: &str) -> String {
    let at = match at.strip_prefix(own) {
        // (the site's root has no name of its own: `/:4:2`)
        Some(rest) if !own.is_empty() && rest.starts_with('/') => rest[1..].starts_with([':', '?']).then_some(rest).unwrap_or(&rest[1..]),
        _ => at,
    };
    let Some(q) = at.find('?') else { return at.to_string() };
    // the query goes, the line and column stay
    let place = at[q..].find(':').map_or("", |i| &at[q + i..]);
    format!("{}{place}", &at[..q])
}

/// Which entries `since` asks for: all, the last load's, or the ones after an id.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Since {
    Start,
    Reload,
    Id(u64),
}

impl Since {
    pub fn parse(v: &serde_json::Value) -> Result<Since, String> {
        if let Some(n) = v.as_u64() {
            return Ok(Since::Id(n));
        }
        match v.as_str().map(str::trim) {
            None | Some("") => Ok(Since::Start),
            Some("reload") => Ok(Since::Reload),
            Some(s) => s.trim_start_matches('#').parse().map(Since::Id).map_err(|_| "`since` is \"reload\" or an entry's id.".to_string()),
        }
    }

    fn has(self, id: u64, section: u32, last: u32) -> bool {
        match self {
            Since::Start => true,
            Since::Reload => section == last,
            Since::Id(n) => id > n,
        }
    }
}

/// 14:03:22.120, the user's time.
fn clock(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%H:%M:%S%.3f").to_string()).unwrap_or_default()
}

fn bytes(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1_048_575 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// `lines` (oldest first) within `max` bytes: the newest stay, with a line for the rest, and a
/// line where a page load begins. Gives the text and how many lines are in it.
fn newest(lines: Vec<(u32, String)>, max: usize) -> (String, usize) {
    let mut size = 0;
    let mut keep = lines.len();
    while keep > 0 && size + lines[keep - 1].1.len() < max {
        size += lines[keep - 1].1.len() + 1;
        keep -= 1;
    }
    // one entry longer than the whole room
    if keep == lines.len() && keep > 0 {
        keep -= 1;
    }
    let shown = lines.len() - keep;
    let mut out = String::new();
    if keep > 0 {
        out.push_str(&format!("… {keep} older left out (narrow it with the filters)\n"));
    }
    let mut section = None;
    for (s, l) in &lines[keep..] {
        if section.is_some_and(|x| x != *s) {
            out.push_str("--- the page was loaded again ---\n");
        }
        section = Some(*s);
        out.push_str(super::agent::cut_lines(l, max).0);
        out.push('\n');
    }
    (out, shown)
}

impl Log {
    /// `review_console`'s entries as lines: `level` is the least serious one wanted.
    pub fn console_text(&self, level: &str, since: Since, pattern: Option<&regex::Regex>, max: usize) -> (String, usize) {
        let wanted = |l: &str| match level {
            "error" => l == "error",
            "warn" => matches!(l, "error" | "warn"),
            _ => true,
        };
        let last = self.section();
        let lines = self
            .console
            .iter()
            .filter(|e| wanted(e.level) && since.has(e.id, e.section, last) && pattern.is_none_or(|p| p.is_match(&e.text) || e.at.as_deref().is_some_and(|a| p.is_match(a))))
            .map(|e| {
                let at = e.at.as_ref().map(|a| format!("  ({a})")).unwrap_or_default();
                (e.section, format!("#{} {} {}{at}  {}", e.id, clock(e.time), e.level, e.text.replace('\n', "\n    ")))
            })
            .collect();
        let (mut text, n) = newest(lines, max);
        if self.dropped > 0 {
            text.insert_str(0, &format!("({} entries aren't kept: the page logged too many)\n", self.dropped));
        }
        (text, n)
    }

    /// `review_network`'s requests as lines.
    pub fn network_text(&self, failed: bool, since: Since, pattern: Option<&regex::Regex>, slow_ms: Option<u64>, max: usize) -> (String, usize) {
        let last = self.section();
        let lines = self
            .network
            .iter()
            .filter(|r| {
                (!failed || r.failed)
                    && since.has(r.id, r.section, last)
                    && slow_ms.is_none_or(|s| r.ms.is_some_and(|m| u64::from(m) >= s))
                    && pattern.is_none_or(|p| p.is_match(&r.url))
            })
            .map(|r| (r.section, r.line()))
            .collect();
        newest(lines, max)
    }
}

impl Request {
    fn line(&self) -> String {
        let how = match (self.status, &self.error) {
            (0, Some(e)) => e.clone(),
            (0, None) => "status not known".into(),
            (s, _) => s.to_string(),
        };
        let mut l = format!("#{} {} {} {} → {how}", self.id, clock(self.time), self.method, self.url);
        if let Some(ms) = self.ms {
            l.push_str(&format!(" · {ms} ms"));
        }
        if let Some(s) = self.size {
            l.push_str(&format!(" · {}", bytes(s)));
        }
        l.push_str(&format!(" · {}", self.mime.as_deref().and_then(|m| m.split(';').next()).unwrap_or(&self.kind)));
        l
    }

    /// `review_network` with an `id`: the request, its headers and its body.
    pub fn text(&self) -> String {
        let list = |h: &[(String, String)]| if h.is_empty() { "  (none known)\n".to_string() } else { h.iter().map(|(k, v)| format!("  {k}: {v}\n")).collect() };
        let d = &self.detail;
        let body = match (&d.body, d.body_cut) {
            (Some(b), false) => format!("Response body:\n{b}"),
            (Some(b), true) => format!("Response body (the first 32 KB):\n{b}\n… cut"),
            (None, true) => "Response body: not kept any more (too many since)".into(),
            (None, false) => "Response body: not kept (only text the page's own site answered to fetch or XMLHttpRequest is)".into(),
        };
        format!("{}\nRequest headers (that the page set):\n{}Response headers:\n{}{body}", self.line(), list(&d.request_headers), list(&d.response_headers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_790_000_000_000;

    fn batch(v: serde_json::Value) -> Batch {
        serde_json::from_value(v).unwrap()
    }

    fn log(batches: Vec<serde_json::Value>) -> Log {
        let mut l = Log::default();
        for b in batches {
            l.take(batch(b), "http://localhost:5173", "s3cr3t", NOW);
        }
        l
    }

    #[test]
    fn console_entries_are_filtered_by_level_load_id_and_pattern() {
        let l = log(vec![
            json!({ "doc": "a", "console": [{ "level": "error", "text": "old", "time": NOW }] }),
            json!({ "doc": "b", "console": [
                { "level": "log", "text": "hi", "time": NOW },
                { "level": "warn", "text": "careful", "at": "http://localhost:5173/src/auth.ts?t=17:42:7", "time": NOW },
                { "level": "error", "text": "TypeError: x\n    at y", "at": "https://cdn.x/a.js:1:2", "time": 5 },
                { "level": "explode", "text": "z", "time": NOW } ] }),
        ]);
        let text = |level, since, p: Option<&str>| l.console_text(level, since, p.map(|p| regex::Regex::new(p).unwrap()).as_ref(), 20_000);
        assert_eq!(text("log", Since::Start, None).1, 5);
        assert_eq!(text("log", Since::Reload, None).1, 4);
        let (t, n) = text("warn", Since::Reload, None);
        assert_eq!(n, 2);
        assert!(t.contains("(src/auth.ts:42:7)  careful") && t.contains("(https://cdn.x/a.js:1:2)  TypeError: x\n        at y"), "{t}");
        assert_eq!(text("log", Since::Id(4), None).1, 1);
        assert_eq!(text("log", Since::Start, Some("auth|old")).1, 2);
        assert!(text("error", Since::Start, None).0.contains("old\n--- the page was loaded again ---\n"));
        assert_eq!(l.counts(), Counts { errors: 1, console: 5, network: 0, section: 2, last: 5 });
        assert_eq!((Since::parse(&json!(null)), Since::parse(&json!("reload")), Since::parse(&json!("#7")), Since::parse(&json!(7))), (Ok(Since::Start), Ok(Since::Reload), Ok(Since::Id(7)), Ok(Since::Id(7))));
        assert!(Since::parse(&json!("yesterday")).is_err());
    }

    #[test]
    fn buffers_are_rings_and_the_text_keeps_the_newest() {
        let mut l = Log::default();
        for i in 0..4 {
            let many: Vec<_> = (0..200).map(|n| json!({ "level": "log", "text": format!("line {}", i * 200 + n), "time": NOW })).collect();
            let reqs: Vec<_> = (0..200).map(|n| json!({ "type": "fetch", "method": "GET", "url": format!("/r{}", i * 200 + n), "status": 200, "time": NOW, "body": "x".repeat(MAX_BODY) })).collect();
            l.take(batch(json!({ "doc": "a", "console": many, "network": reqs, "lost": 3 })), "", "s", NOW);
        }
        assert_eq!((l.console.len(), l.network.len()), (MAX_CONSOLE, MAX_NETWORK));
        assert!(l.bodies <= MAX_BODIES && l.bodies == l.network.iter().filter_map(|r| r.detail.body.as_ref()).map(String::len).sum::<usize>());
        assert!(l.network.back().unwrap().detail.body.is_some() && l.network.front().unwrap().text().contains("not kept any more"));
        let (t, n) = l.console_text("log", Since::Start, None, 1000);
        assert!(t.len() < 1200 && n < 40 && t.trim_end().ends_with("line 799"), "{t}");
        assert!(t.starts_with("(312 entries aren't kept") && t.contains("older left out"), "{t}");
        // one entry over the whole room is cut, not lost
        let one = log(vec![json!({ "doc": "a", "console": [{ "level": "log", "text": "é".repeat(3000), "time": NOW }] })]);
        let (t, n) = one.console_text("log", Since::Start, None, 500);
        assert!(n == 1 && t.len() < 600, "{n} {}", t.len());
    }

    #[test]
    fn requests_have_no_credentials_whatever_the_page_sent() {
        let l = log(vec![json!({ "doc": "a", "console": [{ "level": "log", "text": "the secret is s3cr3t, Bearer abcdefgh1234", "time": NOW }], "network": [
            { "type": "fetch", "method": "POST", "url": "http://localhost:5173/api/login?token=abc", "status": 500, "ms": 182.4, "size": 33, "mime": "application/json; charset=utf-8", "time": NOW,
              "requestHeaders": [["Authorization", "Bearer zzz"], ["Cookie", "sid=1"], ["X-Api-Key", "k"], ["accept", "text/html"]],
              "responseHeaders": [["set-cookie", "sid=2"], ["content-type", "application/json"]], "body": "{\"error\":\"db down\",\"token\":\"abc123\"}" },
            { "type": "img", "method": "GET", "url": "/a.png", "status": 0, "error": "Didn't load", "time": NOW },
            { "type": "fetch", "method": "GET", "url": "/typing", "error": "canceled", "ms": 3, "time": NOW },
            { "type": "fetch", "method": "GET", "url": "/cut", "status": 200, "time": NOW, "body": "{\"a\":1,\"password\":\"hunt", "bodyCut": true } ] })]);
        let all = format!("{:?}{}", l, serde_json::to_string(&l.network.iter().collect::<Vec<_>>()).unwrap());
        for s in ["s3cr3t", "abcdefgh1234", "zzz", "sid=", "abc123", "\"k\"", "token=abc", "hunt"] {
            assert!(!all.contains(s), "{s}: {all}");
        }
        let (t, n) = l.network_text(true, Since::Start, None, None, 20_000);
        assert_eq!(n, 2, "a canceled request didn't fail: {t}");
        assert!(t.contains("POST http://localhost:5173/api/login?token=<hidden> → 500 · 182 ms · 33 B · application/json\n") && t.contains("GET /a.png → Didn't load · img"), "{t}");
        assert_eq!(l.network_text(false, Since::Start, None, Some(100), 20_000).1, 1);
        assert_eq!(l.network_text(false, Since::Start, Some(&regex::Regex::new("png$").unwrap()), None, 20_000).1, 1);
        let one = l.network[0].text();
        assert!(one.contains("  Authorization: <hidden>\n") && one.contains("  accept: text/html\n") && one.contains("\"error\":\"db down\""), "{one}");
        assert!(l.network[3].text().ends_with("{\"a\":1\n… cut"), "{}", l.network[3].text());
        assert_eq!(l.counts().errors, 2);
    }

    #[test]
    fn sources_are_short_on_the_own_site() {
        let s = |a| short_source(a, "http://localhost:5173");
        assert_eq!(s("http://localhost:5173/src/a.ts?t=1:4:2"), "src/a.ts:4:2");
        assert_eq!((s("http://localhost:5173/:4:2"), s("http://localhost:5173/?a=1:4:2")), ("/:4:2".into(), "/:4:2".into()));
        assert_eq!(s("http://localhost:51730/src/a.ts:4:2"), "http://localhost:51730/src/a.ts:4:2");
        assert_eq!(s("https://x.y/a.js?v=2"), "https://x.y/a.js");
        assert_eq!(short_source("/a:1", ""), "/a:1");
    }
}
