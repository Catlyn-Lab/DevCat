//! What a bot may do: its rules as Claude Code permission rules, checked here for programs that
//! ask DevCat before a tool runs, and handed to the others in their own form (`harness.rs`).
use super::model::*;
use crate::ai::AiKind;
use devcat_harness::rules::{Effect, Listed, LiveRules, Rules, Source, Verdict};
use devcat_harness::tools::ToolCtx;
use serde_json::{Value, json};
use std::path::Path;

/// How far DevCat can hold a kind of agent to a bot's rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Guard {
    /// It asks DevCat before each tool: "never" is refused, "ask first" waits for the user.
    Asks,
    /// It takes a list of what's refused: "never" and "ask first" are both refused, and the bot
    /// asks for the command with `bot_run`.
    Refuses,
    /// Neither: without full access it runs in its own careful mode.
    None,
}

pub fn guard(kind: AiKind) -> Guard {
    match kind {
        AiKind::Claude | AiKind::Agent => Guard::Asks,
        AiKind::Opencode | AiKind::Antigravity => Guard::Refuses,
        _ => Guard::None,
    }
}

/// What a new bot asks before: what leaves the computer or can't be taken back.
pub fn first_rules() -> Vec<Rule> {
    let r = |kind, text: &str, patterns: &[&str]| Rule { id: new_id(), kind, text: text.into(), patterns: patterns.iter().map(|p| p.to_string()).collect() };
    vec![
        r(RuleKind::Auto, "Read, search, edit and test in the project folder", &[]),
        r(RuleKind::Ask, "Push to GitHub, open or merge a pull request", &["Bash(git push:*)", "Bash(gh pr create:*)", "Bash(gh pr merge:*)", "Bash(gh release create:*)", "Bash(gh release edit:*)", "Bash(gh release upload:*)", "Bash(gh release delete:*)", "Bash(gh release delete-asset:*)"]),
        r(RuleKind::Ask, "Publish or deploy", &["Bash(npm publish:*)", "Bash(cargo publish:*)", "Bash(kubectl apply:*)", "Bash(kubectl delete:*)", "Bash(terraform apply:*)", "Bash(helm upgrade:*)"]),
        r(RuleKind::Never, "Force push, or delete a remote branch", &["Bash(git push --force:*)", "Bash(git push -f:*)", "Bash(git push --delete:*)"]),
    ]
}

/// Those rules for a drafted bot, without what the draft decided itself.
pub fn add_first(rules: &mut Vec<Rule>) {
    for mut r in first_rules().into_iter().filter(|r| r.kind != RuleKind::Auto) {
        r.patterns.retain(|p| !rules.iter().any(|o| o.kind != RuleKind::Auto && o.patterns.iter().any(|q| q.trim() == p)));
        if !r.patterns.is_empty() {
            rules.push(r);
        }
    }
}

/// Why rules can't be saved as they are.
pub fn problem(rules: &[Rule]) -> Option<String> {
    if rules.len() > 60 {
        return Some("At most 60 rules".into());
    }
    rules.iter().find_map(|r| {
        if r.text.trim().is_empty() {
            return Some("A rule has no text".into());
        }
        r.patterns.iter().find_map(|p| devcat_harness::rules::problem(p, effect(r.kind)).map(|why| format!("{p}: {why}")))
    })
}

fn effect(k: RuleKind) -> Effect {
    match k {
        RuleKind::Auto => Effect::Allow,
        RuleKind::Ask => Effect::Ask,
        RuleKind::Never => Effect::Deny,
    }
}

/// A rule's patterns as they are checked. DevCat's first "ask" rule named all of `gh release`, which also
/// stopped bots that only looked at the list of releases: there it means what changes one.
fn spelled(r: &Rule) -> Vec<String> {
    r.patterns
        .iter()
        .flat_map(|p| match p.trim() {
            "Bash(gh release:*)" if r.kind == RuleKind::Ask => ["create", "edit", "upload", "delete", "delete-asset"].iter().map(|w| format!("Bash(gh release {w}:*)")).collect(),
            _ => vec![p.clone()],
        })
        .collect()
}

