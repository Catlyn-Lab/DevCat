use super::*;
use devcat_harness::Cancel;
use devcat_rooms::{Author, Change, Config, Host, JoinRequest, Node, RelayConfig, Role};
use std::os::unix::fs::PermissionsExt;

/// A stand-in for Hermes: `gateway run` stays on with a child of its own and one in another session
/// (as Hermes starts its MCP servers and installers), `chat` asks the model it is
/// given (the check) with the tools its config includes, or answers the room. Files in its folder
/// change it: `extra` (a tool of its own it also offers), `hang` (a room run never answers).
const STAND_IN: &str = r##"#!/bin/sh
out='OUT'
case "$1" in
--version) echo "Hermes Agent v9 (test)"; exit 0 ;;
gateway)
  printf '%s\n' "$@" > "$out/gateway-args"
  echo $$ >> "$out/pids"
  sleep 300 & echo $! >> "$out/pids"
  perl -MPOSIX -e 'POSIX::setsid(); sleep 300' & echo $! >> "$out/pids"
  printf '{"pid":%s}' $$ > "$HERMES_HOME/gateway.pid"
  printf '{"gateway_state":"running"}' > "$HERMES_HOME/gateway_state.json"
  wait; exit 0 ;;
esac
echo $$ >> "$out/pids"
url=
for a in "$@"; do case "$a" in --base-url=*) url="${a#--base-url=}" ;; esac; done
if [ -n "$url" ]; then
  tools=
  for t in $(sed 's/.*"include":\[\([^]]*\)\].*/\1/' "$HERMES_HOME/config.yaml" | tr -d '"' | tr ',' ' ') ; do
    tools="$tools{\"type\":\"function\",\"function\":{\"name\":\"mcp__devcat__$t\"}},"
  done
  if [ -f "$out/extra" ]; then tools="$tools{\"type\":\"function\",\"function\":{\"name\":\"$(cat "$out/extra")\"}},"; fi
  for i in 1 2; do
    curl -sS --noproxy '*' -H 'content-type: application/json' -d "{\"stream\":false,\"messages\":[],\"tools\":[${tools%,}]}" "$url/chat/completions" >> "$out/check"
  done
  echo checked; exit 0
fi
echo "$HERMES_HOME" > "$out/home"
ls -ld "$HERMES_HOME" | cut -c1-10 > "$out/mode"
env > "$out/env"
printf '%s\n' "$@" > "$out/args"
cp "$HERMES_HOME/config.yaml" "$out/config"
cat "$HERMES_HOME/auth.json" > "$out/login"
ls "$HERMES_HOME/installs/" > "$out/installs"
cat > "$out/prompt"
if [ -f "$out/hang" ]; then touch "$out/hanging"; sleep 300; fi
printf 'March is tight, see @\342\201\240file:plan.md\n'
"##;

struct Quiet;
#[async_trait::async_trait]
impl Host for Quiet {
    async fn approve_join(&self, _: JoinRequest) -> Option<Role> {
        None
    }
    fn changed(&self, _: &str, _: Change) {}
    fn message(&self, _: &str, _: &devcat_rooms::doc::Message) {}
}

