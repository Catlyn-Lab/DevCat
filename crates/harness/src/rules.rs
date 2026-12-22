//! Permission rules: which calls run without asking, always ask or never run, in the format and the
//! files of Claude Code (`permissions` in `~/.claude/settings.json`, `.claude/settings.json` and
//! `.claude/settings.local.json`), so a project set up for it works the same here.
//!
//! A rule is a tool (`Bash`, `mcp__github`) or a tool with what it's about: `Bash(npm test:*)`,
//! `Read(./secrets/**)`, `Edit(src/**)`, `WebFetch(domain:docs.rs)`. Deny wins over ask, ask over
//! allow. What a tool or [`crate::danger::floor`] makes ask, asks whatever is allowed here.
//!
//! The two sides are read differently on purpose, and each errs towards the user:
//! - **allow** covers a command only when [`split`] understands all of it and every part of a chain
//!   (`&&`, `;`, `|`) has its own rule. Substitutions, redirections and groups are never covered.
//! - **deny** and **ask** look for the program anywhere the command can run it (behind `sudo`, in
//!   `bash -c '…'`, in `$( … )`), and a command that can't be read asks while such a rule exists.
//!   It's still not a wall: a script the agent writes can do what a rule refuses by name.
use crate::danger;
use crate::tools::{ToolCtx, resolve};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    Allow,
    Ask,
    Deny,
}

/// The file a rule is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// `~/.claude/settings.json`: the user's own. Never written.
    User,
    /// `.claude/settings.json`: the project's, shared through git. Never written.
    Project,
    /// `.claude/settings.local.json`: the project's, on this computer. New rules go here.
    Local,
}

impl Source {
    pub fn file(self) -> &'static str {
        match self {
            Source::User => "~/.claude/settings.json",
            Source::Project => ".claude/settings.json",
            Source::Local => ".claude/settings.local.json",
        }
    }
}

/// A rule as a file has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listed {
    pub rule: String,
    pub effect: Effect,
    pub source: Source,
}

/// The rules of the files for `cwd`, and the files that couldn't be read (their rules are missing).
#[derive(Debug, Default)]
pub struct Found {
    pub rules: Vec<Listed>,
    pub problems: Vec<String>,
}

pub fn load(cwd: &Path, home: Option<&Path>) -> Found {
    let mut found = Found::default();
    let user = home.map(|h| h.join(Source::User.file().trim_start_matches("~/")));
    let project = cwd.join(Source::Project.file());
    // (a chat in the home folder: its project file is the user's own)
    let same = user.as_ref().is_some_and(|u| *u == project);
    let files = [user.map(|f| (Source::User, f)), (!same).then_some((Source::Project, project)), Some((Source::Local, cwd.join(Source::Local.file())))];
    for (source, file) in files.into_iter().flatten() {
        let text = match std::fs::read_to_string(&file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                found.problems.push(format!("{}: {e}", source.file()));
                continue;
            }
        };
        let v: Value = match serde_json::from_str(text.trim_start_matches('\u{FEFF}')) {
            Ok(v) => v,
            Err(_) if text.trim().is_empty() => continue,
            Err(e) => {
                found.problems.push(format!("{} isn't valid JSON, so its permission rules don't count: {e}", source.file()));
                continue;
            }
        };
        for (effect, key) in [(Effect::Deny, "deny"), (Effect::Ask, "ask"), (Effect::Allow, "allow")] {
            for rule in v["permissions"][key].as_array().into_iter().flatten().filter_map(Value::as_str) {
                let l = Listed { rule: rule.trim().to_string(), effect, source };
                if !found.rules.contains(&l) {
                    found.rules.push(l);
                }
            }
        }
    }
    found
}

/// Add allow rules to the project's `.claude/settings.local.json`; what else is in it stays.
pub fn save_local(cwd: &Path, rules: &[String]) -> Result<(), String> {
    change_local(cwd, |v| {
        if !v.get("permissions").is_none_or(Value::is_object) || !v.pointer("/permissions/allow").is_none_or(Value::is_array) {
            return Err("its `permissions` aren't what they should be".into());
        }
        let list = v["permissions"]["allow"].take();
        let mut list = list.as_array().cloned().unwrap_or_default();
        for r in rules {
            if !list.iter().any(|have| have.as_str() == Some(r)) {
                list.push(json!(r));
            }
        }
        v["permissions"]["allow"] = Value::Array(list);
        Ok(())
    })
}

/// Take a rule out of the project's `.claude/settings.local.json`.
pub fn remove_local(cwd: &Path, effect: Effect, rule: &str) -> Result<(), String> {
    let key = match effect {
        Effect::Allow => "allow",
        Effect::Ask => "ask",
        Effect::Deny => "deny",
    };
    change_local(cwd, |v| {
        if let Some(list) = v.pointer_mut(&format!("/permissions/{key}")).and_then(Value::as_array_mut) {
            list.retain(|r| r.as_str().map(str::trim) != Some(rule));
        }
        Ok(())
    })
}

fn change_local(cwd: &Path, change: impl FnOnce(&mut Value) -> Result<(), String>) -> Result<(), String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let name = Source::Local.file();
    let fail = |e: std::io::Error| format!("Couldn't save {name}: {e}");
    let file = cwd.join(name);
    let mut v = match std::fs::read_to_string(&file) {
        Ok(t) if t.trim().is_empty() => json!({}),
        // never written over: it may hold more than rules
        Ok(t) => serde_json::from_str(t.trim_start_matches('\u{FEFF}')).map_err(|e| format!("{name} isn't valid JSON, so it wasn't changed: {e}"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(fail(e)),
    };
    if !v.is_object() {
        return Err(format!("{name} isn't a JSON object, so it wasn't changed."));
    }
    change(&mut v).map_err(|e| format!("{name} wasn't changed: {e}."))?;
    std::fs::create_dir_all(cwd.join(".claude")).map_err(fail)?;
    // through a link, to the file it names; whole or not at all
    let file = std::fs::canonicalize(&file).unwrap_or(file);
    let tmp = file.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let text = serde_json::to_string_pretty(&v).unwrap_or_default() + "\n";
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        fail(e)
    })
}

