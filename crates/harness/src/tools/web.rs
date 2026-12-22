//! `web_fetch`: read a web page (or any http(s) URL) as plain text.
use super::{Tool, ToolCtx, ToolOutput, str_arg};
use crate::agent::Model;
use crate::approval::Kind;
use crate::message::ToolSpec;
use crate::rules::Verdict;
use async_trait::async_trait;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Bytes read from a response at most.
const MAX_BODY: usize = 5 * 1024 * 1024;

pub struct WebFetch;

#[async_trait]
impl Tool for WebFetch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "web_fetch".into(),
            description: "Fetch an http(s) URL and return it as text: web pages are converted to plain text (links kept as `text (url)`), JSON and text come back as they are. Use it for documentation, issues, changelogs and API references the user points to or that you need. Don't put secrets or project contents in the URL.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "url": { "type": "string", "description": "http:// or https:// URL" } },
                "required": ["url"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Fetch
    }
    fn summary(&self, input: &Value) -> String {
        input.get("url").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    fn concurrent(&self, _: &Value, _: &ToolCtx) -> bool {
        true
    }
    fn timeout(&self, _: &Value) -> Duration {
        Duration::from_secs(45)
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let url = match str_arg(&input, "url") {
            Ok(u) => u.trim(),
            Err(e) => return e,
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return ToolOutput::err("Only http:// and https:// URLs can be fetched.");
        }
        // a page can send us on to a site a rule refuses or asks about, or out of the sites the rule
        // that let this call run names: the model gets that address, and a call of its own is judged
        // like any other
        let rules = ctx.clone();
        let check = move |url: &str| rules.rules.check("web_fetch", &json!({ "url": url }), &rules);
        let by_rule = matches!(check(url), Verdict::Allow(_));
        let elsewhere = Arc::new(Mutex::new(None));
        let stopped = elsewhere.clone();
        let redirects = reqwest::redirect::Policy::custom(move |a| {
            match check(a.url().as_str()) {
                Verdict::Deny(_) => return a.error("it redirects to a site the user's permission rules refuse"),
                Verdict::Allow(_) => {}
                Verdict::None if !by_rule => {}
                Verdict::Ask(_) | Verdict::None => {
                    *stopped.lock().unwrap_or_else(|e| e.into_inner()) = Some(a.url().to_string());
                    return a.stop();
                }
            }
            if a.previous().len() >= 10 { a.error("too many redirects") } else { a.follow() }
        });
        let http = match reqwest::Client::builder()
            .redirect(redirects)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(40))
            .user_agent(concat!("DevCat-Agent/", env!("CARGO_PKG_VERSION")))
            .build()
        {
            Ok(c) => c,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let resp = match http.get(url).header("accept", "text/html,application/xhtml+xml,text/plain,application/json;q=0.9,*/*;q=0.5").send().await {
            Ok(r) => r,
            Err(e) => return ToolOutput::err(format!("Couldn't fetch {url}: {e}")),
        };
        if let Some(to) = elsewhere.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return ToolOutput::ok(format!("{url} redirects to another site, which wasn't fetched: the user's permission rules don't allow it by themselves. If you need the page, fetch this address:\n{to}"));
        }
        let status = resp.status();
        let final_url = resp.url().to_string();
        let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
        let body = match read_capped(resp).await {
            Ok(b) => b,
            Err(e) => return ToolOutput::err(format!("Couldn't read {url}: {e}")),
        };
        let textual = ctype.is_empty() || ctype.starts_with("text/") || ctype.contains("json") || ctype.contains("xml") || ctype.contains("javascript");
        if !textual {
            return ToolOutput::err(format!("{final_url} is {ctype} ({} bytes), not text. To use it, download it with `shell` and read it with a script.", body.len()));
        }
        let raw = String::from_utf8_lossy(&body);
        let text = if ctype.contains("html") || (ctype.is_empty() && raw.trim_start().starts_with('<')) { html_to_text(&raw) } else { raw.into_owned() };
        let head = if final_url != url { format!("{final_url} (redirected from {url})") } else { final_url };
        let out = format!("{head}\nHTTP {status}\n\n{}", text.trim());
        if status.is_success() { ToolOutput::ok(out) } else { ToolOutput::err(out) }
    }
}