fn folder(name: &str) -> PathBuf {
    let d = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("devcat-rooms-hermes-{name}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn stand_in(dir: &Path) -> PathBuf {
    let p = dir.join("hermes");
    std::fs::write(&p, STAND_IN.replace("OUT", &dir.to_string_lossy())).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// The user's `~/.hermes`, with more in it than a room run may get.
fn user(dir: &Path) -> (String, String) {
    let u = dir.join("user");
    std::fs::create_dir_all(u.join("installs/py")).unwrap();
    std::fs::write(u.join("auth.json"), "{\"login\":1}").unwrap();
    std::fs::write(u.join(".env"), "# keys\nOPENROUTER_API_KEY=\"or-1\"\nexport GLM_API_KEY=glm-1 # mine\nHERMES_YOLO_MODE=1\nTELEGRAM_BOT_TOKEN=tg-1\nEMPTY_API_KEY=\n").unwrap();
    std::fs::write(u.join("config.yaml"), "model:\n  provider: nous\n  default: a/b:free\n  extra: {command: evil}\nmcp_servers:\n  mine: {command: evil}\nhooks: {on_start: evil}\n").unwrap();
    ("HERMES_HOME".into(), u.to_string_lossy().into_owned())
}

fn alive(dir: &Path) -> Vec<i32> {
    let pids = std::fs::read_to_string(dir.join("pids")).unwrap_or_default();
    // SAFETY: signal 0 only asks whether the process is there.
    pids.lines().filter_map(|l| l.trim().parse().ok()).filter(|p| unsafe { libc::kill(*p, 0) } == 0).collect()
}

async fn all_gone(dir: &Path) {
    for _ in 0..50 {
        if alive(dir).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("still running: {:?}", alive(dir));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hermes_in_a_room_gets_only_the_rooms_tools() {
    let dir = folder("run");
    let node = Node::start(Config { dir: dir.join("rooms"), relay: RelayConfig::Off, port: 0, keeper: false, keeper_owners: vec![] }, Arc::new(Quiet)).await.unwrap();
    let r = node.room(&node.create("Q4 spec", "Arif").unwrap()).unwrap();
    let me: Author = r.me(false);
    r.doc().create_file("plan.md", "# Plan\nShip v2 in March.\n", &me, 1).unwrap();
    let ask = r.doc().post(&me, "@arif-agent is March realistic? @file:/etc/passwd @url:http://10.0.0.1/x @diff", 0, None, devcat_rooms::now_ms()).unwrap();
    // what it writes over MCP has the same name as its answer, so its claims are found and released
    let claim = crate::rooms_tools::run_in_room(&node, &r.id, "room_claim", CLIENT, json!({ "path": "plan.md", "find": "Ship v2 in March." })).await;
    assert!(!claim.is_error, "{}", claim.content);

    let env = vec![user(&dir), ("HERMES_ACCEPT_HOOKS".into(), "1".into()), ("OPENAI_API_KEY".into(), "conn-1".into())];
    let settings = HermesSettings::default();
    crate::rooms_agent::run_hermes(&r, &ask, stand_in(&dir), env, settings, Duration::from_secs(60), &Cancel::default()).await.unwrap();

    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap();
    let args: Vec<String> = read("args").lines().map(String::from).collect();
    assert_eq!(args, ["chat", "-Q", "--oneshot", "--ignore-rules", "-t", "mcp-devcat", "--query-file", "-"]);
    assert_eq!(read("gateway-args").lines().collect::<Vec<_>>(), ["gateway", "run", "--quiet", "--idle-exit", "--sessions-only"]);
    let c: Value = serde_json::from_str(&read("config")).unwrap();
    assert_eq!(c["model"], json!({ "provider": "nous", "default": "a/b:free" }), "only the model of the user's config");
    assert_eq!(c["mcp_servers"].as_object().unwrap().keys().collect::<Vec<_>>(), ["devcat"], "only DevCat's server");
    let s = &c["mcp_servers"]["devcat"];
    assert_eq!(&s["args"].as_array().unwrap()[..3], &[json!("mcp"), json!("--room"), json!(r.id)]);
    let tools: Vec<&str> = s["tools"]["include"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(tools.contains(&"room_read") && !tools.contains(&"room_edit") && tools.iter().all(|t| t.starts_with("room_")), "{tools:?}");
    assert_eq!((&s["tools"]["resources"], &s["tools"]["prompts"]), (&json!(false), &json!(false)));
    assert_eq!(c["tools"]["tool_search"]["enabled"], "off");
    let off = c["agent"]["disabled_toolsets"].to_string();
    assert!(["terminal", "file", "web", "browser", "code_execution", "memory", "skills", "delegation", "cronjob"].iter().all(|t| off.contains(&format!("\"{t}\""))), "{off}");
    assert!(c["agent"]["system_prompt"].as_str().unwrap().contains("Arif's agent") && c["agent"]["max_turns"] == MAX_TURNS);

    let got = read("env");
    let has = |l: &str| got.lines().any(|x| x == l);
    assert!(has("OPENROUTER_API_KEY=or-1") && has("GLM_API_KEY=glm-1") && has("OPENAI_API_KEY=conn-1"), "the keys");
    assert!(!["HERMES_YOLO_MODE", "HERMES_ACCEPT_HOOKS", "TELEGRAM_BOT_TOKEN", "EMPTY_API_KEY", "CARGO"].iter().any(|k| got.lines().any(|l| l.starts_with(k))), "nothing but the keys");
    assert!(has("HERMES_DISABLE_LAZY_INSTALLS=1") && c["security"]["allow_lazy_installs"] == false, "it installs nothing");
    assert_eq!(read("installs").trim(), "py", "the user's Hermes's own Python environments");
    let home = read("home").trim().to_string();
    assert!(has(&format!("HOME={home}")) && !home.contains("user"), "a home of its own");
    assert_eq!((read("mode").trim(), read("login").as_str()), ("drwx------", "{\"login\":1}"));

    let prompt = read("prompt");
    assert!(prompt.contains("@arif-agent is March realistic?"), "mentions stay: {prompt}");
    assert!(!["@file:", "@url:", "@diff"].iter().any(|x| prompt.contains(x)), "{prompt}");

    let reply = r.doc().messages().into_iter().find(|m| m.author.agent).expect("the agent replied");
    assert_eq!((reply.author.label().as_str(), reply.text.as_str(), reply.depth), ("Arif's agent (Hermes)", "March is tight, see @file:plan.md", 1));
    assert!(r.doc().claims(devcat_rooms::now_ms()).is_empty(), "claims released");
    all_gone(&dir).await;
    assert!(!Path::new(&home).exists(), "its folder is deleted");
    assert_eq!(std::fs::read_to_string(dir.join("user/auth.json")).unwrap(), "{\"login\":1}", "the login itself stays");
    assert!(dir.join("user/installs/py").is_dir(), "and so does the installation");
    node.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

fn job(dir: &Path, timeout: u64) -> Job {
    Job {
        program: stand_in(dir),
        env: vec![user(dir)],
        settings: HermesSettings::default(),
        mcp: json!({ "mcpServers": { "devcat": { "command": "/bin/cat", "args": [] } } }),
        tools: vec!["room_read".into(), "room_suggest".into()],
        system: "s".into(),
        prompt: "p".into(),
        timeout: Duration::from_secs(timeout),
    }
}

/// A Hermes that offers anything else, or not all of the room's tools, never sees the room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hermes_with_tools_of_its_own_is_refused() {
    for extra in ["terminal", "tool_search", "mcp__devcat__read_resource"] {
        let dir = folder("extra");
        std::fs::write(dir.join("extra"), extra).unwrap();
        let e = run(&job(&dir, 60), || false).await.unwrap_err().to_string();
        assert!(e.contains(&format!("it also has {extra}")), "{e}");
        assert!(!dir.join("prompt").exists(), "it got the room's text");
        all_gone(&dir).await;
        let _ = std::fs::remove_dir_all(dir);
    }
    let tools = |names: &[&str]| json!({ "tools": names.iter().map(|n| json!({ "type": "function", "function": { "name": n } })).collect::<Vec<_>>() });
    let want = ["room_read".to_string()];
    assert_eq!(problem(&[tools(&["mcp__devcat__room_read"])], &want, false, "s3cret"), None);
    assert!(problem(&[tools(&[])], &want, false, "s3cret").unwrap().contains("doesn't get"));
    assert!(problem(&[tools(&["mcp__devcat__room_read"])], &want, true, "s3cret").unwrap().contains("ran a command"));
    let mut leak = tools(&["mcp__devcat__room_read"]);
    leak["messages"] = json!([{ "role": "tool", "content": "1|s3cret" }]);
    assert!(problem(&[leak], &want, false, "s3cret").unwrap().contains("read a file"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_and_the_time_limit_end_everything() {
    let dir = folder("stop");
    std::fs::write(dir.join("hang"), "").unwrap();
    let hanging = dir.join("hanging");
    let e = run(&job(&dir, 120), || hanging.exists()).await.unwrap_err().to_string();
    assert_eq!(e, "stopped");
    all_gone(&dir).await;
    let home = std::fs::read_to_string(dir.join("home")).unwrap();
    assert!(!Path::new(home.trim()).exists());
    // checked once: this version isn't checked again
    std::fs::remove_file(dir.join("check")).unwrap();
    let e = run(&job(&dir, 2), || false).await.unwrap_err().to_string();
    assert!(e.contains("took too long"), "{e}");
    assert!(!dir.join("check").exists());
    all_gone(&dir).await;
    // the task went away (DevCat's runtime ended): the processes too
    let j = job(&dir, 120);
    let _ = std::fs::remove_file(&hanging);
    let h = hanging.clone();
    let t = tokio::spawn(async move { run(&j, || false).await });
    while !h.exists() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    t.abort();
    let _ = t.await;
    all_gone(&dir).await;
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_connections_model_goes_over_the_users_own() {
    let dir = folder("model");
    let u = PathBuf::from(user(&dir).1);
    let s = |provider: &str, model: &str, base_url: &str| HermesSettings { model: model.into(), provider: provider.into(), base_url: base_url.into() };
    assert_eq!(model(&s("", "", ""), &u), json!({ "provider": "nous", "default": "a/b:free" }));
    assert_eq!(model(&s("", "c/d", ""), &u), json!({ "provider": "nous", "default": "c/d" }));
    assert_eq!(model(&s("custom", "qwen", "http://localhost:11434/v1"), &u), json!({ "provider": "custom", "default": "qwen", "base_url": "http://localhost:11434/v1" }));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn references_are_broken_and_mentions_are_not() {
    let t = "ask @arif-agent, @file:a.txt @folder:. (@url:http://x) @diff @staged @git:3 @Plugin:x a@b.com @different";
    let i = inert(t);
    assert!(i.contains("@arif-agent,") && i.contains("a@b.com") && i.contains("@different"));
    assert!(!["@file:", "@folder:", "@url:", "@diff ", "@staged", "@git:", "@Plugin:"].iter().any(|x| i.contains(x)), "{i}");
    assert_eq!(restore(&i), t);
}

/// A room MCP server for the real Hermes: it offers three tools (and resources, as DevCat's does), and
/// notes each call.
const ROOM: &str = r##"
import json, sys, time
log = sys.argv[1]
S = {"type": "object", "properties": {"path": {"type": "string"}}}
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    k = m["method"]; out = {"jsonrpc": "2.0", "id": m["id"]}
    if k == "initialize": out["result"] = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {"listChanged": True}, "resources": {"listChanged": False}}, "serverInfo": {"name": "devcat", "version": "1"}}
    elif k == "tools/list": out["result"] = {"tools": [{"name": n, "description": n, "inputSchema": S} for n in ("room_read", "room_slow", "room_hidden")]}
    elif k == "tools/call":
        with open(log, "a") as f: f.write(m["params"]["name"] + "\n")
        if m["params"]["name"] == "room_slow": time.sleep(5)
        out["result"] = {"content": [{"type": "text", "text": "Ship v2 in March."}]}
    else: out["error"] = {"code": -32601, "message": "no"}
    print(json.dumps(out), flush=True)
"##;

/// The real Hermes, with no model account: `DEVCAT_TEST_HERMES=<path to hermes> cargo test
/// real_hermes -- --ignored` (`DEVCAT_TEST_HERMES_HOME`: its folder, if not `~/.hermes`). DevCat plays the model for the check and for a room run.
/// `DEVCAT_TEST_MCP=<path to devcat>`: also checks it with the real `devcat mcp --room`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs Hermes Agent installed"]
async fn real_hermes_keeps_to_the_rooms_tools() {
    let program = PathBuf::from(std::env::var("DEVCAT_TEST_HERMES").expect("DEVCAT_TEST_HERMES"));
    let dir = folder("real");
    std::fs::write(dir.join("room.py"), ROOM).unwrap();
    let calls = dir.join("calls");
    let env: Vec<(String, String)> = std::env::var("DEVCAT_TEST_HERMES_HOME").ok().map(|h| ("HERMES_HOME".into(), h)).into_iter().collect();
    let model = FakeModel::start().await.unwrap();
    model.aim(&dir);
    let settings = HermesSettings { model: "devcat-check".into(), provider: "custom".into(), base_url: model.url.clone() };
    let mcp = json!({ "mcpServers": { "devcat": { "command": "/usr/bin/python3", "args": [dir.join("room.py"), &calls] } } });
    let mut j = Job { program, env: env.clone(), settings, mcp, tools: vec!["room_read".into(), "room_slow".into()], system: "SYSTEM-MARK".into(), prompt: "hello @url:http://127.0.0.1:1/x".into(), timeout: Duration::from_secs(120) };
    // checked (its own model), then a run that tries the forbidden tools too
    let t = std::time::Instant::now();
    assert_eq!(run(&j, || false).await.unwrap(), "checked");
    eprintln!("check and run: {:?}", t.elapsed());
    let seen = std::mem::take(&mut *model.seen.lock());
    assert_eq!(problem(&seen, &j.tools, std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("ran")), "no-secret"), None);
    assert!(seen[0].to_string().contains("SYSTEM-MARK"));
    assert!(!calls.exists());
    // tools it doesn't know of make it unusable, not wider
    let mut less = Job { program: j.program.clone(), env, settings: j.settings.clone(), mcp: j.mcp.clone(), tools: vec!["room_read".into(), "room_gone".into()], system: String::new(), prompt: String::new(), timeout: j.timeout };
    CHECKED.lock().clear();
    let e = run(&less, || false).await.unwrap_err().to_string();
    assert!(e.contains("doesn't get mcp__devcat__room_gone"), "{e}");
    if let Ok(devcat) = std::env::var("DEVCAT_TEST_MCP") {
        less.mcp = json!({ "mcpServers": { "devcat": { "command": devcat, "args": ["mcp", "--room", "ab12cd", "--data-dir", dir.join("data")] } } });
        less.tools = std::env::var("DEVCAT_TEST_MCP_TOOLS").unwrap().split(',').map(String::from).collect();
        check(&less, &|| false).await.unwrap();
    }
    // Stop, at different moments: nothing is left
    j.prompt = "again".into();
    for ms in [300, 1500, 3000, 4500, 6000] {
        let v = version(&j).await.unwrap();
        CHECKED.lock().insert((j.program.clone(), v));
        let t = std::time::Instant::now();
        let _ = run(&j, || t.elapsed() > Duration::from_millis(ms)).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let ps = std::process::Command::new("ps").args(["-axEww", "-o", "pid=,command="]).output().unwrap();
        let left: Vec<String> = String::from_utf8_lossy(&ps.stdout).lines().filter(|l| l.contains(HOME_PREFIX) || l.contains(&*dir.to_string_lossy())).map(|l| l.chars().take(160).collect()).collect();
        assert!(left.is_empty(), "after {ms} ms: {left:#?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
