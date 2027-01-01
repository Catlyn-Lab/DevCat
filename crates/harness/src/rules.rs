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
//!   A `Read` deny also holds for the `git` tool, which can print any file of the repository.
use crate::danger::{self, Arg};
use crate::tools::{ToolCtx, git, resolve};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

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

/// The rules of the files for `cwd`, and what's wrong with a file that can't be used now.
#[derive(Debug, Default)]
pub struct Found {
    pub rules: Vec<Listed>,
    pub problems: Vec<String>,
}

/// The rules each file had when it was last read well: they go on counting while it can't be read, so
/// a typo in it doesn't take away what it refuses.
static LAST_GOOD: LazyLock<Mutex<HashMap<PathBuf, Vec<Listed>>>> = LazyLock::new(Mutex::default);

pub fn load(cwd: &Path, home: Option<&Path>) -> Found {
    let mut found = Found::default();
    let mut last = LAST_GOOD.lock().unwrap_or_else(|e| e.into_inner());
    let user = home.map(|h| h.join(Source::User.file().trim_start_matches("~/")));
    let project = cwd.join(Source::Project.file());
    // (a chat in the home folder: its project file is the user's own)
    let same = user.as_ref().is_some_and(|u| *u == project);
    let files = [user.map(|f| (Source::User, f)), (!same).then_some((Source::Project, project)), Some((Source::Local, cwd.join(Source::Local.file())))];
    for (source, file) in files.into_iter().flatten() {
        match read(source, &file) {
            Ok(rules) => {
                found.rules.extend(rules.iter().cloned());
                last.insert(file, rules);
            }
            Err(why) => {
                let kept = last.get(&file);
                let so = if kept.is_some() { "the permission rules it had before still count" } else { "its permission rules don't count" };
                found.problems.push(format!("{} {why}. Until that's fixed, {so}.", source.file()));
                found.rules.extend(kept.into_iter().flatten().cloned());
            }
        }
    }
    found
}

/// The rules in one file (none when it isn't there), or what's wrong with it.
fn read(source: Source, file: &Path) -> Result<Vec<Listed>, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) if t.trim().is_empty() => return Ok(vec![]),
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("can't be read ({e})")),
    };
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{FEFF}')).map_err(|e| format!("isn't valid JSON ({e})"))?;
    let permissions = v.get("permissions").unwrap_or(&Value::Null);
    if !v.is_object() || !(permissions.is_null() || permissions.is_object()) {
        return Err("doesn't have its `permissions` as a JSON object".into());
    }
    let mut rules = Vec::new();
    for (effect, key) in [(Effect::Deny, "deny"), (Effect::Ask, "ask"), (Effect::Allow, "allow")] {
        let list = &permissions[key];
        if !(list.is_null() || list.is_array()) {
            return Err(format!("doesn't have `permissions.{key}` as a list"));
        }
        for rule in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
            let l = Listed { rule: rule.trim().to_string(), effect, source };
            if !rules.contains(&l) {
                rules.push(l);
            }
        }
    }
    Ok(rules)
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
            Command::Prefix { words: w, clean } => *clean && words.starts_with(w) && !does_more(words, w.len()),
            // (`npm run *` is also `npm run`, as a prefix is)
            Command::Glob(p) => {
                let named: Vec<&str> = p.split(' ').take_while(|w| !w.contains('*')).collect();
                // (an option the pattern itself has is meant)
                let more: Vec<String> = words.iter().enumerate().filter(|(i, w)| *i < named.len() || !p.split(' ').any(|n| n == *w)).map(|(_, w)| w.clone()).collect();
                (like(p, &words.join(" ")) || p.strip_suffix(" *").is_some_and(|p| like(p, &words.join(" ")))) && !does_more(&more, named.len().min(more.len()))
            }
        }
    }

    /// Whether this names a command that's about to run: its program (any folder, any case) and
    /// arguments, also with options in front of them (`git -C x push` is `git push`). Maybe: it
    /// does with the right value in a variable or a pattern (`git pu$1sh`).
    fn names(&self, words: &[Arg]) -> Fit {
        let [prog, args @ ..] = words else { return Fit::No };
        let prog = danger::prog_name(&prog.text);
        let (rule, exact) = match self {
            Command::Any => return Fit::Yes,
            Command::Glob(p) => {
                let line = |word: fn(&Arg) -> &str| args.iter().fold(prog.clone(), |l, a| l + " " + word(a));
                let (said, open) = (line(|a| &a.text), line(|a| a.open.as_deref().unwrap_or(&a.text)));
                let whole = words.iter().map(|a| a.text.as_str()).collect::<Vec<_>>().join(" ");
                let patterns = || std::iter::once(p.as_str()).chain(p.strip_suffix(" *"));
                return if patterns().any(|p| like(p, &said) || like(p, &whole) || like(p, &unescaped(&said))) {
                    Fit::Yes
                } else if args.iter().any(|a| a.open.is_some()) && patterns().any(|p| overlap(p, &open) || overlap(p, &unescaped(&open))) {
                    Fit::Maybe
                } else {
                    Fit::No
                };
            }
            Command::Exact { words, .. } => (words, true),
            Command::Prefix { words, .. } => (words, false),
        };
        let [want, rest @ ..] = rule.as_slice() else { return Fit::No };
        if danger::prog_name(want) != prog {
            return Fit::No;
        }
        let (mut at, mut fit) = (0, Fit::No);
        loop {
            match starts(&args[at..], rest, exact) {
                Fit::Yes => return Fit::Yes,
                Fit::Maybe => fit = Fit::Maybe,
                Fit::No => {}
            }
            // the next start: past an option, or past what may be its value
            let skips = args.get(at).is_some_and(|a| a.text.starts_with('-')) || (at > 0 && args.get(at).is_some() && args[at - 1].text.starts_with('-'));
            if !skips {
                return fit;
            }
            at += 1;
        }
    }
}

/// Whether a command that's about to run is what a rule names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    No,
    /// It can't be told: some of it is only known when it runs.
    Maybe,
    Yes,
}

/// Whether `args` are `want` (`exact`), or start with it.
fn starts(args: &[Arg], want: &[String], exact: bool) -> Fit {
    for (i, w) in want.iter().enumerate() {
        let Some(a) = args.get(i) else { return Fit::No };
        if a.text == *w || unescaped(&a.text) == *w {
            continue;
        }
        // (a variable can also hold several words, or none: what follows says nothing then)
        return if a.any || a.open.as_ref().is_some_and(|o| overlap(o, w)) { Fit::Maybe } else { Fit::No };
    }
    match &args[want.len()..] {
        more if !exact || more.is_empty() => Fit::Yes,
        more if more.iter().all(|a| a.any) => Fit::Maybe,
        _ => Fit::No,
    }
}

/// Without backslashes: `p\ush` is `push` to bash. (On Windows they can be a path's; a rule that
/// compares both ways errs towards the user.)
fn unescaped(text: &str) -> String {
    text.replace('\\', "")
}

/// Whether some text fits both patterns, in which `*` is anything.
fn overlap(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    // `now[j]`: the first `i` characters of `a` and `j` of `b` can stand for the same text
    let mut now = vec![false; b.len() + 1];
    now[0] = true;
    for i in 0..=a.len() {
        let mut next = vec![false; b.len() + 1];
        let any = a.get(i) == Some(&'*');
        for j in 0..=b.len() {
            if !now[j] {
                continue;
            }
            let other = b.get(j) == Some(&'*');
            if j < b.len() && (any || other) {
                now[j + 1] = true;
            }
            if i < a.len() {
                next[j] |= any || other;
                if j < b.len() {
                    next[j + 1] |= a[i] == b[j];
                }
            }
        }
        if i == a.len() {
            return now[b.len()];
        }
        now = next;
    }
    false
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
    std::iter::once("git").chain(git_args(input)).map(String::from).collect()
}