/// Whether a file decides what the agent may do (Claude Code's settings, DevCat's own answers): the
/// agent doesn't get to change one just because edits run without asking.
pub fn guards(ctx: &ToolCtx, path: &str) -> bool {
    let path = resolve(ctx, path);
    [canonical(&path), path].iter().any(|p| {
        let p = slashes(p).to_lowercase();
        [".claude/settings.json", ".claude/settings.local.json", "/agent-permissions.json", "/agent-hooks.json"].iter().any(|g| p.ends_with(g))
    })
}

// ---- one rule ----

#[derive(Debug, Clone)]
struct Rule {
    text: String,
    about: About,
}

#[derive(Debug, Clone)]
enum About {
    Command(Command),
    /// Files, for tools that read or that change them; None: all of them.
    Read(Option<Vec<globset::GlobMatcher>>),
    Edit(Option<Vec<globset::GlobMatcher>>),
    /// `*.docs.rs` covers what's under it.
    Domain(String),
    /// A tool by name; one trailing `*` stands for any ending.
    Tool(String),
}

#[derive(Debug, Clone)]
enum Command {
    Any,
    /// `clean`: [`split`] read the rule as one plain command.
    Exact { words: Vec<String>, clean: bool },
    Prefix { words: Vec<String>, clean: bool },
    /// `*` somewhere else than at the end.
    Glob(String),
}

/// Why a rule does nothing here, if so.
pub fn problem(rule: &str, effect: Effect) -> Option<&'static str> {
    match parse(rule, effect, Path::new("/"), None) {
        None => Some("DevCat Agent doesn't know this rule"),
        Some(Rule { about: About::Command(Command::Exact { clean: false, .. } | Command::Prefix { clean: false, .. }), .. }) if effect == Effect::Allow => Some("a rule can't allow chained commands, substitutions or redirections: allow each command by itself"),
        _ => None,
    }
}

fn parse(text: &str, effect: Effect, cwd: &Path, home: Option<&Path>) -> Option<Rule> {
    let text = text.trim();
    let (tool, spec) = match text.split_once('(') {
        Some((t, rest)) => (t.trim(), Some(rest.strip_suffix(')')?.trim())),
        None => (text, None),
    };
    if tool.is_empty() || !tool.chars().all(|c| c.is_ascii_alphanumeric() || "_-*.".contains(c)) {
        return None;
    }
    let all = spec.is_none_or(|s| matches!(s, "" | "*" | "**"));
    let files = |deny: bool| if all { Some(None) } else { path_globs(spec?, cwd, home, deny).map(Some) };
    let about = match tool {
        "Bash" | "PowerShell" => About::Command(if all || spec == Some(":*") { Command::Any } else { command(spec?) }),
        "Read" => About::Read(files(effect != Effect::Allow)?),
        // (Claude Code: rules for Edit are for every tool that changes files)
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => About::Edit(files(effect != Effect::Allow)?),
        "WebFetch" if !all => {
            let host = spec?.strip_prefix("domain:")?.trim().trim_end_matches('.').to_lowercase();
            let rest = host.strip_prefix("*.").unwrap_or(&host);
            if rest.is_empty() || rest.contains(['*', '/', ':']) {
                return None;
            }
            About::Domain(host)
        }
        // what else goes in brackets (`Skill(…)`, `Agent(…)`) has nothing to match here
        _ if !all || tool.trim_end_matches('*').contains('*') || tool == "*" => return None,
        _ => About::Tool(tool.to_string()),
    };
    Some(Rule { text: text.to_string(), about })
}

fn command(spec: &str) -> Command {
    let words = |s: &str| match split(s).as_deref() {
        Some([one]) => (one.clone(), true),
        _ => (s.split_whitespace().map(String::from).collect(), false),
    };
    let prefix = spec.strip_suffix(":*").or_else(|| spec.strip_suffix(" *"));
    match prefix {
        Some(p) if !p.contains('*') => {
            let (words, clean) = words(p.trim());
            if words.is_empty() { Command::Any } else { Command::Prefix { words, clean } }
        }
        _ if spec.contains('*') => Command::Glob(prefix.map_or(spec.to_string(), |p| format!("{p} *"))),
        _ => {
            let (words, clean) = words(spec);
            Command::Exact { words, clean }
        }
    }
}

/// `text` against a pattern in which `*` is anything.
fn like(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let [first, middle @ .., last] = parts.as_slice() else { return pattern == text };
    let Some(mut rest) = text.strip_prefix(first) else { return false };
    for m in middle {
        let Some(at) = rest.find(m) else { return false };
        rest = &rest[at + m.len()..];
    }
    rest.ends_with(last)
}

impl Command {
    /// Whether this allows one plain command (a part of a chain, see [`split`]).
    fn allows(&self, words: &[String]) -> bool {
        match self {
            Command::Any => true,
            Command::Exact { words: w, clean } => *clean && w == words,
            Command::Prefix { words: w, clean } => *clean && words.starts_with(w),
            // (`npm run *` is also `npm run`, as a prefix is)
            Command::Glob(p) => like(p, &words.join(" ")) || p.strip_suffix(" *").is_some_and(|p| like(p, &words.join(" "))),
        }
    }

