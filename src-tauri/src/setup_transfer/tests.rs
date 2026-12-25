//! Export on one "computer" (a temp data folder + home), import on another.
use super::*;
use crate::bookmarks::BookmarkStore;
use crate::history::HistoryStore;
use crate::models::{McpAccess, SshConfig};
use crate::network::store::tests::MemSecrets;
use crate::network::{NetKind, NetProfile};
use crate::notes::NoteStore;
use crate::projects::ProjectStore;
use crate::store::ConnectionStore;
use serde_json::json;
use std::collections::BTreeMap;

const PASS: &str = "correct horse battery";

struct Env {
    dir: PathBuf,
    home: PathBuf,
    conns: ConnectionStore,
    projects: ProjectStore,
    bookmarks: BookmarkStore,
    history: HistoryStore,
    notes: NoteStore,
    net: NetStore,
    net_secrets: MemSecrets,
}

impl Env {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("devcat-setup-{}", uuid::Uuid::new_v4()));
        let dir = root.join("data");
        let home = root.join("home");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let net_secrets = MemSecrets::default();
        Env {
            conns: ConnectionStore::new(dir.clone()),
            projects: ProjectStore::new(dir.clone()),
            bookmarks: BookmarkStore::new(dir.clone()),
            history: HistoryStore::new(dir.clone()),
            notes: NoteStore::new(dir.clone()),
            net: NetStore::new(dir.clone(), Box::new(net_secrets.clone())),
            net_secrets,
            dir,
            home,
        }
    }

    fn stores(&self) -> Stores<'_> {
        Stores {
            conns: &self.conns,
            projects: &self.projects,
            bookmarks: &self.bookmarks,
            history: &self.history,
            notes: &self.notes,
            net: &self.net,
            data_dir: self.dir.clone(),
            home: Some(self.home.clone()),
        }
    }

    fn file(&self, rel: &str, body: &[u8]) -> PathBuf {
        let p = self.home.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    }

    fn conn(&self, id: &str) -> ConnectionConfig {
        self.conns.load_all().unwrap().into_iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no connection {id}"))
    }
}

fn conn(v: serde_json::Value) -> ConnectionConfig {
    serde_json::from_value(v).unwrap()
}

fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

const ALL: Cats = Cats { connections: true, network: true, notes: true, quick_commands: true };

const KUBECONFIG: &str = "apiVersion: v1\nkind: Config\nclusters:\n- name: c\n  cluster:\n    server: https://k8s.example:6443\n    certificate-authority: ca.crt\ncontexts:\n- name: c\n  context:\n    cluster: c\n    user: u\ncurrent-context: c\nusers:\n- name: u\n  user:\n    token: abc\n";

/// Export everything `a` has (every file picked) and open it.
fn export_all(a: &Env, quick: Vec<serde_json::Value>) -> Bundle {
    let scan = export::scan(&a.stores(), ALL).unwrap();
    let keys: Vec<String> = scan.files.iter().filter(|f| f.size.is_some()).map(|f| f.key.clone()).collect();
    let (bytes, _) = export::build(&a.stores(), ALL, &keys, quick, PASS).unwrap();
    assert!(import::read(&bytes, "not the passphrase").is_err());
    import::read(&bytes, PASS).unwrap()
}

