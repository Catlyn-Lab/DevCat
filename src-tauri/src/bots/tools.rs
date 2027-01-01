//! The tools a bot has besides its agent's own: talk to the user and the team, show pictures and
//! files, make screenshots and PDFs. The Admin also proposes bots and changes. They run in the
//! bots' process; a bot reaches them over `devcat mcp --bot <id>`, with `devcat bot <tool>` in its
//! shell (agents DevCat can't give MCP servers to), or built in (the DevCat Agent).
//!
//! `bot_list`, `bot_assign` and `bot_status` are for the user's other agents (Claude Code in a
//! terminal), so "give this to <bot>" works from there.
use super::client;
use async_trait::async_trait;
use devcat_harness::approval::Kind;
use devcat_harness::message::ToolSpec;
use devcat_harness::tools::{Tool, ToolCtx, ToolOutput};
use serde_json::{Value, json};
use std::sync::Arc;

pub struct Spec {
    pub name: &'static str,
    pub about: &'static str,
    /// (name, type, what it is, required)
    pub inputs: &'static [(&'static str, &'static str, &'static str, bool)],
}

const HANDOVER: &[(&str, &str, &str, bool)] = &[
    ("bot", "string", "The bot's name", true),
    ("task", "string", "What to do, so that someone who saw nothing of this conversation understands it", true),
    ("done", "string", "What is done already (files, decisions, what was tried); \"nothing yet\" if so", true),
    ("left", "string", "What is left to do", true),
    ("finished_when", "string", "How to tell that it's finished (a test that passes, a page that shows…)", true),
    ("branch", "string", "The git branch with the work; \"none\" if there's none", true),
];

const GIVE: &[(&str, &str, &str, bool)] = &[
    HANDOVER[0], HANDOVER[1], HANDOVER[2], HANDOVER[3], HANDOVER[4], HANDOVER[5],
    ("topic", "string", "The topic this belongs to, by the name it has in your instructions. Left out: the topic of your own task, if that has one", false),
];

pub const BOT: &[Spec] = &[
    Spec { name: "bot_say", about: "Tell the user in the chat how your work goes, in a sentence or two, while you go on. Your last answer is shown by itself: don't repeat it here.", inputs: &[("text", "string", "What to say", true)] },
    Spec { name: "bot_show", about: "Show the user a file in the chat: a picture, a PDF, a report. It must be in your project folder or the temporary folder.", inputs: &[("path", "string", "The file", true), ("text", "string", "A line about it", false)] },
    Spec {
        name: "bot_screenshot",
        about: "Take a screenshot of a web page or an HTML file of your folder with a headless browser, and show it to the user in the chat. You see the picture too.",
        inputs: &[("page", "string", "An http(s) address, or an HTML file in your folder", true), ("width", "integer", "Pixels, 1280 if left out", false), ("height", "integer", "Pixels, 800 if left out; more for a long page", false), ("text", "string", "A line about it", false)],
    },
    Spec {
        name: "bot_pdf",
        about: "Make a PDF of a web page or an HTML file of your folder with a headless browser, save it in your folder and show it to the user in the chat. For a report, write the HTML first.",
        inputs: &[("page", "string", "An http(s) address, or an HTML file in your folder", true), ("save_as", "string", "Where to save it in your folder, like reports/june.pdf", true), ("text", "string", "A line about it", false)],
    },
    Spec { name: "bot_ask", about: "Ask the user something you can't decide yourself. This doesn't wait: end your turn after it, and the answer comes as your next message.", inputs: &[("question", "string", "The question", true), ("options", "array", "Answers to pick from (the user can also type one)", false)] },
    Spec { name: "bot_run", about: "Ask the user to allow a command that your rules make you ask for or that was refused. If they say yes, DevCat runs it in your folder and its output comes as your next message. This doesn't wait: end your turn after it.", inputs: &[("command", "string", "The exact command", true), ("why", "string", "What it does and what for, in the user's language and without code: the user decides by this sentence", true)] },
    Spec { name: "bot_team", about: "The bots of your project: what each is responsible for, whether it works, waits or is off, and what it did last.", inputs: &[] },
    Spec { name: "bot_give", about: "Give another bot of your team a task, or ask it something. It works on it by itself; what it answers comes to you as a message.", inputs: GIVE },
    Spec {
        name: "bot_message",
        about: "Write to the other bots in a topic's group chat: ask them, answer them, tell them something. They read it with what was said there last. For real work with a result use bot_give.",
        inputs: &[("topic", "string", "The topic, by its name", true), ("text", "string", "What to write", true), ("to", "array", "Names, when it's only for some of them; left out: everyone in the topic", false), ("answer", "boolean", "false when you only tell them something and need no answer", false)],
    },
];