    /// Whether this names a command that's about to run: its program (any folder, any case) and
    /// arguments, also with options in front of them (`git -C x push` is `git push`).
    fn names(&self, words: &[String]) -> bool {
        let [prog, args @ ..] = words else { return false };
        let prog = danger::prog_name(prog);
        let (rule, exact) = match self {
            Command::Any => return true,
            Command::Glob(p) => {
                let line = format!("{prog} {}", args.join(" "));
                return like(p, line.trim_end()) || like(p, &words.join(" ")) || p.strip_suffix(" *").is_some_and(|p| like(p, line.trim_end()));
            }
            Command::Exact { words, .. } => (words, true),
            Command::Prefix { words, .. } => (words, false),
        };
        let [want, rest @ ..] = rule.as_slice() else { return false };
        if danger::prog_name(want) != prog {
            return false;
        }
        let mut at = 0;
        loop {
            let tail = &args[at..];
            if if exact { tail == rest } else { tail.starts_with(rest) } {
                return true;
            }
            // the next start: past an option, or past what may be its value
            let skips = args.get(at).is_some_and(|a| a.starts_with('-')) || (at > 0 && args.get(at).is_some() && args[at - 1].starts_with('-'));
            if !skips {
                return false;
            }
            at += 1;
        }
    }
}

/// A command as plain commands, each as its words, when that's all it is: words and quotes, joined by
/// `&&`, `||`, `;`, `|` or `&`. None for anything that could run or write something else (`$( … )`,
/// `${…}`, backticks, redirections, groups, a second line) or that bash and PowerShell read
/// differently (a backslash before a quote).
pub fn split(command: &str) -> Option<Vec<Vec<String>>> {
    if command.len() > 10_000 {
        return None;
    }
    let c: Vec<char> = command.trim().chars().collect();
    let odd = |x: char| x.is_control() && x != '\t' || (x.is_whitespace() && x != ' ' && x != '\t') || matches!(x, '\u{2018}'..='\u{201F}') || danger::invisible(x);
    if c.iter().any(|&x| odd(x)) {
        return None;
    }
    let (mut parts, mut words, mut word) = (Vec::new(), Vec::new(), None::<String>);
    let mut i = 0;
    while i < c.len() {
        let (x, next) = (c[i], c.get(i + 1).copied());
        i += 1;
        match x {
            ' ' | '\t' => words.extend(word.take()),
            '\'' | '"' => {
                let w = word.get_or_insert_default();
                loop {
                    let (y, next) = (*c.get(i)?, c.get(i + 1).copied());
                    i += 1;
                    match y {
                        _ if y == x => break,
                        '\\' if next.is_none_or(|n| matches!(n, '\'' | '"') || (x == '"' && !plain(n))) => return None,
                        '`' if x == '"' => return None,
                        '$' if x == '"' && next.is_some_and(|n| "({[".contains(n)) => return None,
                        _ => w.push(y),
                    }
                }
            }
            '\\' if !next.is_some_and(plain) => return None,
            '$' if next.is_some_and(|n| "({['\"".contains(n)) => return None,
            '<' | '>' | '(' | ')' | '{' | '}' | '`' => return None,
            '#' if word.is_none() => return None,
            ';' | '&' | '|' => {
                if x != ';' && next == Some(x) {
                    i += 1;
                }
                words.extend(word.take());
                if words.is_empty() {
                    return None;
                }
                parts.push(std::mem::take(&mut words));
            }
            _ => word.get_or_insert_default().push(x),
        }
    }
    words.extend(word);
    if words.is_empty() {
        return None;
    }
    parts.push(words);
    Some(parts)
}

/// After a backslash: a character it can't make mean something else in one of the shells.
fn plain(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._-".contains(c)
}

/// The commands a `shell` or `git` call runs, when they can all be read.
fn commands(name: &str, input: &Value) -> Option<Vec<Vec<String>>> {
    match name {
        "shell" => split(input.get("command")?.as_str()?),
        // (no shell in between: the arguments go to git as they are)
        "git" => Some(vec![git_words(input)]),
        _ => None,
    }
}

