//! What a reviewed page said, before an agent or the drawer sees it: credentials taken out. The
//! page is untrusted and may also be the user's own signed-in session, and what an agent reads
//! goes to its model's provider.

use regex::Regex;
use std::sync::LazyLock;

pub const HIDDEN: &str = "<hidden>";

/// Names of query parameters, headers, form fields and JSON keys whose value is a credential.
pub fn secret_name(name: &str) -> bool {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    const PARTS: &[&str] = &["password", "passwd", "passphrase", "secret", "token", "apikey", "accesskey", "authkey", "privatekey", "credential", "authorization", "cookie", "signature", "session", "csrf", "xsrf", "jwt"];
    const WHOLE: &[&str] = &["auth", "xauth", "sig", "pwd", "pass", "key", "code", "state", "sid", "otp", "pin", "cvv", "cvc"];
    PARTS.iter().any(|p| n.contains(p)) || WHOLE.contains(&n.as_str())
}

/// A long run of random-looking characters: letters and digits mixed, no words.
fn token_like(v: &str) -> bool {
    v.len() >= 32
        && v.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~+/=%".contains(c))
        && v.chars().any(|c| c.is_ascii_digit())
        && v.chars().any(|c| c.is_ascii_alphabetic())
}

static PARAM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?P<pre>[?&#;])(?P<name>[A-Za-z0-9_.\-\[\]%]{1,64})=(?P<value>[^&#\s\x22'`<>;]+)").expect("query pattern"));
static BEARER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?P<how>bearer|basic)\s+[A-Za-z0-9\-._~+/]{8,}=*").expect("bearer pattern"));
/// `"token": "…"`, `password=…`, `Set-Cookie: …` in text and JSON.
static PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?P<name>[A-Za-z][A-Za-z0-9_\-]{1,63})(?P<sep>\\?["']?\s*[:=]\s*)(?P<value>\\?"(?:[^"\\]|\\[^"])*\\?"|'[^']*'|[^\s"',;&{}\[\]()<>]+)"#).expect("pair pattern"));
static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)\b(?P<name>set-cookie2?|cookie|authorization|proxy-authorization|x-auth(?:-[a-z]+)?)\s*:\s*[^\r\n]+").expect("header pattern"));

/// `"tokens": [` and `credentials = {`: a list or an object of them.
static OPENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?P<name>[A-Za-z][A-Za-z0-9_\-]{1,63})\\?["']?\s*[:=]\s*[\[{]"#).expect("list pattern"));
/// `<meta name="csrf-token" content="…">`, `<input name="authenticity_token" value="…">` (a tag's end may
/// be cut off), and its attributes.
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<(?:meta|input)\b(?:"[^"]*(?:"|$)|'[^']*(?:'|$)|[^'">])*"#).expect("tag pattern"));
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(?P<pre>[\s"'/](?P<name>[a-z][a-z\-]*)\s*=\s*)(?P<value>\\*"[^"]*(?:"|$)|\\*'[^']*(?:'|$)|[^\s"'>\\]+)"#).expect("attribute pattern"));

/// Words that name a secret in an address, but say too little in other text (`state: open`).
fn says_little(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "code" | "state" | "key" | "pass" | "session" | "auth" | "signature" | "pin")
}

/// Nothing but brackets: an empty list or object, whatever it is called.
fn blank(s: &str) -> bool {
    s.chars().all(|c| c.is_whitespace() || "[]{}(),;".contains(c))
}

/// Lists and objects that only sound like credentials: `sessions` (of a class, a user, an agent) and
/// `prompt_tokens_details`. What is in them is still looked at.
fn harmless_list(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "sessions" || n.ends_with("_details")
}

