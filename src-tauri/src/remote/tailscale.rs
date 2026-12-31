//! This computer's address on its Tailscale network (tailnet), for `devcat serve --tailscale`:
//! phones with Tailscale on reach it at that one address at home and away, so a browser paired
//! there stays paired. And the user's other computers there, for Computers → Add a computer: found
//! by Tailscale's own list, asked what they are, and paired after the user compared a number.
use serde::Serialize;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::time::Duration;

/// Tailscale's addresses (100.64.0.0/10).
pub fn is_tailnet_ip(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (64..128).contains(&o[1])
}

/// The host phones should use, from `tailscale status --json`: the MagicDNS name, else the
/// first IPv4 address. An error says why there's none (not running, logged out…).
pub fn parse_status(json: &str) -> Result<String, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("Couldn't read Tailscale's status: {e}"))?;
    let state = v["BackendState"].as_str().unwrap_or_default();
    if state != "Running" {
        let why = if state.is_empty() { "not running".to_string() } else { state.to_lowercase() };
        return Err(format!("Tailscale isn't connected ({why}): run `tailscale up`, or start without --tailscale"));
    }
    let me = &v["Self"];
    if let Some(name) = me["DNSName"].as_str().map(|n| n.trim_end_matches('.')).filter(|n| !n.is_empty()) {
        return Ok(name.to_string());
    }
    me["TailscaleIPs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ip| ip.as_str()?.parse::<Ipv4Addr>().ok())
        .next()
        .map(|ip| ip.to_string())
        .ok_or_else(|| "Tailscale is connected but this computer has no tailnet address yet".into())
}

async fn tailscale_bin() -> Option<PathBuf> {
    if let Some(p) = crate::claude::locate::find_program("tailscale").await {
        return Some(p);
    }
    // The Mac App Store / standalone app keeps its CLI inside the bundle.
    let app = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
    app.is_file().then_some(app)
}

/// Another computer of the same Tailscale user.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Own {
    pub name: String,
    pub os: String,
    pub ip: Ipv4Addr,
    pub online: bool,
}

