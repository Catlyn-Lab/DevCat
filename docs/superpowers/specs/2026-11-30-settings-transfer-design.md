# Move DevCat's setup to another computer: design

## Intent

The user runs DevCat on two PCs (possibly Mac and Windows). Setting up every connection, VPN, note and quick
command a second time, with passwords and driver / key files, is a hassle. They want to **export everything on
one PC into one file and import it on the other**, and after import nothing needs setting up by hand.

Success: export on A, copy the file over, import on B, and each connection, VPN, SSH session and JDBC connection
connects without being re-entered or re-pointed at files.

## Goals

- One file holds everything in the Connections tab, the network profiles, notes and quick commands, **with**
  their passwords and the files their settings point at.
- The file is encrypted with a passphrase. Without the passphrase it reveals nothing (no names, no hosts).
- On import the user sees what's in the file and picks, per run, **Merge** or **Replace** (see below).
- Works across macOS / Windows / Linux: paths and keychains are rewritten for the importing computer.

## Non-goals

- Live sync between PCs (memory sync exists for memory; this is a manual, one-shot transfer).
- Sharing with other people. The file holds every password; the UI says so.
- Query history, rooms, ticket boards, integrations / bots, agent sessions, memory, appearance settings, MCP sync
  state. (They can come later as more categories; the format must allow adding categories.)
- Phone, browser build, `devcat serve`'s web UI, agents. The commands are desktop-only and stay out of
  `remote/dispatch.rs`, `mobile/`, `agent_tools/` and `devcat mcp`.

## Anti-goals (a failure even if it works)

- A file that's readable without the passphrase, or passwords ever written unencrypted to disk (no temp files).
- Secrets passing through the webview. The webview sends paths, the passphrase and choices; Rust reads and writes
  the keychain and files.
