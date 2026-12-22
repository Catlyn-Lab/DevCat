//! `devcat mcp sync | status | remove | off | on | config`: Sync MCP and the pause from a
//! terminal, for a computer without the window (`devcat serve` on a server). The same code as the
//! app's Sync MCP dialog (`mcp_sync.rs`).
use crate::error::AppResult;
use crate::mcp_sync::{self, Action, Plan};
use std::path::PathBuf;

const HELP: &str = "\
devcat mcp sync     Put DevCat's MCP server in every agent found, and keep it there (the open
                    DevCat or `devcat serve` repairs it). Agents switched off stay off; for an
                    agent installed later, run it again
devcat mcp status   What each agent's config has, and whether AI access is paused
devcat mcp remove   Take DevCat's server out of every agent and stop syncing
devcat mcp off      Pause AI access: every DevCat tool an agent calls is refused. An agent that
                    runs since before DevCat was updated must be restarted first
devcat mcp on       Resume it
devcat mcp config --agent <id>
                    Print the entry to paste into an agent: claude-code, codex, cursor, gemini,
                    command-code, opencode, claude-desktop, copilot, windsurf, cline, zed,
                    vscode (VS Code's user mcp.json) or other

  --data-dir <path>   DevCat's data folder (default: the app's)
  --home <path>       Look for the agents' settings here (default: your home folder)
";

pub(crate) fn is_command(a: &str) -> bool {
    matches!(a, "sync" | "status" | "remove" | "off" | "on" | "config")
}

pub fn main(args: &[String]) -> i32 {
    let command = args.first().map(String::as_str).unwrap_or("");
    let (mut data_dir, mut home, mut agent) = (None::<PathBuf>, None::<PathBuf>, None::<String>);
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let slot = match a.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return 0;
            }
            "--data-dir" | "--home" | "--agent" => a.as_str(),
            other => {
                eprintln!("Unknown option {other}\n\n{HELP}");
                return 2;
            }
        };
        let Some(v) = it.next() else {
            eprintln!("{slot} needs a value\n\n{HELP}");
            return 2;
        };
        match slot {
            "--data-dir" => data_dir = Some(v.into()),
            "--home" => home = Some(v.into()),
            _ => agent = Some(v.clone()),
        }
    }
    let Some(dir) = data_dir.or_else(crate::cli::default_data_dir) else {
        eprintln!("devcat mcp: can't find DevCat's data folder: pass --data-dir");
        return 1;
    };
    if std::env::var_os("DEVCAT_TEST_MEMORY_SECRETS").is_some() {
        crate::secrets::memory_only();
    }
    crate::init_process();
    crate::secrets::follow_data_dir(&dir);
    crate::ai::init(dir.clone());
    crate::mcp_sync::init(dir.clone());
    crate::mcp_gate::init(dir.clone());
    if let Some(h) = home {
        mcp_sync::set_home(h);
    }
    let run = || -> AppResult<i32> {
        if matches!(command, "off" | "on") {
            std::fs::create_dir_all(&dir)?;
            crate::mcp_gate::set_paused(command == "off")?;
            println!("{}", if command == "off" { "AI access is paused: agents can't use DevCat's tools until `devcat mcp on`." } else { "AI access is on." });
            return Ok(0);
        }
        crate::state::init(dir.clone());
        match command {
            "sync" => Ok(report(&mcp_sync::apply_all()?)),
            "remove" => Ok(report(&mcp_sync::remove()?)),
            "status" => {
                status(&mcp_sync::preview(None, None)?);
                Ok(0)
            }
            "config" => {
                let Some(agent) = &agent else {
                    eprintln!("config needs --agent\n\n{HELP}");
                    return Ok(2);
                };
                let s = mcp_sync::snippet(agent)?;
                eprintln!("Add this to {}:", s.file);
                print!("{}", s.text);
                Ok(0)
            }
            _ => Ok(2),
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("devcat mcp {command}: {e}");
        1
    })
}

/// What a sync or remove did; 1 when something was left for the user.
fn report(plan: &Plan) -> i32 {
    for c in &plan.changes {
        let word = match c.action {
            Action::Add => "added",
            Action::Update => "updated",
            Action::Remove => "removed",
            Action::Unchanged => "up to date",
        };
        println!("{}: {word} ({}, {})", c.agent, c.scope, c.file);
    }
    for l in &plan.lookalikes {
        println!("{}: \"{}\" also reaches {} ({}); Sync MCP in the app can replace it", l.agent, l.server, l.connection, l.file);
    }
    for n in &plan.notes {
        println!("{n}");
    }
    i32::from(!plan.notes.is_empty())
}

/// One agent's state, from what a sync would change.
fn state(plan: &Plan, agent: &str) -> &'static str {
    let has = |a: Action| plan.changes.iter().any(|c| c.agent == agent && c.action == a);
    if plan.off.iter().any(|a| a == agent) {
        return if has(Action::Remove) { "off, but DevCat's server is still there" } else { "off" };
    }
    if plan.offered.iter().any(|a| a == agent) {
        return "not set up (`devcat mcp sync` adds it)";
    }
    if has(Action::Update) || has(Action::Remove) {
        "out of date"
    } else if has(Action::Add) {
        "not set up"
    } else if has(Action::Unchanged) {
        "synced"
    } else {
        "left alone (see below)"
    }
}

fn status(plan: &Plan) {
    println!("AI access: {}", if crate::mcp_gate::paused() { "paused" } else { "on" });
    println!("Keeping configs up to date: {}", if plan.enabled { "yes" } else { "no" });
    for a in &plan.agents {
        println!("{a}: {}", state(plan, a));
    }
    for n in &plan.notes {
        println!("{n}");
    }
}
