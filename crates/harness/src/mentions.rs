//! `@path` in a message: the files and folders the user names go to the model with the message, so it
//! needn't read them first. They're read by the chat's own `read` tool, so a folder is listed, a long
//! file is cut and a folder on an SSH host works the same. The user's permission rules hold: a file
//! they keep from the agent isn't read, nor is one that asks (the agent can ask for it). Nor is what
//! lies outside the chat's folder once links are followed: a pasted message can name any file.
use crate::rules::Verdict;
use crate::tools::{Tool, ToolCtx};
use serde_json::json;

/// Files read for one message, and how much of them in all.
const MAX_MENTIONS: usize = 20;
const MAX_CHARS: usize = 120_000;

/// What the mentions of a message bring.
#[derive(Debug, Default, PartialEq)]
pub struct Mentioned {
    /// For the model, with the message: one per file or folder.
    pub context: Vec<String>,
    /// For the user: what the agent didn't get, and why.
    pub kept_back: Vec<String>,
}

/// How a mentioned file's block starts (also how the log says that the model has seen it).
pub(crate) fn marker(path: &str) -> String {
    format!("<mentioned path=\"{path}\">")
}

/// Why the user's rules keep `path` from being read for them, if they do.
pub fn refused(path: &str, ctx: &ToolCtx) -> Option<String> {
    match ctx.rules.check("read", &json!({ "path": path }), ctx) {
        Verdict::Deny(rule) => Some(format!("your rule `{rule}` keeps it from the agent")),
        Verdict::Ask(why) => Some(format!("reading it asks first, because {why}")),
        _ => None,
    }
}

/// Why a mention of something outside the chat's folder stays behind.
const OUTSIDE: &str = "it's outside the chat's folder";

/// Whether `path` is there on this computer and, with links followed, outside the chat's folder.
/// What can't be told counts as outside.
pub fn leads_out(path: &str, ctx: &ToolCtx) -> bool {
    let at = crate::tools::resolve(ctx, path);
    at.exists() && !matches!((at.canonicalize(), ctx.cwd.canonicalize()), (Ok(at), Ok(root)) if at.starts_with(&root))
}

impl Mentioned {
    fn keep(&mut self, path: &str, why: &str) {
        self.kept_back.push(format!("@{path} wasn't given to the agent: {why}."));
        self.context.push(format!("The user mentioned @{path}, but it wasn't read for you: {why}."));
    }

    /// Keep back a mention that leads out of the chat's folder (for a folder on an SSH host, whose
    /// links only the host can follow: the caller finds these).
    pub fn keep_outside(&mut self, path: &str) {
        self.keep(path, OUTSIDE);
    }
}

/// Read what `paths` name (relative to the chat's folder) with `read`. Names that lead nowhere are
/// left out: `@` also starts a user's name or a decorator.
pub async fn read(paths: &[String], read: &dyn Tool, ctx: &ToolCtx) -> Mentioned {
    let mut out = Mentioned::default();
    let mut chars = 0;
    for (n, path) in paths.iter().enumerate() {
        let there = crate::tools::resolve(ctx, path).exists();
        if let Some(why) = refused(path, ctx).filter(|_| there) {
            out.keep(path, &why);
            continue;
        }
        // (a folder on an SSH host isn't on this computer: see `Mentioned::keep_outside`)
        if !ctx.cwd.to_string_lossy().starts_with("ssh://") && leads_out(path, ctx) {
            out.keep_outside(path);
            continue;
        }
        if n >= MAX_MENTIONS || chars >= MAX_CHARS {
            out.context.push(format!("The user mentioned @{path} too: read it yourself if you need it."));
            continue;
        }
        let got = read.run(json!({ "path": path }), ctx).await;
        // (a file that's there but can't be shown, such as a PDF: the model hears how to go about it.
        // On an SSH host an error may be either, so it goes unsaid)
        if got.is_error && !there {
            continue;
        }
        chars += got.content.len();
        out.context.push(format!("The user mentioned @{path}. This is what `read` gives for it now, so you needn't read it again:\n{}\n{}\n</mentioned>", marker(path), got.content));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Effect, Listed, LiveRules, Rules, Source};
    use crate::tools::fs::Read;

    #[tokio::test]
    async fn files_and_folders_go_with_the_message_but_not_what_the_rules_keep() {
        let dir = std::env::temp_dir().join(format!("devcat-mentions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        for (f, text) in [("README.md", "# Shop\n"), ("src/a.rs", "fn a() {}\n"), ("secret.txt", "hunter2"), ("ask.txt", "maybe")] {
            std::fs::write(dir.join(f), text).unwrap();
        }
        let rules = LiveRules::default();
        let listed = [(Effect::Deny, "Read(./secret.txt)"), (Effect::Ask, "Read(./ask.txt)")].map(|(effect, r)| Listed { rule: r.into(), effect, source: Source::Local });
        rules.set(Rules::new(&listed, &dir, None));
        let ctx = ToolCtx { rules, ..ToolCtx::at(&dir) };
        let names = ["README.md", "src", "someone", "secret.txt", "ask.txt"].map(String::from);
        let m = read(&names, &Read, &ctx).await;
        assert_eq!(m.context.len(), 4, "{m:?}");
        assert!(m.context[0].contains("<mentioned path=\"README.md\">") && m.context[0].contains("# Shop"));
        assert!(m.context[1].contains("a.rs"), "a folder is listed");
        assert!(!format!("{m:?}").contains("hunter2") && !format!("{m:?}").contains("maybe"));
        assert_eq!(m.kept_back.len(), 2);
        assert!(m.kept_back[0].starts_with("@secret.txt wasn't given to the agent: your rule"), "{:?}", m.kept_back);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn what_leads_outside_the_folder_stays_behind() {
        let dir = std::env::temp_dir().join(format!("devcat-mentions-{}", uuid::Uuid::new_v4()));
        let (proj, away) = (dir.join("proj"), dir.join("away"));
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::create_dir_all(&away).unwrap();
        std::fs::write(away.join("config"), "hunter2").unwrap();
        std::fs::write(proj.join("src/a.rs"), "fn a() {}").unwrap();
        std::os::unix::fs::symlink(away.join("config"), proj.join("link")).unwrap();
        std::os::unix::fs::symlink(&away, proj.join("linked")).unwrap();
        std::os::unix::fs::symlink("src/a.rs", proj.join("near")).unwrap();
        let absolute = away.join("config").to_string_lossy().into_owned();
        let names = ["../away/config", absolute.as_str(), "link", "linked/config", "..", "near", "src/a.rs", "../nothing"].map(String::from);
        let m = read(&names, &Read, &ToolCtx::at(&proj)).await;
        assert!(!format!("{m:?}").contains("hunter2"), "{m:?}");
        assert_eq!(m.kept_back.len(), 5, "{:?}", m.kept_back);
        assert!(m.kept_back.iter().all(|k| k.ends_with("it's outside the chat's folder.")));
        assert_eq!(m.context.iter().filter(|c| c.contains("fn a()")).count(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn many_or_large_files_are_left_for_the_agent_to_read() {
        let dir = std::env::temp_dir().join(format!("devcat-mentions-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let names: Vec<String> = (0..25).map(|i| format!("f{i}.txt")).collect();
        for n in &names {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        let m = read(&names, &Read, &ToolCtx::at(&dir)).await;
        assert_eq!(m.context.iter().filter(|c| c.contains("<mentioned")).count(), MAX_MENTIONS);
        assert!(m.context[24].contains("read it yourself"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
