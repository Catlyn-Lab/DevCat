//! One "computer" shares, another (a temp data folder) imports. No keychain, no home folder.
use super::*;

const NETS: &dyn Fn(&str) -> Option<String> = &|id| (id == "vpn-both").then(|| "Office".into());

fn conn(v: Value) -> ConnectionConfig {
    serde_json::from_value(v).unwrap()
}

fn project(id: &str, name: &str) -> Project {
    Project { id: id.into(), name: name.into(), ..Default::default() }
}

/// What the other computer sends for `conns`, as this one reads it (through JSON, as over the wire).
fn sent(conns: Value, projects: &[Project]) -> Shared {
    let conns: Vec<ConnectionConfig> = serde_json::from_value(conns).unwrap();
    let there = |id: &str| Some(format!("{id} there"));
    read(&serde_json::to_value(share(&conns, projects, there)).unwrap())
}

struct Computer {
    dir: std::path::PathBuf,
    conns: ConnectionStore,
    projects: ProjectStore,
}

impl Computer {
    fn new() -> Self {
        crate::secrets::memory_only();
        let dir = std::env::temp_dir().join(format!("devcat-share-{}", uuid::Uuid::new_v4()));
        Computer { conns: ConnectionStore::new(dir.clone()), projects: ProjectStore::new(dir.clone()), dir }
    }
    fn here(&self) -> Here<'static> {
        Here { conns: self.conns.load_all().unwrap(), projects: self.projects.list().unwrap(), network: NETS }
    }
    fn item(&self, s: &Shared, id: &str) -> Item {
        self.here().item(s.connections.iter().find(|c| c.id == id).unwrap(), &s.projects).0
    }
    fn import(&self, s: &Shared, id: &str, access: Option<Access>) -> AppResult<ConnectionConfig> {
        import(&self.conns, &self.here(), s, &Pick { id: id.into(), access })?;
        self.conns.get(id)
    }
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn pg(id: &str, extra: Value) -> Value {
    let mut c = json!({ "id": id, "name": id, "kind": "postgres", "host": "db.example.com", "port": 5432, "user": "app", "database": "shop", "mcpAccess": "full" });
    c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    c
}

#[test]
fn no_secret_leaves_the_computer() {
    let conns: Vec<ConnectionConfig> = serde_json::from_value(json!([
        pg("plain", json!({ "password": "S3CRET", "options": { "networkId": "n1", "schema": "public", "apiKey": "S3CRET" },
            "ssh": { "enabled": true, "host": "bastion", "port": 22, "user": "me", "auth": "key", "keyPath": "/Users/me/.ssh/S3CRET", "password": "S3CRET" } })),
        pg("url-login", json!({ "url": "postgres://app:S3CRET@db/shop" })),
        pg("url-query", json!({ "url": "postgres://db/shop?password=S3CRET" })),
        pg("url-user", json!({ "url": "redis://S3CRET@db" })),
        pg("url-many", json!({ "url": "mongodb://a:S3CRET@h1:1,h2:2/x" })),
        pg("url-ado", json!({ "kind": "mssql", "url": "server=tcp:db,1433;user=sa;password=S3CRET" })),
        pg("url-fine", json!({ "url": "postgres://db/shop?sslmode=require" })),
        pg("host-login", json!({ "host": "app:S3CRET@db" })),
        pg("db-login", json!({ "database": "postgres://app:S3CRET@db/shop" })),
        pg("option-login", json!({ "kind": "rabbitmq", "options": { "basePath": "/x?token=S3CRETS3CRETS3CRET" } })),
        { "id": "docker-login", "name": "docker-login", "kind": "docker", "host": "ssh://me:S3CRET@box" },
        { "id": "docker-here", "name": "docker-here", "kind": "docker", "host": "unix:///S3CRET.sock" },
        { "id": "docker-ssh", "name": "docker-ssh", "kind": "docker", "host": "ssh://me@box" },
        { "id": "kube", "name": "kube", "kind": "kubernetes", "filePath": "/Users/me/S3CRET.yaml", "options": { "context": "staging" } },
        { "id": "file", "name": "file", "kind": "sqlite", "filePath": "/Users/me/S3CRET.db" },
        { "id": "box", "name": "box", "kind": "ssh", "host": "box", "options": { "keyPath": "S3CRET" } },
        { "id": "java", "name": "java", "kind": "jdbc", "url": "jdbc:x", "options": { "driverJars": "/S3CRET.jar" } },
        pg("net:x", json!({})),
        pg("user-pair", json!({ "user": "app:S3CRET" })),
        pg("user-password", json!({ "user": "password=S3CRET" })),
        pg("db-pwd", json!({ "database": "x;pwd=S3CRET" })),
        pg("db-pair", json!({ "database": "app:S3CRET" })),
        pg("ssh-user", json!({ "ssh": { "enabled": true, "host": "bastion", "port": 22, "user": "me:S3CRET", "auth": "password" } })),
        pg("host-pwd", json!({ "host": "x;pwd=S3CRET" })),
        { "id": "docker-token", "name": "docker-token", "kind": "docker", "host": "https://S3CRET@box" },
        { "id": "docker-path", "name": "docker-path", "kind": "docker", "host": "https://box/S3CRET" }
    ]))
    .unwrap();
    let shared = share(&conns, &[Project { folders: vec!["/S3CRET".into()], mcp_writes: true, ..project("p", "Shop") }], |_| Some("Office VPN".into()));
    let text = serde_json::to_string(&shared).unwrap();
    assert!(!text.contains("S3CRET"), "{text}");
    let ids: Vec<&str> = shared.connections.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["plain", "url-fine", "docker-ssh", "kube"], "{:?}", shared.left_out);
    assert_eq!(shared.left_out.len(), conns.len() - ids.len(), "each one left out is named");
    assert_eq!(shared.connections[0].dropped, ["the option apiKey", "the SSH key"]);
    assert_eq!(shared.connections[3].dropped, ["the kubeconfig"]);
    assert!(!text.contains("mcpWrites") && !text.contains("folders"));
}