- An import that silently auto-connects a VPN or starts SSH forwards on the new PC.
- An import that half-applies and leaves dangling references (a connection pointing at a project or network
  profile that didn't come in).

## Constraints from the code (see the report in this session for refs)

- Stores: `connections.json` (`ConnectionStore`, secrets `"{id}:password"`, `"{id}:ssh"` in the keychain),
  `projects.json`, `bookmarks.json`, `saved_queries.json`, `network.json` + `network/<id>.ovpn|.conf`
  (`NetStore::save(profile, config_text)`, secrets `"net:{id}:password"`, `"net:{id}:ssh"`), `notes.json`.
  `net:{id}:session` is runtime-only: never exported.
- Quick commands live only in the window's localStorage (`devcat.quickCommands`, `quickCommands.ts`).
- Ids cross-reference each other (project ids, connection ids in bookmarks / saved queries / quick-command scope /
  SSH variants' `options.parent` / k8s forward `options.k8sConnId`, network ids in `options.networkId`,
  `ssh://devcat-<connId>/…` folder URIs). **Ids are kept as they are**, which keeps every reference valid.
- Saving must go through the existing save paths so their checks run: projects first (`save_connection` nulls an
  unknown `projectId`), SSH-session parents before variants, `net_save` id/config checks, JDBC `pin_jars`.
- `mcpAccess` is the user's own policy; import keeps the exported value (this is the user acting, not an agent).

## Approaches

- **A. Backend builds one encrypted file (chosen).** Rust gathers stores + keychain + referenced files into a zip,
  encrypts it with a passphrase; import previews then applies through the existing save code. Secrets never reach
  the webview; works across OSes; supports merge and replace.
- B. Webview gathers via existing commands and writes the file. Rejected: every secret crosses the webview, and
  reading arbitrary jar / key files from the page fights the fs plugin scope.
- C. Copy the data folder and keychain vault (like `devcat dev-copy-data`). Rejected: Windows / Linux keychains
  can't be listed, no merge, carries machine-specific state, paths still point at the old PC.

The user picked A.

## What's in the file

Categories (each can be unticked at export and at import):

| Category | Contents |
|---|---|
| Connections | every `ConnectionConfig` (all kinds, SSH sessions included), its keychain secrets, plus `projects`, `bookmarks`, `saved_queries` (they're what the Connections tab shows) |
| Network | every `NetProfile`, its config text, its keychain secrets; `autoConnect` is exported but **forced off on import** |
| Notes | every `Note`, plus `review-images/` files the exported notes reference (builder: check how bodies reference them) |
| Quick commands | the `commands` list from localStorage (not `visible`) |
| Files | copies of files the settings point at (below) |

Unticking Connections while keeping Network (or the reverse) can leave references dangling; the export dialog
warns, and import clears references to items that neither the file nor this PC has (e.g. `networkId` → none),
listing them in the result.

### Referenced files

Bundled by default:

- SSH private keys: connection `ssh.key_path`, SSH session `options.keyPath`, tunnel profile `ssh.key_path`
  (`~` expanded). Also the matching `.pub` if present.
- Kubeconfigs: `file_path` of k8s connections, each entry of a PATH-style list; empty means `~/.kube/config`,
  which is bundled too.
- JDBC `options.driverJars`: each jar; a folder entry bundles the `.jar` files in it (not recursive, matching how
  the driver loader reads folders; builder: confirm in `db/jdbc.rs`).

Listed but **off by default** (user ticks them): SQLite database files (data, can be large).

Never bundled: `options.javaPath` (a JDK is OS-specific and large; on import, if the path doesn't exist it's
cleared so DevCat finds Java itself), JDBC-over-SSH jar paths (they're on the remote host), Docker sockets,
`jarHashes`, anything on an `ssh://` path.

The export dialog lists every file with its size and the settings that use it; a missing file is shown as missing
and skipped. Limit: 200 MB per file (builder may tune), refused with a clear message.

On import each bundled file is written to `<data>/imported/<first 12 hex of sha256>/<original file name>` (mode
0600 on Unix; a folder per hash so names never clash and re-imports dedupe). **Exception:** if the setting's
original path exists on this PC with identical contents, the original path is kept. The setting is rewritten to
the new path; a JDBC folder entry becomes the list of imported jar paths. Kubeconfig auth plugins (`aws`,
`gcloud`, `kubelogin`) still need installing on the new PC; the result screen says so when a kubeconfig uses
`exec`.

### SSH files that settings don't name (user's choice: bundle, never overwrite)

DB-over-SSH with no key path tries `~/.ssh/id_ed25519`, `id_ecdsa`, `id_rsa` (`db/ssh.rs` `key_candidates`), and
SSH sessions run the system `ssh`, which reads `~/.ssh/config`. When the Connections category has any SSH-based
item, export also bundles `~/.ssh/config` and the default identity files (`id_ed25519`, `id_ecdsa`, `id_rsa` and
their `.pub`) that exist, listed in the file list like other files (each can be unticked).

On import each goes to `~/.ssh/<same name>` **only if no file with that name exists there**; `~/.ssh` is created
0700 if missing, private keys 0600, `config` 0600, `.pub` 0644, CRLF → LF for keys. If the name exists (even with
different content) it is left alone, the copy goes under `<data>/imported/…`, and the result says so. Lines in
the imported `config` that name Windows paths (`IdentityFile C:\…`, `%USERPROFILE%`, Windows `ProxyCommand`
executables) are listed as warnings; DevCat doesn't rewrite them. ssh-agent / Pageant keys that exist only in the
agent can't be exported; the result mentions it when a session uses agent auth.

### Kubeconfig contents

Files a bundled kubeconfig names (`certificate-authority`, `client-certificate`, `client-key`, `tokenFile`) are
bundled too, and the **imported copy** of the kubeconfig is rewritten (YAML) to point at their imported paths; the
user's original is never edited. The "keep the original path when identical" rule compares the original bytes
and applies only when no inner path needed rewriting. `exec` commands that are Windows paths or `.exe` are
flagged ("install `<tool>` on this PC").

### Duplicates and projects

- **Projects match by id, then by name (case-insensitive)**, because `ProjectStore::save` refuses two projects
  with the same name. A file project that matches a local one by name only is mapped to the local id, and every
  reference to it in the file (connections, profiles, notes) is rewritten to that id. This is the one exception
  to "ids are kept".
- Connections and profiles with the same kind + name + host as a local item but another id are flagged in the
  preview as "looks like a duplicate"; import still saves both.

### Project folders

`Project.folders` are machine paths. On import a local folder is kept only if it exists on this PC; an
`ssh://devcat-<id>/…` folder is kept if that connection exists after import. Dropped folders are listed in the
preview ("2 project folders not found on this PC") so the user can re-add them.

## Across operating systems (must-work case: exported on Windows, imported on Fedora)

The user runs DevCat on Windows, macOS and Fedora Linux. **Windows → Fedora is the reference flow** and gets its
own test. What has to hold:

- **Windows paths parsed on Linux.** `std::path::Path` on Linux doesn't split `C:\Users\me\.ssh\id_ed25519` on `\`.
  The manifest stores each original path plus the OS it came from, and file-name / "is this a Windows path"
  logic handles both separators and drive letters explicitly, whatever OS runs the import.
- **Defaults resolve per OS.** An empty kubeconfig path on Windows means `%USERPROFILE%\.kube\config`; export
  bundles that file and import writes it under `<data>/imported/…` and sets the path explicitly (never overwrites
  `~/.kube/config` on Fedora). Same for `~` in key paths: expanded on the exporting machine.
- **Permissions.** Imported private keys and kubeconfigs are written 0600 (OpenSSH on Fedora refuses a key
  readable by others); `<data>/imported/` is 0700.
- **Line endings.** A key saved on Windows can have CRLF, which some OpenSSH versions reject ("invalid format").
  On import, files recognised as PEM / OpenSSH private keys get CRLF → LF; everything else is copied byte for byte
  (sha256 is checked against the bundled bytes before any normalising).
- **Settings that only make sense on the old OS are reset, and listed in the result:** `javaPath` that doesn't
  exist → cleared (auto-detect); Docker `host` that's an `npipe://` on Linux (or a unix socket on Windows) →
  cleared to the default for this OS; project folders like `C:\…` → dropped (as above); SQLite path rewritten to the
  imported copy or, if not bundled, kept and flagged as missing.
- **Keychain on Linux.** Secrets go through `keyring`'s Secret Service (GNOME Keyring / KWallet on Fedora). If
  Secret Service isn't available or locked, `secrets::set` fails: import must **not** count that item as done.
  It reports "N passwords couldn't be saved: the system keyring isn't available" and keeps the settings, so the
  user can unlock the keyring and import again (merge re-saves them).
- **VPNs.** OpenVPN / WireGuard config text is OS-neutral, but `.ovpn` lines that only work on Windows
  (`block-outside-dns`, `dhcp-option` handled by the Windows TAP driver, `route-method`, `ip-win32`, Windows paths
  in inline-able directives that weren't inlined) get a warning in the result; DevCat doesn't edit the config.
  Builder: check how DevCat runs OpenVPN / WireGuard on Linux (helper, `pkexec`, `wg-quick`) and say in the result
  if the tool isn't installed.
- **Text encoding.** Everything in the bundle is UTF-8 JSON; Windows file names with non-ASCII characters keep
  their names.

## File format

`<name>.devcat` (default name `DevCat setup <date>.devcat`).

```
magic   "DEVCATX1"         8 bytes
kdf     argon2id params    m_cost (KiB), t_cost, p_cost as u32 LE
salt    16 bytes
nonce   24 bytes
body    XChaCha20-Poly1305(zip bytes), with the header above as associated data
```

- Key: Argon2id(passphrase, salt), 32 bytes; defaults m=64 MiB, t=3, p=1. `argon2` and `chacha20poly1305` are
  already in Cargo.lock transitively; add them as direct deps. Wrong passphrase / tampered file → one message,
  "Wrong passphrase or damaged file".
- Zip (existing `zip` crate) contains `manifest.json` (`format: 1`, app version, OS, created time, category
  counts, file list with sha256 / size / original paths), `connections.json`, `projects.json`, `bookmarks.json`,
  `saved_queries.json`, `network.json` (profiles with config text and secrets inline), `notes.json`,
  `quick_commands.json`, `files/<sha256>`, `review-images/…`. Secrets are inline in the JSON **inside** the
  encrypted zip only.
- Built and read in memory; no plaintext temp files. Whole file capped (e.g. 512 MB).
- Passphrase: at least 8 characters, typed twice at export. No recovery; the dialog says so.
- Reader refuses unknown `format` major versions; unknown extra entries are ignored (future categories).

## Merge and Replace

Matching is by id, per ticked category.

- **Merge:** items in the file are saved over same-id items on this PC (settings and secrets); this PC's other
  items stay. A local password stays when the file has none for that item. A project on both PCs keeps its local
  folders plus the file's folders that exist here. Notes: a same-id note keeps the newer `updated_at`. Quick commands: same id replaced, others kept,
  order = this PC's order then new ones.
- **Replace:** after saving the file's items, this PC's items **of the ticked categories** that aren't in the file
  are deleted, with their keychain secrets (and network config files). A same-id item's local password is
  deleted when the file has none. **Projects are never deleted** (memory, ticket boards and window state are
  filed by project id); projects matched in the file get the file's name / color / description and the folder
  rule above. Before deleting or overwriting a network
  profile that's connected, it's disconnected. Connections with open tabs: the builder follows whatever
  `delete_connection` does today.
- Order of apply: projects → network profiles → connections (parents before SSH variants) → bookmarks / saved
  queries → notes → quick commands. Replace deletes run last, in reverse.
- Errors: every item is validated before anything is written (dry run through the same checks where possible); an
  item that can't be saved is skipped and listed, the rest still apply. A JDBC connection whose jars can't be
  pinned is saved without the pin and flagged (builder: check whether `pin_jars` can be skipped; otherwise save
  and report "open and save it after fixing the jars").

## User interface

- **Entry points:** Settings menu (`SettingsMenu.tsx`) gets "Export setup…" and "Import setup…". The Connections
  tree background menu (`backgroundMenu()` in `tree/menus.tsx`) gets the same two items.
- **Export dialog:** category checkboxes with counts; the file list (path, size, used by, missing / off-by-default
  SQLite); passphrase ×2; a warning line "This file contains every password and key. Keep it private.";
  Export → system save dialog → done toast with the path.
- **Import dialog:** pick file → passphrase → preview (counts per category: new / will update / will delete
  under Replace; files; dropped project folders; warnings) → Merge / Replace radio (Merge default; choosing Replace
  shows the delete counts in red) → Import → result list (saved, skipped with reason, follow-ups like kubeconfig
  auth tools). The connections tree, network panel and notes reload afterwards.

```
Import setup
  File: DevCat setup 2026-11-30.devcat   (from macOS, DevCat 0.33.2)
  [x] Connections   23  (5 new, 18 update)      [x] Network      4  (all new)
  [x] Notes         12  (12 new)                [x] Quick cmds   9  (2 update)
  Files: 6 (3 keys, 2 jars, 1 kubeconfig)       2 project folders not on this PC
  (•) Merge: keep this PC's other items   ( ) Replace: make this PC match the file
                                                         [Cancel] [Import]
```

## Commands (desktop only)

- `setup_export_scan(categories) -> ExportScan` — counts and the referenced-file list (no secrets).
- `setup_export(path, passphrase, categories, extra_files, quick_commands) -> ExportResult` — `quick_commands` is
  the JSON from localStorage.
- `setup_import_open(path, passphrase) -> ImportPreview` — decrypts and keeps the parsed bundle in memory under a
  token (dropped after apply / cancel / 10 min).
- `setup_import_apply(token, mode, categories) -> ImportResult` — returns the quick commands to write; the window
  writes them to localStorage (merge or replace) and other windows pick them up through the storage event.

Rust module: `src-tauri/src/setup_transfer/` (`bundle.rs` format + crypto, `export.rs`, `import.rs`, `files.rs`
path collect / rewrite). Frontend: `src/features/setupTransfer/`.

## Testing

Rust unit tests: encrypt / decrypt round trip, wrong passphrase, tampered byte, unknown format; export → import
into a fresh temp data dir restores configs, secrets (test keychain backend), network config text, files with
rewritten paths; merge vs replace (extras kept vs deleted, secrets deleted); identical-file path kept; missing
project folder dropped; `autoConnect` forced off; parent-before-variant order. **A fixture bundle "exported on
Windows"** (Windows paths, CRLF key, empty kubeconfig path meaning `%USERPROFILE%`, `npipe` Docker host, `C:\`
project folder, a `javaPath`) imported by a test that runs on Linux CI: paths rewritten, key LF and 0600, Docker
host and `javaPath` reset, folder dropped, keyring failure reported rather than swallowed. Manual check before
release: real export on Windows, import on Fedora, connect SSH session, JDBC, k8s and an OpenVPN profile. Frontend: a test for quick-command
merge / replace.

## Left to the builder

Exact dialog layout and copy, size limits, the Argon2 cost if 64 MiB is too slow on low-end machines, how review
images are referenced, helper boundaries between modules.