fn git_words(input: &Value) -> Vec<String> {
    std::iter::once("git".to_string()).chain(input["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from)).collect()
}

// ---- files ----

fn slashes(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.trim_start_matches(r"\\?\").replace('\\', "/") } else { s.into_owned() }
}

/// `path` with its links followed, as far as it exists.
fn canonical(path: &Path) -> PathBuf {
    for a in path.ancestors() {
        if let Ok(real) = std::fs::canonicalize(a) {
            return path.strip_prefix(a).ok().filter(|r| !r.as_os_str().is_empty()).map_or(real.clone(), |r| real.join(r));
        }
    }
    path.to_path_buf()
}

/// A path pattern as Claude Code reads it: `//abs`, `~/in-home`, `/in-project`, `in-project`, and a
/// bare name at any depth, like `.gitignore`. What's in a folder it names is covered too.
fn path_globs(spec: &str, cwd: &Path, home: Option<&Path>, any_case: bool) -> Option<Vec<globset::GlobMatcher>> {
    let drive = cfg!(windows) && spec.get(1..2) == Some(":");
    let spec = if cfg!(windows) { spec.replace('\\', "/") } else { spec.to_string() };
    let (base, rest) = if let Some(abs) = spec.strip_prefix("//") {
        (None, format!("/{abs}"))
    } else if drive {
        (None, spec)
    } else if let Some(r) = spec.strip_prefix("~/") {
        (Some(home?), r.to_string())
    } else {
        (Some(cwd), spec.strip_prefix("./").or(spec.strip_prefix('/')).map(String::from).unwrap_or_else(|| if spec.trim_end_matches('/').contains('/') { spec.clone() } else { format!("**/{spec}") }))
    };
    let rest = rest.trim_end_matches('/');
    let bases = match base {
        Some(b) => {
            let mut v = vec![format!("{}/", globset::escape(slashes(b).trim_end_matches('/'))), format!("{}/", globset::escape(slashes(&canonical(b)).trim_end_matches('/')))];
            v.dedup();
            v
        }
        None => vec![String::new()],
    };
    let mut out = Vec::new();
    for b in &bases {
        for tail in ["", "/**"] {
            out.push(globset::GlobBuilder::new(&format!("{b}{rest}{tail}")).literal_separator(true).case_insensitive(any_case).build().ok()?.compile_matcher());
        }
    }
    Some(out)
}

/// The two ways to a file: as it was asked for, and with links followed.
fn ways(ctx: &ToolCtx, path: &str) -> [String; 2] {
    let p = resolve(ctx, path);
    [slashes(&canonical(&p)), slashes(&p)]
}

// ---- all of them ----

/// The rules that count for a chat.
#[derive(Debug, Default)]
pub struct Rules {
    deny: Vec<Rule>,
    ask: Vec<Rule>,
    allow: Vec<Rule>,
}

/// What the rules say about a call; the text names the rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Deny(String),
    /// Ask the user, whatever the mode.
    Ask(String),
    Allow(String),
    /// Nothing: the mode decides.
    None,
}

impl Rules {
    pub fn new<'a>(rules: impl IntoIterator<Item = &'a Listed>, cwd: &Path, home: Option<&Path>) -> Rules {
        let mut out = Rules::default();
        for l in rules {
            if let Some(r) = parse(&l.rule, l.effect, cwd, home) {
                match l.effect {
                    Effect::Deny => out.deny.push(r),
                    Effect::Ask => out.ask.push(r),
                    Effect::Allow => out.allow.push(r),
                }
            }
        }
        out
    }

    fn check(&self, chat: &[Rule], name: &str, input: &Value, ctx: &ToolCtx) -> Verdict {
        if let Some(r) = self.deny.iter().find(|r| r.stops(name, input, ctx)) {
            return Verdict::Deny(r.text.clone());
        }
        if let Some(r) = self.ask.iter().find(|r| r.stops(name, input, ctx)) {
            return Verdict::Ask(format!("the rule `{}`", r.text));
        }
        if name == "shell" && self.deny.iter().chain(&self.ask).any(|r| matches!(r.about, About::Command(_))) && ran(name, input).1 {
            return Verdict::Ask("it can't be checked against your deny rules".into());
        }
        let allow = || self.allow.iter().chain(chat);
        if let Some(cmds) = commands(name, input) {
            let by: Option<Vec<&str>> = cmds.iter().map(|c| allow().find(|r| matches!(&r.about, About::Command(a) if a.allows(c))).map(|r| r.text.as_str())).collect();
            return match by {
                Some(mut by) => {
                    by.dedup();
                    Verdict::Allow(by.join(", "))
                }
                None => Verdict::None,
            };
        }
        allow().find(|r| r.allows(name, input, ctx)).map_or(Verdict::None, |r| Verdict::Allow(r.text.clone()))
    }

    /// Whether a file is kept from the agent: searches leave it out.
    fn hides(&self, ctx: &ToolCtx, path: &Path) -> bool {
        self.deny.iter().any(|r| match &r.about {
            About::Read(None) => true,
            About::Read(Some(globs)) => ways(ctx, &path.to_string_lossy()).iter().any(|p| globs.iter().any(|g| g.is_match(p))),
            _ => false,
        })
    }
}

/// Every command a `shell` or `git` call runs, wherever it is in it, as words from each place a
/// program is named (`sudo rm x`: `sudo …` and `rm x`); and whether some of it couldn't be read.
fn ran(name: &str, input: &Value) -> (Vec<Vec<String>>, bool) {
    if name == "git" {
        return (vec![git_words(input)], false);
    }
    danger::commands(input.get("command").and_then(Value::as_str).unwrap_or_default())
}

fn host(input: &Value) -> Option<String> {
    let url = reqwest::Url::parse(input.get("url")?.as_str()?.trim()).ok()?;
    Some(url.host_str()?.trim_end_matches('.').to_lowercase())
}

fn is_mcp(rule: &str, name: &str) -> bool {
    // the names the model sees (see `McpTool::all`)
    let clean: String = rule.chars().map(|c| if c.is_ascii_alphanumeric() || "_-*".contains(c) { c } else { '_' }).take(64).collect();
    match clean.strip_suffix('*') {
        Some(start) => name.starts_with(start),
        None => name == clean || name.strip_prefix(&clean).is_some_and(|r| r.starts_with("__")),
    }
}

impl Rule {
    fn tool(&self, name: &str) -> bool {
        matches!(&self.about, About::Tool(t) if if name.starts_with("mcp__") { is_mcp(t, name) } else { crate::hooks::tool_names(name).contains(&t.as_str()) })
    }

    /// For deny and ask: whether the call does what this rule is about, read broadly.
    fn stops(&self, name: &str, input: &Value, ctx: &ToolCtx) -> bool {
        let path = |default: &str| ways(ctx, input.get("path").and_then(Value::as_str).unwrap_or(default));
        let files = |globs: &Option<Vec<globset::GlobMatcher>>, ways: [String; 2]| globs.as_ref().is_none_or(|g| ways.iter().any(|p| g.iter().any(|g| g.is_match(p))));
        match &self.about {
            About::Command(c) => matches!(name, "shell" | "git") && (matches!(c, Command::Any) || ran(name, input).0.iter().any(|w| c.names(w)) || self.same_text(name, input)),
            About::Read(g) => matches!(name, "read" | "glob" | "grep") && files(g, path(".")),
            About::Edit(g) => matches!(name, "write" | "edit") && files(g, path(".")),
            About::Domain(d) => name == "web_fetch" && host(input).is_some_and(|h| {
                let d = d.strip_prefix("*.").unwrap_or(d);
                h == d || h.ends_with(&format!(".{d}"))
            }),
            About::Tool(_) => self.tool(name),
        }
    }

    /// `Bash(a && b)`: the whole line, as written.
    fn same_text(&self, name: &str, input: &Value) -> bool {
        name == "shell" && matches!(&self.about, About::Command(Command::Exact { clean: false, words }) if input.get("command").and_then(Value::as_str).is_some_and(|c| c.split_whitespace().eq(words.iter().map(String::as_str))))
    }

    /// For allow (commands apart, see [`Rules::check`]): whether the call is only what this names.
    fn allows(&self, name: &str, input: &Value, ctx: &ToolCtx) -> bool {
        match &self.about {
            About::Command(_) | About::Read(_) => false,
            About::Edit(globs) => {
                let Some(path) = input.get("path").and_then(Value::as_str).filter(|_| matches!(name, "write" | "edit")) else { return false };
                match globs {
                    Some(globs) => ways(ctx, path).iter().all(|p| globs.iter().any(|g| g.is_match(p))),
                    // (every file of the project: one outside is named by its path)
                    None => crate::tools::inside(&ToolCtx::at(canonical(&ctx.cwd)), &canonical(&resolve(ctx, path))),
                }
            }
            About::Domain(d) => name == "web_fetch" && host(input).is_some_and(|h| d.strip_prefix("*.").map_or(h == *d, |d| h.ends_with(&format!(".{d}")))),
            About::Tool(_) => self.tool(name),
        }
    }
}

/// The rules a running agent goes by, shared with the app: one the user adds or removes counts from
/// the next call on.
#[derive(Clone, Default)]
pub struct LiveRules(Arc<RwLock<State>>);

#[derive(Default)]
struct State {
    files: Rules,
    /// Allowed in this chat only.
    chat: Vec<Rule>,
}

impl LiveRules {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, State> {
        self.0.write().unwrap_or_else(|e| e.into_inner())
    }
    pub fn set(&self, rules: Rules) {
        self.write().files = rules;
    }
    /// Allow `rules` in this chat.
    pub fn allow(&self, rules: &[String]) {
        let mut s = self.write();
        for r in rules {
            if !s.chat.iter().any(|have| have.text == *r) {
                s.chat.extend(parse(r, Effect::Allow, Path::new("/"), None));
            }
        }
    }
    /// The rules of this chat only.
    pub fn of_chat(&self) -> Vec<String> {
        self.read().chat.iter().map(|r| r.text.clone()).collect()
    }
    pub fn forget(&self, rule: &str) {
        self.write().chat.retain(|r| r.text != rule);
    }
    pub fn check(&self, name: &str, input: &Value, ctx: &ToolCtx) -> Verdict {
        let s = self.read();
        s.files.check(&s.chat, name, input, ctx)
    }
    /// Files kept from the agent, when there's a rule for that.
    pub fn hides_any(&self) -> bool {
        self.read().files.deny.iter().any(|r| matches!(r.about, About::Read(_)))
    }
    pub fn hides(&self, ctx: &ToolCtx, path: &Path) -> bool {
        self.read().files.hides(ctx, path)
    }
}

// ---- what to offer ----

/// Programs whose next word is what they do, with how many such words there can be.
const VERBS: &[(&str, usize)] = &[
    ("npm", 1), ("pnpm", 1), ("yarn", 1), ("bun", 1), ("deno", 1), ("cargo", 1), ("go", 1), ("git", 1), ("make", 1), ("just", 1), ("task", 1), ("mvn", 1), ("gradle", 1), ("dotnet", 1), ("swift", 1),
    ("bundle", 1), ("rake", 1), ("rails", 1), ("composer", 1), ("pip", 1), ("pip3", 1), ("uv", 1), ("poetry", 1), ("brew", 1), ("flutter", 1), ("mix", 1), ("turbo", 1), ("nx", 1),
    ("kubectl", 1), ("helm", 1), ("terraform", 1), ("gh", 2), ("docker", 1), ("aws", 2), ("gcloud", 2), ("az", 2),
];
/// Their words that run another command or whose options change what others mean: such a call is
/// offered only as it is.
const NOT_VERBS: &[&str] = &["run", "exec", "x", "dlx", "create", "init", "config", "push", "reset", "clean", "rebase", "bisect", "submodule", "filter-branch", "delete", "destroy", "apply", "rm", "tool", "compose", "publish", "eval"];
/// Programs that only look or check, whatever their arguments.
const LOOKS: &[&str] = &["ls", "cat", "head", "tail", "wc", "pwd", "which", "grep", "rg", "tree", "du", "df", "stat", "file", "diff", "echo", "jq", "pytest", "jest", "vitest", "eslint", "tsc", "mypy", "rspec", "phpunit", "shellcheck"];

/// The rules to offer for a command the user is asked about: its first words, or the whole of it
/// when its first words say too little about what it does (`rm`, `python`, `sudo`). None when no
/// rule can cover it.
pub fn suggest(name: &str, input: &Value) -> Option<Vec<String>> {
    let cmds = commands(name, input)?;
    let mut rules: Vec<String> = Vec::new();
    for words in &cmds {
        let r = suggest_one(words);
        if !rules.contains(&r) {
            rules.push(r);
        }
    }
    // (it must do what the button says; more than three isn't something a person reads)
    let live = LiveRules::default();
    live.allow(&rules);
    (rules.len() <= 3 && matches!(live.check(name, input, &ToolCtx::at("/")), Verdict::Allow(_))).then_some(rules)
}

fn suggest_one(words: &[String]) -> String {
    let word = |s: &String| !s.is_empty() && s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_:".contains(c));
    let prog = words[0].as_str();
    let rest = &words[1..];
    let keep = match VERBS.iter().find(|(p, _)| *p == prog) {
        // a script of the project, by its name
        Some(_) if matches!(prog, "npm" | "pnpm" | "yarn" | "bun") && rest.first().is_some_and(|w| w == "run") => rest.get(1).filter(|w| word(w)).map(|_| 3),
        Some((_, n)) => (rest.len() >= *n && rest[..*n].iter().all(|w| word(w) && !NOT_VERBS.contains(&w.as_str()))).then_some(n + 1),
        None => LOOKS.contains(&prog).then_some(1),
    };
    match keep {
        Some(n) => format!("Bash({}:*)", words[..n].join(" ")),
        None => format!("Bash({})", words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")),
    }
}

fn quote(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_alphanumeric() || "-_./:=+,@%~$!?^[]\\".contains(c)) {
        w.to_string()
    } else if w.contains('\'') {
        format!("\"{w}\"")
    } else {
        format!("'{w}'")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live(cwd: &Path, home: Option<&Path>, rules: &[(Effect, &str)]) -> LiveRules {
        let l: Vec<Listed> = rules.iter().map(|(effect, r)| Listed { rule: r.to_string(), effect: *effect, source: Source::Local }).collect();
        let live = LiveRules::default();
        live.set(Rules::new(&l, cwd, home));
        live
    }
    fn shell(rules: &[(Effect, &str)], command: &str) -> Verdict {
        live(Path::new("/p"), None, rules).check("shell", &json!({ "command": command }), &ToolCtx::at("/p"))
    }
    fn allowed(rule: &str, command: &str) -> bool {
        matches!(shell(&[(Effect::Allow, rule)], command), Verdict::Allow(_))
    }
    fn denied(rule: &str, command: &str) -> bool {
        matches!(shell(&[(Effect::Deny, rule)], command), Verdict::Deny(_))
    }

    #[test]
    fn a_prefix_covers_its_own_command_and_nothing_else() {
        let rule = "Bash(npm test:*)";
        for c in ["npm test", "npm test -- --watch=false", "  npm   test  ", "npm test 'a b' \"c;d\"", "npm test $FILE", r"npm test src\app.ts"] {
            assert!(allowed(rule, c), "{c}");
        }
        for c in ["npm install", "npm", "npm tests", "npm testing", "rm -rf x", "NODE_OPTIONS=-r./x npm test", "sudo npm test", "npm -g test", "/tmp/npm test", "npx npm test", "", "   "] {
            assert!(!allowed(rule, c), "{c}");
        }
        assert!(allowed("Bash(npm test *)", "npm test a") && !allowed("Bash(npm test *)", "npm testing"));
        assert!(allowed("Bash(git status)", "git  status") && !allowed("Bash(git status)", "git status -v"));
        assert!(allowed("Bash(npm run * --fix)", "npm run lint --fix") && !allowed("Bash(npm run * --fix)", "npm run lint"));
        assert!(allowed("Bash", "anything at all") && allowed("Bash(*)", "x"));
    }

    #[test]
    fn nothing_chained_or_hidden_gets_through_an_allow() {
        let rule = "Bash(npm test:*)";
        for c in [
            "npm test && rm -rf x", "npm test; rm x", "npm test;rm x", "npm test | sh", "npm test|sh", "npm test || rm x", "npm test & rm x", "npm test &", "npm test $(rm x)", "npm test `rm x`",
            "npm test \"$(rm x)\"", "npm test \"`rm x`\"", "npm test > ~/.bashrc", "npm test >> x", "npm test 2>&1", "npm test < x", "npm test <(rm x)", "npm test\nrm x", "npm test\r\nrm x", "npm test ${X}",
            "npm test ${x:=$(rm x)}", "npm test $[1]", "npm test $'a'", "(npm test)", "{ npm test; }", "npm test |& sh", "npm test ;; x", "npm test 'a", "npm test \"a", r#"npm test "a\"; rm x; "b""#, r"npm test \; rm x",
            r"npm test 'a\'; rm x '", "npm test \\\nrm", "npm test \u{201C}a\u{201D}; rm x", "npm test # x", "npm test\u{2028}rm x", "npm\u{200B} test", "&& npm test", "; npm test", "npm test && ", "npm test \u{0}",
        ] {
            assert!(!allowed(rule, c), "{c:?}");
        }
        // a chain runs when each part has its own rule
        let two = [(Effect::Allow, "Bash(npm test:*)"), (Effect::Allow, "Bash(cargo check)")];
        assert!(matches!(shell(&two, "npm test a && cargo check; npm test"), Verdict::Allow(_)));
        assert_eq!(shell(&two, "npm test && cargo check --all"), Verdict::None);
        // everything allowed still isn't what can't be read
        assert!(allowed("Bash", "a && b") && !allowed("Bash", "a $(b)"));
        // and a rule that is a chain itself allows nothing
        assert!(!allowed("Bash(a && b)", "a && b") && problem("Bash(a && b)", Effect::Allow).is_some());
    }

    #[test]
    fn a_denied_program_is_found_wherever_it_runs() {
        for c in [
            "rm x", "rm", "/bin/rm x", r"\rm x", "r\"m\" x", "RM x", "sudo rm x", "sudo -u me rm x", "env A=1 rm x", "A=1 rm x", "timeout 5 rm x", "xargs rm", "ls && rm x", "ls; rm x", "ls | xargs rm -f",
            "echo $(rm x)", "echo `rm x`", "bash -c 'rm x'", "sh -c \"cd a && rm x\"", "eval rm x", "find . -exec rm {} ;", "if true; then rm x; fi", "(rm x)", "ls\nrm x", "cat <(rm x)", "r\u{200B}m x",
        ] {
            assert!(denied("Bash(rm:*)", c), "{c:?}");
        }
        for c in ["ls", "echo rm", "npm run rm-dist", "rmdir x", "git rm x", "grep rm x"] {
            assert!(!denied("Bash(rm:*)", c), "{c}");
        }
        assert!(denied("Bash(sudo:*)", "sudo ls") && denied("Bash(sudo:*)", "ls && sudo ls"));
        assert!(denied("Bash(git push:*)", "git push -f") && denied("Bash(git push:*)", "git -C x push") && denied("Bash(git push:*)", "git --no-pager push") && !denied("Bash(git push:*)", "git log push"));
        assert!(denied("Bash(curl *)", "curl https://x") && denied("Bash(* --force)", "git push --force"));
        assert!(denied("Bash(a && b)", "a && b"));
        assert!(denied("Bash", "ls"));
    }

    #[test]
    fn a_command_that_cant_be_read_asks_while_something_is_denied() {
        let deny = [(Effect::Deny, "Bash(rm:*)"), (Effect::Allow, "Bash")];
        for c in ["$X y", "$(which rm) x", "/bin/r? x", "'rm x", "eval $X"] {
            assert!(matches!(shell(&deny, c), Verdict::Ask(_)), "{c}: {:?}", shell(&deny, c));
        }
        assert!(matches!(shell(&deny, "ls $X"), Verdict::Allow(_)));
        assert_eq!(shell(&[(Effect::Allow, "Bash(ls:*)")], "$X y"), Verdict::None);
    }

    #[test]
    fn deny_wins_over_ask_and_ask_over_allow() {
        let all = [(Effect::Allow, "Bash(git:*)"), (Effect::Ask, "Bash(git commit:*)"), (Effect::Deny, "Bash(git push:*)")];
        assert!(matches!(shell(&all, "git status"), Verdict::Allow(_)));
        assert!(matches!(shell(&all, "git status && git commit"), Verdict::Ask(_)));
        assert_eq!(shell(&all, "git commit && git push"), Verdict::Deny("Bash(git push:*)".into()));
        // the git tool is held to the same rules
        let git = |args: Value| live(Path::new("/p"), None, &all).check("git", &json!({ "args": args }), &ToolCtx::at("/p"));
        assert!(matches!(git(json!(["-C", "x", "push"])), Verdict::Deny(_)) && matches!(git(json!(["commit", "-m", "a; b $(c)"])), Verdict::Ask(_)) && matches!(git(json!(["add", "."])), Verdict::Allow(_)));
    }

    #[test]
    fn files_domains_and_mcp_tools() {
        let dir = std::env::temp_dir().join(format!("devcat-rules-{}", uuid::Uuid::new_v4()));
        let (proj, home) = (dir.join("proj"), dir.join("home"));
        for d in [proj.join("src/a"), proj.join("secrets"), home.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let ctx = ToolCtx::at(&proj);
        let is = |effect: Effect, rule: &str, name: &str, input: Value| match live(&proj, Some(&home), &[(effect, rule)]).check(name, &input, &ctx) {
            Verdict::None => false,
            Verdict::Allow(_) => effect == Effect::Allow,
            _ => effect == Effect::Deny,
        };
        let edit = |effect, rule: &str, path: &str| is(effect, rule, "edit", json!({ "path": path }));
        use Effect::{Allow, Deny};
        assert!(edit(Allow, "Edit(src/**)", "src/a/b.ts") && edit(Allow, "Edit(/src/**)", "src/b.ts") && edit(Allow, "Edit(./src)", "src/a/b.ts") && edit(Allow, "Edit(*.ts)", "src/a/b.ts"));
        assert!(!edit(Allow, "Edit(src/**)", "lib/b.ts") && !edit(Allow, "Edit(src/**)", "src/../lib/b.ts") && !edit(Allow, "Edit(src/*.ts)", "src/a/b.ts"));
        assert!(edit(Allow, "Edit", "any.ts") && !edit(Allow, "Edit", "../out.ts") && !edit(Allow, "Read(src/**)", "src/b.ts"));
        assert!(edit(Allow, "Edit(~/notes/**)", home.join("notes/x").to_str().unwrap()));
        assert!(is(Allow, "Write(src/**)", "write", json!({ "path": "src/n.ts" })));
        let read = |rule: &str, path: &str| is(Deny, rule, "read", json!({ "path": path }));
        assert!(read("Read(./secrets/**)", "secrets/k") && read("Read(secrets)", "secrets/k") && read("Read(.env)", "src/.ENV") && !read("Read(.env)", ".env.example"));
        assert!(is(Deny, "Read(secrets/**)", "grep", json!({ "pattern": "x", "path": "secrets/a" })) && !is(Deny, "Read(secrets/**)", "grep", json!({ "pattern": "x" })));
        #[cfg(unix)]
        {
            // a link doesn't get around a rule, either way
            std::os::unix::fs::symlink(proj.join("secrets"), proj.join("src/link")).unwrap();
            assert!(read("Read(secrets/**)", "src/link/k"));
            assert!(!edit(Allow, "Edit(src/**)", "src/link/k"));
        }
        let hidden = live(&proj, None, &[(Deny, "Read(secrets/**)")]);
        assert!(hidden.hides_any() && hidden.hides(&ctx, &proj.join("secrets/k")) && !hidden.hides(&ctx, &proj.join("src/k")));

        let fetch = |effect, rule: &str, url: &str| is(effect, rule, "web_fetch", json!({ "url": url }));
        assert!(fetch(Allow, "WebFetch(domain:docs.rs)", "https://Docs.rs/tokio") && fetch(Allow, "WebFetch(domain:*.x.dev)", "https://a.x.dev") && fetch(Allow, "WebFetch", "https://any.dev"));
        for u in ["https://docs.rs.evil.dev", "https://evil.dev/docs.rs", "https://docs.rs@evil.dev", "https://a.docs.rs", "docs.rs"] {
            assert!(!fetch(Allow, "WebFetch(domain:docs.rs)", u), "{u}");
        }
        assert!(fetch(Deny, "WebFetch(domain:evil.dev)", "https://a.evil.dev") && !fetch(Deny, "WebFetch(domain:evil.dev)", "https://notevil.dev"));

        let mcp = |rule: &str, name: &str| is(Allow, rule, name, json!({}));
        assert!(mcp("mcp__gh", "mcp__gh__list") && mcp("mcp__gh__*", "mcp__gh__list") && mcp("mcp__gh__list", "mcp__gh__list") && mcp("mcp__gh__li*", "mcp__gh__list"));
        assert!(!mcp("mcp__gh__list", "mcp__gh__lists") && !mcp("mcp__gh", "mcp__ghost__x") && !mcp("mcp__gh__list", "mcp__gh__drop"));
        for r in ["", "(x)", "Bash(x", "Skill(x)", "WebFetch(docs.rs)", "WebFetch(domain:*)", "*", "a b"] {
            assert!(problem(r, Allow).is_some(), "{r:?}");
        }
        assert!(guards(&ctx, ".claude/settings.local.json") && guards(&ctx, "./x/../.Claude/Settings.json") && !guards(&ctx, "settings.json"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_is_offered_covers_the_command_and_no_more_than_it_says() {
        let s = |c: &str| suggest("shell", &json!({ "command": c }));
        let one = |c: &str| s(c).map(|r| r.join(" + ")).unwrap_or_default();
        assert_eq!(one("npm test -- --watch=false"), "Bash(npm test:*)");
        assert_eq!(one("npm run build:web --x"), "Bash(npm run build:web:*)");
        assert_eq!(one("cargo check --all && git status"), "Bash(cargo check:*) + Bash(git status:*)");
        assert_eq!(one("gh pr view 1"), "Bash(gh pr view:*)");
        assert_eq!(one("ls -la src"), "Bash(ls:*)");
        // only as it is: these words don't say what it does
        for c in ["rm -rf x", "python x.py", "node -e 1", "sudo ls", "bash x.sh", "git push origin main", "git -C x status", "docker run a", "npx tsc", "./x.sh a", "npm exec x", "terraform -chdir=x plan", "FOO=1 npm test"] {
            assert_eq!(one(c), format!("Bash({c})"), "{c}");
        }
        assert_eq!(one("python -c 'print(1)'"), "Bash(python -c 'print(1)')");
        for c in ["a $(b)", "npm test > x", "find . -name '*.ts'", "a; b; c; d", "x\ny"] {
            assert_eq!(s(c), None, "{c}");
        }
        assert_eq!(suggest("git", &json!({ "args": ["commit", "-m", "it's $(fine); really"] })), Some(vec!["Bash(git commit:*)".into()]));
        assert_eq!(suggest("web_fetch", &json!({ "url": "https://x" })), None);
    }

    #[test]
    fn rules_are_read_from_the_three_files_and_saved_in_the_local_one() {
        let dir = std::env::temp_dir().join(format!("devcat-rules-{}", uuid::Uuid::new_v4()));
        let (proj, home) = (dir.join("proj"), dir.join("home"));
        for d in [&proj, &home] {
            std::fs::create_dir_all(d.join(".claude")).unwrap();
        }
        let put = |d: &Path, f: &str, v: &str| std::fs::write(d.join(".claude").join(f), v).unwrap();
        put(&home, "settings.json", r#"{"permissions":{"allow":["Bash(ls:*)"],"deny":["Bash(rm:*)"]}}"#);
        put(&proj, "settings.json", r#"{"permissions":{"ask":["Bash(git push:*)"]}}"#);
        put(&proj, "settings.local.json", r#"{"model":"x","permissions":{"allow":["Bash(a)"],"deny":["Read(.env)"]}}"#);
        let list = || load(&proj, Some(&home)).rules.iter().map(|l| format!("{:?} {:?} {}", l.source, l.effect, l.rule)).collect::<Vec<_>>();
        assert_eq!(list(), ["User Deny Bash(rm:*)", "User Allow Bash(ls:*)", "Project Ask Bash(git push:*)", "Local Deny Read(.env)", "Local Allow Bash(a)"]);
        let add = ["Bash(npm test:*)".to_string(), "Bash(a)".to_string()];
        save_local(&proj, &add).unwrap();
        save_local(&proj, &add).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(proj.join(".claude/settings.local.json")).unwrap()).unwrap();
        assert_eq!(v, json!({ "model": "x", "permissions": { "allow": ["Bash(a)", "Bash(npm test:*)"], "deny": ["Read(.env)"] } }));
        remove_local(&proj, Effect::Allow, "Bash(a)").unwrap();
        assert!(!list().iter().any(|l| l.contains("Bash(a)")));
        // the user's own file is never touched, nor one that can't be read
        assert_eq!(std::fs::read_to_string(home.join(".claude/settings.json")).unwrap(), r#"{"permissions":{"allow":["Bash(ls:*)"],"deny":["Bash(rm:*)"]}}"#);
        for broken in ["{ nope", "[]", r#"{"permissions":[]}"#, r#"{"permissions":{"allow":"x"}}"#] {
            put(&proj, "settings.local.json", broken);
            assert!(save_local(&proj, &add).is_err(), "{broken}");
            assert_eq!(std::fs::read_to_string(proj.join(".claude/settings.local.json")).unwrap(), broken);
        }
        put(&proj, "settings.local.json", "{ nope");
        assert_eq!(load(&proj, Some(&home)).problems.len(), 1);
        // made when it isn't there
        std::fs::remove_dir_all(proj.join(".claude")).unwrap();
        save_local(&proj, &add[..1]).unwrap();
        assert_eq!(list().last().unwrap(), "Local Allow Bash(npm test:*)");
        assert_eq!(std::fs::read_dir(proj.join(".claude")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