pub const ADMIN: &[Spec] = &[
    Spec {
        name: "bot_topic",
        about: "Make a topic, when the user wants one: a group chat about a subject with the bots that belong to it. Or change one that is there. It counts at once.",
        inputs: &[
            ("topic", "string", "Its name, one to three words (\"Checkout\", \"Accounting\")", true),
            ("about", "string", "What it's for, in a sentence or two: its bots are told", false),
            ("bots", "array", "The names of all bots that are in it from now on; left out: they stay", false),
            ("new_name", "string", "Another name for a topic that is there", false),
        ],
    },
    Spec {
        name: "bot_draft",
        about: "Show the user a new bot to look over: it's made when they press Create. Ask first when you don't know what it should be responsible for; pick the rest yourself.",
        inputs: &[
            ("name", "string", "A short name", true),
            ("role", "string", "What it's responsible for, one or two sentences", true),
            ("instructions", "string", "How it should work: what to read first, how to check its work, how to report", false),
            ("does", "array", "What it does by itself, one sentence each", false),
            ("asks", "array", "What it asks the user before (pushing, pull requests and deploying are added by themselves), each {\"text\": …, \"patterns\": [\"Bash(git push:*)\"]}", false),
            ("never", "array", "What it never does, each {\"text\": …, \"patterns\": […]}", false),
            ("plans", "array", "Work it does by the clock, each {\"text\": …, \"every_minutes\": 60} or {\"text\": …, \"time\": \"09:00\", \"days\": [1,2,3,4,5]}", false),
        ],
    },
    Spec {
        name: "bot_change",
        about: "Propose a change of a bot's name, responsibility, instructions or rules. The user sees what it was and what it becomes, and it counts once they say yes. Leave out what stays. `rules` replaces the whole list.",
        inputs: &[
            ("bot", "string", "The bot's name", true),
            ("what", "string", "The change in one sentence", true),
            ("name", "string", "Its new name", false),
            ("role", "string", "Its new responsibility", false),
            ("instructions", "string", "Its new instructions", false),
            ("rules", "array", "All its rules from then on, each {\"kind\": \"auto\"|\"ask\"|\"never\", \"text\": …, \"patterns\": […]}", false),
        ],
    },
];

pub const AGENTS: &[Spec] = &[
    Spec { name: "bot_list", about: "The user's DevCat bots for this project: name, responsibility, and whether each works, waits or is off.", inputs: &[] },
    Spec { name: "bot_assign", about: "Hand work over to one of the user's DevCat bots, when the user says so (\"give this to <bot>\", \"assign it to <bot>\"). Fill in every part from this conversation: the bot saw none of it. Commit your work first if it goes on from your changes.", inputs: HANDOVER },
    Spec { name: "bot_status", about: "What became of work given to DevCat bots: the latest tasks with their state and result.", inputs: &[("bot", "string", "Only this bot's", false), ("task_id", "string", "Only this task (from bot_assign), with its whole result", false)] },
];

pub fn schema(s: &Spec) -> Value {
    let props: serde_json::Map<String, Value> = s
        .inputs
        .iter()
        .map(|(n, t, d, _)| {
            let mut p = json!({ "type": t, "description": d });
            if *t == "array" {
                // (some providers refuse an array that doesn't say what's in it)
                p["items"] = if s.name == "bot_ask" || matches!(*n, "does" | "to" | "bots") { json!({ "type": "string" }) } else { json!({ "type": "object" }) };
            }
            (n.to_string(), p)
        })
        .collect();
    let required: Vec<&str> = s.inputs.iter().filter(|i| i.3).map(|i| i.0).collect();
    json!({ "type": "object", "properties": props, "required": required })
}

/// The commands an agent without MCP runs in its shell, for its instructions.
pub fn as_commands(admin: bool, call: &str) -> String {
    let mut out = format!("You have DevCat tools as shell commands. Run `{call} <tool> '<JSON>'`, for example `{call} bot_say '{{\"text\":\"Tests pass, writing the report\"}}'`. The tools:\n");
    for s in BOT.iter().chain(if admin { ADMIN } else { &[] }) {
        let inputs: Vec<String> = s.inputs.iter().map(|(n, t, d, r)| format!("{n} ({t}{}): {d}", if *r { "" } else { ", optional" })).collect();
        out.push_str(&format!("- {}: {} JSON: {}\n", s.name, s.about, if inputs.is_empty() { "{}".into() } else { inputs.join("; ") }));
    }
    out
}

struct Remote {
    spec: &'static Spec,
    /// The bot that uses it; None: one of the user's other agents (`agent`) in `folder`.
    bot: Option<String>,
    agent: String,
    folder: Option<std::path::PathBuf>,
    project: Option<String>,
}