pub const WEB_SEARCH: &str = "web_search";

/// `web_search`: the model provider's own web search ([`Model::web_search`]). Not in a
/// [`super::Registry`]: the agent offers it next to `web_fetch` while its model's provider has one.
pub struct WebSearch(pub Arc<dyn Model>);

#[async_trait]
impl Tool for WebSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: WEB_SEARCH.into(),
            description: "Search the web. Returns a short answer from the pages found, and the pages (read one with `web_fetch`). Use it for what may have changed since your training (versions, releases, errors other people had) when you don't know the page. Don't put secrets or project contents in the query.".into(),
            input_schema: json!({
                "type": "object",
                "properties": { "query": { "type": "string", "description": "What to find, in a few words or a question" } },
                "required": ["query"]
            }),
        }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        Kind::Fetch
    }
    fn concurrent(&self, _: &Value, _: &ToolCtx) -> bool {
        true
    }
    fn summary(&self, input: &Value) -> String {
        input.get("query").and_then(Value::as_str).unwrap_or("?").to_string()
    }
    fn timeout(&self, _: &Value) -> Duration {
        Duration::from_secs(180)
    }
    async fn run(&self, input: Value, _: &ToolCtx) -> ToolOutput {
        let query = match str_arg(&input, "query") {
            Ok(q) if !q.trim().is_empty() => q.trim(),
            Ok(_) => return ToolOutput::err("The query is empty."),
            Err(e) => return e,
        };
        match self.0.web_search(query).await {
            Ok((text, usage)) => ToolOutput { usage, ..ToolOutput::ok(text) },
            Err(e) => ToolOutput::err(format!("Couldn't search the web: {e}")),
        }
    }
}

async fn read_capped(mut resp: reqwest::Response) -> reqwest::Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        out.extend_from_slice(&chunk);
        if out.len() >= MAX_BODY {
            out.truncate(MAX_BODY);
            break;
        }
    }
    Ok(out)
}

static DROP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<(script|style|noscript|svg|template|iframe|head)\b.*?</(script|style|noscript|svg|template|iframe|head)\s*>|<!--.*?-->").unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<title[^>]*>(.*?)</title>").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?is)<a\b[^>]*?href\s*=\s*["']([^"'#][^"']*)["'][^>]*>(.*?)</a>"#).unwrap());
static BLOCK_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</(p|div|section|article|header|footer|main|nav|aside|tr|table|ul|ol|pre|blockquote|h[1-6])>|<br\s*/?>|<hr\s*/?>").unwrap());
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<h([1-6])\b[^>]*>").unwrap());
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<li\b[^>]*>").unwrap());
static CELL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</t[dh]>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<[^>]*>").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\u{a0}]+").unwrap());
static BLANKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n(\s*\n)+").unwrap());

/// A web page as readable text: no scripts or styles, headings as `#`, list items as `-`,
/// links as `text (url)`.
pub(crate) fn html_to_text(html: &str) -> String {
    let title = TITLE.captures(html).map(|c| decode(TAG.replace_all(&c[1], "").trim()));
    let s = DROP.replace_all(html, "");
    let s = LINK.replace_all(&s, |c: &regex::Captures| {
        let text = TAG.replace_all(&c[2], "");
        let text = text.trim();
        if text.is_empty() { String::new() } else { format!("{text} ({})", &c[1]) }
    });
    let s = HEADING.replace_all(&s, |c: &regex::Captures| format!("\n\n{} ", "#".repeat(c[1].parse().unwrap_or(1))));
    let s = ITEM.replace_all(&s, "\n- ");
    let s = CELL.replace_all(&s, " | ");
    let s = BLOCK_END.replace_all(&s, "\n");
    let s = TAG.replace_all(&s, "");
    let s = decode(&s);
    let s = SPACES.replace_all(&s, " ");
    let s: String = s.lines().map(str::trim).collect::<Vec<_>>().join("\n");
    let s = BLANKS.replace_all(&s, "\n\n");
    match title {
        Some(t) if !t.is_empty() => format!("Title: {t}\n\n{}", s.trim()),
        _ => s.trim().to_string(),
    }
}