#[test]
fn round_trip_moves_settings_secrets_and_files() {
    let a = Env::new();
    let key = a.file(".ssh/work_key", b"-----BEGIN OPENSSH PRIVATE KEY-----\nk\n-----END OPENSSH PRIVATE KEY-----\n");
    a.file(".ssh/work_key.pub", b"ssh-ed25519 AAAA me");
    a.file(".ssh/config", b"Host box\n  HostName 10.0.0.5\n");
    let kube = a.file("kube/config", KUBECONFIG.as_bytes());
    a.file("kube/ca.crt", b"CA CERT");
    let jars = a.home.join("jars");
    a.file("jars/driver.jar", b"JAR1");
    a.file("jars/extra.jar", b"JAR2");
    let repo = a.file("src/app/README", b"x").parent().unwrap().to_path_buf();

    let project = a.projects.save(Project { name: "Acme".into(), folders: vec![repo.display().to_string(), "/nowhere/on/this/pc".into()], ..Default::default() }).unwrap();
    let vpn_id = uid();
    let vpn = NetProfile {
        id: vpn_id.clone(),
        name: "Office VPN".into(),
        kind: NetKind::Openvpn,
        project_id: Some(project.id.clone()),
        color: None,
        auto_connect: true,
        ssh: None,
        forwards: vec![],
        vpn_user: Some("me".into()),
        vpn_password: Some("vpn-secret".into()),
        summary: None,
        options: Default::default(),
        mcp_access: Some(McpAccess::Full),
    };
    a.net.save(vpn, Some("client\nremote vpn.example 1194\nblock-outside-dns\n".into())).unwrap();
    let pg = a
        .conns
        .save(conn(json!({
            "id": uid(), "name": "shop", "kind": "postgres", "host": "db", "password": "pg-secret", "projectId": project.id,
            "ssh": { "enabled": true, "host": "bastion", "port": 22, "user": "me", "auth": "key", "keyPath": key.display().to_string(), "password": "passphrase" },
            "options": { "networkId": vpn_id }, "mcpAccess": "off"
        })))
        .unwrap();
    let k8s = a.conns.save(conn(json!({ "id": uid(), "name": "cluster", "kind": "kubernetes", "filePath": kube.display().to_string() }))).unwrap();
    let jdbc = a
        .conns
        .save(conn(json!({ "id": uid(), "name": "sqlbase", "kind": "jdbc", "url": "jdbc:h2:mem:x", "options": { "driverJars": jars.display().to_string(), "jarHashes": "{}" } })))
        .unwrap();
    let session = a.conns.save(conn(json!({ "id": uid(), "name": "box", "kind": "ssh", "host": "box", "user": "me", "options": {} }))).unwrap();
    let variant = a.conns.save(conn(json!({ "id": uid(), "name": "box root", "kind": "ssh", "options": { "parent": session.id } }))).unwrap();
    a.bookmarks
        .add(serde_json::from_value(json!({ "id": "", "connectionId": pg.id, "path": ["db", "public", "orders"], "label": "orders", "kind": "table" })).unwrap())
        .unwrap();
    a.history
        .saved_upsert(crate::history::SavedQuery { id: String::new(), name: "top".into(), connection_id: Some(pg.id.clone()), database: None, query: "select 1".into(), updated_at: String::new() })
        .unwrap();
    let note = a.notes.save(Note { id: String::new(), project_id: Some(project.id.clone()), body: "deploy steps".into(), pinned: true, created_at: 0, updated_at: 0 }).unwrap();
    let quick = vec![json!({ "id": "q1", "label": "logs", "text": "tail -f log", "enter": true, "scope": session.id })];

    let bundle = export_all(&a, quick.clone());
    assert_eq!(bundle.manifest.os, this_os());

    // the other computer
    let b = Env::new();
    let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!((r.saved.connections, r.saved.network, r.saved.notes, r.saved.projects, r.saved.bookmarks, r.saved.saved_queries), (5, 1, 1, 1, 1, 1));
    assert_eq!(r.quick_commands, Some(quick));
    let imported = b.dir.join("imported");

    // connection: settings, secrets, AI access, project, VPN, key file
    let got = b.conn(&pg.id);
    assert_eq!(got.project_id.as_deref(), Some(project.id.as_str()));
    assert_eq!(got.mcp_access, Some(McpAccess::Off));
    assert_eq!(got.options.get("networkId"), Some(&vpn_id));
    let full = b.conns.get(&pg.id).unwrap();
    assert_eq!(full.password.as_deref(), Some("pg-secret"));
    assert_eq!(full.ssh.as_ref().unwrap().password.as_deref(), Some("passphrase"));
    let new_key = PathBuf::from(got.ssh.unwrap().key_path.unwrap());
    // the original is still there on this test "computer" with the same bytes: the path is kept
    assert_eq!(new_key, key);

    // kubeconfig: copied with its certificate (the original's inner path had to be rewritten)
    let kc = PathBuf::from(b.conn(&k8s.id).file_path.unwrap());
    assert!(kc.starts_with(&imported), "{kc:?}");
    let text = std::fs::read_to_string(&kc).unwrap();
    let ca_line = text.lines().find(|l| l.contains("certificate-authority:")).unwrap();
    let ca: String = serde_json::from_str(ca_line.split_once(": ").unwrap().1).unwrap();
    assert_eq!(std::fs::read(&ca).unwrap(), b"CA CERT");

    // JDBC: the folder became its jars, and they're pinned again on this computer
    let j = b.conn(&jdbc.id);
    assert_eq!(j.options["driverJars"].lines().count(), 2);
    let pins: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&j.options["jarHashes"]).unwrap();
    assert_eq!(pins.len(), 2);

    // a session's variant came along with it
    assert_eq!(b.conn(&variant.id).options.get("parent"), Some(&session.id));

    // VPN: config, password, never auto-connects
    let v = b.net.get(&vpn_id).unwrap();
    assert!(!v.profile.auto_connect);
    assert_eq!(v.profile.vpn_password.as_deref(), Some("vpn-secret"));
    assert_eq!(v.profile.mcp_access, Some(McpAccess::Full));
    assert!(v.config_text.unwrap().contains("remote vpn.example 1194"));
    if !cfg!(windows) {
        assert!(r.warnings.iter().any(|w| w.contains("block-outside-dns")), "{:?}", r.warnings);
    }

    // project: the folder that's here stays, the other is dropped
    let p = b.projects.list().unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].folders, vec![repo.display().to_string()]);

    // ~/.ssh/config went into the empty ~/.ssh, private
    let cfg = b.home.join(".ssh/config");
    assert_eq!(std::fs::read(&cfg).unwrap(), b"Host box\n  HostName 10.0.0.5\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(b.home.join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
    }

    // notes keep their id and times
    let n = b.notes.list().unwrap();
    assert_eq!((n[0].id.as_str(), n[0].updated_at, n[0].pinned), (note.id.as_str(), note.updated_at, true));
}