#[async_trait]
impl Tool for Remote {
    fn spec(&self) -> ToolSpec {
        ToolSpec { name: self.spec.name.into(), description: self.spec.about.into(), input_schema: schema(self.spec) }
    }
    fn kind(&self, _: &Value, _: &ToolCtx) -> Kind {
        match self.spec.name {
            "bot_assign" => Kind::Exec,
            _ => Kind::Read,
        }
    }
    fn summary(&self, input: &Value) -> String {
        ["bot", "topic", "page", "path", "command", "name", "text", "question"].iter().find_map(|k| input[*k].as_str()).map(|s| s.lines().next().unwrap_or("").chars().take(100).collect()).unwrap_or_default()
    }
    async fn run(&self, input: Value, ctx: &ToolCtx) -> ToolOutput {
        let folder = self.folder.clone().unwrap_or_else(|| ctx.cwd.clone());
        let args = match &self.bot {
            Some(b) => json!({ "bot": b, "tool": self.spec.name, "input": input }),
            None => json!({ "agent": self.agent, "folder": folder, "project": self.project, "tool": self.spec.name, "input": input }),
        };
        match client::call(if self.bot.is_some() { "tool" } else { "agent_tool" }, args).await {
            Ok(v) => output(&v),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }
}

fn output(v: &Value) -> ToolOutput {
    let text = v["text"].as_str().unwrap_or("").to_string();
    let images = v["images"].as_array().into_iter().flatten().filter_map(|i| Some(devcat_harness::Block::Image { media_type: i["mediaType"].as_str()?.into(), data: i["data"].as_str()?.into() })).collect();
    ToolOutput { is_error: v["error"] == json!(true), images, ..ToolOutput::ok(text) }
}

/// A bot's own tools.
pub fn for_bot(id: &str) -> Vec<Arc<dyn Tool>> {
    let admin = client::is_admin(id);
    BOT.iter().chain(if admin { ADMIN } else { &[] }).map(|spec| Arc::new(Remote { spec, bot: Some(id.into()), agent: String::new(), folder: None, project: None }) as Arc<dyn Tool>).collect()
}

/// The user's other agents' tools, only where there are bots.
pub fn for_scope(scope: &crate::agent_tools::Scope, client_name: &str) -> Vec<Arc<dyn Tool>> {
    if scope.unattended || scope.room.is_some() || client::names_for(scope).is_empty() {
        return vec![];
    }
    let project = crate::agent_tools::view(scope).project.map(|p| p.id);
    AGENTS.iter().map(|spec| Arc::new(Remote { spec, bot: None, agent: client_name.into(), folder: scope.folder.clone(), project: project.clone() }) as Arc<dyn Tool>).collect()
}

/// Told to those agents when they start.
pub fn brief(scope: &crate::agent_tools::Scope) -> String {
    let names = if scope.unattended || scope.room.is_some() { vec![] } else { client::names_for(scope) };
    if names.is_empty() {
        return String::new();
    }
    format!(
        "# The user's bots (DevCat)\nThe user has bots that work by themselves: {}. When the user says to give, assign or hand something to one of them, or names one for a task, use `bot_assign` and fill in all its parts from this conversation (the bot saw none of it); commit first if it goes on from your changes. `bot_status` says what became of it. Don't give them work the user didn't ask you to.\n\n",
        names.join(", ")
    )
}

/// `devcat bot <tool> --bot <id> [--data-dir <dir>] '<JSON>'` (or `-`: from stdin). Exit code.
pub fn cli_main(args: &[String]) -> i32 {
    let (mut tool, mut bot, mut json_text, mut dir) = (None, None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--bot" => bot = it.next().cloned(),
            "--data-dir" => dir = it.next().map(std::path::PathBuf::from),
            _ if tool.is_none() => tool = Some(a.clone()),
            _ if json_text.is_none() => json_text = Some(a.clone()),
            _ => {
                eprintln!("Put the JSON in one pair of quotes.");
                return 2;
            }
        }
    }
    let (Some(tool), Some(bot)) = (tool, bot) else {
        eprintln!("devcat bot <tool> --bot <id> '<JSON>': for DevCat's bots.");
        return 2;
    };
    let Some(dir) = dir.or_else(crate::cli::default_data_dir) else { return 1 };
    let mut text = json_text.unwrap_or_else(|| "{}".into());
    if text == "-" {
        text.clear();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text);
    }
    let input: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("That isn't JSON: {e}");
            return 2;
        }
    };
    client::init(dir);
    match crate::rt::block_on(client::call("tool", json!({ "bot": bot, "tool": tool, "input": input }))) {
        Ok(v) => {
            println!("{}", v["text"].as_str().unwrap_or(""));
            i32::from(v["error"] == json!(true))
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_and_commands() {
        for s in BOT.iter().chain(ADMIN).chain(AGENTS) {
            let v = schema(s);
            assert_eq!(v["type"], "object");
            for (n, t, ..) in s.inputs {
                assert!(*t != "array" || v["properties"][n]["items"].is_object(), "{} {n}", s.name);
            }
        }
        let c = as_commands(false, "devcat bot --bot b1");
        assert!(c.contains("bot_screenshot") && !c.contains("bot_draft") && c.contains("bot_message") && !c.contains("bot_topic"));
        assert!(as_commands(true, "x").contains("bot_draft"));
        // every part of a handover has to be filled in
        assert_eq!(schema(&AGENTS[1])["required"].as_array().unwrap().len(), 6);
    }
}