/// Where the list or object that starts before `s` ends (all of `s` when it's cut off).
fn closes(s: &str) -> usize {
    let (mut depth, mut quoted, mut escaped) = (1, false, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '[' | '{' if !quoted => depth += 1,
            ']' | '}' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    s.len()
}

/// Lists and objects of credentials, without what is in them.
fn lists(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while let Some(c) = OPENS.captures_at(s, at) {
        let start = c.get(0).map_or(s.len(), |m| m.end());
        out.push_str(&s[at..start]);
        at = start;
        if secret_name(&c["name"]) && !says_little(&c["name"]) && !harmless_list(&c["name"]) {
            let end = start + closes(&s[start..]);
            out.push_str(if blank(&s[start..end]) { &s[start..end] } else { HIDDEN });
            at = end;
        }
    }
    out.push_str(&s[at..]);
    out
}

/// A `<meta>` or `<input>` tag whose name gives a credential away, without its value.
fn tag(c: &regex::Captures) -> String {
    let bare = |v: &str| v.trim_matches(|c| matches!(c, '\\' | '"' | '\'')).to_string();
    let named = |a: &regex::Captures| matches!(a["name"].to_ascii_lowercase().as_str(), "name" | "id" | "property" | "itemprop" | "http-equiv" | "type") && secret_name(&bare(&a["value"]));
    if !ATTR.captures_iter(&c[0]).any(|a| named(&a)) {
        return c[0].to_string();
    }
    ATTR.replace_all(&c[0], |a: &regex::Captures| {
        if !matches!(a["name"].to_ascii_lowercase().as_str(), "content" | "value") {
            return a[0].to_string();
        }
        let quote: String = a["value"].chars().take_while(|c| matches!(c, '\\' | '"' | '\'')).collect();
        format!("{}{quote}{HIDDEN}{quote}", &a["pre"])
    })
    .into_owned()
}

/// `text` without credentials: known key formats (`memory::scrub`), `Bearer …`, cookie and
/// authorization headers, values of query parameters and of `name: value` pairs that a name gives away.
pub fn text(s: &str) -> String {
    // (its own `token=…` pattern takes the rest of an address with it: rather too much than too little)
    let s = crate::memory::scrub(s);
    let s = HEADER.replace_all(&s, |c: &regex::Captures| {
        // (`cookie: []` in logged data)
        if c[0].split_once(':').is_some_and(|(_, v)| blank(v)) { c[0].to_string() } else { format!("{}: {HIDDEN}", &c["name"]) }
    });
    let s = TAG.replace_all(&s, tag);
    let s = lists(&s);
    let s = BEARER.replace_all(&s, |c: &regex::Captures| format!("{} {HIDDEN}", &c["how"]));
    let s = PARAM.replace_all(&s, |c: &regex::Captures| {
        let hide = secret_name(&c["name"]) || token_like(&c["value"]);
        if hide { format!("{}{}={HIDDEN}", &c["pre"], &c["name"]) } else { c[0].to_string() }
    });
    PAIR.replace_all(&s, |c: &regex::Captures| {
        let (name, value) = (&c["name"], &c["value"]);
        let bare = value.trim_matches(|c| matches!(c, '\\' | '"' | '\''));
        // short words that say nothing (`state: open`, `code: 500`) stay
        let short = says_little(name) && !token_like(bare);
        if !secret_name(name) || short || matches!(bare, "" | "null" | "true" | "false" | "undefined") || value.starts_with('<') {
            return c[0].to_string();
        }
        let quote: String = value.chars().take_while(|c| matches!(c, '\\' | '"' | '\'')).collect();
        format!("{name}{}{quote}{HIDDEN}{quote}", &c["sep"])
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_in_addresses() {
        assert_eq!(text("http://a.b/cb?code=abc&page=2&access_token=xyz&x=1"), "http://a.b/cb?code=<hidden>&page=2&access_token=<hidden>");
        assert_eq!(text("https://a.b/x?q=red+shoes&sort=price"), "https://a.b/x?q=red+shoes&sort=price");
        let long = "a1b2c3d4e5f6a7b8c9d0a1b2c3d4e5f6a7b8";
        assert_eq!(text(&format!("/x?z={long}")), "/x?z=<hidden>");
    }

    #[test]
    fn credentials_by_other_names_in_lists_and_in_tags() {
        for (said, want) in [
            ("X-Auth-Key: abc 123\nnext", "X-Auth-Key: <hidden>\nnext"),
            ("X-Auth: abc", "X-Auth: <hidden>"),
            (r#"{"X-Auth-Key":"abc","x-auth":"def"}"#, r#"{"X-Auth-Key":"<hidden>","x-auth":"<hidden>"}"#),
            (r#"{"accessKey":"abc","accessKeyId":"d"}"#, r#"{"accessKey":"<hidden>","accessKeyId":"<hidden>"}"#),
            (r#"{"tokens":["a]b","c"],"n":[1]}"#, r#"{"tokens":[<hidden>],"n":[1]}"#),
            (r#"{"tokens":[{"id":1,"value":["abc"]}, "d"],"ok":true}"#, r#"{"tokens":[<hidden>],"ok":true}"#),
            (r#"{"credentials":{"user":"ann","value":"abc"}}"#, r#"{"credentials":{<hidden>}}"#),
            (r#"{\"tokens\":[\"abc\"],\"n\":1}"#, r#"{\"tokens\":[<hidden>],\"n\":1}"#),
            (r#"{"a":1,"tokens":["abc","de"#, r#"{"a":1,"tokens":[<hidden>"#),
            (r#"{"tokens":[],"session":{"user":"ann"}}"#, r#"{"tokens":[],"session":{"user":"ann"}}"#),
            // lists that only sound like credentials: read on, so what is one in them still goes
            (r#"{"sessions":[{"id":7,"title":"Checkout","token":"abc"}]}"#, r#"{"sessions":[{"id":7,"title":"Checkout","token":"<hidden>"}]}"#),
            (r#"{"session_details":{"started":"9:00"},"token_details":[{"n":1,"secret":"abc"}]}"#, r#"{"session_details":{"started":"9:00"},"token_details":[{"n":1,"secret":"<hidden>"}]}"#),
            (r#"{"cookies":[],"cookie":[],"credentials":{},"n":1}"#, r#"{"cookies":[],"cookie":[],"credentials":{},"n":1}"#),
            ("{ cookies:[], tokens: [ {}, [] ] }\n  cookie: [],", "{ cookies:[], tokens: [ {}, [] ] }\n  cookie: [],"),
            ("cookie: [], sid=1", "cookie: <hidden>"),
            (r#"{"cookies":["abc"]}"#, r#"{"cookies":[<hidden>]}"#),
            (r#"<meta name="csrf-token" content="abc"><p>"#, r#"<meta name="csrf-token" content="<hidden>"><p>"#),
            (r#"<META content='abc>d' name='csrf-token' />"#, r#"<META content='<hidden>' name='csrf-token' />"#),
            (r#"<meta name=csrf-token content=abc>"#, r#"<meta name=csrf-token content=<hidden>>"#),
            (r#""<meta name=\"csrf-token\" content=\"abc\">""#, r#""<meta name=\"csrf-token\" content=\"<hidden>\">""#),
            (r#"<input type="hidden" name="authenticity_token" value="abc">"#, r#"<input type="hidden" name="authenticity_token" value="<hidden>">"#),
            (r#"<meta name="description" content="Shoes">"#, r#"<meta name="description" content="Shoes">"#),
        ] {
            assert_eq!(text(said), want, "{said}");
        }
        assert!(!text(r#"<meta name="csrf-token" content="abc"#).contains("abc"), "cut off");
        for h in ["X-Auth-Key", "X-Auth", "x-access-key"] {
            assert!(secret_name(h), "{h}");
        }
        assert!(!secret_name("author") && !secret_name("WWW-Authenticate"));
    }

    #[test]
    fn credentials_in_text_and_json() {
        for (said, want) in [
            (r#"{"user":"ann","token":"s3cr3t-value","n":1}"#, r#"{"user":"ann","token":"<hidden>","n":1}"#),
            (r#"{"accessToken":"abc","ok":true}"#, r#"{"accessToken":"<hidden>","ok":true}"#),
            ("Authorization: Bearer abc.def", "Authorization: <hidden>"),
            ("sent Bearer abcdefgh12345 ok", "sent Bearer <hidden> ok"),
            ("Set-Cookie: sid=1; HttpOnly\nnext", "Set-Cookie: <hidden>\nnext"),
            ("password=hunter22 retry", "password=<hidden> retry"),
            ("TypeError: x is undefined, code: 500, state: open", "TypeError: x is undefined, code: 500, state: open"),
            (r#"{"token":null}"#, r#"{"token":null}"#),
        ] {
            assert_eq!(text(said), want, "{said}");
        }
        assert!(!text(r#""{\"refresh_token\":\"abc123\"}""#).contains("abc123"));
        assert!(!text("key ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").contains("ghp_a"));
    }
}