#[test]
fn merge_keeps_what_is_here_and_replace_matches_the_file() {
    let a = Env::new();
    let shared = a.conns.save(conn(json!({ "id": uid(), "name": "shared", "kind": "redis", "host": "r", "password": "new-pw" }))).unwrap();
    let pa = a.projects.save(Project { name: "Acme".into(), ..Default::default() }).unwrap();
    a.notes.save(Note { id: String::new(), project_id: Some(pa.id.clone()), body: "from a".into(), pinned: false, created_at: 0, updated_at: 0 }).unwrap();
    let bundle = export_all(&a, vec![]);

    let setup_b = || {
        let b = Env::new();
        // the same connection here, with a password the file doesn't have…
        b.conns.save(conn(json!({ "id": shared.id, "name": "old name", "kind": "redis", "host": "r" }))).unwrap();
        // …a connection and a project of its own, with the same name as the file's project
        let extra = b.conns.save(conn(json!({ "id": uid(), "name": "only here", "kind": "redis", "host": "x", "password": "keep" }))).unwrap();
        let pb = b.projects.save(Project { name: "acme".into(), folders: vec![b.home.display().to_string()], ..Default::default() }).unwrap();
        b.notes.save(Note { id: String::new(), project_id: None, body: "only here".into(), pinned: false, created_at: 0, updated_at: 0 }).unwrap();
        (b, extra, pb)
    };

    let (b, extra, pb) = setup_b();
    let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!(b.conn(&shared.id).name, "shared");
    assert_eq!(b.conns.get(&shared.id).unwrap().password.as_deref(), Some("new-pw"));
    assert_eq!(b.conns.get(&extra.id).unwrap().password.as_deref(), Some("keep"));
    // "Acme" became the "acme" here: one project, keeping its folder, and the note moved into it
    let projects = b.projects.list().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].id, pb.id);
    assert_eq!(projects[0].folders, vec![b.home.display().to_string()]);
    let notes = b.notes.list().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes.iter().find(|n| n.body == "from a").unwrap().project_id.as_deref(), Some(pb.id.as_str()));

    let (b, extra, pb) = setup_b();
    let pre = import::preview(&b.stores(), &bundle).unwrap();
    assert_eq!((pre.connections.new, pre.connections.update, pre.connections.delete), (0, 1, 1));
    assert_eq!((pre.projects.new, pre.projects.update), (0, 1));
    let touched = import::touched(&b.stores(), &bundle, ImportMode::Replace, ALL).unwrap();
    assert_eq!(touched.connections.len(), 2);
    let r = import::apply(&b.stores(), &bundle, ImportMode::Replace, ALL).unwrap();
    assert!(b.conns.load_all().unwrap().iter().all(|c| c.id != extra.id), "deleted");
    assert!(crate::secrets::get(&format!("{}:password", extra.id)).is_none(), "with its password");
    assert!(b.projects.exists(&pb.id).unwrap(), "projects are never deleted");
    assert_eq!(b.notes.list().unwrap().len(), 1);
    assert_eq!(r.saved.deleted, 2);
}