/// The user's own computers in `tailscale status --json`: the same user as this one. A device
/// someone shared, another user's and a tagged one (a server that belongs to no user) aren't.
pub fn own_computers(json: &str) -> Result<Vec<Own>, String> {
    parse_status(json)?;
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let me = v["Self"]["UserID"].as_i64().ok_or("Tailscale doesn't say who this computer belongs to")?;
    let tagged = |p: &Value| p["Tags"].as_array().is_some_and(|t| !t.is_empty());
    if tagged(&v["Self"]) {
        return Ok(vec![]);
    }
    let mut out: Vec<Own> = v["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter(|p| p["UserID"].as_i64() == Some(me) && !tagged(p) && p["ShareeNode"] != serde_json::json!(true))
        .filter_map(|p| {
            Some(Own {
                // (its name in the tailnet: a HostName may be "localhost")
                name: p["DNSName"].as_str().and_then(|n| n.split('.').next()).filter(|n| !n.is_empty()).or(p["HostName"].as_str()).unwrap_or("computer").to_string(),
                os: p["OS"].as_str().unwrap_or_default().to_lowercase(),
                ip: p["TailscaleIPs"].as_array()?.iter().find_map(|ip| ip.as_str()?.parse().ok())?,
                online: p["Online"] == serde_json::json!(true),
            })
        })
        .collect();
    out.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

async fn status_json() -> Result<String, String> {
    let bin = tailscale_bin().await.ok_or("Tailscale isn't installed (no `tailscale` command found)")?;
    let mut cmd = crate::claude::locate::tool_command(&bin.to_string_lossy()).await;
    cmd.args(["status", "--json"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
        .await
        .map_err(|_| "Tailscale didn't answer in time".to_string())?
        .map_err(|e| format!("Couldn't run tailscale: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// This computer's tailnet host name (or address).
pub async fn tailnet_host() -> Result<String, String> {
    parse_status(&status_json().await?)
}

pub async fn own() -> Result<Vec<Own>, String> {
    own_computers(&status_json().await?)
}

/// Whether `addr` ("ip:port") is one of the user's own computers. Tailscale's network proves the
/// address; its list says whose it is (read again after a few seconds: anyone there may ask).
pub async fn is_own(addr: &str) -> bool {
    static LAST: tokio::sync::Mutex<Option<(std::time::Instant, Vec<Ipv4Addr>)>> = tokio::sync::Mutex::const_new(None);
    let Some(ip) = addr.parse::<std::net::SocketAddr>().ok().and_then(|a| match a.ip().to_canonical() {
        IpAddr::V4(v4) => Some(v4),
        IpAddr::V6(_) => None,
    }) else {
        return false;
    };
    if !is_tailnet_ip(ip) || !on_tailnet() {
        return false;
    }
    let mut last = LAST.lock().await;
    if last.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(10)) {
        *last = Some((std::time::Instant::now(), own().await.unwrap_or_default().into_iter().map(|o| o.ip).collect()));
    }
    last.as_ref().is_some_and(|(_, ips)| ips.contains(&ip))
}

/// This computer has a tailnet address itself. Without one, 100.64.0.0/10 is some provider's
/// network, and an address from there proves nothing.
fn on_tailnet() -> bool {
    if_addrs::get_if_addrs().unwrap_or_default().iter().any(|i| matches!(i.ip(), IpAddr::V4(v4) if is_tailnet_ip(v4)))
}

/// What the DevCat on another computer says it is ([`devcat_remote_proto::WHO_PATH`]).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Who {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub version: String,
    /// It takes requests to pair without a code.
    #[serde(default)]
    pub asks: bool,
}

/// `Ok(None)`: a DevCat from before this, which can't be asked.
pub async fn who(ip: Ipv4Addr) -> Result<Option<Who>, String> {
    let url = format!("http://{ip}:{}{}", devcat_remote_proto::DEFAULT_PORT, devcat_remote_proto::WHO_PATH);
    // straight to it: never through a proxy, and nowhere else
    let c = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(3)).timeout(Duration::from_secs(6)).build().map_err(|e| e.to_string())?;
    let r = c.get(url).send().await.map_err(|_| "No DevCat answers there".to_string())?;
    if !r.status().is_success() || r.content_length().is_some_and(|n| n > 4096) {
        return Ok(None);
    }
    let Ok(mut w) = r.json::<Who>().await else { return Ok(None) };
    if w.id.len() > 128 || !w.id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    w.name = w.name.chars().filter(|c| !c.is_control()).take(60).collect();
    Ok(Some(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailnet_ips() {
        assert!(is_tailnet_ip("100.64.181.64".parse().unwrap()));
        assert!(is_tailnet_ip("100.127.0.1".parse().unwrap()));
        assert!(!is_tailnet_ip("100.128.0.1".parse().unwrap()));
        assert!(!is_tailnet_ip("192.168.0.130".parse().unwrap()));
    }

    #[test]
    fn status() {
        let running = r#"{"BackendState":"Running","Self":{"DNSName":"mini.tail123.ts.net.","TailscaleIPs":["100.64.1.2","fd7a::1"]}}"#;
        assert_eq!(parse_status(running).unwrap(), "mini.tail123.ts.net");
        let no_dns = r#"{"BackendState":"Running","Self":{"DNSName":"","TailscaleIPs":["fd7a::1","100.64.1.2"]}}"#;
        assert_eq!(parse_status(no_dns).unwrap(), "100.64.1.2");
        let stopped = r#"{"BackendState":"Stopped","Self":{"DNSName":"mini.tail123.ts.net."}}"#;
        assert!(parse_status(stopped).unwrap_err().contains("stopped"));
        assert!(parse_status("").is_err());
    }

    #[test]
    fn only_the_users_own_computers() {
        let json = r#"{"BackendState":"Running","Self":{"UserID":7,"DNSName":"laptop.t.ts.net.","TailscaleIPs":["100.64.0.1"]},"Peer":{
            "a":{"UserID":7,"HostName":"localhost","DNSName":"mini.t.ts.net.","OS":"macOS","TailscaleIPs":["fd7a::2","100.64.0.2"],"Online":true},
            "b":{"UserID":8,"DNSName":"friend.t.ts.net.","OS":"macOS","TailscaleIPs":["100.64.0.3"],"Online":true},
            "c":{"UserID":7,"DNSName":"old.t.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.4"],"Online":false},
            "d":{"UserID":7,"DNSName":"ci.t.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.5"],"Online":true,"Tags":["tag:ci"]},
            "e":{"UserID":7,"DNSName":"lent.t.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.6"],"Online":true,"ShareeNode":true}}}"#;
        let own = own_computers(json).unwrap();
        assert_eq!(own.iter().map(|o| (o.name.as_str(), o.online)).collect::<Vec<_>>(), [("mini", true), ("old", false)]);
        assert_eq!(own[0].ip.to_string(), "100.64.0.2");
        // a tagged computer belongs to nobody
        assert!(own_computers(&json.replace(r#""Self":{"UserID":7,"#, r#""Self":{"UserID":7,"Tags":["tag:x"],"#)).unwrap().is_empty());
        assert!(own_computers(r#"{"BackendState":"Stopped"}"#).is_err());
    }

    #[tokio::test]
    async fn other_addresses_are_never_own() {
        for a in ["", "192.168.0.10:5000", "127.0.0.1:47100", "[::1]:1", "100.64.0.2"] {
            assert!(!is_own(a).await, "{a}");
        }
    }
}