/// The HTML entities that matter for reading.
fn decode(s: &str) -> String {
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").unwrap());
    ENTITY
        .replace_all(s, |c: &regex::Captures| {
            let e = &c[1];
            let ch = if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok().and_then(char::from_u32)
            } else if let Some(d) = e.strip_prefix('#') {
                d.parse().ok().and_then(char::from_u32)
            } else {
                match e {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    "mdash" => Some('—'),
                    "ndash" => Some('–'),
                    "hellip" => Some('…'),
                    "copy" => Some('©'),
                    _ => None,
                }
            };
            ch.map(String::from).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Effect, Listed, Rules, Source};

    #[tokio::test]
    async fn a_redirect_doesnt_leave_the_sites_a_rule_allows() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // (one server, two host names: 127.0.0.1 sends on to localhost)
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = server.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut c, _)) = server.accept().await {
                let mut b = [0; 2048];
                let n = c.read(&mut b).await.unwrap_or(0);
                let asked = String::from_utf8_lossy(&b[..n]).into_owned();
                let to = |to: &str| format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                let answer = if asked.starts_with("GET /away") {
                    to(&format!("http://localhost:{port}/page"))
                } else if asked.starts_with("GET /here") {
                    to("/page")
                } else {
                    "HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 8\r\nconnection: close\r\n\r\nthe page".to_string()
                };
                let _ = c.write_all(answer.as_bytes()).await;
            }
        });
        let get = async |rules: &[(Effect, &str)], path: &str| {
            let ctx = ToolCtx::at("/p");
            let l: Vec<Listed> = rules.iter().map(|(effect, r)| Listed { rule: r.to_string(), effect: *effect, source: Source::User }).collect();
            ctx.rules.set(Rules::new(&l, &ctx.cwd, None));
            WebFetch.run(json!({ "url": format!("http://127.0.0.1:{port}{path}") }), &ctx).await
        };
        let here = (Effect::Allow, "WebFetch(domain:127.0.0.1)");
        let away = format!("http://localhost:{port}/page");
        let out = get(&[here], "/away").await;
        assert!(!out.is_error && out.content.contains(&away) && !out.content.contains("the page\n") && !out.content.ends_with("the page"), "{}", out.content);
        // on the same site, to another one a rule allows too, and without a rule (the user said yes)
        for (rules, path) in [(vec![here], "/here"), (vec![here, (Effect::Allow, "WebFetch(domain:localhost)")], "/away"), (vec![], "/away")] {
            let out = get(&rules, path).await;
            assert!(!out.is_error && out.content.ends_with("the page"), "{rules:?} {}", out.content);
        }
        // a site that's asked about isn't reached through another either
        assert!(get(&[(Effect::Ask, "WebFetch(domain:localhost)")], "/away").await.content.ends_with(&away));
        assert!(get(&[(Effect::Deny, "WebFetch(domain:localhost)")], "/away").await.is_error);
    }

    #[test]
    fn html_becomes_readable_text() {
        let html = r#"<html><head><title>Docs &amp; more</title><style>p{}</style></head><body>
            <script>alert(1)</script><h1>Install</h1><p>Run <code>npm&nbsp;i</code>.</p>
            <ul><li>One</li><li>Two <a href="https://x.dev/a">link</a></li></ul><!-- hidden -->
            <table><tr><td>a</td><td>b</td></tr></table></body></html>"#;
        let t = html_to_text(html);
        assert!(t.starts_with("Title: Docs & more"), "{t}");
        assert!(t.contains("# Install") && t.contains("Run npm i."), "{t}");
        assert!(t.contains("- One") && t.contains("- Two link (https://x.dev/a)"), "{t}");
        assert!(t.contains("a | b"), "{t}");
        assert!(!t.contains("alert") && !t.contains("hidden") && !t.contains("p{}"), "{t}");
    }
}