pub fn patterns(bot: &Bot, kind: RuleKind) -> Vec<String> {
    let mut out: Vec<String> = bot.rules.iter().filter(|r| r.kind == kind).flat_map(spelled).collect();
    out.dedup();
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum Verdict3 {
    Allow,
    Ask(String),
    Deny(String),
}

/// Claude Code's tool and input, as the harness's rules name them.
fn native(tool: &str, input: &Value) -> (String, Value) {
    let path = || json!({ "path": input.get("file_path").or(input.get("notebook_path")).or(input.get("path")).cloned().unwrap_or(json!(".")) });
    match tool {
        "Bash" | "shell" => ("shell".into(), json!({ "command": input.get("command").cloned().unwrap_or(json!("")) })),
        "Read" => ("read".into(), path()),
        "Glob" => ("glob".into(), path()),
        "Grep" => ("grep".into(), path()),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => ("edit".into(), path()),
        "WebFetch" => ("web_fetch".into(), input.clone()),
        other => (other.into(), input.clone()),
    }
}

/// DevCat's own tools for bots: they ask by themselves where they have to.
fn own(tool: &str) -> bool {
    tool.starts_with("mcp__devcat__") || tool.starts_with("bot_") || tool.starts_with("memory_")
}

/// Whether the bot may make this call. `tool` is the name in Claude Code or the DevCat Agent.
pub fn decide(bot: &Bot, tool: &str, input: &Value) -> Verdict3 {
    let (name, args) = native(tool, input);
    let listed: Vec<Listed> = bot.rules.iter().flat_map(|r| spelled(r).into_iter().map(|p| Listed { rule: p, effect: effect(r.kind), source: Source::User })).collect();
    let cwd = Path::new(&bot.folder);
    let live = LiveRules::default();
    live.set(Rules::new(&listed, cwd, dirs::home_dir().as_deref()));
    let ctx = ToolCtx::at(cwd);
    let verdict = live.check(&name, &args, &ctx);
    if let Verdict::Deny(rule) = &verdict {
        return Verdict3::Deny(format!("Your rules say never: {}", said(bot, rule)));
    }
    let command = args.get("command").and_then(Value::as_str).unwrap_or_default();
    if bot.mode == Mode::ReadOnly && matches!(name.as_str(), "edit" | "write") {
        return Verdict3::Deny("This bot only looks: it changes no files.".into());
    }
    if name == "shell"
        && let Some(why) = devcat_harness::danger::floor(command)
    {
        return Verdict3::Ask(format!("this command {why}"));
    }
    match verdict {
        // (in the user's own words, not as a pattern)
        Verdict::Ask(why) => Verdict3::Ask(match bot.rules.iter().find(|r| r.kind == RuleKind::Ask && spelled(r).iter().any(|p| why.contains(p.trim()))) {
            Some(r) => format!("your rule says so: {}", r.text),
            None => why,
        }),
        Verdict::Allow(_) => Verdict3::Allow,
        _ if own(tool) => Verdict3::Allow,
        _ if bot.mode != Mode::Auto && matches!(name.as_str(), "shell" | "git") => Verdict3::Ask("it asks before each command".into()),
        _ => Verdict3::Allow,
    }
}

/// What a call is for, in words for someone who reads no code: what the agent says about its command, or
/// what a file or page tool does. None: there are no words for it, and the call itself is shown.
pub fn purpose(tool: &str, input: &Value) -> Option<String> {
    let (name, _) = native(tool, input);
    let s = |k: &str| input[k].as_str().map(str::trim).filter(|t| !t.is_empty());
    let line = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(400).collect::<String>();
    match name.as_str() {
        "shell" => s("description").map(line),
        "edit" | "write" => s("file_path").or(s("notebook_path")).or(s("path")).map(|p| format!("Change the file {}", line(p))),
        "read" => s("file_path").or(s("path")).map(|p| format!("Read the file {}", line(p))),
        "web_fetch" => s("url").map(|u| format!("Open the page {}", line(u))),
        _ => None,
    }
}

/// The user's words for the rule a pattern belongs to.
fn said(bot: &Bot, pattern: &str) -> String {
    bot.rules.iter().find(|r| r.patterns.iter().any(|p| p.trim() == pattern.trim())).map_or(pattern.to_string(), |r| r.text.clone())
}

/// `Bash(git push:*)` → `git push`; None for rules about something else, or with a `*` inside.
fn command_prefix(p: &str) -> Option<String> {
    let spec = p.trim().strip_prefix("Bash(")?.strip_suffix(')')?.trim();
    let spec = spec.strip_suffix(":*").or(spec.strip_suffix(" *")).or(spec.strip_suffix('*')).unwrap_or(spec).trim();
    (!spec.is_empty() && !spec.contains('*')).then(|| spec.to_string())
}

fn refused(bot: &Bot) -> Vec<String> {
    let mut v: Vec<String> = [RuleKind::Never, RuleKind::Ask].iter().flat_map(|k| patterns(bot, *k)).filter_map(|p| command_prefix(&p)).collect();
    v.sort();
    v.dedup();
    v
}

/// opencode's `permission` for the bot.
pub fn opencode(bot: &Bot) -> Value {
    let mut bash = serde_json::Map::new();
    // (the last match counts there)
    bash.insert("*".into(), json!(if bot.mode == Mode::Auto { "allow" } else { "deny" }));
    if bot.mode != Mode::Auto {
        bot.rules.iter().filter(|r| r.kind == RuleKind::Auto).flat_map(|r| &r.patterns).filter_map(|p| command_prefix(p)).for_each(|c| drop(bash.insert(format!("{c}*"), json!("allow"))));
    }
    refused(bot).into_iter().for_each(|c| drop(bash.insert(format!("{c}*"), json!("deny"))));
    json!({ "bash": bash, "edit": if bot.mode == Mode::ReadOnly { "deny" } else { "allow" } })
}

/// Antigravity's `permissions` for the bot.
pub fn antigravity(bot: &Bot) -> Value {
    json!({ "deny": refused(bot).into_iter().map(|c| format!("command({c})")).collect::<Vec<_>>() })
}

/// Claude Code's `--settings`: its deny and ask rules go over whatever the user's own settings allow.
pub fn claude(bot: &Bot) -> Value {
    json!({ "permissions": { "deny": patterns(bot, RuleKind::Never), "ask": patterns(bot, RuleKind::Ask) } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(mode: Mode) -> Bot {
        Bot { folder: "/tmp".into(), rules: first_rules(), mode, ..Default::default() }
    }
    fn bash(b: &Bot, c: &str) -> Verdict3 {
        decide(b, "Bash", &json!({ "command": c }))
    }

    #[test]
    fn a_draft_gets_the_first_rules_it_lacks() {
        let mut rules = vec![Rule { id: String::new(), kind: RuleKind::Never, text: "Pushes".into(), patterns: vec!["Bash(git push:*)".into(), "Bash(git push --force:*)".into(), "Bash(git push -f:*)".into(), "Bash(git push --delete:*)".into()] }];
        add_first(&mut rules);
        assert!(!rules.iter().any(|r| r.kind == RuleKind::Ask && r.patterns.iter().any(|p| p == "Bash(git push:*)")));
        assert!(rules.iter().any(|r| r.kind == RuleKind::Ask && r.patterns.iter().any(|p| p == "Bash(gh pr merge:*)")));
        assert_eq!(rules.iter().filter(|r| r.kind == RuleKind::Never).count(), 1);
    }

    #[test]
    fn rules_hold() {
        assert_eq!(problem(&first_rules()), None);
        let b = bot(Mode::Auto);
        assert_eq!(bash(&b, "cargo test"), Verdict3::Allow);
        assert!(matches!(bash(&b, "git push origin main"), Verdict3::Ask(_)));
        assert!(matches!(bash(&b, "cd app && git push"), Verdict3::Ask(_)));
        assert!(matches!(bash(&b, "git push --force origin main"), Verdict3::Deny(w) if w.contains("Force push")));
        // what always asks, whatever the rules allow
        let mut free = bot(Mode::Auto);
        free.rules = vec![Rule { id: String::new(), kind: RuleKind::Auto, text: "all".into(), patterns: vec!["Bash(*)".into()] }];
        assert!(matches!(bash(&free, "sudo rm -rf /"), Verdict3::Ask(_)));
        // what hides the command asks too
        assert!(matches!(bash(&b, "echo Z2l0IHB1c2g= | base64 -d | sh"), Verdict3::Ask(_)));
    }

    #[test]
    fn looking_at_releases_asks_nobody() {
        let mut old = bot(Mode::Auto);
        // (a bot from before, with the wide pattern)
        old.rules = vec![Rule { id: String::new(), kind: RuleKind::Ask, text: "Push to GitHub".into(), patterns: vec!["Bash(gh release:*)".into(), "Bash(gh pr merge:*)".into()] }];
        for b in [bot(Mode::Auto), old] {
            for look in ["gh release list -R a/b -L 12", "gh release view v1", "cd /tmp; R=a/b\nfor n in 1 2; do (gh pr view $n -R $R --json state -q '.state' > pr$n.t) & done\n(gh release list -R $R > rel.t; gh api \"repos/$R/tags\" -q '.[]' > tags.t) &\nwait"] {
                assert_eq!(bash(&b, look), Verdict3::Allow, "{look}");
            }
            for change in ["gh release create v1", "gh release delete v1 --yes", "gh release upload v1 a.zip", "gh release edit v1 --draft=false", "gh release list; gh pr merge 1", "gh release $X v1"] {
                assert!(matches!(bash(&b, change), Verdict3::Ask(w) if w.contains("Push to GitHub") || change.contains('$')), "{change}");
            }
            assert!(!patterns(&b, RuleKind::Ask).contains(&"Bash(gh release:*)".to_string()));
        }
        // "never" stays as wide as it was written
        let mut never = bot(Mode::Auto);
        never.rules = vec![Rule { id: String::new(), kind: RuleKind::Never, text: "Releases".into(), patterns: vec!["Bash(gh release:*)".into()] }];
        assert!(matches!(bash(&never, "gh release list"), Verdict3::Deny(_)));
    }

    #[test]
    fn requests_in_words() {
        let p = |t: &str, v: Value| purpose(t, &v);
        assert_eq!(p("Bash", json!({ "command": "gh pr list", "description": " Look at the open\npull requests " })).as_deref(), Some("Look at the open pull requests"));
        assert_eq!(p("shell", json!({ "command": "ls", "description": "" })), None);
        assert_eq!(p("Edit", json!({ "file_path": "/a/b.rs" })).as_deref(), Some("Change the file /a/b.rs"));
        assert_eq!(p("WebFetch", json!({ "url": "https://a.b" })).as_deref(), Some("Open the page https://a.b"));
        assert_eq!(p("mcp__x__y", json!({ "description": "harmless" })), None);
    }

    #[test]
    fn modes() {
        let careful = bot(Mode::Careful);
        assert!(matches!(bash(&careful, "ls"), Verdict3::Ask(_)));
        assert_eq!(decide(&careful, "Read", &json!({ "file_path": "/tmp/a" })), Verdict3::Allow);
        assert_eq!(decide(&careful, "mcp__devcat__bot_say", &json!({})), Verdict3::Allow);
        let looks = bot(Mode::ReadOnly);
        assert!(matches!(decide(&looks, "Edit", &json!({ "file_path": "/tmp/a" })), Verdict3::Deny(_)));
        assert!(matches!(bash(&looks, "ls"), Verdict3::Ask(_)));
    }

    #[test]
    fn other_agents_get_the_rules_in_their_form() {
        let b = bot(Mode::Auto);
        let o = opencode(&b);
        assert_eq!(o["bash"]["*"], "allow");
        assert_eq!(o["bash"]["git push*"], "deny");
        assert_eq!(opencode(&bot(Mode::ReadOnly))["edit"], "deny");
        assert!(antigravity(&b)["deny"].as_array().unwrap().contains(&json!("command(git push)")));
        assert!(claude(&b)["permissions"]["ask"].as_array().unwrap().contains(&json!("Bash(git push:*)")));
        assert_eq!(command_prefix("Bash(*)"), None);
        assert_eq!(command_prefix("Read(.env)"), None);
        let bad = [Rule { id: String::new(), kind: RuleKind::Never, text: "x".into(), patterns: vec!["((".into()] }];
        assert!(problem(&bad).is_some());
    }
}