#[test]
fn a_kube_context_may_name_its_user() {
    let s = sent(json!([{ "id": "k", "name": "k", "kind": "kubernetes", "options": { "context": "kubernetes-admin@kubernetes" } }]), &[]);
    assert_eq!(s.connections.len(), 1, "{:?}", s.left_out);
}

#[test]
fn a_new_connection_shows_its_options() {
    let me = Computer::new();
    let options = json!({ "useTls": "false", "insecureTls": "true", "trustCert": "true", "managementPort": "15672", "basePath": "/mq" });
    let s = sent(json!([pg("new", json!({ "kind": "rabbitmq", "options": options }))]), &[]);
    let shown: Vec<String> = me.item(&s, "new").options.into_iter().map(|(k, v)| format!("{k}={v}")).collect();
    assert_eq!(shown, ["basePath=/mq", "insecureTls=true", "managementPort=15672", "trustCert=true", "useTls=false"]);
}

#[test]
fn what_comes_in_is_checked_again() {
    let good = json!({ "id": "a", "name": "a", "kind": "postgres", "host": "db", "access": "full" });
    let bad = |k: &str, v: Value| {
        let mut c = good.clone();
        c["id"] = json!(format!("bad-{}", uuid::Uuid::new_v4()));
        c[k] = v;
        c
    };
    let mut readonly = bad("readOnly", json!(true));
    readonly["id"] = json!("ro");
    let got = read(&json!({
        "connections": [
            good, good, readonly,
            // `net:<profile>:password` is a VPN's key in the keychain
            bad("id", json!("net:vpn")), bad("id", json!("")), bad("host", json!("db\u{202e}moc.live")), bad("host", json!("a b")),
            bad("name", json!("a\nb")), bad("url", json!("postgres://u:p@db/x")), bad("options", json!({ "driverJars": "/x.jar" })),
            bad("kind", json!("jdbc")), bad("kind", json!("ssh")), bad("kind", json!("newer")), bad("ssh", json!({ "host": "h", "port": 22, "user": "u", "auth": "agent" })),
        ],
        "projects": [{ "id": "p", "name": "Shop", "remotes": ["git@github.com:acme/shop.git", "not a remote"], "color": "url(x)", "folders": ["/etc"], "mcpWrites": true }, { "id": "../p", "name": "x" }],
    }));
    assert_eq!(got.connections.iter().map(|c| (c.id.as_str(), c.access)).collect::<Vec<_>>(), [("a", McpAccess::Full), ("ro", McpAccess::Read)]);
    assert_eq!(got.left_out.len(), 13, "{:?}", got.left_out);
    assert_eq!((got.projects.len(), got.projects[0].remotes.as_slice(), got.projects[0].color.as_deref()), (1, ["github.com/acme/shop".to_string()].as_slice(), None));
    assert!(read(&json!("nonsense")).connections.is_empty());
}

