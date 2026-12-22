//! `devcat mcp` end to end: the real program, started the way Claude Code starts it, spoken to
//! with the DevCat Agent's MCP client. A project's connections show up in its code folder only,
//! and over MCP data changes only where the connection's AI access (or, for connections saved
//! before it, the project) allows them. Every call lands in the MCP activity log.
use devcat_harness::mcp::{McpTool, Server, ServerConfig};
use devcat_harness::tools::{Tool, ToolCtx, ToolOutput};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn tmp(what: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("devcat-mcp-{what}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

async fn start(data: &Path, args: &[&str]) -> Vec<McpTool> {
    let mut a = vec!["mcp".to_string()];
    a.extend(args.iter().map(|s| s.to_string()));
    a.extend(["--data-dir".to_string(), data.to_string_lossy().to_string()]);
    // a fresh test build reading the macOS keychain would wait for the user to allow it
    let env = vec![("DEVCAT_TEST_MEMORY_SECRETS".to_string(), "1".to_string())];
    let cfg = ServerConfig { name: "devcat".into(), command: env!("CARGO_BIN_EXE_devcat").into(), args: a, env, source: "test".into(), ..Default::default() };
    McpTool::all(&Server::start(&cfg).await.expect("devcat mcp starts"))
}

async fn call(tools: &[McpTool], name: &str, input: Value) -> ToolOutput {
    let t = tools.iter().find(|t| t.spec().name == format!("mcp__devcat__{name}")).unwrap_or_else(|| panic!("no tool {name}"));
    t.run(input, &ToolCtx::at(std::env::temp_dir())).await
}

#[tokio::test]
async fn serves_the_folders_connections() {
    let (data, repo, elsewhere) = (tmp("data"), tmp("repo"), tmp("elsewhere"));
    for db in ["shop.db", "notes.db", "scratch.db", "secret.db"] {
        std::fs::write(data.join(db), b"").unwrap();
    }
    let projects = json!([
        { "id": "shop", "name": "Shop", "order": 0, "folders": [repo.to_string_lossy()], "mcpWrites": true },
        { "id": "misc", "name": "Misc", "order": 1 }
    ]);
    let connections = json!([
        { "id": "c1", "name": "shop-db", "kind": "sqlite", "filePath": data.join("shop.db").to_string_lossy(), "projectId": "shop" },
        { "id": "c2", "name": "notes", "kind": "sqlite", "filePath": data.join("notes.db").to_string_lossy(), "projectId": "misc" },
        { "id": "c3", "name": "scratch", "kind": "sqlite", "filePath": data.join("scratch.db").to_string_lossy(), "projectId": "misc", "mcpAccess": "full" },
        { "id": "c4", "name": "secret", "kind": "sqlite", "filePath": data.join("secret.db").to_string_lossy(), "mcpAccess": "off" }
    ]);
    std::fs::write(data.join("projects.json"), projects.to_string()).unwrap();
    std::fs::write(data.join("connections.json"), connections.to_string()).unwrap();

    // in the project's folder: its connections and the shared ones
    let tools = start(&data, &["--folder", &repo.to_string_lossy()]).await;
    let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();
    let memory = ["memory_search", "memory_read", "memory_save", "memory_forget", "handoff_write", "handoff_take"].map(|n| format!("mcp__devcat__{n}"));
    assert_eq!(names[..memory.len()], memory, "the shared memory first");
    let rest = [
        "devcat_connections", "devcat_connection_test", "db_history", "db_saved_query_save", "devcat_open_file", "db_open_query", "devcat_connection_add", "devcat_connection_edit",
        "agent_jobs", "agent_job_save", "agent_job_run", "net_status", "net_profile_save", "db_schema", "db_query", "db_ddl", "db_import", "db_dump",
        "db_export", "review_list", "review_read", "review_act", "review_console", "review_network", "review_screenshot", "review_wait",
        "devcat_notes", "devcat_note_write", "github_attach_image",
    ]
    .map(|n| format!("mcp__devcat__{n}"));
    assert_eq!(names[memory.len()..], rest, "and no To do tools: the list is off until the user turns it on");
    // page review needs DevCat's window, and a ticket's run doesn't get it at all
    let closed = call(&tools, "review_read", json!({})).await;
    assert!(closed.is_error && closed.content.contains("open DevCat"), "{}", closed.content);
    // an upload to GitHub is asked about in the window: without one nothing goes out
    let png = [&b"\x89PNG\r\n\x1a\n"[..], &[0, 0, 0, 0], b"IEND", &[0; 4]].concat();
    std::fs::write(repo.join("shot.png"), png).unwrap();
    let closed = call(&tools, "github_attach_image", json!({ "image": repo.join("shot.png").to_string_lossy(), "repo": "acme/app" })).await;
    assert!(closed.is_error && closed.content.contains("open DevCat"), "{}", closed.content);
    let ticket = start(&data, &["--folder", &repo.to_string_lossy(), "--unattended"]).await;
    assert!(!ticket.is_empty() && !ticket.iter().any(|t| t.spec().name.contains("__review_") || t.spec().name.contains("__github_")));
    // turned on (the To do panel's switch): the two tools are offered too
    std::fs::create_dir_all(data.join("todos")).unwrap();
    std::fs::write(data.join("todos").join(".settings.json"), r#"{"enabled":true}"#).unwrap();
    let with_todo: Vec<String> = start(&data, &["--folder", &repo.to_string_lossy()]).await.iter().map(|t| t.spec().name).collect();
    assert_eq!(with_todo[..names.len()], names[..]);
    assert_eq!(with_todo[names.len()..], ["mcp__devcat__todo_write", "mcp__devcat__todo_list"]);
    std::fs::remove_file(data.join("todos").join(".settings.json")).unwrap();
    let list = call(&tools, "devcat_connections", json!({})).await;
    assert!(list.content.contains("Project Shop") && list.content.contains("shop-db") && list.content.contains("notes"), "{}", list.content);
    assert!(!list.content.contains("secret"), "AI access off: no agent sees it: {}", list.content);

    let made = call(&tools, "db_query", json!({ "connection": "shop-db", "query": "CREATE TABLE orders (id INTEGER PRIMARY KEY, total REAL); INSERT INTO orders (total) VALUES (9.5), (12);" })).await;
    assert!(!made.is_error, "the project allows writes: {}", made.content);
    let read = call(&tools, "db_query", json!({ "connection": "shop-db", "query": "SELECT count(*) AS n FROM orders" })).await;
    assert!(!read.is_error && read.content.starts_with("n\n2\n"), "{}", read.content);
    let schema = call(&tools, "db_schema", json!({ "connection": "shop-db" })).await;
    assert!(schema.content.contains("orders(id INTEGER PK, total REAL)"), "{}", schema.content);

    let refused = call(&tools, "db_query", json!({ "connection": "notes", "query": "CREATE TABLE x (a INTEGER)" })).await;
    assert!(refused.is_error && refused.content.contains("AI / MCP access"), "{}", refused.content);
    let own = call(&tools, "db_query", json!({ "connection": "scratch", "query": "CREATE TABLE x (a INTEGER)" })).await;
    assert!(!own.is_error, "the connection's own full access wins over its project: {}", own.content);
    let off = call(&tools, "db_query", json!({ "connection": "secret", "query": "SELECT 1" })).await;
    assert!(off.is_error && off.content.contains("No DevCat connection"), "{}", off.content);
    // the activity log has the refused write, with the statement and the reason
    let log = std::fs::read_to_string(data.join("mcp-audit.jsonl")).unwrap();
    let entry: Value = log.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|e| e["connection"] == "notes" && e["ok"] == false).expect("refused write logged");
    assert_eq!(entry["tool"], "db_query");
    assert!(entry["detail"].as_str().unwrap().contains("CREATE TABLE x") && entry["error"].as_str().unwrap().contains("only lets agents read"), "{entry}");
    let reads = call(&tools, "db_query", json!({ "connection": "notes", "query": "SELECT 1 AS one" })).await;
    assert!(!reads.is_error, "reads are fine: {}", reads.content);

    // anywhere else the project's connections aren't there
    let tools = start(&data, &["--folder", &elsewhere.to_string_lossy()]).await;
    let list = call(&tools, "devcat_connections", json!({})).await;
    assert!(!list.content.contains("shop-db") && list.content.contains("notes"), "{}", list.content);
    let hidden = call(&tools, "db_query", json!({ "connection": "shop-db", "query": "SELECT 1" })).await;
    assert!(hidden.is_error && hidden.content.contains("No DevCat connection"), "{}", hidden.content);

    // one project by id, whatever the folder
    let tools = start(&data, &["--project", "shop"]).await;
    assert!(call(&tools, "devcat_connections", json!({})).await.content.contains("shop-db"));

    for d in [data, repo, elsewhere] {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[tokio::test]
async fn agents_share_one_memory() {
    let (data, repo, other) = (tmp("data"), tmp("repo"), tmp("other"));
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("api")).unwrap();
    let first = start(&data, &["--folder", &repo.to_string_lossy()]).await;
    let saved = call(&first, "memory_save", json!({ "name": "staging-first", "description": "Deploy to staging before prod", "type": "feedback", "body": "Always deploy to staging first.\n**Why:** prod broke once." })).await;
    assert!(!saved.is_error, "{}", saved.content);
    let user = call(&first, "memory_save", json!({ "name": "prefers-pnpm", "description": "Uses pnpm, not npm", "type": "user", "body": "pnpm everywhere" })).await;
    assert!(user.content.contains("every project"), "{}", user.content);
    call(&first, "handoff_write", json!({ "summary": "Migrated users; orders still to do" })).await;

    // another agent, another process, in a subfolder of the same repository
    let second = start(&data, &["--folder", &repo.join("api").to_string_lossy()]).await;
    let found = call(&second, "memory_search", json!({ "query": "staging" })).await;
    assert!(found.content.contains("staging-first"), "{}", found.content);
    let handoff = call(&second, "handoff_take", json!({})).await;
    assert!(handoff.content.contains("orders still to do"), "{}", handoff.content);
    assert!(call(&first, "handoff_take", json!({})).await.content.contains("No open handoff"), "taken once");

    // elsewhere: the memories for every project, not this project's
    let elsewhere = start(&data, &["--folder", &other.to_string_lossy()]).await;
    let all = call(&elsewhere, "memory_search", json!({ "query": "" })).await;
    assert!(all.content.contains("prefers-pnpm") && !all.content.contains("staging-first"), "{}", all.content);

    for d in [data, repo, other] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The images a tool gives go out as MCP `image` blocks. No DevCat tool a plain folder has makes
/// one, so the test is the "open DevCat" `devcat mcp` hands the call to (agent_bridge.rs).
#[tokio::test]
async fn a_tools_images_go_out_as_image_blocks() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let data = tmp("data");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    std::fs::write(data.join("agent-bridge.json"), json!({ "v": 5, "port": port, "token": "t", "pid": 1 }).to_string()).unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut line = String::new();
            BufReader::new(r).read_line(&mut line).await.unwrap();
            let reply = json!({ "content": "the page", "is_error": false, "images": [{ "type": "image", "media_type": "image/png", "data": PIXEL }] });
            w.write_all(format!("{reply}\n").as_bytes()).await.unwrap();
        }
    });
    let tools = start(&data, &[]).await;
    let out = call(&tools, "memory_search", json!({ "query": "page" })).await;
    // read back by DevCat's own MCP client: the text, and the image beside it
    assert_eq!(out.content, "the page\n[image 1×1 png]");
    assert_eq!(out.images, [devcat_harness::Block::Image { media_type: "image/png".into(), data: PIXEL.into() }]);
}

