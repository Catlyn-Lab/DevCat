//! The permission rules of DevCat Agent's chats (`devcat_harness::rules`): which ones count for a
//! chat, "always allow … in this project", and the Permissions dialog (`/permissions`).
//!
//! A project's files can come with a `git clone`, so an **allow** rule in them counts only once the
//! user accepted it for that folder (`agent-permissions.json` in DevCat's data folder); one added
//! here is accepted with it. Deny and ask rules, and the user's own file, always count. DevCat writes
//! only the project's `.claude/settings.local.json`.
use crate::error::{AppError, AppResult};
use devcat_harness::prompt::home_dir;
use devcat_harness::rules::{self, Effect, Listed, LiveRules, Rules, Source};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What a chat does with the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Use {
    /// None: a ghost chat (nothing of the user's), a folder on an SSH host (its files aren't here).
    #[default]
    Off,
    /// Only what refuses or asks: a scheduled or delegated task, a chat app's chat. Nobody at this
    /// computer started what they do.
    Strict,
    /// All of them; new ones can be saved.
    Full,
}

impl Use {
    pub fn of(ghost: bool, remote: bool, owner: &str) -> Use {
        if ghost || remote {
            Use::Off
        } else if owner == crate::agent::SCHEDULE || owner.starts_with("integration:") {
            Use::Strict
        } else {
            Use::Full
        }
    }
}

fn accepted_file() -> AppResult<PathBuf> {
    Ok(crate::agent::dir()?.parent().unwrap_or(crate::agent::dir()?).join("agent-permissions.json"))
}

/// The allow rules of its own files the user accepted, per folder.
struct Accepted(PathBuf);

/// One change at a time: each reads the file and writes it back.
static CHANGE: Mutex<()> = Mutex::new(());

impl Accepted {
    fn read(&self) -> Value {
        std::fs::read_to_string(&self.0).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}))
    }
    fn of(&self, cwd: &str) -> Vec<String> {
        self.read()["accepted"][crate::agent::folder_key(cwd)].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect()
    }
    fn change(&self, cwd: &str, rules: &[String], on: bool) -> AppResult<()> {
        let _one = CHANGE.lock();
        let mut now = self.of(cwd);
        now.retain(|r| !rules.contains(r));
        if on {
            now.extend(rules.iter().cloned());
        }
        let mut v = self.read();
        if !v["accepted"].is_object() {
            v["accepted"] = json!({});
        }
        v["accepted"][crate::agent::folder_key(cwd)] = json!(now);
        std::fs::write(&self.0, serde_json::to_string_pretty(&v).unwrap_or_default())?;
        Ok(())
    }
}

/// Whether a rule counts: an allow rule from the project's files only when it was accepted.
fn counts(l: &Listed, accepted: &[String]) -> bool {
    l.effect != Effect::Allow || l.source == Source::User || accepted.contains(&l.rule)
}

/// Read the rules for `cwd` again into `live`. Returns what to tell the user: files that couldn't be
/// read (the rules they had last still count), and how many allow rules wait for them.
pub fn refresh(live: &LiveRules, how: Use, cwd: &str) -> (Vec<String>, usize) {
    if how == Use::Off {
        return Default::default();
    }
    let accepted = accepted_file().map(|f| Accepted(f).of(cwd)).unwrap_or_default();
    refresh_with(live, how, Path::new(cwd), home_dir().as_deref(), &accepted)
}

fn refresh_with(live: &LiveRules, how: Use, cwd: &Path, home: Option<&Path>, accepted: &[String]) -> (Vec<String>, usize) {
    let found = rules::load(cwd, home);
    let on = found.rules.iter().filter(|l| counts(l, accepted) && (how == Use::Full || l.effect != Effect::Allow));
    live.set(Rules::new(on, cwd, home));
    let waiting = found.rules.iter().filter(|l| how == Use::Full && !counts(l, accepted) && rules::problem(&l.rule, l.effect).is_none()).count();
    (found.problems, waiting)
}

/// "Always allow … in this project": keep `new` in the project's local settings.
pub fn save(cwd: &str, new: &[String]) -> Result<(), String> {
    rules::save_local(Path::new(cwd), new)?;
    accepted_file().and_then(|f| Accepted(f).change(cwd, new, true)).map_err(|e| format!("Couldn't save the rule: {e}."))?;
    crate::agent::rules_changed(cwd);
    Ok(())
}

/// One line of the Permissions dialog.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleRow {
    rule: String,
    effect: Effect,
    /// "user", "project", "local", or "chat" (allowed in this chat only).
    source: &'static str,
    /// The file it's in, as shown.
    file: String,
    /// It counts: an allow rule from the project's files does once the user accepted it.
    on: bool,
    /// Why it does nothing here.
    problem: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    rules: Vec<RuleRow>,
    problems: Vec<String>,
    /// Why this chat has no rules, or not all of them.
    note: Option<&'static str>,
}

fn source_name(s: Source) -> &'static str {
    match s {
        Source::User => "user",
        Source::Project => "project",
        Source::Local => "local",
    }
}

/// The rules in effect for a chat, with where each is from.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_permissions(session_id: String) -> AppResult<Permissions> {
    let (cwd, how, live) = crate::agent::rules_of(&session_id)?;
    let chat = live.of_chat().into_iter().map(|rule| RuleRow { rule, effect: Effect::Allow, source: "chat", file: "This chat".into(), on: true, problem: None });
    let mut out = Permissions { rules: chat.collect(), problems: vec![], note: None };
    out.note = match how {
        Use::Full => None,
        Use::Strict => Some("Nobody at this computer started this chat's work, so allow rules don't count in it."),
        Use::Off => {
            out.note = Some("Permission files aren't used in this chat: what you always allow here is for this chat only.");
            return Ok(out);
        }
    };
    let accepted = Accepted(accepted_file()?).of(&cwd);
    let found = rules::load(Path::new(&cwd), home_dir().as_deref());
    out.problems = found.problems;
    out.rules.extend(found.rules.into_iter().map(|l| RuleRow {
        on: counts(&l, &accepted) && (how == Use::Full || l.effect != Effect::Allow),
        problem: rules::problem(&l.rule, l.effect),
        effect: l.effect,
        source: source_name(l.source),
        file: l.source.file().into(),
        rule: l.rule,
    }));
    Ok(out)
}