fn git_args(input: &Value) -> Vec<&str> {
    input["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

// What a `git` call prints, read strictly: an option counts only when it's in one of these lists (as
// `tools::git::parsed` reads them: `=` takes a value, `?` only an attached one), spelled out and before
// `--`. Everything else can print what's in files.

/// Options with which `git diff` prints names and numbers instead of lines.
const DIFF_NAMES: &[&str] = &["--stat?", "--numstat", "--shortstat", "--dirstat?", "--name-only", "--name-status", "--summary", "--compact-summary", "--raw", "--no-patch", "-s", "--quiet"];
const DIFF_MORE: &[&str] = &[
    "--cached", "--staged", "--exit-code", "--diff-filter=", "--find-renames?", "--no-renames", "--abbrev?", "--no-color", "--color?", "--no-ext-diff", "--no-textconv", "--ignore-all-space",
    "--ignore-space-change", "--ignore-blank-lines", "-M?", "-R", "-w", "-b", "-z",
];
/// `git diff` with lines (nothing here takes the next argument, which could be a revision).
const DIFF_LINES: &[&str] = &["--patch", "--unified?", "--function-context", "--minimal", "--patience", "--histogram", "--diff-algorithm=", "--word-diff?", "--color-words?", "--text", "--full-index", "--no-prefix", "-p", "-u", "-U?", "-W", "-a"];
const LOG: &[&str] = &[
    "-#", "-n=", "-i", "-E", "-F", "-g", "-M?", "-z", "--oneline", "--max-count=", "--skip=", "--since=", "--until=", "--after=", "--before=", "--author=", "--committer=", "--grep=", "--all-match", "--invert-grep",
    "--format=", "--pretty?", "--date=", "--merges", "--no-merges", "--first-parent", "--reverse", "--graph", "--all", "--branches?", "--tags?", "--remotes?", "--decorate?", "--no-decorate", "--abbrev-commit",
    "--no-abbrev-commit", "--topo-order", "--date-order", "--author-date-order", "--left-right", "--left-only", "--right-only", "--cherry", "--cherry-pick", "--cherry-mark", "--boundary", "--count", "--follow",
    "--full-history", "--simplify-merges", "--parents", "--children", "--walk-reflogs", "--no-walk?", "--not",
];
const COMMIT: &[&str] = &[
    "-a", "-m=", "-F=", "-C=", "-s", "-q", "-n", "-o", "-i", "--all", "--message=", "--file=", "--signoff", "--quiet", "--no-verify", "--amend", "--no-edit", "--allow-empty", "--author=", "--date=", "--fixup=", "--squash=",
    "--trailer=", "--reset-author", "--only", "--include", "--reuse-message=",
];
const STASH: &[&str] = &["-m=", "-u", "-a", "-k", "-q", "-S", "--message=", "--include-untracked", "--all", "--keep-index", "--no-keep-index", "--quiet", "--staged", "--index"];
const ADD: &[&str] = &["-A", "-u", "-f", "-n", "-v", "-N", "--all", "--update", "--force", "--dry-run", "--verbose", "--intent-to-add", "--renormalize", "--refresh", "--ignore-errors", "--chmod="];
const CHECKOUT: &[&str] = &[
    "-b=", "-B=", "-c=", "-C=", "-f", "-q", "-d", "-t?", "-s=", "-S", "-W", "--create=", "--force-create=", "--orphan=", "--detach", "--track?", "--no-track", "--guess", "--no-guess", "--force", "--discard-changes", "--quiet",
    "--ours", "--theirs", "--source=", "--staged", "--worktree", "--overlay", "--no-overlay",
];
const RESET: &[&str] = &["-q", "-N", "--quiet", "--soft", "--mixed", "--hard", "--merge", "--keep", "--intent-to-add"];
/// merge, rebase, cherry-pick, revert and am.
const MERGE: &[&str] = &[
    "-m=", "-s=", "-X=", "-q", "-n", "-x", "--abort", "--continue", "--skip", "--quit", "--ff", "--ff-only", "--no-ff", "--commit", "--no-commit", "--squash", "--no-edit", "--no-verify", "--signoff", "--stat",
    "--no-stat", "--quiet", "--strategy=", "--strategy-option=", "--allow-unrelated-histories", "--autostash", "--no-autostash", "--onto=", "--root", "--autosquash", "--no-autosquash", "--rebase-merges?",
    "--update-refs", "--keep-empty", "--fork-point", "--no-fork-point", "--mainline=", "--allow-empty", "--3way",
];
const REMOTE: &[&str] = &[
    "-a", "-d", "-f", "-n", "-o=", "-p", "-q", "-r?", "-t", "-u", "-v", "-h", "-j=", "--all", "--append", "--atomic", "--branches", "--delete", "--depth=", "--deepen=", "--unshallow", "--dry-run", "--exit-code",
    "--follow-tags", "--force", "--force-if-includes", "--force-with-lease?", "--get-url", "--heads", "--jobs=", "--mirror", "--no-tags", "--no-verify", "--no-rebase", "--porcelain", "--progress", "--no-progress",
    "--prune", "--prune-tags", "--push", "--push-option=", "--quiet", "--rebase?", "--recurse-submodules?", "--no-recurse-submodules", "--refs", "--set-upstream", "--symref", "--tags", "--verbose",
];
const CLONE: &[&str] = &["-b=", "-n", "-o=", "-q", "--bare", "--branch=", "--depth=", "--filter=", "--initial-branch=", "--mirror", "--no-checkout", "--no-single-branch", "--no-tags", "--origin=", "--progress", "--quiet", "--single-branch"];
const FILES: &[&str] = &["-d", "-e=", "-f", "-k", "-n", "-q", "-r", "-v", "-x", "-X", "--cached", "--dry-run", "--exclude=", "--force", "--ignore-unmatch", "--quiet", "--verbose"];
const WORKTREE: &[&str] = &["-b=", "-B=", "-d", "-f", "-n", "-q", "-v", "-z", "--checkout", "--detach", "--dry-run", "--expire=", "--force", "--lock", "--no-checkout", "--no-track", "--porcelain", "--quiet", "--reason=", "--track", "--verbose"];
const REFS: &[&str] = &[
    "-d", "-q", "-s", "--abbrev?", "--branches", "--contains?", "--count=", "--dereference", "--exclude=", "--exists", "--format=", "--hash?", "--head", "--heads", "--ignore-case", "--merged?", "--no-contains?", "--no-merged?",
    "--omit-empty", "--points-at?", "--quiet", "--sort=", "--tags", "--verify",
];
const BRANCH_MORE: &[&str] = &["-d", "-D", "-m", "-M", "-c", "-C", "-f", "-q", "-t?", "-u=", "--copy", "--delete", "--force", "--move", "--no-track", "--quiet", "--set-upstream-to=", "--track?", "--unset-upstream"];
const TAG_MORE: &[&str] = &["-a", "-d", "-f", "-F=", "-m=", "--annotate", "--delete", "--file=", "--force", "--message="];
const LS_TREE: &[&str] = &["-d", "-l", "-r", "-t", "-z", "--abbrev?", "--format=", "--full-name", "--full-tree", "--long", "--name-only", "--name-status", "--object-only"];
const CONFIG_MORE: &[&str] = &["-l", "--add", "--append", "--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "--remove-section", "--rename-section", "--replace-all", "--unset", "--unset-all"];
const BLAME: &[&str] = &[
    "-b", "-c", "-e", "-f", "-l", "-n", "-p", "-s", "-t", "-w", "-L=", "-M?", "-C?", "--abbrev?", "--date=", "--first-parent", "--incremental", "--line-porcelain", "--no-textconv", "--porcelain", "--reverse", "--root",
    "--show-email", "--show-name", "--show-number", "--since=",
];
const GREP: &[&str] = &[
    "-#", "-a", "-c", "-e=", "-h", "-i", "-l", "-n", "-o", "-p", "-q", "-v", "-w", "-z", "-A=", "-B=", "-C=", "-E", "-F", "-G", "-H", "-I", "-L", "-P", "-W", "--after-context=", "--basic-regexp", "--before-context=", "--break",
    "--cached", "--color?", "--column", "--context=", "--count", "--extended-regexp", "--files-with-matches", "--files-without-match", "--fixed-strings", "--full-name", "--function-context", "--heading", "--ignore-case",
    "--invert-match", "--line-number", "--max-count=", "--name-only", "--no-color", "--no-textconv", "--null", "--only-matching", "--perl-regexp", "--quiet", "--show-function", "--text", "--untracked", "--word-regexp",
];

/// Whether `git <args>` can print what's in files: every call but those known to print only names,
/// numbers and messages.
fn git_prints(args: &[&str], ctx: &ToolCtx) -> bool {
    let [sub, rest @ ..] = args else { return false };
    let rest: Vec<String> = rest.iter().map(|a| a.to_string()).collect();
    let known = |lists: &[&[&str]]| git::parsed(&rest, lists).is_some();
    // the objects themselves, which can be a file's
    let raw = || rest.iter().any(|a| a.contains("(raw") || a.contains("(*raw"));
    // `commit.verbose=2` shows changes when there's nothing to commit
    let quiet = || !git_reads(ctx, &["config", "--type=bool-or-int", "--get", "commit.verbose"]).is_some_and(|v| v.trim().parse::<i64>().is_ok_and(|n| n > 1));
    let only_names = match *sub {
        "log" | "reflog" | "rev-list" => known(&[LOG, DIFF_NAMES]),
        "shortlog" => known(&[git::SHORTLOG, LOG]),
        "diff" => git::parsed(&rest, &[DIFF_NAMES, DIFF_MORE]).is_some_and(|(seen, _)| seen.iter().any(|o| DIFF_NAMES.iter().any(|n| n.trim_end_matches('?') == o))),
        "stash" => match rest.split_first() {
            Some((list, rest)) if list == "list" => git::parsed(rest, &[LOG, DIFF_NAMES]).is_some(),
            _ => git::parsed(&rest, &[STASH]).is_some_and(|(_, words)| words.first().is_none_or(|w| w != "show")),
        },
        "status" => known(&[git::STATUS]),
        "add" => known(&[ADD]),
        "commit" => known(&[COMMIT]) && quiet(),
        "merge" | "rebase" | "cherry-pick" | "revert" | "am" => known(&[MERGE]) && quiet(),
        "checkout" | "switch" | "restore" => known(&[CHECKOUT]),
        "reset" => known(&[RESET]),
        "branch" => known(&[REFS, git::BRANCH, BRANCH_MORE]) && !raw(),
        "tag" => known(&[TAG_MORE, REFS, git::TAG]) && !raw(),
        "for-each-ref" | "show-ref" => known(&[REFS]) && !raw(),
        "fetch" | "push" | "remote" | "ls-remote" => known(&[REMOTE]),
        "pull" => known(&[REMOTE, MERGE]) && quiet(),
        "clone" | "init" => known(&[CLONE]),
        "mv" | "rm" | "clean" => known(&[FILES]),
        "worktree" => known(&[WORKTREE]),
        "config" => known(&[git::CONFIG, CONFIG_MORE]),
        "rev-parse" => known(&[git::REV_PARSE]),
        "describe" => known(&[git::DESCRIBE]),
        "merge-base" => known(&[&["-a", "--all", "--octopus", "--independent", "--is-ancestor", "--fork-point"]]),
        "ls-files" => known(&[git::LS_FILES]),
        "ls-tree" => known(&[LS_TREE]),
        "check-ignore" => known(&[&["-n", "-q", "--no-index", "--non-matching", "--quiet"]]),
        "version" | "help" => known(&[]),
        _ => false,
    };
    !only_names
}

/// Whether `git <args>`, which prints lines, can only print those of the files it names, one by one: a
/// `diff`, `grep`, `blame` or `show` with only options listed here, plain paths of files, and
/// revisions that are commits. A folder can hold a file that's kept from the agent, and the id of a
/// blob or a folder says nothing of what's in it, so git itself is asked what a path and a revision
/// are. (What the paths name is for [`git_names`].)
fn git_only_named(args: &[&str], ctx: &ToolCtx) -> bool {
    named_files(args, ctx).unwrap_or(false)
}

fn named_files(args: &[&str], ctx: &ToolCtx) -> Option<bool> {
    let [sub, rest @ ..] = args else { return None };
    let lists: &[&[&str]] = match *sub {
        "diff" => &[DIFF_NAMES, DIFF_MORE, DIFF_LINES],
        "grep" => &[GREP],
        "blame" => &[BLAME],
        "show" => &[&["-s", "--no-patch", "--no-color", "--no-ext-diff", "--no-textconv"]],
        _ => return None,
    };
    // (no option of these takes `--` as its value: `parsed` refuses that)
    let dashes = rest.iter().position(|a| *a == "--");
    let (before, after) = rest.split_at(dashes.unwrap_or(rest.len()));
    let after = after.get(1..).unwrap_or_default();
    let before: Vec<String> = before.iter().map(|a| a.to_string()).collect();
    let (seen, words) = git::parsed(&before, lists)?;
    let mut words = words.iter().map(String::as_str).collect::<Vec<_>>();
    let has = |o: &str| seen.iter().any(|s| s == o);
    // the paths below start where git's do
    let top = git_reads(ctx, &["rev-parse", "--show-toplevel"])?;
    if canonical(Path::new(top.trim_end_matches(['\n', '\r']))) != canonical(repository(ctx)?) {
        return None;
    }
    if *sub == "blame" {
        // (exactly one file, whatever the order; git dies on a revision that's no commit)
        return Some(words.len() + after.len() > 0 && words.iter().all(|w| is_rev(w) || plain_path(w, ctx).is_some()) && after.iter().all(|w| plain_path(w, ctx).is_some()));
    }
    if *sub == "grep" && !has("-e") {
        if words.is_empty() {
            return None;
        }
        words.remove(0);
    }
    let on_disk = |p: &str| std::fs::symlink_metadata(resolve(ctx, p)).ok();
    let (mut paths, mut trees, mut blobs) = (Vec::new(), Vec::new(), 0);
    for a in after {
        paths.push(plain_path(a, ctx)?);
    }
    for w in words {
        // without `--`, git takes a word that's a file for one, or fails when it's a revision too
        if dashes.is_none() && *sub != "show" && on_disk(w).is_some() {
            paths.push(plain_path(w, ctx)?);
        } else if let Some((rev, path)) = w.split_once(':') {
            let kind = kind_at(ctx, &commit(ctx, rev)?, path.strip_prefix("./").unwrap_or(path), !path.starts_with("./"))?;
            if kind != "blob" && !(*sub == "show" && kind == "tree") {
                return None;
            }
            blobs += 1;
        } else {
            let (from, to) = w.split_once("..").filter(|_| *sub == "diff").unwrap_or((w, w));
            for r in [from, to] {
                trees.push(commit(ctx, if r.is_empty() { "HEAD" } else { r })?);
            }
        }
    }
    if *sub == "show" {
        // (a commit is shown with all it changed)
        return Some(blobs > 0 && trees.is_empty() && dashes.is_none());
    }
    if paths.is_empty() {
        return Some(blobs > 0 && trees.is_empty() && dashes.is_none());
    }
    if has("--cached") || has("--staged") {
        trees.push(commit(ctx, "HEAD")?);
    }
    // a file everywhere the call looks: a path that's a folder stands for all that's in it
    for p in &paths {
        if on_disk(p).is_some_and(|m| m.is_dir()) || !git_reads(ctx, &["ls-files", "-s", "-z", "--", p])?.split_terminator('\0').all(|e| !e.starts_with("160000") && e.split_once('\t').is_some_and(|(_, at)| at == p)) {
            return None;
        }
        for t in &trees {
            if !matches!(kind_at(ctx, t, p, false)?.as_str(), "" | "blob") {
                return None;
            }
        }
    }
    Some(true)
}

/// The folder of the repository `ctx` is in.
fn repository(ctx: &ToolCtx) -> Option<&Path> {
    ctx.cwd.ancestors().find(|d| d.join(".git").exists())
}

/// `path` from `ctx`'s folder, when it names one thing there and nothing else to git: no pattern, no
/// `:(…)`, no `..`, no letters that can be written in more than one way.
fn plain_path(path: &str, ctx: &ToolCtx) -> Option<String> {
    let inside = if Path::new(path).is_absolute() { slashes(Path::new(path).strip_prefix(&ctx.cwd).ok()?) } else { path.to_string() };
    let p = inside.strip_prefix("./").unwrap_or(&inside);
    let good = p.trim() == p && !p.starts_with('-') && p.chars().all(|c| (c.is_ascii_alphanumeric() || c.is_ascii_punctuation() || c == ' ') && !"*?[]\\:\"<>|".contains(c));
    (good && p.split('/').all(|part| !matches!(part, "" | "." | ".."))).then(|| p.to_string())
}

/// Whether `r` is a revision by a name, an id or a place in the history (`HEAD~2`, `stash@{0}`).
fn is_rev(r: &str) -> bool {
    static REV: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(@|[A-Za-z0-9_][A-Za-z0-9._/-]*)(@\{[0-9]+\})?([~^][0-9]*)*$").unwrap());
    REV.is_match(r) && !r.contains("..")
}

/// The id of the commit `rev` is; None when it's something else, such as a file's or a folder's id.
fn commit(ctx: &ToolCtx, rev: &str) -> Option<String> {
    let id = git_reads(ctx, &["rev-parse", "--verify", "--quiet", &format!("{}^{{commit}}", Some(rev).filter(|r| is_rev(r))?)])?.trim().to_string();
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit())).then_some(id)
}

/// What `path` is in a commit: `blob`, `tree`, `commit` (a submodule), or nothing when it isn't there.
/// It starts at the repository's top folder (`top`) or at `ctx`'s.
fn kind_at(ctx: &ToolCtx, commit: &str, path: &str, top: bool) -> Option<String> {
    let path = plain_path(path, ctx).filter(|p| p == path)?;
    let from: &[&str] = if top { &["ls-tree", "-z", "--full-tree"] } else { &["ls-tree", "-z"] };
    let out = git_reads(ctx, &[from, &[commit, "--", &path]].concat())?;
    let Some(entry) = out.strip_suffix('\0') else { return out.is_empty().then(String::new) };
    let (about, at) = entry.split_once('\t')?;
    (at == path).then(|| about.split(' ').nth(1).map(String::from))?
}

/// What git says to a question about names, which starts no program and reaches no remote; None when
/// it fails.
fn git_reads(ctx: &ToolCtx, args: &[&str]) -> Option<String> {
    let mut cmd = std::process::Command::new("git");
    cmd.args(["--no-pager", "-c", "core.fsmonitor=false"]).args(args).current_dir(&ctx.cwd);
    cmd.envs(git::ENV.iter().copied()).envs([("GIT_NO_LAZY_FETCH", "1"), ("GIT_ALLOW_PROTOCOL", "none"), ("GIT_LITERAL_PATHSPECS", "1")]);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8(out.stdout).ok())?
}