/// `devcat mcp sync | status | off | on | config | remove` against a made-up home folder, and the
/// pause and a project's allowed agents as a running server sees them.
#[tokio::test]
async fn the_commands_sync_pause_and_remove() {
    let (data, home) = (tmp("data"), tmp("home"));
    std::fs::create_dir_all(home.join(".cursor")).unwrap();
    let mine = r#"{"mcpServers":{"web":{"command":"npx"}}}"#;
    std::fs::write(home.join(".cursor/mcp.json"), mine).unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_devcat"))
            .arg("mcp")
            .args(args)
            .args(["--data-dir".as_ref(), data.as_os_str(), "--home".as_ref(), home.as_os_str()])
            .env("HOME", &home)
            .env("DEVCAT_TEST_MEMORY_SECRETS", "1")
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string())
    };
    let config = || std::fs::read_to_string(home.join(".cursor/mcp.json")).unwrap();

    let (ok, said) = run(&["status"]);
    assert!(ok && said.contains("Cursor: not set up") && said.contains("AI access: on"), "{said}");
    assert_eq!(config(), mine, "status writes nothing");
    let (ok, said) = run(&["sync"]);
    assert!(ok && said.contains("Cursor: added"), "{said}");
    let v: Value = serde_json::from_str(&config()).unwrap();
    assert_eq!(v["mcpServers"]["devcat"]["args"].as_array().unwrap()[..3], [json!("mcp"), json!("--agent"), json!("cursor")]);
    assert_eq!(v["mcpServers"]["web"]["command"], "npx");
    assert!(run(&["status"]).1.contains("Cursor: synced"));
    let (ok, said) = run(&["config", "--agent", "zed"]);
    assert!(ok && said.contains("context_servers"), "{said}");

    // a project only Codex reaches: this client is another agent
    let shop = |agents: &str| {
        std::fs::write(data.join("projects.json"), json!([{ "id": "shop", "name": "Shop", "order": 0, "agents": [agents] }]).to_string()).unwrap();
    };
    std::fs::write(data.join("connections.json"), json!([{ "id": "c1", "name": "shop-db", "kind": "sqlite", "filePath": data.join("shop.db"), "projectId": "shop" }]).to_string()).unwrap();
    shop("codex");
    let tools = start(&data, &[]).await;
    assert!(!call(&tools, "devcat_connections", json!({})).await.content.contains("shop-db"));
    shop("devcat-agent");
    assert!(call(&tools, "devcat_connections", json!({})).await.content.contains("shop-db"));

    // paused from a terminal: the running server refuses at once, and logs it
    assert!(run(&["off"]).0);
    let refused = call(&tools, "devcat_connections", json!({})).await;
    assert!(refused.is_error && refused.content.contains("paused") && !refused.content.contains("shop-db"), "{}", refused.content);
    assert!(run(&["status"]).1.contains("AI access: paused"));
    assert!(std::fs::read_to_string(data.join("mcp-audit.jsonl")).unwrap().contains("paused AI access"));
    assert!(run(&["on"]).0);
    assert!(!call(&tools, "devcat_connections", json!({})).await.is_error);

    let (ok, said) = run(&["remove"]);
    assert!(ok && said.contains("Cursor: removed"), "{said}");
    let v: Value = serde_json::from_str(&config()).unwrap();
    assert_eq!(v["mcpServers"], json!({ "web": { "command": "npx" } }));
    for d in [data, home] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// A folder says itself which remote it's a clone of: it gets the project's connections only once
