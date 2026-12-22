//! What a reviewed page said, before an agent or the drawer sees it: credentials taken out. The
//! page is untrusted and may also be the user's own signed-in session, and what an agent reads
//! goes to its model's provider.

use regex::Regex;
use std::sync::LazyLock;

pub const HIDDEN: &str = "<hidden>";

/// Names of query parameters, headers, form fields and JSON keys whose value is a credential.
pub fn secret_name(name: &str) -> bool {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    const PARTS: &[&str] = &["password", "passwd", "passphrase", "secret", "token", "apikey", "privatekey", "credential", "authorization", "cookie", "signature", "session", "csrf", "xsrf", "jwt"];
    const WHOLE: &[&str] = &["auth", "sig", "pwd", "pass", "key", "code", "state", "sid", "otp", "pin", "cvv", "cvc"];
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
static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)\b(?P<name>set-cookie2?|cookie|authorization|proxy-authorization)\s*:\s*[^\r\n]+").expect("header pattern"));

/// `text` without credentials: known key formats (`memory::scrub`), `Bearer …`, cookie and
/// authorization headers, values of query parameters and of `name: value` pairs that a name gives away.
pub fn text(s: &str) -> String {
    // (its own `token=…` pattern takes the rest of an address with it: rather too much than too little)
    let s = crate::memory::scrub(s);
    let s = HEADER.replace_all(&s, |c: &regex::Captures| format!("{}: {HIDDEN}", &c["name"]));
    let s = BEARER.replace_all(&s, |c: &regex::Captures| format!("{} {HIDDEN}", &c["how"]));
    let s = PARAM.replace_all(&s, |c: &regex::Captures| {
        let hide = secret_name(&c["name"]) || token_like(&c["value"]);
        if hide { format!("{}{}={HIDDEN}", &c["pre"], &c["name"]) } else { c[0].to_string() }
    });
    PAIR.replace_all(&s, |c: &regex::Captures| {
        let (name, value) = (&c["name"], &c["value"]);
        let bare = value.trim_matches(|c| matches!(c, '\\' | '"' | '\''));
        // short words that say nothing (`state: open`, `code: 500`) stay
        let short = matches!(name.to_ascii_lowercase().as_str(), "code" | "state" | "key" | "pass" | "session" | "auth" | "signature" | "pin") && !token_like(bare);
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