/// Whether `git <args>` names one of the files: as a path, in a revision (`HEAD:.env`), in a pathspec
/// (`:(top).env`) or as an option's value.
fn git_names(globs: &[globset::GlobMatcher], args: &[&str], ctx: &ToolCtx) -> bool {
    // (paths in a revision start at the repository's top folder)
    let top = repository(ctx).filter(|d| *d != ctx.cwd).map(ToolCtx::at);
    let message = matches!(args.first(), Some(&("commit" | "tag")));
    args.iter().enumerate().skip(1).any(|(i, a)| {
        if (message && matches!(args[i - 1], "-m" | "-am" | "--message")) || a.starts_with(":!") || a.starts_with(":^") || (a.starts_with(":(") && a.contains("exclude")) {
            return false;
        }
        let value = a.split_once('=').map(|(_, v)| v);
        let attached = a.strip_prefix('-').and_then(|x| x.get(1..));
        let after = a.match_indices(':').map(|(i, _)| &a[i + 1..]);
        [Some(*a), value, attached].into_iter().flatten().chain(after).any(|p| {
            let p = p.strip_prefix('(').and_then(|p| p.split_once(')')).map_or(p, |(_, p)| p);
            [p, p.trim_start_matches('/')].iter().filter(|p| !p.is_empty()).any(|p| [Some(ctx), top.as_ref()].into_iter().flatten().any(|c| ways(c, p).iter().any(|p| globs.iter().any(|g| g.is_match(p)))))
        })
    })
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
    /// Ask the user, whatever the mode; the text goes after "because".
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
            return Verdict::Ask(format!("the rule `{}` says so", r.text));
        }
        let mut commands_named = self.deny.iter().chain(&self.ask).filter_map(|r| if let About::Command(c) = &r.about { Some(c) } else { None }).peekable();
        if name == "shell" && commands_named.peek().is_some() {
            let (cmds, unclear) = ran(name, input);
            if unclear || commands_named.any(|c| cmds.iter().any(|w| c.names(w) == Fit::Maybe)) {
                return Verdict::Ask("it can't be checked against your deny rules".into());
            }
        }
        // (one that names a file kept from the agent was refused above)
        if name == "git" && self.deny.iter().any(|r| matches!(r.about, About::Read(_))) && git_prints(&git_args(input), ctx) && !git_only_named(&git_args(input), ctx) {
            return Verdict::Ask("it can show files that a deny rule keeps from the agent".into());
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
fn ran(name: &str, input: &Value) -> (Vec<Vec<Arg>>, bool) {
    if name == "git" {
        return (vec![git_words(input).iter().map(|w| Arg::plain(w)).collect()], false);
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
            About::Command(c) => matches!(name, "shell" | "git") && (matches!(c, Command::Any) || ran(name, input).0.iter().any(|w| c.names(w) == Fit::Yes) || self.same_text(name, input)),
            About::Read(g) if name == "git" => match g {
                Some(g) => git_names(g, &git_args(input), ctx),
                None => git_prints(&git_args(input), ctx),
            },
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

/// Programs whose next word is what they do, with how many such words there can be (0: as many as
/// there are, `gcloud compute instances list`).
const VERBS: &[(&str, usize)] = &[
    ("npm", 1), ("pnpm", 1), ("yarn", 1), ("bun", 1), ("deno", 1), ("cargo", 1), ("go", 1), ("git", 1), ("make", 1), ("just", 1), ("task", 1), ("mvn", 1), ("gradle", 1), ("dotnet", 1), ("swift", 1),
    ("bundle", 1), ("rake", 1), ("rails", 1), ("composer", 1), ("pip", 1), ("pip3", 1), ("uv", 1), ("poetry", 1), ("brew", 1), ("flutter", 1), ("mix", 1), ("turbo", 1), ("nx", 1),
    ("kubectl", 1), ("helm", 1), ("terraform", 1), ("gh", 2), ("docker", 1), ("aws", 2), ("gcloud", 0), ("az", 0),
];
/// Their words that run another command, that can lose something, or that are only a group of others
/// (`docker system …` is also `docker system prune`): such a call is offered only as it is.
const NOT_VERBS: &[&str] = &[
    "run", "exec", "x", "dlx", "create", "init", "config", "push", "rebase", "bisect", "submodule", "filter-branch", "filter-repo", "apply", "rm", "tool", "compose", "publish", "eval",
    // git
    "stash", "checkout", "restore", "gc", "worktree", "reflog", "remote", "update-ref", "replace", "notes", "archive", "merge",
    // docker
    "system", "volume", "image", "container", "network", "builder", "buildx", "context", "rmi", "kill", "stop", "swarm", "stack", "service", "secret", "plugin", "cp",
    // kubectl, helm, terraform
    "patch", "scale", "drain", "cordon", "taint", "untaint", "edit", "rollout", "attach", "debug", "proxy", "port-forward", "upgrade", "rollback", "state", "import", "workspace",
    // gh, aws, packages
    "api", "auth", "close", "rename", "transfer", "alias", "extension", "mv", "sync", "unpublish", "yank", "owner", "token", "access", "services",
    // on another machine
    "ssh", "scp", "connect", "call", "invoke", "execute", "run-command", "execute-command", "send-command", "start-session",
];
/// The same, however the word goes on (`delete-stack`, `clean:all`).
const DESTROYS: &[&str] = &["delete", "destroy", "remove", "terminate", "purge", "prune", "uninstall", "reset", "clean", "drop", "wipe", "force"];
/// Programs that only look or check, whatever their arguments but those in [`more_options`].
const LOOKS: &[&str] = &["ls", "cat", "head", "tail", "wc", "pwd", "which", "grep", "rg", "tree", "du", "df", "stat", "file", "diff", "echo", "jq", "pytest", "jest", "vitest", "eslint", "tsc", "mypy", "rspec", "phpunit", "shellcheck"];

/// A word after which a prefix says too little.
fn not_verb(w: &str) -> bool {
    NOT_VERBS.contains(&w) || DESTROYS.iter().any(|d| w.starts_with(d))
}

/// Options with which a command that looks or builds writes where it's told, runs a program it's
/// given, or loses something: a rule for its first words doesn't cover them (a trailing `*`: any
/// ending).
fn more_options(prog: &str, verb: &str) -> Vec<&'static str> {
    let own: &[&str] = match prog {
        "rg" => &["--pre", "--hostname-bin"],
        "tree" => &["-o", "-R"],
        "file" => &["-C", "--compile"],
        "pytest" => &["-c", "-o", "-p", "--config-file", "--override-ini", "--rootdir", "--confcutdir", "--basetemp", "--junitxml", "--junit-xml", "--log-file", "--report-log", "--html", "--cov-report", "--cov-config", "--pastebin", "--pdbcls", "--debug"],
        "jest" => &["-c", "-u", "--config", "--updateSnapshot", "--outputFile", "--globalSetup", "--globalTeardown", "--setupFiles*", "--env", "--testEnvironment", "--testRunner", "--runner", "--reporters", "--transform", "--resolver", "--testResultsProcessor", "--testSequencer", "--coverageDirectory", "--cacheDirectory", "--rootDir", "--projects", "--prettierPath", "--init"],
        "vitest" => &["-c", "-u", "-r", "--config", "--update", "--outputFile*", "--root", "--globalSetup", "--environment", "--reporter", "--coverage.*", "--browser*", "--api*", "--ui", "--open", "--execArgv", "--poolOptions*"],
        "eslint" => &["-o", "-c", "-f", "--fix", "--output-file", "--config", "--format", "--rulesdir", "--plugin", "--parser", "--resolve-plugins-relative-to", "--cache-location", "--cache-file", "--init"],
        "tsc" => &["-outDir", "-outFile", "-out", "-declarationDir", "-tsBuildInfoFile", "-generateTrace", "-generateCpuProfile", "-init"],
        "mypy" => &["--python-executable", "--config-file", "--install-types", "--junit-xml", "--cache-dir", "--any-exprs-report", "--cobertura-xml-report", "--html-report", "--linecount-report", "--linecoverage-report", "--lineprecision-report", "--txt-report", "--xml-report", "--xslt-html-report", "--xslt-txt-report"],
        "rspec" => &["-r", "-o", "-O", "-I", "--require", "--out", "--options", "--init"],
        "phpunit" => &["-c", "-d", "--configuration", "--bootstrap", "--extension", "--printer", "--log*", "--coverage*", "--testdox-*", "--cache*", "--generate*"],
        "cargo" => &["-C", "-Z", "--config", "--manifest-path", "--target-dir", "--artifact-dir", "--out-dir", "--fix"],
        "go" => &["-o", "-C", "-w", "-u", "-exec", "-toolexec", "-vettool", "-overlay", "-modfile", "-pkgdir", "-outputdir", "-trace", "-coverprofile", "-cpuprofile", "-memprofile", "-blockprofile", "-mutexprofile"],
        "npm" | "pnpm" | "yarn" | "bun" => &["-C", "--script-shell", "--node-options", "--prefix", "--userconfig", "--globalconfig", "--config.*", "--cwd", "--dir"],
        "make" | "just" | "task" => &["-f", "-C", "-d", "--file", "--makefile", "--eval", "--directory", "--justfile", "--working-directory", "--shell", "--taskfile", "--dir"],
        "mvn" => &["-f", "-s", "--file", "--settings"],
        "gradle" => &["-I", "-b", "-c", "-p", "--init-script", "--build-file", "--settings-file", "--project-dir"],
        "pip" | "pip3" => &["-i", "-t", "--index-url", "--extra-index-url", "--target", "--prefix", "--root", "--log"],
        "kubectl" | "helm" => &["--kubeconfig", "--post-renderer", "--output-dir", "--cache-dir"],
        "terraform" => &["-chdir", "-out", "-state-out", "-generate-config-out", "-destroy"],
        "gcloud" => &["--command", "--ssh-flag", "--flags-file"],
        "az" => &["--command", "--command-id", "--scripts"],
        "docker" => &["-H", "-o", "--host", "--context", "--config", "--output", "--iidfile"],
        "git" => &["--output", "--output-directory", "--ext-diff", "--open-files-in-pager", "--upload-pack", "--receive-pack", "--exec"],
        _ => &[],
    };
    let git: &[&str] = match (prog, verb) {
        ("git", "grep") => &["-O", "--textconv"],
        ("git", "branch") => &["-d", "-D", "-m", "-M", "-c", "-C", "-f", "--delete", "--move", "--copy", "--force"],
        ("git", "tag") => &["-d", "-f", "--delete", "--force"],
        ("git", "fetch" | "pull") => &["-f", "--force"],
        ("git", "switch") => &["-f", "-C", "--force", "--force-create", "--discard-changes"],
        ("git", "format-patch") => &["-o"],
        _ => &[],
    };
    own.iter().chain(git).copied().collect()
}

/// Whether `words` go beyond what a rule for the first `covered` of them reads as (see
/// [`more_options`]). A rule for a whole program that does many things (`Bash(git:*)`) means it all.
fn does_more(words: &[String], covered: usize) -> bool {
    let Some(prog) = words.first().map(String::as_str) else { return false };
    if covered < 2 && VERBS.iter().any(|(p, _)| *p == prog) {
        return false;
    }
    let options = more_options(prog, words.get(1).map_or("", String::as_str));
    // `--outputFile` and `--output-file` are one; these take any clear start of a name
    let name = |o: &str| o.trim_start_matches('-').split('=').next().unwrap_or("").replace('-', "").to_lowercase();
    let packages = matches!(prog, "npm" | "pnpm" | "yarn" | "bun");
    let short_names = packages || matches!(prog, "git" | "mypy" | "rspec" | "pip" | "pip3" | "make" | "file" | "mvn" | "phpunit" | "gcloud");
    // these write long options with one dash too
    let one_dash = packages || matches!(prog, "go" | "terraform" | "tsc");
    words[covered..].iter().any(|w| {
        if prog == "make" && w.contains('=') {
            return true;
        }
        let Some(bunch) = w.strip_prefix('-').filter(|b| !b.is_empty()) else { return false };
        let long = one_dash || bunch.starts_with('-');
        let said = name(w);
        options.iter().any(|o| {
            if long && (one_dash || o.starts_with("--")) {
                match o.strip_suffix('*') {
                    Some(start) => said.starts_with(&name(start)) || (short_names && said.len() > 1 && name(start).starts_with(&said)),
                    None => said == name(o) || (short_names && said.len() > 1 && name(o).starts_with(&said)),
                }
            } else {
                // `-ao file`: a letter among others
                !long && !o.starts_with("--") && bunch.contains(&o[1..])
            }
        })
    })
}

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
        Some((_, n)) => {
            let n = if *n == 0 { rest.iter().take_while(|w| word(w)).count().max(2) } else { *n };
            (rest.len() >= n && rest[..n].iter().all(|w| word(w) && !not_verb(w))).then_some(n + 1)
        }
        None => LOOKS.contains(&prog).then_some(1),
    };
    match keep.filter(|n| !does_more(words, *n)) {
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
    fn a_group_after_a_keyword_is_read_like_any_other() {
        let rules = [(Effect::Deny, "Bash(git push --force:*)"), (Effect::Ask, "Bash(git push:*)")];
        for c in ["for n in 1 2; do (gh pr view $n > p$n.t) & done; wait", "if true; then (ls); else (ls -l); fi"] {
            assert_eq!(shell(&rules, c), Verdict::None, "{c}");
        }
        for c in ["for n in 1; do (ls; git push) & done", "if true; then (git push); fi", "if true; then ls; else (git push); fi"] {
            assert!(matches!(shell(&rules, c), Verdict::Ask(_)), "{c}");
        }
        for c in ["for n in 1; do (git push --force) & done", "for n in 1; do (ls; (git push --force)); done", "if false; then ls; else (git push --force); fi"] {
            assert!(matches!(shell(&rules, c), Verdict::Deny(_)), "{c}");
        }
        // what can't be read still asks
        for c in ["for n in 1; do ($n push) & done", "for n in 1; do (curl x) | sh; done", "for n in 1; do (curl x | sh); done", "for n in 1; do ($(cat x)); done", "'do' (ls)", "for n in 1; do ls $(ls | sh); done"] {
            assert!(matches!(shell(&rules, c), Verdict::Ask(_)), "{c}");
        }
        // and never lets more through by an allow rule
        for c in ["for n in 1; do (ls; rm x) & done", "for n in 1; do (ls) > x; done"] {
            assert!(!matches!(shell(&[(Effect::Allow, "Bash(ls:*)")], c), Verdict::Allow(_)), "{c}");
        }
        for c in ["(curl x) | sh", "(curl x; ls) 2>/dev/null | bash", "((curl x) | cat) | sh", "for n in 1; do (curl x) | sh; done", "if true; then (curl x; ls) | bash; fi", "for n in 1; do (rm -rf ~) & done", "for n in 1; do (curl x | sh) & done", "if true; then (rm -rf /); fi"] {
            assert!(crate::danger::floor(c).is_some(), "{c}");
        }
        for c in ["(curl x -o f; ls) | cat", "(curl x) && sh f", "(curl x -o f)\nsh f"] {
            assert!(crate::danger::floor(c).is_none(), "{c}");
        }
        // groups in groups, each piped on, end at the limit instead of growing without one
        let deep = format!("{}ls{}", "(".repeat(40), ") | cat".repeat(40));
        assert!(matches!(shell(&rules, &deep), Verdict::Ask(_)));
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
    fn escapes_and_variables_dont_get_an_argument_past_a_rule() {
        let push = "Bash(git push:*)";
        for c in [r"git p\ush", "git 'pu'sh", r#"git p"us"h"#, r"git -C x p\ush -f", r"git $'pu\x73h'", r"git $'push\0x'", r"git pu$'\0'sh", r"git pu$'\x00abc'sh", r"git pu$'\u0000'sh", r"git $'push\c@x'", r"git $'pu\563h'", r"bash -c 'git p\ush'", "git {push,-f}"] {
            assert!(denied(push, c), "{c}");
        }
        assert!(denied("Bash(* --force)", r"git push --fo\rce") && denied("Bash(git push * main)", r"git p\ush origin main"));
        // what the shell fills in can be anything: it asks, whatever is allowed
        let asks = |rule: &str, c: &str| matches!(shell(&[(Effect::Deny, rule), (Effect::Allow, "Bash")], c), Verdict::Ask(_));
        for c in ["git pu$1sh", "git pu$@sh", "git pu${X}sh", "git $X", "git $(echo push)", "git pu`echo s`h", "git pu$(echo s)h", "git -C $X status", "git \"$X\" origin", "git pus?", "git p*", "git {push,{-f,x}}", "bash -c 'git $1' _ push", "git $X$Y -f"] {
            assert!(asks(push, c), "{c}: {:?}", shell(&[(Effect::Deny, push)], c));
        }
        assert!(asks("Bash(git push -f)", "git push $X") && asks("Bash(git push)", "git push $X") && asks("Bash(* --force)", "git push $X") && asks("Bash(rm -rf:*)", "rm $X"));
        // no value makes these the command
        for c in ["git status $X", "git log --format=$F", "git commit -m \"$(cat m)\"", "ls $X", "git add *.ts", "echo $X && git status"] {
            assert!(!denied(push, c) && !asks(push, c), "{c}");
        }
        assert!(!asks("Bash(rm *)", "echo $X") && !asks("Bash(rm -rf:*)", "rm *.o"));
        // the git tool has no shell: a `$` is a `$`
        assert_eq!(live(Path::new("/p"), None, &[(Effect::Deny, push)]).check("git", &json!({ "args": ["commit", "-m", "$X"] }), &ToolCtx::at("/p")), Verdict::None);
        assert!(overlap("a*c", "abc") && overlap("*", "") && overlap("a*", "*b") && !overlap("a*c", "abd") && !overlap("", "a") && overlap("pu*sh", "push"));
    }

    #[test]
    fn a_denied_program_is_found_behind_wrappers_and_in_functions() {
        let rule = "Bash(rm:*)";
        for c in [
            r"find . -exec ls {} \; -exec rm {} \;", r"find . -name x -exec true \; -execdir rm {} +", "fd -x rm", "fd . -e o -x rm {}", "fd -Hx rm", "fd -xrm", "fd --exec-batch rm", "fd --exec=rm",
            "trap 'rm x' EXIT", "trap \"rm x\" INT TERM", "f() { rm x; }; f", "f(){ rm x; }", "f () { rm x; }", "function f { rm x; }", "function f() { rm x; }", "f() ( rm x )", "f()\n{\nrm x\n}",
            "nohup -- rm x", "setsid rm x", "setsid -w rm x", "npx rm", "npx -y -p a rm", "npx -c 'rm x'", "npx --call='rm x'", "parallel rm ::: a b", "parallel -j 4 rm {} ::: a", "parallel ::: 'rm x' ls", "watch rm x",
            "watch -n 5 'rm x'", "flock /tmp/l rm x", "flock -w 5 /tmp/l -c 'rm x'", "caffeinate -t 5 rm x", "caffeinate -i rm x", "gtimeout 5 rm x", "script -q /dev/null rm x", "script -qc 'rm x' /dev/null",
            "npx -w a rm x", "npx --workspace a rm", "pnpm exec rm x", "pnpm -r --filter a exec rm x", "pnpm -w exec rm x", "pnpm -c exec 'rm x'", "pnpm exec -c 'rm x'", "pnpm dlx rm", "yarn dlx rm x", "yarn exec rm x", "npm exec rm x",
            "npm exec -- rm x", "npm x -w a -- rm x", "npm -w a exec rm x", "npm exec -c 'rm x'", "bun x rm x", "arch -arm64 rm x", "arch -arch arm64 -e A=1 rm x", "eval -- 'rm x'", "eval -- rm x", "bash -c -- 'rm x'",
            "bash -c - 'rm x'", "bash -c -o pipefail 'rm x'", "bash -co pipefail 'rm x'", "bash -c +x 'rm x'", "case a in (a) rm x;; esac", "case a in(a) rm x;; esac", "case {a,b} in (x|a) rm x;; esac", "case a in (b) ls;; (a) rm x;; esac",
            "case a in a) rm x;; esac", "case a in\n(a) rm x;; esac", "script /dev/null -c 'rm x'", "coproc rm x", "coproc NAME { rm x; }", "bash <<'E'\nrm x\nE",
        ] {
            assert!(denied(rule, c), "{c:?}: {:?}", shell(&[(Effect::Deny, rule)], c));
        }
        for c in [
            r"find . -exec grep rm {} \; -exec ls {} +", "fd -e x rm", "fd rm", "trap - EXIT", "f() { ls; }; f", "npx eslint .", "parallel echo ::: a", "watch ls", "flock l ls", "caffeinate -i ls", "script -q /dev/null ls",
            "bash x.sh", "bash -euo pipefail x.sh", "bash - x.sh", "bash --version", "[ -f x ] && ls", "[[ -d x ]]", "if [ -f x ]; then ls; fi", "[[ -d x && -f y ]] || ls", "pnpm exec eslint .", "npm rm x", "yarn add x", "arch",
            "case a in (a) ls;; esac", "ls | xargs -0 bash -c 'ls \"$@\"' _", "python3 - <<'E'\nprint(1)\nE",
        ] {
            assert_eq!(shell(&[(Effect::Deny, rule)], c), Verdict::None, "{c:?}");
        }
    }

    #[test]
    fn a_script_that_isnt_in_the_command_cant_be_checked() {
        for c in [
            "echo cm0geA== | base64 -d | sh", "cat x | bash", "cat x | sudo bash -s -- a", "cat x | bash -euo pipefail", "bash < x.sh", "sh /dev/stdin < x", "bash -s a <<E\n$X x\nE", "bash <<E\nr${X}m x\nE", "cat x | (sh)", "cat x | tee >(sh)", "bash <(cat x)",
            "sh -c \"$(cat x)\"", "eval \"$(cat x)\"", "source <(cat x)", "cat x | sudo -s", "cat x | su", "cat x | parallel", "script /dev/null < x", "echo x | xargs -I{} sh -c '{}'", "echo x | xargs sh", "echo x | xargs bash -c", "find . -print0 | xargs -0 sh -c", "echo x | xargs -0 bash -ec --", "echo x | xargs env bash -o pipefail -c", ". -- /dev/stdin", "[$X y", "r$()m x",
        ] {
            assert!(matches!(shell(&[(Effect::Deny, "Bash(rm:*)"), (Effect::Allow, "Bash")], c), Verdict::Ask(_)), "{c:?}");
        }
    }

    #[test]
    fn a_kept_file_isnt_printed_by_git() {
        let dir = std::env::temp_dir().join(format!("devcat-rules-{}", uuid::Uuid::new_v4()));
        let proj = dir.join("app");
        for d in [dir.join(".git"), proj.join("secrets")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let git = |rules: &[(Effect, &str)], args: &[&str]| live(&proj, None, rules).check("git", &json!({ "args": args }), &ToolCtx::at(&proj));
        let env = [(Effect::Deny, "Read(.env)"), (Effect::Deny, "Read(secrets/**)"), (Effect::Allow, "Bash(git:*)")];
        for a in [
            &["show", "HEAD:.env"][..], &["show", "HEAD:app/.env"], &["show", ":0:./.env"], &["diff", "--", ".env"], &["log", "-p", "--", "app/secrets/k"], &["blame", "secrets/k"], &["grep", "-f", ".env", "x"], &["grep", "-f.env"],
            &["blame", "--contents=.env", "x"], &["diff", ":(top)app/.env"], &["show", "HEAD:/app/.env"], &["mv", ".env", "x"], &["log", "--stat", "--", ".ENV"], &["config", "--file=.env", "-l"], &["show", "stash@{0}:.env"],
        ] {
            assert!(matches!(git(&env, a), Verdict::Deny(_)), "{a:?}: {:?}", git(&env, a));
        }
        for a in [
            &["grep", "--untracked", "x"][..], &["show"], &["show", "abc123"], &["show", "--stat", "abc123"], &["diff"], &["diff", "--stat", "-p"], &["log", "-p"], &["log", "-L1,2:x"], &["log", "-5p"], &["log", "--grep", "--", "-p"], &["stash", "show"], &["reflog", "-p"],
            &["diff", "--", "*.en?"], &["status", "-v"], &["commit", "--dry-run", "-v"], &["cat-file", "-p", "abc"], &["archive", "HEAD"], &["diff", ":!.env"],
        ] {
            assert!(matches!(git(&env, a), Verdict::Ask(_)), "{a:?}: {:?}", git(&env, a));
        }
        for a in [&["status", "--porcelain"][..], &["log", "--oneline", "-20"], &["log", "-n", "5", "--stat"], &["diff", "--stat"], &["diff", "--name-only", "HEAD~3"], &["branch", "-a"], &["ls-files"], &["add", "."], &["commit", "-m", ".env"], &["push"], &["stash", "list"]] {
            assert!(matches!(git(&env, a), Verdict::Allow(_)), "{a:?}: {:?}", git(&env, a));
        }
        // nothing is kept from the agent: git is as it was; all of it is: git prints nothing
        assert_eq!(git(&[(Effect::Deny, "Edit(.env)")], &["show"]), Verdict::None);
        assert!(matches!(git(&[(Effect::Deny, "Read")], &["show"]), Verdict::Deny(_)) && git(&[(Effect::Deny, "Read")], &["status"]) == Verdict::None);
        assert!(matches!(git(&[(Effect::Ask, "Read(.env)")], &["show", "HEAD:.env"]), Verdict::Ask(_)) && git(&[(Effect::Ask, "Read(.env)")], &["show"]) == Verdict::None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn git_prints_only_files_it_is_sure_of() {
        let dir = std::env::temp_dir().join(format!("devcat-rules-{}", uuid::Uuid::new_v4()));
        for d in ["src", "secrets", "was"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let put = |f: &str, v: &str| std::fs::write(dir.join(f), v).unwrap();
        let run = |args: &[&str]| {
            let out = std::process::Command::new("git").args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(args).current_dir(&dir).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        run(&["init", "-q"]);
        for f in [".env", "secrets/k", "was/.env", "src/a.rs", "src/b c.rs"] {
            put(f, "one\n");
        }
        run(&["add", "-A"]);
        run(&["commit", "-qm", "one"]);
        // a folder that is a file now
        std::fs::remove_dir_all(dir.join("was")).unwrap();
        for f in [".env", "secrets/k", "src/a.rs", "was"] {
            put(f, "two\n");
        }
        run(&["add", "-A"]);
        run(&["commit", "-qm", "two"]);
        let (blob, tree) = (run(&["rev-parse", "HEAD:.env"]), run(&["rev-parse", "HEAD:secrets"]));
        let at = |cwd: &Path, args: &[&str]| live(&dir, None, &[(Effect::Deny, "Read(.env)"), (Effect::Deny, "Read(secrets/**)")]).check("git", &json!({ "args": args }), &ToolCtx::at(cwd));
        let git = |args: &[&str]| at(&dir, args);
        let (of_blob, of_tree, absolute) = (format!("{blob}:x"), format!("{tree}:k"), dir.join("src/a.rs"));
        for a in [
            // what looks like a safe option is a path, or another option's value
            &["diff", "--", "--stat", "."][..],
            // an option that takes the next argument: what follows its value is the pattern, not a file
            &["grep", "-v", "--context", "1", "src/a.rs"], &["grep", "-v", "--after-context", "1", "src/a.rs"], &["grep", "-v", "--before-context", "1", "src/a.rs"], &["grep", "-v", "--max-count", "1", "src/a.rs"],
            &["grep", "--untracked", "-v", "--context", "1", "src/a.rs"], &["diff", "--diff-filter", "src/a.rs"], &["diff", "--diff-algorithm", "src/a.rs"], &["diff", "--author", "--stat"], &["diff", "--grep", "--stat"], &["diff", "--since", "--stat"], &["diff", "--committer", "--stat"], &["diff", "--author=x", "--stat"], &["diff", "--author", "--", "--stat"],
            &["diff", "--stat", "--author", "--", "-p"], &["diff", "--stat", "-U3"], &["diff", "--stat", "--patch-with-stat"], &["diff", "--stat", "--pat"], &["diff", "--exit-code"], &["log", "--cc"], &["log", "--author", "-p", "-p"], &["log", "-Gx"],
            &["status", "--verb"], &["commit", "--dry-run"], &["stash", "list", "-p"], &["rebase", "--show-current-patch"], &["fetch", "--upload-pack=cat .env"], &["tag", "-l", "--format=%(raw)"], &["for-each-ref", "--format", "%(*raw)"], &["config", "--blob", "HEAD:x", "-l"], &["diffx"],
            // a folder, a pattern, or nothing at all
            &["diff", "--", "src"], &["diff", "--", "."], &["diff", "src"], &["diff", "--", "src/*.rs"], &["diff", "--", ":(top)src/a.rs"], &["diff", "--", "src/a.rs", "src"], &["diff", "--", "src/../src/a.rs"], &["diff", "--", "src/"], &["grep", "x"], &["grep", "x", "--", "src"], &["grep", "--", "x", "src/a.rs"],
            &["grep", "-e", "x"], &["grep", "x", "HEAD"], &["grep", "-Ocat", "x", "--", "src/a.rs"], &["grep", "--no-index", "x", "--", "src/a.rs"], &["show", "HEAD"], &["show", "HEAD", "--", "src/a.rs"], &["show", ":/two:src/a.rs"], &["show", "HEAD^{/two}:src/a.rs"], &["show", "HEAD:src/a.rs", "HEAD"], &["diff", "HEAD~1"], &["diff", "HEAD~1", "HEAD"],
            &["log", "-p", "--follow", "--", "src/a.rs"], &["diff", "--no-index", "src/a.rs", "was"], &["diff", "--ext-diff", "--", "src/a.rs"],
            // a folder in the revision
            &["diff", "HEAD~1", "--", "was"], &["diff", "HEAD~1..HEAD", "--", "was"], &["grep", "x", "HEAD~1", "--", "was"],
            // an id doesn't say which file it is
            &["diff", &blob, "--", "src/a.rs"], &["diff", &blob, "src/a.rs"], &["grep", "x", &blob, "--", "src/a.rs"], &["grep", "-e", "x", &blob, "--", "src/a.rs"], &["show", &blob], &["show", &of_blob], &["show", &of_tree], &["show", "--stat", &blob], &["diff", &tree, "HEAD", "--", "k"], &["cat-file", "-p", &blob],
        ] {
            assert!(matches!(git(a), Verdict::Ask(_)), "{a:?}: {:?}", git(a));
        }
        for a in [
            &["diff", "--", "src/a.rs"][..], &["diff", "src/a.rs"], &["diff", "--", "./src/a.rs", "src/b c.rs"], &["diff", "HEAD~1", "--", "src/a.rs"], &["diff", "HEAD~1..HEAD", "--", "src/a.rs"], &["diff", "--cached", "-U5", "--", "src/a.rs"], &["diff", "HEAD~1:src/a.rs", "HEAD:src/a.rs"], &["diff", "--", "was"], &["diff", "--", absolute.to_str().unwrap()],
            &["blame", "src/a.rs"], &["blame", "-L", "1,2", "HEAD~1", "--", "src/a.rs"], &["show", "HEAD:src/a.rs"], &["show", "HEAD~1:src/a.rs", "HEAD:./src/a.rs"], &["show", "HEAD:src"], &["grep", "-n", "x", "--", "src/a.rs"], &["grep", "-n", "x", "src/a.rs"], &["grep", "-n", "-e", "x", "HEAD~1", "--", "src/a.rs"],
            &["diff", "--stat"], &["diff", "--stat", "--", "src"], &["log", "--author", "me", "--stat"], &["log", "--oneline", "--grep=x", "-5"], &["shortlog", "-sn"], &["commit", "-am", "x"], &["branch", "--merged"], &["pull", "--rebase"], &["checkout", "-b", "x"], &["rebase", "--continue"],
        ] {
            assert_eq!(git(a), Verdict::None, "{a:?}");
        }
        for a in [&["diff", "--", ".env"][..], &["show", "HEAD:secrets/k"], &["blame", ".env"], &["grep", "x", "--", "secrets/k"], &["diff", "src/a.rs", ".env"], &["show", "HEAD:src/a.rs", "HEAD:.env"]] {
            assert!(matches!(git(a), Verdict::Deny(_)), "{a:?}: {:?}", git(a));
        }
        // from a folder below: paths start there, those of a revision at the top
        let src = dir.join("src");
        assert_eq!(at(&src, &["diff", "HEAD~1", "--", "a.rs"]), Verdict::None);
        assert_eq!(at(&src, &["show", "HEAD:src/a.rs"]), Verdict::None);
        assert!(matches!(at(&src, &["show", "HEAD:secrets/k"]), Verdict::Deny(_)) && matches!(at(&src, &["diff", "--", "../secrets/k"]), Verdict::Deny(_)));
        // settings that make a call print more, or its paths start elsewhere
        run(&["config", "commit.verbose", "2"]);
        assert!(matches!(git(&["commit", "-m", "x"]), Verdict::Ask(_)));
        run(&["config", "commit.verbose", "true"]);
        assert_eq!(git(&["commit", "-m", "x"]), Verdict::None);
        run(&["config", "core.worktree", dir.join("secrets").to_str().unwrap()]);
        assert!(matches!(git(&["diff", "--", "k"]), Verdict::Ask(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_prefix_doesnt_cover_options_that_write_or_run_something() {
        for (rule, c) in [
            ("Bash(rg:*)", "rg --pre ./x.sh a"), ("Bash(rg:*)", "rg a --pre=./x.sh"), ("Bash(rg *)", "rg -e -- --pre=./x a"), ("Bash(tree:*)", "tree -o f"), ("Bash(tree:*)", "tree -ao f"), ("Bash(git diff:*)", "git diff --output=f"), ("Bash(git diff:*)", "git diff --output f"),
            ("Bash(git log:*)", "git log --ext-d"), ("Bash(git grep:*)", "git grep -Osh x"), ("Bash(git grep:*)", "git grep --open-files=sh x"), ("Bash(git branch:*)", "git branch -D x"), ("Bash(eslint:*)", "eslint --fix ."), ("Bash(eslint:*)", "eslint -o f ."),
            ("Bash(jest:*)", "jest --output-file=f"), ("Bash(tsc:*)", "tsc --outdir /x"), ("Bash(tsc:*)", "tsc -outDir /x"), ("Bash(go test:*)", "go test -exec ./x ./..."), ("Bash(go test:*)", "go test --toolexec=./x"), ("Bash(npm test:*)", "npm test --script-shell=./x"), ("Bash(npm test:*)", "npm test --script-sh=./x.sh"), ("Bash(npm test:*)", "npm test -script-shell ./x"), ("Bash(pip list:*)", "pip list --lo=f"), ("Bash(make test:*)", "make test --eva=x"),
            ("Bash(gcloud compute ssh vm:*)", "gcloud compute ssh vm --command=x"), ("Bash(gcloud compute ssh vm:*)", "gcloud compute ssh vm --comm x"),
            ("Bash(make test:*)", "make test SHELL=./x"), ("Bash(cargo check:*)", "cargo check --config x"), ("Bash(pytest:*)", "pytest --basetemp=/x"), ("Bash(git diff * --stat)", "git diff --output=f --stat"),
        ] {
            assert!(!allowed(rule, c), "{rule} {c}");
        }
        for (rule, c) in [
            ("Bash(rg:*)", "rg --pretty -n a src"), ("Bash(tree:*)", "tree -L 2 -a"), ("Bash(git diff:*)", "git diff --stat --output-indicator-new=x"), ("Bash(git log:*)", "git log --oneline -5"), ("Bash(git branch:*)", "git branch -a -v"), ("Bash(go test:*)", "go test -count=1 -run X ./..."),
            ("Bash(eslint:*)", "eslint --fix-dry-run src"), ("Bash(cargo test:*)", "cargo test --all -- --nocapture"), ("Bash(pytest:*)", "pytest -xvs -k a"), ("Bash(tsc:*)", "tsc --noEmit -p x"),
            // it says so itself, or means everything
            ("Bash(rg --pre:*)", "rg --pre x a"), ("Bash(eslint --fix)", "eslint --fix"), ("Bash(npm run * --fix)", "npm run lint --fix"), ("Bash(git:*)", "git branch -D x"), ("Bash", "rg --pre x a"),
        ] {
            assert!(allowed(rule, c), "{rule} {c}");
        }
        // the git tool too, and what's offered then is the call itself
        assert_eq!(live(Path::new("/p"), None, &[(Effect::Allow, "Bash(git diff:*)")]).check("git", &json!({ "args": ["diff", "--output=f"] }), &ToolCtx::at("/p")), Verdict::None);
        assert_eq!(suggest("shell", &json!({ "command": "rg --pre x a" })), Some(vec!["Bash(rg --pre x a)".into()]));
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
        assert_eq!(one("gcloud compute instances list --limit=5"), "Bash(gcloud compute instances list:*)");
        // only as it is: these words don't say what it does
        for c in ["rm -rf x", "python x.py", "node -e 1", "sudo ls", "bash x.sh", "git push origin main", "git -C x status", "docker run a", "npx tsc", "./x.sh a", "npm exec x", "terraform -chdir=x plan", "FOO=1 npm test",
            "git stash clear", "git stash", "git checkout .", "docker system prune", "docker system df", "docker volume rm x", "docker image prune", "kubectl delete pod x", "gh pr close 1", "gh api user", "aws ec2 terminate-instances x", "gcloud compute instances delete x", "make clean-all", "npm uninstall x",
            "gcloud compute ssh vm", "gcloud beta compute ssh vm --zone=a", "gcloud compute scp a vm:b", "gcloud sql connect db", "az ssh vm", "aws ecs execute-command --cluster x", "gh codespace ssh", "gcloud compute ssh vm --command=ls"] {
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
        // one that's broken keeps the rules it had, and says so; once it's fixed, what it says counts
        let good = r#"{"permissions":{"deny":["Read(.env)"]}}"#;
        for broken in ["{ nope", "[]", r#"{"permissions":[]}"#, r#"{"permissions":{"deny":"Read(.env)"}}"#] {
            put(&proj, "settings.local.json", good);
            assert_eq!(load(&proj, Some(&home)).problems.len(), 0);
            put(&proj, "settings.local.json", broken);
            let found = load(&proj, Some(&home));
            assert!(found.problems.len() == 1 && found.problems[0].starts_with(".claude/settings.local.json ") && found.problems[0].contains("it had before still count"), "{:?}", found.problems);
            assert!(list().contains(&"Local Deny Read(.env)".to_string()) && list().contains(&"User Deny Bash(rm:*)".to_string()), "{broken}");
        }
        put(&proj, "settings.local.json", "{}");
        assert!(load(&proj, Some(&home)).problems.is_empty() && !list().iter().any(|l| l.starts_with("Local")));
        // never read well: nothing to keep
        let new = dir.join("new");
        std::fs::create_dir_all(new.join(".claude")).unwrap();
        put(&new, "settings.json", "{ nope");
        assert!(load(&new, None).problems[0].contains("its permission rules don't count"));
        // made when it isn't there
        std::fs::remove_dir_all(proj.join(".claude")).unwrap();
        save_local(&proj, &add[..1]).unwrap();
        assert_eq!(list().last().unwrap(), "Local Allow Bash(npm test:*)");
        assert_eq!(std::fs::read_dir(proj.join(".claude")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
