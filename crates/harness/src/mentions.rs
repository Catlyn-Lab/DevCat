//! `@path` in a message: the files and folders the user names go to the model with the message, so it
//! needn't read them first. They're read by the chat's own `read` tool, so a folder is listed, a long
//! file is cut and a folder on an SSH host works the same. The user's permission rules hold: a file
//! they keep from the agent isn't read, nor is one that asks (the agent can ask for it).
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

/// Read what `paths` name (relative to the chat's folder) with `read`. Names that lead nowhere are
/// left out: `@` also starts a user's name or a decorator.
pub async fn read(paths: &[String], read: &dyn Tool, ctx: &ToolCtx) -> Mentioned {
    let mut out = Mentioned::default();
    let mut chars = 0;
    for (n, path) in paths.iter().enumerate() {
        let there = crate::tools::resolve(ctx, path).exists();
        if let Some(why) = refused(path, ctx).filter(|_| there) {
            out.kept_back.push(format!("@{path} wasn't given to the agent: {why}."));
            out.context.push(format!("The user mentioned @{path}, but it wasn't read for you: {why}."));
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