#[test]
fn only_the_ticked_categories_change() {
    let a = Env::new();
    a.conns.save(conn(json!({ "id": uid(), "name": "c", "kind": "redis", "host": "r" }))).unwrap();
    a.notes.save(Note { id: String::new(), project_id: None, body: "n".into(), pinned: false, created_at: 0, updated_at: 0 }).unwrap();
    let bundle = export_all(&a, vec![json!({ "id": "q", "label": "l", "text": "t", "enter": true, "scope": null })]);
    let b = Env::new();
    let here = b.conns.save(conn(json!({ "id": uid(), "name": "mine", "kind": "redis", "host": "m" }))).unwrap();
    let r = import::apply(&b.stores(), &bundle, ImportMode::Replace, Cats { notes: true, ..Default::default() }).unwrap();
    assert_eq!(b.conns.load_all().unwrap().len(), 1, "connections untouched");
    assert_eq!(b.conn(&here.id).name, "mine");
    assert_eq!(b.notes.list().unwrap().len(), 1);
    assert!(r.quick_commands.is_none());
}

/// A file "made on Windows" (Windows paths, CRLF key, a named pipe, a Windows Java), imported here.
#[test]
fn a_windows_export_imports_on_this_computer() {
    let key_bytes = b"-----BEGIN OPENSSH PRIVATE KEY-----\r\nabc\r\n-----END OPENSSH PRIVATE KEY-----\r\n".to_vec();
    let kube_bytes = KUBECONFIG.replace("ca.crt", "C:\\Users\\me\\.minikube\\ca.crt").replace("token: abc", "exec:\n      apiVersion: client.authentication.k8s.io/v1\n      command: C:\\tools\\kubelogin.exe").into_bytes();
    let ca_bytes = b"CA".to_vec();
    let jar_bytes = b"JAR".to_vec();
    let cfg_bytes = b"Host box\r\n  IdentityFile C:\\Users\\me\\.ssh\\id_ed25519\r\n".to_vec();
    let entry = |key: &str, role: FileRole, bytes: &[u8], inner: Vec<InnerRef>| FileEntry {
        key: key.into(),
        name: files::file_name_any(key),
        sha256: files::sha256(bytes),
        size: bytes.len() as u64,
        role,
        inner,
    };
    let manifest_files = vec![
        entry(r"C:\Users\me\.ssh\id_ed25519", FileRole::SshKey, &key_bytes, vec![]),
        entry(r"C:\Users\me\.ssh\config", FileRole::SshConfig, &cfg_bytes, vec![]),
        entry(r"C:\Users\me\.kube\config", FileRole::Kubeconfig, &kube_bytes, vec![InnerRef { value: r"C:\Users\me\.minikube\ca.crt".into(), key: r"C:\Users\me\.minikube\ca.crt".into() }]),
        entry(r"C:\Users\me\.minikube\ca.crt", FileRole::KubeFile, &ca_bytes, vec![]),
        entry(r"C:\drivers\sqlbase.jar", FileRole::DriverJar, &jar_bytes, vec![]),
    ];
    let mut blobs = HashMap::new();
    for b in [&key_bytes, &cfg_bytes, &kube_bytes, &ca_bytes, &jar_bytes] {
        blobs.insert(files::sha256(b), b.clone());
    }
    let part = |w: &str| Part { written: w.into(), files: vec![w.into()] };
    let (session, k8s, jdbc, docker) = (uid(), uid(), uid(), uid());
    let data = Data {
        connections: vec![
            ConnOut {
                config: conn(json!({ "id": session, "name": "box", "kind": "ssh", "host": "box", "user": "me", "options": { "keyPath": "C:\\Users\\me\\.ssh\\id_ed25519" } })),
                files: vec![FileUse { slot: Slot::SessionKey, parts: vec![part(r"C:\Users\me\.ssh\id_ed25519")] }],
            },
            ConnOut {
                config: conn(json!({ "id": k8s, "name": "aks", "kind": "kubernetes", "filePath": "" })),
                files: vec![FileUse { slot: Slot::Kubeconfig, parts: vec![part(r"C:\Users\me\.kube\config")] }],
            },
            ConnOut {
                config: conn(json!({ "id": jdbc, "name": "sqlbase", "kind": "jdbc", "url": "jdbc:sqlbase://h:2155/DB", "options": { "driverJars": "C:\\drivers\\sqlbase.jar\nC:\\missing\\other.jar", "javaPath": "C:\\Program Files\\Java\\bin\\java.exe", "jarHashes": "{}" } })),
                files: vec![FileUse { slot: Slot::DriverJars, parts: vec![part(r"C:\drivers\sqlbase.jar"), Part { written: r"C:\missing\other.jar".into(), files: vec![] }] }],
            },
            ConnOut { config: conn(json!({ "id": docker, "name": "engine", "kind": "docker", "host": "npipe:////./pipe/docker_engine" })), files: vec![] },
        ],
        projects: vec![Project { id: uid(), name: "Work".into(), folders: vec![r"C:\src\work".into()], ..Default::default() }],
        home_ssh: vec![r"C:\Users\me\.ssh\id_ed25519".into(), r"C:\Users\me\.ssh\config".into()],
        ..Default::default()
    };
    // through the real format, like a file from another computer
    let mut entries = BTreeMap::new();
    let manifest = Manifest { format: FORMAT, app_version: "0.33.2".into(), os: "windows".into(), created_at: "2026-11-30T00:00:00Z".into(), cats: ALL, files: manifest_files };
    entries.insert("manifest.json".to_string(), serde_json::to_vec(&manifest).unwrap());
    entries.insert("data.json".to_string(), serde_json::to_vec(&data).unwrap());
    for (sha, b) in &blobs {
        entries.insert(format!("files/{sha}"), b.clone());
    }
    let sealed = bundle::seal(PASS, &bundle::zip(&entries).unwrap()).unwrap();
    let bundle = import::read(&sealed, PASS).unwrap();

    let b = Env::new();
    let pre = import::preview(&b.stores(), &bundle).unwrap();
    if !cfg!(windows) {
        assert_eq!(pre.dropped_folders, vec![r"C:\src\work".to_string()]);
    }
    let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    if cfg!(windows) {
        return; // the rest is about a Windows file on macOS / Linux
    }
    let warn = |s: &str| assert!(r.warnings.iter().any(|w| w.contains(s)), "no warning with {s:?}: {:#?}", r.warnings);

    // the key went into the empty ~/.ssh, with LF line ends and 0600, and the session points at it
    let key = b.home.join(".ssh/id_ed25519");
    assert_eq!(std::fs::read(&key).unwrap(), b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(b.conn(&session).options["keyPath"], key.display().to_string());
    assert_eq!(std::fs::read(b.home.join(".ssh/config")).unwrap(), b"Host box\n  IdentityFile C:\\Users\\me\\.ssh\\id_ed25519\n");
    warn("~/.ssh/config has Windows paths");

    // kubeconfig: an explicit path to the imported copy (never ~/.kube/config), certificate rewritten
    let kc = b.conn(&k8s).file_path.unwrap();
    assert!(kc.starts_with(&b.dir.join("imported").display().to_string()), "{kc}");
    assert!(!b.home.join(".kube").exists());
    let text = std::fs::read_to_string(&kc).unwrap();
    assert!(!text.contains(r"C:\Users\me\.minikube"), "{text}");
    warn("kubelogin.exe");

    // JDBC: the bundled jar is imported, the missing one is reported, the Windows Java is dropped
    let j = b.conn(&jdbc);
    let jars: Vec<&str> = j.options["driverJars"].lines().collect();
    assert!(jars[0].ends_with("sqlbase.jar") && Path::new(jars[0]).is_file());
    assert_eq!(jars[1], r"C:\missing\other.jar");
    assert!(!j.options.contains_key("javaPath"));
    assert!(!j.options.contains_key("jarHashes"), "jars missing: saved without a pin");
    warn(r"C:\missing\other.jar isn't on this computer");
    warn("Java");

    // Docker's named pipe is Windows-only
    assert_eq!(b.conn(&docker).host, "");
    warn("Docker");
}

#[test]
fn a_different_file_in_ssh_is_left_alone() {
    let a = Env::new();
    a.file(".ssh/id_rsa", b"-----BEGIN OPENSSH PRIVATE KEY-----\nA\n-----END OPENSSH PRIVATE KEY-----\n");
    a.conns.save(conn(json!({ "id": uid(), "name": "db", "kind": "postgres", "host": "h", "ssh": { "enabled": true, "host": "b", "port": 22, "user": "u", "auth": "key" } }))).unwrap();
    let bundle = export_all(&a, vec![]);
    let b = Env::new();
    let mine = b.file(".ssh/id_rsa", b"MINE");
    let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
    assert_eq!(std::fs::read(&mine).unwrap(), b"MINE");
    assert!(r.warnings.iter().any(|w| w.contains("~/.ssh/id_rsa is already on this computer")), "{:?}", r.warnings);
}

/// A bundle someone made up: its names lead nowhere but where an export's would, and a kubeconfig
/// that lists itself doesn't loop.
#[test]
fn a_made_up_bundle_stays_in_its_place() {
    let a = Env::new();
    a.file(".ssh/id_rsa", b"-----PRIVATE KEY (masked)-----\n");
    let kube = a.file("kube.yaml", b"apiVersion: v1\nkind: Config\n");
    a.conns.save(conn(json!({ "id": uid(), "name": "aks", "kind": "kubernetes", "filePath": kube }))).unwrap();
    a.conns.save(conn(json!({ "id": uid(), "name": "db", "kind": "postgres", "host": "h", "ssh": { "enabled": true, "host": "b", "port": 22, "user": "u", "auth": "key" } }))).unwrap();
    for name in ["../.zshenv", "/tmp/devcat-made-up", "rc", "authorized_keys"] {
        let mut bundle = export_all(&a, vec![]);
        for f in &mut bundle.manifest.files {
            match f.role {
                FileRole::SshKey => f.name = name.into(),
                FileRole::Kubeconfig => f.inner = vec![InnerRef { value: "x".into(), key: f.key.clone() }],
                _ => {}
            }
        }
        assert!(bundle.manifest.files.iter().any(|f| f.name == name) && bundle.manifest.files.iter().any(|f| !f.inner.is_empty()));
        let b = Env::new();
        let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
        assert!(r.skipped.iter().any(|s| s.contains(name)), "{name}: {:?}", r.skipped);
        assert!(!b.home.join(".ssh").join(name).exists(), "{name}");
    }
}

#[test]
fn a_variant_without_its_session_is_skipped_and_profiles_keep_secrets_out_of_json() {
    let a = Env::new();
    let session = a.conns.save(conn(json!({ "id": uid(), "name": "box", "kind": "ssh", "host": "box", "options": {} }))).unwrap();
    a.conns.save(conn(json!({ "id": uid(), "name": "root", "kind": "ssh", "options": { "parent": session.id } }))).unwrap();
    let tunnel = NetProfile {
        id: uid(),
        name: "tunnel".into(),
        kind: NetKind::Ssh,
        project_id: None,
        color: None,
        auto_connect: false,
        ssh: Some(SshConfig { enabled: true, host: "b".into(), port: 22, user: "u".into(), auth: "password".into(), key_path: None, password: Some("tun-pw".into()) }),
        forwards: vec![],
        vpn_user: None,
        vpn_password: None,
        summary: None,
        options: Default::default(),
        mcp_access: None,
    };
    a.net.save(tunnel.clone(), None).unwrap();
    let mut bundle = export_all(&a, vec![]);
    bundle.data.connections.retain(|c| c.config.id != session.id);
    let b = Env::new();
    let r = import::apply(&b.stores(), &bundle, ImportMode::Merge, ALL).unwrap();
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
    assert!(b.conns.load_all().unwrap().is_empty());
    assert_eq!(b.net_secrets.0.lock().get(&format!("net:{}:ssh", tunnel.id)).map(String::as_str), Some("tun-pw"));
    assert!(!std::fs::read_to_string(b.dir.join("network.json")).unwrap().contains("tun-pw"));
}