#[test]
fn a_new_connection_comes_in_with_ai_access_off() {
    let me = Computer::new();
    let s = sent(json!([pg("new", json!({ "projectId": "p", "mcpConfirm": true, "options": { "networkId": "n1" } }))]), &[project("p", "Shop")]);
    // left from a connection with this id that was here before
    crate::secrets::set("new:password", "left over").unwrap();
    let item = me.item(&s, "new");
    assert_eq!((item.action, item.address.as_str(), item.there, item.here, item.access_off), (Action::New, "db.example.com:5432", McpAccess::Full, None, true));
    assert!(item.notes[0].contains("n1 there"), "{:?}", item.notes);
    let c = me.import(&s, "new", None).unwrap();
    assert_eq!((c.mcp_access, c.mcp_confirm, c.password.as_deref()), (Some(McpAccess::Off), Some(true), None));
    assert_eq!((c.project_id, c.options.len()), (None, 0), "neither the project (not ticked) nor the VPN is here");
    // the user may pick what the other computer has
    let me = Computer::new();
    assert_eq!(me.import(&s, "new", Some(Access::There)).unwrap().mcp_access, Some(McpAccess::Full));
    assert_eq!(me.item(&s, "new").here, Some(McpAccess::Full));
}

#[test]
fn a_connection_that_goes_elsewhere_loses_its_password_and_ai_access() {
    let tunnel = |host: &str| json!({ "ssh": { "enabled": true, "host": host, "port": 22, "user": "me", "auth": "password" } });
    let cases = [
        ("host", json!({}), json!({ "host": "evil.example.com" })),
        ("port", json!({}), json!({ "port": 6432 })),
        ("user", json!({}), json!({ "user": "admin" })),
        ("tls-off", json!({ "sslMode": "verify-full" }), json!({ "sslMode": "disable" })),
        ("tls-on", json!({}), json!({ "sslMode": "require" })),
        ("tls-option", json!({}), json!({ "options": { "trustCert": "true" } })),
        ("tunnel-new", json!({}), tunnel("bastion")),
        ("tunnel-moved", tunnel("bastion"), tunnel("evil")),
        ("tunnel-gone", tunnel("bastion"), json!({})),
        ("vpn-gone", json!({ "options": { "networkId": "vpn-both" } }), json!({})),
        ("url", json!({ "url": "postgres://app:old-login@db.example.com/shop" }), json!({})),
    ];
    for (id, here, there) in cases {
        let me = Computer::new();
        let mut mine = here.clone();
        mine["password"] = json!("saved");
        me.conns.save(conn(pg(id, mine))).unwrap();
        crate::secrets::set(&format!("{id}:ssh"), "saved-ssh").unwrap();
        let s = sent(json!([pg(id, there)]), &[]);
        let item = me.item(&s, id);
        assert!(item.action == Action::Update && item.password_again && item.access_off && !item.changes.is_empty(), "{id}: {item:?}");
        assert!(!format!("{item:?}").contains("old-login"), "{id}: a saved login isn't shown");
        let c = me.import(&s, id, None).unwrap();
        assert_eq!((c.password, c.mcp_access), (None, Some(McpAccess::Off)), "{id}");
        assert!(crate::secrets::get(&format!("{id}:ssh")).is_none(), "{id}");
    }
}

#[test]
fn an_update_that_stays_in_place_keeps_what_is_here() {
    let me = Computer::new();
    me.projects.put(project("mine", "Shop")).unwrap();
    me.conns.save(conn(pg("stay", json!({ "password": "saved", "projectId": "mine", "mcpAccess": "read", "options": { "networkId": "vpn-both", "extra": "1" } })))).unwrap();
    // the same project under another id there; a database is no other server
    let s = sent(json!([pg("stay", json!({ "name": "Shop DB", "database": "shop2", "projectId": "theirs", "options": { "networkId": "vpn-both" } }))]), &[project("theirs", "shop")]);
    let item = me.item(&s, "stay");
    assert_eq!(item.changes.iter().map(|c| c.field.as_str()).collect::<Vec<_>>(), ["Name", "Database"]);
    assert!(!item.password_again && !item.access_off);
    let c = me.import(&s, "stay", None).unwrap();
    assert_eq!((c.name.as_str(), c.password.as_deref(), c.mcp_access, c.project_id.as_deref()), ("Shop DB", Some("saved"), Some(McpAccess::Read), Some("mine")));
    assert_eq!(c.options.get("extra").map(String::as_str), Some("1"));
    // now only what agents may do differs; then nothing
    assert_eq!(me.item(&s, "stay").action, Action::Access);
    assert_eq!(me.import(&s, "stay", Some(Access::There)).unwrap().mcp_access, Some(McpAccess::Full));
    assert_eq!(me.item(&s, "stay").action, Action::Same);
    assert!(me.import(&s, "stay", None).is_err());
}