/// the user allowed it (the window writes the answer, here the test).
#[tokio::test]
async fn a_clone_of_a_projects_remote_waits_for_the_user() {
    let (data, repo) = (tmp("data"), tmp("clone"));
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::write(repo.join(".git/config"), "[remote \"origin\"]\n\turl = https://github.com/acme/shop.git\n").unwrap();
    std::fs::write(data.join("projects.json"), json!([{ "id": "shop", "name": "Shop", "order": 0, "remotes": ["github.com/acme/shop"] }]).to_string()).unwrap();
    std::fs::write(data.join("connections.json"), json!([{ "id": "c1", "name": "shop-db", "kind": "sqlite", "filePath": data.join("shop.db"), "projectId": "shop" }]).to_string()).unwrap();
    let tools = start(&data, &["--folder", &repo.to_string_lossy()]).await;
    let list = call(&tools, "devcat_connections", json!({})).await.content;
    assert!(!list.contains("shop-db") && list.contains("hasn't allowed this folder"), "{list}");
    let asked: Vec<PathBuf> = std::fs::read_dir(data.join("clone-requests")).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(asked.len(), 1);
    let clone: Value = serde_json::from_slice(&std::fs::read(&asked[0]).unwrap()).unwrap();
    assert_eq!((clone["remote"].as_str(), clone["project"].as_str()), (Some("github.com/acme/shop"), Some("shop")));
    std::fs::write(data.join("project-clones.json"), json!({ "allowed": [clone] }).to_string()).unwrap();
    let list = call(&tools, "devcat_connections", json!({})).await.content;
    assert!(list.contains("shop-db") && !list.contains("hasn't allowed"), "{list}");
    for d in [data, repo] {
        let _ = std::fs::remove_dir_all(d);
    }
}