/// Change one rule of the Permissions dialog. `accept`: use an allow rule from the project's files;
/// `decline`: don't anymore; `remove`: take it out of the chat or the project's local settings.
#[cfg_attr(feature = "gui", tauri::command)]
pub async fn agent_permission_change(session_id: String, rule: String, effect: Effect, source: String, action: String) -> AppResult<()> {
    let (cwd, how, live) = crate::agent::rules_of(&session_id)?;
    if source == "chat" && action == "remove" {
        live.forget(&rule);
        return Ok(());
    }
    if how != Use::Full {
        return Err(AppError::msg("This chat doesn't change the project's permission rules."));
    }
    let accepted = Accepted(accepted_file()?);
    let one = [rule.clone()];
    let project = matches!(source.as_str(), "project" | "local");
    match action.as_str() {
        // only what's there to see: the rule as the file has it now
        "accept" if project && effect == Effect::Allow => {
            if !rules::load(Path::new(&cwd), None).rules.iter().any(|l| l.rule == rule && l.effect == effect && source_name(l.source) == source) {
                return Err(AppError::msg("That rule isn't in the file anymore."));
            }
            accepted.change(&cwd, &one, true)?;
        }
        "decline" if project && effect == Effect::Allow => accepted.change(&cwd, &one, false)?,
        "remove" if source == "local" => {
            rules::remove_local(Path::new(&cwd), effect, &rule).map_err(AppError::msg)?;
            // (the shared file may have the same one, accepted)
            if effect == Effect::Allow && !rules::load(Path::new(&cwd), None).rules.iter().any(|l| l.rule == rule && l.effect == effect) {
                accepted.change(&cwd, &one, false)?;
            }
        }
        _ => return Err(AppError::msg("That rule is changed in its own file.")),
    }
    crate::agent::rules_changed(&cwd);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use devcat_harness::rules::Verdict;
    use devcat_harness::tools::ToolCtx;

    #[test]
    fn a_projects_allow_rules_count_once_accepted_and_only_where_a_person_works() {
        let dir = std::env::temp_dir().join(format!("devcat-perms-{}", uuid::Uuid::new_v4()));
        let (proj, home) = (dir.join("proj"), dir.join("home"));
        for d in [&proj, &home] {
            std::fs::create_dir_all(d.join(".claude")).unwrap();
        }
        std::fs::write(home.join(".claude/settings.json"), r#"{"permissions":{"allow":["Bash(ls:*)"]}}"#).unwrap();
        std::fs::write(proj.join(".claude/settings.json"), r#"{"permissions":{"allow":["Bash(make:*)"],"deny":["Bash(rm:*)"]}}"#).unwrap();
        let live = LiveRules::default();
        let is = |c: &str| live.check("shell", &json!({ "command": c }), &ToolCtx::at(&proj));
        let accepted = Accepted(dir.join("agent-permissions.json"));
        let cwd = proj.to_string_lossy().into_owned();
        let refresh = |how| refresh_with(&live, how, &proj, Some(&home), &accepted.of(&cwd));

        assert_eq!(refresh(Use::Full), (vec![], 1));
        assert!(matches!(is("ls"), Verdict::Allow(_)) && matches!(is("rm x"), Verdict::Deny(_)));
        assert_eq!(is("make x"), Verdict::None, "a cloned repository can't allow itself");
        // accepted for this folder: it counts, in a new chat too
        accepted.change(&cwd, &["Bash(make:*)".into()], true).unwrap();
        assert_eq!(refresh(Use::Full), (vec![], 0));
        assert!(matches!(is("make x"), Verdict::Allow(_)));
        assert!(accepted.of("/another/folder").is_empty());
        // a task nobody started here: what refuses still does, nothing is allowed
        refresh(Use::Strict);
        assert!(is("make x") == Verdict::None && is("ls") == Verdict::None && matches!(is("rm x"), Verdict::Deny(_)));
        accepted.change(&cwd, &["Bash(make:*)".into()], false).unwrap();
        refresh(Use::Full);
        assert_eq!(is("make x"), Verdict::None);
        // a file someone broke meanwhile still refuses what it did, and the chat hears of it
        std::fs::write(proj.join(".claude/settings.json"), r#"{"permissions":{"deny":["Bash(rm:*)",]}}"#).unwrap();
        for how in [Use::Full, Use::Strict] {
            let (problems, _) = refresh(how);
            assert!(problems.len() == 1 && problems[0].contains(".claude/settings.json"), "{problems:?}");
            assert!(matches!(is("rm x"), Verdict::Deny(_)));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn which_chats_use_the_rules() {
        assert_eq!(Use::of(false, false, "desktop"), Use::Full);
        assert_eq!(Use::of(false, false, "a-phone"), Use::Full);
        assert_eq!(Use::of(false, false, crate::agent::SCHEDULE), Use::Strict);
        assert_eq!(Use::of(false, false, "integration:x"), Use::Strict);
        assert_eq!(Use::of(true, false, "desktop"), Use::Off);
        assert_eq!(Use::of(false, true, "desktop"), Use::Off);
    }
}