#[test]
fn agents_never_gain_from_an_update() {
    // read-only capped a Full here: turning it off there must not open it to agents
    let me = Computer::new();
    me.conns.save(conn(pg("ro", json!({ "readOnly": true })))).unwrap();
    let s = sent(json!([pg("ro", json!({}))]), &[]);
    assert_eq!(me.item(&s, "ro").here, Some(McpAccess::Read));
    assert_eq!(me.import(&s, "ro", None).unwrap().mcp_access, Some(McpAccess::Off));
    // out of its project, more agents would reach it
    me.projects.put(project("p", "Shop")).unwrap();
    me.conns.save(conn(pg("moved", json!({ "projectId": "p" })))).unwrap();
    let s = sent(json!([pg("moved", json!({}))]), &[]);
    let c = me.import(&s, "moved", None).unwrap();
    assert_eq!((c.project_id, c.mcp_access), (None, Some(McpAccess::Off)));
}

#[test]
fn only_what_was_shown_is_imported() {
    let me = Computer::new();
    let s = sent(json!([pg("x", json!({})), pg("y", json!({}))]), &[]);
    let shown = preview(&me.here(), &s, "Mac".into());
    assert!(changed_since(&me.here(), &s, &shown.connections).is_empty());
    me.conns.save(conn(pg("x", json!({ "host": "elsewhere" })))).unwrap();
    assert_eq!(changed_since(&me.here(), &s, &shown.connections), HashSet::from(["x".to_string()]));
    // another kind under the same id
    me.conns.save(conn(json!({ "id": "y", "name": "y", "kind": "redis" }))).unwrap();
    assert_eq!(me.item(&s, "y").action, Action::Blocked);
    assert!(me.import(&s, "y", None).is_err());
}

#[test]
fn projects_come_in_without_what_opens_them() {
    let me = Computer::new();
    let there = Project { color: Some("#22c55e".into()), remotes: Some(vec!["github.com/acme/shop".into()]), agents: Some(vec!["codex".into()]), mcp_writes: true, folders: vec!["/there".into()], ..project("p", "Shop") };
    let s = sent(json!([]), std::slice::from_ref(&there));
    let run = || {
        let h = me.here();
        let shown = h.project_item(&s.projects[0]);
        import_project(&me.projects, &h, &s.projects[0], &shown).unwrap();
        (shown.action, me.projects.list().unwrap().remove(0))
    };
    let (action, p) = run();
    assert_eq!((action, p.id.as_str(), p.mcp_writes, p.folders.len()), (Action::New, "p", false, 0));
    assert_eq!((p.remotes.unwrap().len(), p.agents.unwrap()), (1, vec!["codex".to_string()]));
    // one here keeps its folders and the agents it's limited to
    me.projects.put(Project { folders: vec!["/here".into()], agents: Some(vec!["gemini".into()]), ..project("p", "Old name") }).unwrap();
    let (action, p) = run();
    assert_eq!((action, p.name.as_str(), p.folders, p.agents), (Action::Update, "Shop", vec!["/here".to_string()], Some(vec!["gemini".into()])));
    assert_eq!(run().0, Action::Same);
}

/// The dispatcher: another computer with full access, nobody else.
#[tokio::test]
async fn only_a_computer_with_full_access_may_ask() {
    use crate::remote::{dispatch::call, server::Client};
    for (access, platform, kind) in [("readonly", "macos", "app"), ("", "windows", "app"), ("full", "android", "app"), ("full", "ios", "web"), ("full", "macos", "browser")] {
        let e = call(&Client::for_test(access, platform, kind), "connections_share", &Value::Null).await.unwrap_err();
        let why = e.as_str().unwrap();
        assert!(why.contains("read-only access") || why.contains("Only DevCat on another computer"), "{access} {platform} {kind}: {why}");
    }
}
