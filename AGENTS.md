# DevCat: notes for developers and coding agents

## Issues and pull requests

Use the templates in `.github/` (GitHub fills them in; with `gh issue create` / `gh pr create --body`,
follow the same sections):

- **Bug** (`bug` label): Problem (steps, example, environment) · Why (from reading the code) · Proposal · Notes.
- **Feature** (`enhancement` label): What · Expected · Notes (code pointers; what it means for SSH folders,
  the phone / browser version, agent tools, security).
- **Pull request**: Summary · `Closes #N` · Test plan (tick what you ran, leave manual checks unticked) · Notes.
- Titles start with the area: `Page review: …`, `DevCat Agent: …`, `Terminal: …`.
- Plain words. Name files with their paths. A big feature gets one issue per part that can ship on its own,
  linked to each other.

## Rule: the SSH workbench is desktop-only

The Xshell-style features (SSH sessions in the sidebar, SFTP tab, quick-command bar, session port
forwards, and pasting or dropping images into a terminal on an SSH host) live in the desktop app
only. **Don't add them to DevCat Mobile** (`mobile/`), the phone dispatcher
(`src-tauri/src/remote/dispatch.rs`) or the browser version, unless you've read the limitations
below and the change handles each one explicitly.

Why the phone can't simply reuse the desktop flow:

- **Files land on the wrong machine.** The phone talks to DevCat on the computer, and the computer
  talks to the SSH host. A file the phone sends ends up on the computer (`paste_dir`, agent
  attachments); an agent running on the SSH host can't read that path. Anything meant for the host
  must be copied there (see `remote::stage_bytes` / `sftp::remote_stage_files`) and the *host's*
  path typed into the terminal.
- **The clipboard is the computer's, not the phone's.** `remote_paste_image` reads the desktop OS
  clipboard. From a phone it would paste whatever happens to be on the computer.
- **Saved passwords.** SSH sessions keep their password in the computer's keychain and DevCat types
  it into the login prompt (`pty.rs`, `AutoPass`). Letting a paired phone open a session would let it
  log in to the server with that password; that needs its own consent and audit design first.
- **Port forwards listen on the computer.** A session's forwards (`claude/ssh_forward.rs`) bind
  127.0.0.1 on the computer, so a phone starting one would open a port it can't reach, and log in
  with the saved password (see above).
- **Transfers are long-running.** SFTP jobs stream over the computer's `ssh` and report progress as
  desktop window events (`sftp-progress`), which the phone protocol doesn't carry.

What the phone side does today: `list_connections` leaves SSH sessions out, and `pty_open` refuses
an SSH-session folder (`ssh://devcat-…`). Keep it that way unless the work above is done.

### Agents on SSH hosts

Two ways an agent works on a server, both desktop-only, nothing installed on the host:

- **A DevCat Agent chat in an `ssh://` folder** (`agent_ssh.rs`): `read`, `write`, `edit`, `glob`, `grep`, `shell` and
  `git` are swapped for versions with the same names and inputs that run one small POSIX sh script per call over
  the system `ssh` (`remote::exec`). The logic stays the harness's (`tools::fs::numbered` / `replaced`, `tools::git`'s
  `read_only` / `harmless_with`, with the repository's config read on the host): only the I/O moves. The chat probes
  the host once (`agent_ssh::probe`: its real folder, home, OS, shell, ripgrep, `timeout`, git, and the project's rule
  files) for `prompt::system_prompt_remote`. Hooks, skills and the OS sandbox are off there (they're this computer's),
  attachments are copied to the host (`agent_ssh::stage`), and DevCat's own tools that write files (`db_dump`,
  `db_export`) never treat the `ssh://` folder as a local one (`agent_tools::on_ssh_host`). The phone dispatcher
  refuses these chats (`agent::on_ssh_host`).
- **`ssh_*` tools for SSH sessions** (`agent_tools/ssh.rs`, the same tools with a `session` input): only for a session
  whose AI access the user set (`ssh::access`: **Off** when unset, unlike other connections), only where
  `Scope::ssh` (a desktop chat, `devcat mcp` and its bridge calls; never a phone's, a chat app's, a delegate's or a job's
  chat, nor `unattended` / room runs), over MCP changing ones need **Full**, and `ssh_read` / `ssh_grep` refuse
  secret-like files (`integrations::text::secret_like`). SSH sessions stay out of `agent_tools::visible`: no database,
  connection-editing or brief tool sees them. A chat that has these tools (or works on a host) is refused to a phone
  too, and a chat app gets no approval or question buttons for it (`integrations::bridge`, `press` checks again):
  it's answered on the computer. `ssh_grep` also drops hits in secret-like files, and `ssh_read` checks what a link
  points to on the host (`Host::real_path`).
- **A Claude Code tab in a session's folder, the server without `claude`** (`claude/ssh_claude.rs`, from `pty::open`
  with origin "desktop" only): this computer's Claude Code starts in `<data>/ssh-work/<session id>` with `devcat mcp`
  for the session's project (`mcp_sync::ssh_config`) and a system prompt sending its work to the `ssh_*` tools. Same
  opt-in: the session's AI access must be Read or Full, else the tab tells the user how to turn it on.

## Connections over MCP

Agents get what DevCat manages through the tools in `src-tauri/src/agent_tools/` (one file per area: `mod.rs`
connections, schema, query, dump, export, drop, k8s get / logs, `brief`; `db.rs`, `k8s.rs`, `docker.rs`,
`rabbitmq.rs`, `network.rs` VPNs and tunnels, `ssh.rs` SSH sessions (see above), `workspace.rs` adding and editing
connections, history, scheduled jobs, tickets):
built into the DevCat Agent, and served to other agents by `devcat mcp` (`mcp_server.rs`, `tools_for`), which Sync
MCP (`mcp_sync.rs`) writes into the agents' configs (`AGENTS`; the same code serves `devcat mcp sync|status|remove`,
`mcp_cli.rs`). Sync writes only into agents the user accepted (`SyncState::accepted`; a
new one is offered, never written by itself), changes only the entry named `devcat`, keeps what the user added to it
and, in a config that may hold comments, edits in place (`jsonc_servers`). Once synced, the DevCat that serves `devcat mcp` watches the configs
(`mcp_sync::watch`). Add an agent only with a config format its own docs give. Keep one implementation: a new tool
goes in `agent_tools/` and both get it. `for_scope` only offers tools for what the folder has (no Docker tools
without a Docker connection), and `devcat mcp` tells the agent when that changes (`notifications/tools/list_changed`).
Which connections, network profiles, notes and ticket boards an agent sees follows its folder (`agent_tools::Scope`,
`in_reach`, a project's `folders`). Each connection's AI access (`McpAccess`: off / read / full,
`ConnectionConfig::agent_access`) decides the rest: off hides it from every agent, and over MCP changes need full
(`may_change`; connections without the setting follow the project's `mcp_writes`; a read-only connection is never
full). Network profiles have their own (`NetProfile::agent_access`, default read: status, logs and connect; full
also disconnect and edit). Rules that hold whatever the caller: a connection an agent adds gets AI access read;
agents never raise a connection's or profile's access (an edit may turn `read_only` on, never off); an agent's edit
(`devcat_connection_edit`, only connections it sees, SSH sessions and JDBC never) that points a connection elsewhere
(host, port, url, file, network, options, a weaker ssl_mode) needs a new password on every kind that logs in with one,
whatever the keychain returned, so the saved one never goes to a server the agent chose, and can't change where a
connection through an SSH tunnel goes; pointing it elsewhere or a new `user` drops AI access full to read, and an
edit saves nothing if the user changed the connection meanwhile; VPN configs an agent writes can't run programs
(`network::agent_config_problem`, the passwordless helper's checks); jobs stay in the agent's folder and never Bypass;
secret-looking values are hidden (`redact_secrets`). A run fed outside text (a ticket's agent: `Scope::unattended`)
gets no tool that reaches boards, jobs, connection setup, profile changes, notes or rooms, and tests only existing
connections; a ticket's Claude Code gets the same through `devcat mcp --unattended` (`mcp_sync::run_config`) and the
bridge (`Call::unattended`: a call can narrow its scope, never widen it). `devcat mcp` logs every call in
`mcp_audit.rs` (the UI's MCP activity). `devcat_open_file` (`workspace.rs`) shows the user a file in the window
through `opened::show`, the same queue as a file opened with DevCat: it returns only where the file opened, never its
content, opens a `.ovpn` as text rather than in the VPN import form (`OpenedFile::agent`), and an unattended run
doesn't get it. `db_open_query` (`workspace.rs`, `opened::show_query`, "opened-queries") opens SQL in a query tab
the same way and may run it there once (`autoRun`): a read by its words runs on a read-only session
(`db_execute_read_only`), anything else only where `may_change` allows (`run_mode`), since the window's own session
would otherwise run what the agent may not.
`agent_delegate` (`workspace.rs`) hands a task to a DevCat Agent connection only if the user turned
on `AgentSettings::delegate` for it (`ai::delegates`; off by default, and no tool at all without one): a chat in the
caller's folder (or below, like jobs), never Bypass, where whatever would ask the user is refused at once
(`agent_jobs::is_delegated`: nobody watches it, and the caller would wait forever), with no DevCat tools (`connections: false`, so it can't
delegate on), a task capped to a share of the model's window (`task_fits`), and only a short answer and the changed
files back. It needs the open DevCat and isn't offered to unattended runs.

Judging a query by its words can be fooled, so a query DevCat lets through only because it looks like a read (an
agent's `Kind::Query`, read access over MCP, `db_export`, a read-only phone) runs on a read-only session
(`St::read_only_driver`), where the driver and, where it can, the server refuse writes. A kubeconfig an agent names
may not log in by running a program (`infra::k8s::agent_kubeconfig_problem`). The ticket worker runs git without
the repository's hooks unless the board allows commands, and no git at all in a repository whose git settings
(config, attributes, hooks) changed while the agent worked (`tickets::worker::git_setup`), nor in a worktree
board's clone whose shared settings changed since its job started (`shared_setup`: another run's agent).

Over MCP the user holds three more things (`mcp_gate.rs`, `models.rs`). **Pause AI access** refuses every tool call.
**Ask me before an agent changes data** (`ConnectionConfig::mcp_confirm`): every tool that changes data calls
`mcp_gate::ask_first` after its other checks, so a new one must too; it refuses in an unattended run, and with neither a
window nor a phone that may answer. **One exception** to "the window only": a phone or browser paired with **full**
access may answer (`mcp_approval_pending`, `mcp_approval_answer`; `mcp_gate::may_answer`, `dispatch::FULL_ONLY` and
`WRITES`). It shows the whole statement; one too long for that can only be refused there. Never an agent, a read-only
device, another computer or a chat app (its note names neither the connection nor the change), and a change on an SSH
session never leaves the window (`Ask::at_computer`). The test `only_a_phone_with_full_access_answers` guards it. A project can be mapped to git
remotes: a clone counts as a code folder once the user allowed that folder (`project_clones.rs`, by path, `origin` and
project; the answer is a window command only), because a folder's `.git/config` can claim any remote. It
can be limited to some agents (`Project::agents`, applied by `projects_for`): that goes by the name an agent gives itself, so it isn't a security boundary.

A connection behind a tunnel profile (SSH or Kubernetes port-forward) connects to the matching forward's live local
port (`network::route`, used by `db::ssh::open_endpoint` and RabbitMQ's client). A driver that uses it keeps
`Endpoint::through` and returns it from `Driver::through`, so `state::cached` drops the session once the tunnel
reconnected. Check certificates against `Endpoint::server`, never less strictly because of the tunnel; where the
library can't tell the two names apart (Postgres and MySQL `verify-full`, MongoDB) the check fails and the error says why.

One exception to "both get it": what can't be undone is for the DevCat Agent only (`db_drop_database`,
`db_restore`, `k8s_delete`, `docker_remove`, `rmq_delete`, `net_profile_delete`, `db_import` emptying the table
first), because the user confirms it by typing its name (`Tool::confirm`, which the harness asks for whatever the
policy, hooks or "always allow"), and over MCP DevCat can't ask; the phone dispatcher refuses that confirmation too.
Such a tool isn't offered when `Scope::mcp` and refuses to run there. Keep any new tool that can't be undone the same
way. A chat opened from a connection (`agent_open` with `connection_id`, "Ask DevCat Agent") starts with
`agent_tools::brief`: that connection's structure, never its rows.

VPNs, tunnels, scheduled jobs, ticket runs and rooms live in the open DevCat, not in the `devcat mcp` process each
agent starts. So with DevCat open (app or `devcat serve`), `devcat mcp` hands each call to it over `agent_bridge.rs`
(127.0.0.1, a random port and token in `<data>/agent-bridge.json`, one JSON line each way) and DevCat runs the same
tool with the same scope (`tools_for(…, in_app)`); with DevCat closed it runs the call itself, passive
(`network::set_passive`: it never starts networks), and tools that need DevCat say so. Sync MCP and the bridge are
about this computer, so they stay out of the phone dispatcher, like the SSH workbench above.

## Remote computers (`computers.rs`, `crates/remote-client`)

The desktop is a second kind of client of the phone protocol: Sidebar → Computers pairs with another
computer's DevCat (its pairing link) and shows a terminal or Claude Code running there as a tab
(`docs/remote-computers.md`). The other computer sees a device that is a **full-access phone**: it
can start any program in any folder and type into any terminal there. That is the feature; pair it
Full, and a Read-only pairing can only watch.

- **Same dispatcher, nothing new on the host.** Pairing, approval, Full / Read-only, revoke and every
  refusal live in `remote/dispatch.rs`. Don't add a command or relax a check there for the desktop
  client. Host wording says "device", not "phone". Two exceptions. **The first**, at the owner's request (22 Dec 2026):
  `ai_sessions` and `ai_conversation` (`ai/history.rs`), the past sessions of every coding agent in a folder and one
  of them as Markdown. Any paired device with **Full** access may call them, a computer or a phone. A Read-only
  device is refused (`dispatch::FULL_ONLY`, `may_call`), SSH folders are refused, and secrets in titles, prompts
  and text are hidden on the host before they are sent (`chat_search::redact`). The host does all of this; never
  move a check to the client. `ai_folders` (23 Dec 2026) has the same
  rule: it lists the folders that hold those sessions. The exception covers these three commands only. The test
  `past_conversations_need_full_access` guards it.
- **Second exception: `connections_share`** (`conn_share.rs`, 23 Dec 2026, #18), the host's connection definitions,
  projects and AI access for the panel's **Copy connections from here…**. Keep these rules:
  - Only another computer paired with **Full** access may call it: a Read-only device, a phone and a browser are refused.
    It stays out of `CALLS`: `computers_connections_pull` calls it, on the user's click only, never on a timer, on
    connecting or at start.
  - The host never sends a secret: no password, connection string with a login or an unknown parameter, kubeconfig, key or
    path to one. `OPTIONS` and `URL_KEYS` are allowlists; add only what can't hold a secret. SSH sessions, JDBC and
    what only exists on that computer (a SQLite file, a local Docker) stay out. What is left out is named with the reason.
  - The importing computer checks everything again (`problem`), ids too: they are parts of keychain keys. The window shows each item
    with its address and changes, nothing ticked, and `computers_connections_apply` saves only ticked items of the list it showed.
  - A connection whose host, port, user, URL, options, tunnel, VPN or TLS changes (`moved`) has its saved password deleted
    **before** it's saved, and the user enters it again.
  - AI access starts **Off** for a new connection, and for one that moved, changed project or is no longer read-only,
    unless the user picks the other computer's in its row. A project's `mcp_writes`, folders and (for one that is here) allowed agents never come along.
- **Pairing without a code** (`remote/server.rs` `may_ask`, `remote/tailscale.rs`): a computer may ask to pair without one
  only if Tailscale says it's the user's own (`is_own`: same user, no tags, not shared in), one at a time, five in ten
  minutes. Both sides show six digits made from that connection (`pair_number`), so someone in between shows others. It
  always waits for a person: `devcat serve --approve` never answers it. `GET /devcat.json` (name, OS, version) is
  answered to those computers only. A phone with **Full** access may answer (`pair_asks` in `FULL_ONLY`, `pair_ask_answer`
  in `WRITES`); neither is in `CALLS`. The test `own_computers_pair_with_a_number_instead_of_a_code` guards it.
- **Bots of a paired computer** go through `bots_read` / `bots_write` (`computers::bots`), a path of their own that
  stays out of `CALLS`; the host checks them as it does a phone's (see Bots).
- **`computers_call` has its own allowlist** (`computers::CALLS`: `pty_*`, `agents`, `home_dir`,
  `list_projects`, `claude_projects`, `claude_sessions`, `ai_sessions`, `ai_conversation`, `fs_list`,
  `ai_providers_list`, and for a pasted file `paste_dir`, `fs_upload`, `fs_upload_cancel`). Adding to it is a security change: say why in the PR, and keep the
  test that lists what must stay out. `fs_upload` writes a file on the other computer, so
  `computers_call` accepts it only with `dir` equal to the `paste_dir` that computer last returned and
  never with `overwrite: true` (`check_upload`); without that, a bad page in the window could write any file there.
- **The client's key is its own**, `<data>/computers/key` (0600), not the host key in `<data>/remote/`.
  Don't share them: a host "reset identity" must not unpair the computers, and one revoke must not
  take down the other role.
- **Its events never become local ones.** Another computer's events arrive as `computer-event` /
  `computer-conn` window events (emitted to the windows only, not through `events::emit`, whose taps
  hand events to phones). Never re-emit them as `pty-output` / `remote-pty-opened`: a remote `pty-output`
  would reach the local terminals' listener and a remote `remote-pty-opened` would open a local tab.
- **Terminals go through `features/terminal/ptyBackend.ts`** (`localPty` / `remotePty`). New terminal
  code calls the backend, not `api.pty*`. Writes to another computer are one in flight per terminal,
  keys typed meanwhile joined (`remoteQueue.ts`: the host runs calls in tasks of their own, so two
  quick writes can arrive swapped). After a lost connection the tab re-attaches and shows only the
  bytes past what it showed (`pty_attach`'s `end`).
- **What stays refused**, as for phones: SSH-session folders in `pty_open`, private folders, saved
  passwords, the SSH workbench, rooms, memory sync, page review, the agent bridge, setup export / import
  (see the rules above). A remote tab doesn't widen any of them.
- **Files in a remote tab** would land on the wrong machine, so a pasted or dropped file or image is copied to the
  other computer (`paste_dir`, `fs_upload`) and its path there is typed. A file dragged from the Files tree is read
  here by `computers_read_local` (local regular files only, 512 MB at most; not in `CALLS`). A path printed in the
  output opens a read-only copy of the other computer's file (`computers_open_file`), never a local file of that
  path. Text paste and OSC 52 copy stay (the clipboard
  should be this computer's). A remote tab's `cwd` is a path on the other computer: never match it to a
  local project, recent folder or Quick open (`tabFolder` is null for it).
- **Files of the other computer** (`docs/remote-computers.md`, PR 3) are fetched by this computer's Rust code with
  the dispatcher's `fs_download`, never through `computers_call` (`fs_download` stays out of `CALLS`).
  `computers_open_file` reads a path only if that computer announced it (`open-file`) or the pairing is Full, 50 MB
  at most (`REMOTE_OPEN_MAX`), into `<data>/computers/files/`. On the host, `devcat_open_file` also sends the file
  to the one computer client with the most recent call in the last hour (`remote::driving_computer`; never a
  phone), as the event `open-file` to that client only (not in `BROADCAST_EVENTS`), after the same checks.
  It also sends the event `phone-open-file` (same payload, same checks, `open_file::send_to_phones`) to every connected
  phone or browser, never to a computer; the phone shows a banner with Open that opens the file in `FileView`.
  On Android, Open and "Open in another app" save a copy in the app's cache folder `open/` and open it through a
  FileProvider link (`m_open_file`, keepalive plugin `view`): `tauri-plugin-opener` `openPath` passes a bare path there and opens nothing.
- **Notes from the other computer**: its `agent-notify` (already sent to every device) becomes a notification of
  this computer's OS (`computers::on_note`, `notify::desktop`: a Windows toast whose click opens that terminal;
  `notify-rust` elsewhere, never `tauri-plugin-notification`, whose page script would reach the review webview),
  by this computer's own notify settings, once per (computer, `boot`, `seq`). While a computer drives a host (typed there in
  the last hour) and the host's window is focused, the host sends the note to the computers only (`notify::audience`). DevCat never overrides Focus Assist / Do not disturb.
- **Only the user's own close of a tab ends its program there** (`features/computers/closeTab.ts`, the tab's close
  guard, sends `pty_close`). It asks first when the program works or waits, when another device or the host's window
  started it, when another device or tab shows it, or when the host doesn't say (`closing.ts`, `closePlan`). The host
  tells it with `mine` and `viewers` in `agents`; this app counts its own tabs (`computers::Views`, `tabsHere`).
  Everything else only detaches: the tab menu's **Detach**, "Move to new window", a window close, a quit
  (`computers::shutdown`), a lost network, a crash. Never add a `pty_close` to an unmount, `pagehide` or a shutdown.
  What keeps running is under **Running** in the sidebar. Every `online` event makes the tabs attach again (re-pairing
  replaces the session without an `offline`); a failed retry that is "not paired" or Forget marks the tabs removed.
  `machines.json` has one writer: the client's `Store` (rename goes through it, not a second `Store`).
  `cargo test --no-default-features --lib computers` pairs, calls, gets events and is revoked against the host's
  `TestBackend`; `node --experimental-strip-types --test scripts/remote-*.test.mjs scripts/ai-history.test.mjs`
  checks the write queue, what a closed tab asks and ends, and the session lists.

## Several Claude Code and Antigravity accounts

A Claude Code AI connection with "its own login" (`AiProvider::own_login`, never the built-in one) runs with
`CLAUDE_CONFIG_DIR=<data>/claude-accounts/<id>` (`ai::launch`, `ai/claude_account.rs`), where Claude Code keeps that
account's login. The folder links back to the main config (`~/.claude`) for `projects`, settings, `CLAUDE.md`,
skills, agents, commands and plugins, so the Sessions list, resume, memory sync and settings stay one; only the login
and `.claude.json` are the account's own, and Sync MCP writes DevCat's server into each account's `.claude.json` too.
Deleting the connection deletes its folder: `claude_account::remove` unlinks the shared entries first and refuses a
shared one that isn't a link, so nothing in `~/.claude` can go with it. Anything new that reads Claude Code's config
must still find the transcripts under the main `projects`. The account's email (`AiProvider::login`) is read only for
the window and the phone (`ai_providers_list`); DevCat's own lookups use `ai::providers()`. On SSH hosts the host's
own login is used (only `DEVCAT_` variables go there).

An Antigravity (`agy`) OAuth connection with "its own login" (`AiProvider::own_login`, `ai/antigravity_account.rs`) runs
with `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1` and `HOME=<data>/antigravity-accounts/<id>` (plus `USERPROFILE` on Windows),
bypassing the global OS keyring so several Google accounts can run side by side with separate tokens and local CLI
servers. The folder links the user's top-level home entries (except `.gemini`) and shared Antigravity customizations
and settings (`~/.gemini/config`, `settings.json`, `antigravity-cli/{settings.json,mcp_config.json,skills,rules,agents,plugins,hooks,…}`),
leaving `antigravity-unified-session` and `antigravity-oauth-token` isolated per account. Deleting the connection
unlinks every symlink first and refuses a real shared directory (`antigravity_account::remove`), so nothing in `$HOME`
or `~/.gemini` can go with it. On SSH hosts the host's own login is used.

Plan usage (`ai/usage.rs`, `ai_usage`: the title bar, the AI connections list and the phone) reads each Claude Code
account's OAuth login where Claude Code keeps it (the keychain entry named after the config folder, through
`/usr/bin/security`; `.credentials.json` elsewhere) and only reads it: it never refreshes or writes a token back, so
Claude Code stays the login's one writer. Antigravity's (`agy`) comes from `agy --print /usage` (with each own-login
account's isolated `HOME` and `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`). The phone gets the percentages only, never a token
or an email beyond what `ai_providers_list` already shows.

## Claude Code as a chat on the phone

DevCat Mobile drives Claude Code through the same stream-json runner as the desktop (`claude/runner.rs`), exposed by
`remote/claude_chat.rs` (`claude_start`, `claude_send`, `claude_permission`, `claude_control`, `claude_stop`, and
`claude_attach` / `claude_detach` / `claude_runs` / `claude_run_info` to follow one), drawn by
`mobile/src/screens/claudechat.tsx` with the DevCat Agent chat's pieces. Keep these rules:

- **A run belongs to the phone that started it** (`runner::phone_owner`): only it sends, answers, interrupts, changes
  the mode or stops; other phones and read-only ones only watch; the computer's own runs (reviews, jobs) aren't
  reachable at all. `claude-msg` / `claude-exit` go only to phones attached to that run id. A run that waits for an
  answer notifies the phone and stays up to 12 hours while its phone is paired with full access (`remote::reap_now`).
- **Permissions**: a read-only phone can't start or answer anything. Bypass permissions is a full-access phone's choice,
  as with DevCat Agent chats; a connection's own arguments never choose the mode (`runner::without_permission_args`).
  A permission answer saves only rules Claude Code suggested for that prompt, and changes a tool's input only to give
  `AskUserQuestion` its answers (`claude_chat::phone_decision`).
- **An account is a Claude Code connection** (`StartOptions::provider_id`, `ai::claude_launch`: its login through
  `CLAUDE_CONFIG_DIR`, program, variables and key); none = the built-in Claude Code, as before.
- No `ssh://` folders, as everywhere on the phone. Images come from the phone's paste folder (`paste_dir`) or files a
  phone may read (`paths::check_within`).
- A phone's run stops once it's idle and no phone follows it (`remote::reap_claude_run`): a minute after the phone
  leaves the chat (any phone's detach re-arms it, so a watcher that leaves last doesn't strand it), `PHONE_GHOST_GRACE` after it
  disconnects. A sub-agent's page opened from that chat follows the run too, since agents run on after the turn
  (`lib/follow.ts`: the computer keeps follows as a set and answers calls side by side, so a detach goes out only when
  no screen holds the run). One process per session: a run's `session_id` is known from `--resume` at spawn, and `claude_start` with a
  session that's already running (not a fork) attaches to that run instead, saying so (`reused`, `optionsIgnored`). The chat
  screen only attaches when it opens; a process starts with the first message. Bypass can't be switched on mid-run (Claude
  Code refuses it unless launched in it): the phone stops the idle run and starts it again on the session with the mode.

A Claude Code session in a **terminal** (the computer's own tabs too) shows as a chat as well (`agents.tsx` Terminal,
`sessionchat.tsx`), but nothing else runs for it: the messages are its transcript, read a page at a time
(`claude_transcript` with `from`; a session can be 180 MB, so never without it), what's typed goes into the terminal, and
its menus are read from the terminal's screen (`lib/screenmenu.ts`, `pnpm mobile:check-menu`). A button presses the
option's number only if that menu is still on the screen. What can't be read as a menu stays reachable under **Screen**.

The transcript gets a message or a tool result only once it's complete, so a long step would look stuck. Two things show
that it goes on (`pnpm mobile:check-live`):

- A running step shows how long (`lib/steptime.ts`: the entry's `timestamp`, or when the phone first saw it if that
  can't be right by the phone's clock). Not while a permission is asked or the computer is away. A permission's wait
  doesn't count for the step that waited, and doesn't restart a helper's (`countsFrom`). A step left by a killed run is
  never part of a new turn: a message is `during` the turn only while Claude Code works (`sentDuring`).
- Under the last item: Claude Code's status line and newest lines, read from the terminal's screen (`lib/livescreen.ts`,
  no command of its own). Only while it works (`terminalWorks`: the hooks say "working", or "waiting" with a status line
  and no menu, as after a permission allowed at the computer); what can't be read shows nothing. Only the lines after
  the last one the chat has are shown, and a line of a few letters counts only as a whole (`newLines`). A block that
  starts as an answer the chat has, and ends as it or has another block after it, is that answer however the screen
  draws it between; a new answer that only starts that way still shows. It redraws by
  itself (`LivePart`), isn't a live region, and moves the list only when it grew.
- It follows Claude Code's screen: check it against a real one when that changes. In 2.1.358, a message typed while it
  works sits above the status line (only the last of several says "Queued"), and the status line goes away while a long
  answer is written: then the answer's newest lines show (`LiveScreen::status` is empty), until the transcript has it.

`claude_transcript` with `from` reads only what was written since the last call (`sessions.rs` `PageIndex`: offsets per
file, never entries). Its answer must be the whole read's, so it reads all again whenever the file may have been
written anew.

These reads and the sub-agents' come every few seconds, and the audit log keeps only its newest rows: it gets
one row per device and chat or agent in 30 minutes, and every refusal (`dispatch::audited`). The computer decides that by
itself, never by what the phone says of a read, or a changed app could read without a row.

**Another agent's terminal** shows as a chat too (Antigravity, Codex, opencode; the seam is `ai/transcript.rs`:
`KINDS`, `page`, `follow`). `PtyInfo::agent` stays Claude Code's; `agentKind` names the others, and Home lists both
(`mobile/src/lib/agentkind.ts`, `pnpm mobile:check-kind`). Keep:

- `ai_transcript` answers in Claude Code's transcript shape and goes where `claude_transcript` goes (never an SSH folder,
  never a path from the phone, the conversation must be the folder's). Show no chat rather than another terminal's.
- **Only an open terminal's conversation** (`transcript::page_for_device`), for every device: one of that kind, in that
  folder (any spelling of it), must be on it now (`PtyInfo::session` or `AgentStatus::session_id`). Every other one is
  `Session <id> not found`, as one that isn't there, so nothing is told about it. The device sees that terminal's screen
  already. A past conversation is what `ai_conversation` is for: Full access, secrets hidden. Don't widen this. The phone
  keeps the chat it showed when the terminal ends (`agentkind.ts` `chatSession`).
- **The phone reads by index**, so while a log only grows, `total` does, and an entry never changes. A log can also go
  back, so each page has a `mark` (which entry the last one is) and a `fromMark` (the same of the first `from`). A
  `fromMark` that isn't the last `mark` means that what the phone has is no longer the log's start: it reads from the
  top (`lib/claudechat.ts` `readNext`, `pnpm mobile:check-claude`). A computer without marks, and a phone that passes
  them by, work as before. What goes back: opencode's `/undo` removes rows; a Codex rewind goes on in another file; `agy`'s
  `/rewind` appends from an earlier step.
- Never write to the user's settings or hooks of an agent. What DevCat needs comes from a per-launch argument, variable
  or file of DevCat's own. Text from a terminal or a plugin is cleaned and cut (`notify::osc::clean`).
- **Status**: `agy` (switched on by `AGY_CLI_OSC7501`) and `codex` (by itself) write OSC 7501 into their terminal
  (`notify/osc.rs`; Codex keeps some under an `id` and takes them back with `state=clear`). opencode writes nothing, so
  DevCat's plugin writes a file (`ai/opencode_status.js`, `ai/opencode_chat.rs`). The DevCat that tells the user follows
  it (`claude/agent_status.rs`). The terminal host follows the OSC ones too, without telling: a state is written once,
  and a DevCat that attaches later reads the kept output only.
- **Antigravity**: the conversation is the one `agy`'s own open log names (`ai/antigravity_chat.rs`), if it is one of the
  terminal's folder; else no chat, so the phone shows the screen. The fallback guesses only where no other terminal could
  be meant. After `/rewind`, the next message has the step number of the one gone back to, so the steps from there on are
  left out (checked with 1.6.4; nothing is written until that message).
- **Codex** (`ai/codex_chat.rs`): the session is one whose lock and rollout the terminal's `codex` holds open; of
  several (after `/new`), the last one loaded, or the last one resumed (its rows in `logs_N.sqlite`). That needs
  `--no-daemon` (`claude/pty.rs`; only when `codex --help` lists it): with the shared server the server holds the files.
  A rewind (Esc Esc) leaves the rollout as it is and goes on in `…-<thread>_<segment>.jsonl`, whose `history_base` names
  the file before and how far it counts: the log is that chain, and the session stays the thread's id.
  `codex` takes an Enter within 120 ms of typed text for a new line, so the phone waits longer. Checked against 0.179.0.
- **opencode** (`ai/opencode_chat.rs`): the database's rows are written again while a step runs, so an entry is made
  only of what is finished, in order, and the list stops at the first step that still runs. The plugin comes in by
  `OPENCODE_TUI_CONFIG`; the user's own value stays. opencode stops a turn at a second Esc within 5 seconds, and two Esc
  bytes in one read are neither: the phone's "Stop the answer" sends two presses (`agentkind.ts` `stopAnswer`). Checked
  against 1.18.26.
- **Images** from the phone are pasted as their path (`agentkind.ts` `imageInput`): `agy`, Codex and opencode take that
  as the image (a path with a space in quotes). Other programs get the path typed, and the phone says so.
- Menus are read from the screen by each agent's own rules (`menuOf`, `pnpm mobile:check-menu`): `agy` and Codex pick
  by a digit; `agy`'s lists without numbers use the arrows; opencode's questions pick by a digit, and its permission
  buttons say which is selected only by their background color, so the phone reads the color and uses the arrows.
- A real one of each (it uses quota; a folder that the CLI trusts or needs no trust):
  `DEVCAT_AGY_DIR=<folder> cargo test --lib real_agy -- --ignored --nocapture`, and likewise `DEVCAT_CODEX_DIR` with
  `real_codex` and `DEVCAT_OPENCODE_DIR` with `real_opencode`.

A session's **sub-agents** (`claude/subagents.rs`, `mobile/src/screens/subagents.tsx`, rules in `lib/subagents.ts`) are
read from `<project>/<session>/subagents/` (`agent-<id>.jsonl` and `.meta.json`). View only. Keep:

- `claude_subagents` and `claude_subagent_transcript` go to the same devices as `claude_transcript` (not in
  `computers::CALLS`, never an SSH folder). The second is a command of its own: an older computer would pass by an
  argument and answer with the session's transcript. Ids are names, and nothing outside that folder is read (links too).
- The list is polled, so it never reads a whole transcript: meta files, file times, the first lines once (the first may
  be a `fork-context-ref`), and the end of an unfinished one. A screen draws again only for what it shows of the list
  (`listShown`, `cardOf`): an agent's transcript isn't drawn at each tick or poll.
- "Running" needs a reason (`agentState`). Claude Code 2.1.358 sets `finished` in the meta file and takes it back when
  it runs the agent again. A stopped agent gets no mark there, only "[Request interrupted…" at its file's end. A killed
  one gets neither, so the state of the session and the last write decide, else it says when it last wrote. A write
  from before the session's Claude Code started is a dead one's: that start is a terminal's or a run's `startedAt`
  (a run's `since` is its last message).

## Git on the phone

`remote/git.rs` (`git_repos`, `git_state`, `git_file_diff`, `git_commit`, `git_push`; `mobile/src/screens/git.tsx`). Keep:

- Looking is for every paired device, like the files; `git_commit` and `git_push` are in `dispatch::WRITES`. None of them is
  in `computers::CALLS`. SSH folders are refused, and `paths::check` runs on the folder, its repository and each file.
- A commit takes the ticked files by the names `git_state` gave, never a folder, a pattern or "what is staged". `git_file_diff`
  shows the same thing a commit of that file has (staged and unstaged parts, against the last commit). It's made in an index
  of its own with `update-index` (exact paths); never `git add` / `commit --only`, which take whatever a path matches: a
  `.env` removed from Git but kept on the disk would be committed again. The repository's `index.lock` is held from before
  the commit until its index has the commit too: with an old index, the next commit there would undo this one.
- A push always goes to the branch of the same name on one remote, never a plain `git push` (a branch made from
  `origin/main` tracks it, and `push.default` may send it there). No force, no tags, no options from the phone.
- Commit and push carry the branch and commit the user saw, and a commit each file's size and time (`seen`); if an agent
  switched, committed or edited since, nothing is done. A push sends that commit, not the branch.
- Nothing that loses work (discard, reset, checkout, force) without the owner's request.

## JDBC connections

A `jdbc` connection (`src-tauri/src/db/jdbc.rs`) reaches a database through a driver jar the user supplies. DevCat has
no Java in it: it embeds a small helper (`src-tauri/jdbc-bridge/DevcatJdbc.java`, built into the committed
`devcat-jdbc.jar` by `build.sh`, Java 11 bytecode, no dependencies) and starts it with a Java that's already there,
speaking one JSON line each way over its stdin / stdout. With SSH on, DevCat logs in itself, copies the helper to
`~/.devcat/jdbc/` on that host and runs it there: the database is reached from that host (how a computer without Java,
or outside the database's network, uses JDBC). Keep these rules:

- **A JDBC connection runs programs**: its Java path and its driver jars. So agents can't add one
  (`agent_tools::workspace::KINDS`), as with a kubeconfig or VPN config an agent names, and nothing that comes from
  outside (a room, a chat app, the phone) may create or change one without the user in the window.
- **Driver jars are pinned**: saving the connection (`save_connection` → `jdbc::pin_jars`) records the sha-256 of
  every jar on this computer, and a jar that changed or appeared in a jar folder since isn't run (`pinned_jars`),
  so an agent that can write next to the jars can't get its code run by a query. The Java program isn't pinned
  (a JDK updates itself); jars on an SSH host are that host's.
- **Read-only can't trust one database's lexing**: `jdbc::read_only_sql` refuses `$`, `\`, `` ` ``, `[`, a `;`
  between statements and any writing or transaction word outside quotes (agents, a read-only phone and read-only
  connections all go through it). The helper's read-only session also rolls back after every statement, but that's
  a backstop only: DDL and an embedded `COMMIT` commit anyway.
- **Several databases go through `{db}`**: a driver that can't list a server's databases (SQLBase's) gets the names
  from the connection (`options.databases`, `jdbc::databases_of`), put into the URL one at a time, one helper each
  (`JdbcDriver` over `JdbcOne`). The names may only be letters, digits and `_-$#@`: nothing that could end the name
  or add a URL property. A request naming another database is refused, not tried.
- **Old drivers bend JDBC**: SQLBase's `isValid` always says false, `setSchema` / `getSchemas(c, p)` throw a plain
  `SQLException`, it decodes text with Java's default charset (the connection's text encoding sets it), and from
  server 11.5 on sends SQL holding non-ASCII as UTF-8, which a Shift-JIS database drops the connection over (a
  Japanese string literal): with a text encoding set, the helper makes it send SQL in that encoding
  (`sqlbaseLegacyText`). Fall back
  on any `SQLException` where a call is optional, and test against such a driver, not only H2.
- **Never ship a driver jar**: drivers are the vendors' (SQLBase's has its own licence). The user points at one.
- **Change the Java, rebuild the jar**: run `src-tauri/jdbc-bridge/build.sh` (needs a JDK 17+) and commit the jar
  with the source; bump `PROTOCOL` on both sides when the requests change. Building DevCat itself needs no Java.
- **stdout is the protocol**: the helper points `System.out` at stderr so a driver that prints can't break it, and
  DevCat skips any line that isn't JSON (a login banner over SSH).

## DevCat Agent: undo, learning and guards

Ideas taken from Hermes Agent (MIT), adapted to these rules:

- **Checkpoints** (`crates/harness/src/checkpoint.rs`): the project's files are saved in a shadow git store
  (`<data>/agent-checkpoints`) before a turn's first change and before each command `danger::destructive` names;
  each one is noted in `<session>.checkpoints.json` (`Session::marks`), not in the log. Every git call runs with
  the user's global and system config, hooks, attributes and fsmonitor off: never let one read the user's git
  config or touch the project's `.git`. `agent_restore` is for the computer's window only, like `agent_fork`: keep
  it out of the phone dispatcher. No checkpoints in a ghost chat or an SSH folder.
- **The danger floor** (`danger::floor`): a `shell` command it names asks whatever the policy, hooks or an earlier
  "always allow" say, and is allowed one call at a time (`ApprovalRequest::warning`). Tests of it must never run
  such a command for real: use a fake `shell` tool.
- **Permission rules** (`crates/harness/src/rules.rs`, `src-tauri/src/agent_rules.rs`) are Claude Code's, from its
  files. Order: deny, then the floor and `Tool::confirm`, then ask rules, then allow, then the mode; a deny holds
  in every mode, for helpers, and over hooks. Allow fails closed: `rules::split` refuses what it doesn't know
  (substitutions, redirections, groups, odd characters) and each part of a chain needs its own rule; loosen it only
  with tests of what still doesn't get through. Deny and ask fail closed too: a compared word the shell fills in (`$x`,
  `$( … )`, a pattern), or a script that isn't in the command (`… | sh`), asks (`Fit::Maybe`, `Prog::hides_script`),
  never "no match". A prefix rule doesn't cover options that write or run something (`rules::more_options`: `rg --pre`,
  `git diff --output`); a program added to `LOOKS` or `VERBS` needs its own there. While a `Read` deny exists, the `git`
  tool refuses a call that names such a file and asks before it prints file contents. Two readings let a call through,
  and both fail closed: `git_prints` (every option is in the command's list, before `--`; never look for a safe option
  anywhere in the arguments) and `git_only_named` (each path is a plain path of a file, each revision a commit; git is
  asked, since a blob's or a folder's id doesn't say what's in it). A settings file
  that can't be read keeps the rules it had (`LAST_GOOD`), and the chat says so. "Always allow" for a command is never the whole `shell` tool: the
  harness suggests the rule (`rules::suggest`) and the answer only says yes (`Decision::AllowRule`). DevCat writes
  only the project's `.claude/settings.local.json`. An allow rule in the project's files counts once the user
  accepted it for that folder (`agent-permissions.json`), so a cloned repository can't allow itself, and the agent's
  edits to these files ask in every mode but Bypass (`rules::guards`). Scheduled, delegated and chat-app chats take
  only deny and ask rules; ghost and SSH chats none; adding or accepting one is for the computer's window (the phone
  dispatcher refuses `allow-rule` and has no `agent_permission*`).
- **`chat_search`** reads the folder's earlier chats, which hold what agents read from connections: it's given only
  where connections are (`agent::build`, `connections`), never in a ghost chat, and redacts secrets.
- **Background review** (`review.rs`, `AgentSettings::learn`, off by default): a fork in `<session>.agents/` with
  only `REVIEW_TOOLS` (memory) allowed; never in a ghost chat or a scheduled job, and it never gets `skill_save`
  or anything that reaches outside memory. A new message cancels it.
- **`skill_save`** writes `.agents/skills/<name>/SKILL.md` (never Claude's own folders), asks like an edit, never
  replaces a skill, and refuses secret-looking text. Not in a ghost chat or an SSH folder.

## Ghost chats

A ghost chat (`agent_open` with `ghost_window`, `features/agent/ghost.ts`, a window with only the chat:
`GhostWindow.tsx`) starts from nothing: it ignores the folder it's given and works in an empty scratch folder of its
own, without rule files or skills (`system_prompt_with_home(…, None)`), MCP servers, hooks or DevCat connections. It
keeps nothing once it closes: its session and scratch folder live in a temporary folder (`agent.rs` `ghost_dir`) that's deleted when its tab or window closes
(`windows::on_destroyed` → `agent::close_ghosts_of`), when the app quits, and at the next start after a crash. It has
no memory, notes or rooms tools and no memory brief, isn't in `agent::list` or the Sessions list, saves no sandbox
choice and no ↑ history, and the phone dispatcher refuses every `agent_*` call on it. Anything new that records a
chat (titles, logs, notifications with its text) must skip ghost chats too.

A phone has ghost chats of its own (`agent_open` with `ghost`): tied to the phone (`agent::phone_ghost`, its device
id) instead of a window, so only that phone can use one (`dispatch.rs` checks `agent::ghost_of` on every `agent_*`
call) and a window's stay refused. One ends when the phone leaves its screen (`agent_close`) or stays away for
`PHONE_GHOST_GRACE` (`remote::disconnected`), and calls on it aren't in the phone activity log.

## DevCat Agent: turns that run for hours

The harness (`crates/harness`: `agent.rs` the loop, `session.rs` the log, `llm/` the model adapters) runs turns of
hundreds of steps, where anything that can go wrong once will. Keep these rules:

- **Nothing ends a turn that another try can fix.** `Llm::step` tries a step again when the provider is busy, the
  connection breaks, or the stream stops before the answer is complete (`Broken`, `RETRIES`), and says so
  (`Delta::Retry` → `AgentEvent::Retry`: what the step streamed before is void, and the chat takes it out,
  `model.ts`). An adapter must tell a complete answer from a cut one (`finished` / `stopped`); only a server that
  ends whole answers without saying so twice in a row, and never said "done", is believed (`quiet_end`,
  Chat Completions only). An answer that was complete stays, whatever the connection does after it.
- **Every loop is bounded.** Each `continue` in `Agent::run` has its own counter or flag (an empty answer is asked
  about once, a cut-off one goes on `MAX_CUT_OFF` times, a refused-as-too-long conversation is summarized once per
  step and at most `MAX_SQUEEZED` times in a row). A new one needs the same.
- **Summarizing must leave the model where it was.** The summary carries the user's messages and the open checklist
  word for word (`user_words`, `open_todos`), and the messages nothing answered yet (the one that starts the turn,
  with its images) stay whole after it (`Compacted::kept`). It isn't done again until the conversation grew
  (`WORTH_COMPACTING`): with a small window that would be every step. A summary that fails doesn't end the turn,
  and a conversation too long to summarize is cut down for the request (`shrink`), never the log.
- **A summary's `tail` replays events as they were** (`Compacted::tail`, `Session::tail_within`): it starts at one of
  the model's steps after the first since the last summary, so every call keeps its result; it takes in the
  unanswered messages (`kept` is 0 then); and a conversation that still doesn't fit is summarized again without it.
  Anything that copies or cuts a log (`Session::fork`) keeps every event before a `Compacted`, titles too: `tail`
  counts them.
- **The context is weighed without trusting the provider**: no token count means characters (`Session::weight`),
  a window guessed too large shows as the provider's "too long" (`llm::is_overflow`), and that is cured by a
  summary, not shown as an error.
- **`Session::messages` is what providers accept**: roles alternate, every tool call has its result, no message is
  empty (a step that said nothing is left out), and a turn that didn't finish is told to the model with the next
  message (`interrupted_note`), so "continue" continues.
- **A turn that ends at the output limit isn't answered**: after `MAX_CUT_OFF` tries it ends with `Error::OutputLimit`,
  so whoever waits for it (a delegate's caller, a job, a ticket) hears why.
- **What the harness tells the model itself** (an empty or cut-off answer, a helper out of steps) is a `User` event
  with `hook: NOTE` ("DevCat"): not the user's message (titles, counts, `user_words` skip it), and shown in the
  chat as "DevCat told the agent". A helper's stay in the helper's log.
- **A helper's work comes back.** At `HELPER_MAX_STEPS` it's asked for what it found (`wrap_up`) and that's its
  answer, marked as partial: an error there makes the agent ask the same helper again from the start. Whoever reads
  "the answer" of a chat reads `answer_of`: one cut off at the output limit goes on over several steps.
- **A tool can't take the turn down**: a panic in one fails its call (`catch_unwind` in `Agent::call`), a panic
  anywhere else ends the turn with an error and leaves the chat usable (`agent.rs` `crashed`), and a command that
  times out or is stopped is killed with what it started (`hooks::Tree`).

## DevCat Agent: tools, commands and settings

- **A command's output is shown while it runs, never recorded twice**: a tool says it to `ToolCtx::live`, and
  `run_live` passes it on as `AgentEvent::ToolProgress` at most every 100 ms and only the end of a burst. It isn't in
  the session log (the result is), `send_with` keeps one event per call for a chat opened meanwhile, and a call that is
  cut short keeps what was printed (`Live::cut_short`).
- **One thing at a time waits for the user**: approvals, `ask_user` and plans all take `Agent::asking`. A card ignores
  the keys that answer it for half a second after it shows up or takes the focus (`tooSoon` in keys.ts), so a second
  press meant for the card before can't answer it; a new kind of card needs both.
- **Calls run side by side only when that can't change the outcome** (`Tool::concurrent`): read, glob, grep,
  read-only git, web pages, and MCP tools whose server says `readOnlyHint` (which changes nothing about asking).
  Questions to the user go one at a time, and so do hooks (`Agent::asking`, `Agent::hooking`; take them in that
  order); the model gets results in call order, the chat hears of each as it finishes. A call that isn't `concurrent`
  runs alone, after all calls before it: only its hooks and its question may come while they run
  (`Agent::side_by_side`), and it's held to the mode again when its turn comes (`Agent::still_allowed`). When a hook
  stops the agent, calls that haven't started don't run; looks that run already finish. A new tool opts in only if
  that holds for every input it says yes to.
- **`web_search` is the provider's own** (`llm/search.rs`): a request of its own to the chat's provider, offered only
  on Anthropic's and OpenAI's own APIs and only to agents that have `web_fetch`. It asks like a page to fetch.
- **What the model is sent about tools comes from the log** (`agent::active_tools`, `Registry::declared`): with many
  MCP tools only the ones found with `tool_search` or used go along, in the registry's order. Don't keep that state in
  the agent: a chat opened again must declare the same tools.
- **`@path` and `!command` are for the computer's chat box** (`features/agent/mentions.ts`, `mentions.rs` and
  `Agent::user_command` in the harness): the window finds the mentions and passes them to `agent_send`; the phone
  and chat apps pass none, so there `@` is text, and `agent_run_command` isn't in the phone dispatcher. A mentioned
  file is read by the chat's own `read`; one that a deny or ask rule names isn't, and the user is told. `!` runs
  through the chat's own `shell` without asking, except for ask rules and the danger floor; deny rules refuse it. In
  the log it's a `User` event with the hook `Shell`, so it's never a title or a message to go back to, and it ends
  with `userCommandEnd`, not `turnEnd`.
- **Commands in the background** (`jobs.rs` in the harness; `shell` with `background`, `shell_output`, `shell_stop`)
  belong to one chat (`Run::jobs`) and die with it: `agent::close` and `shutdown_all` kill them, and so does dropping
  the last `Jobs`. Starting one is a `shell` call, so approvals, rules, the danger floor and the sandbox hold. Only
  chats of this computer's window get them (`background()` in `agent.rs`), and ticket agents where the board allows
  commands: a phone's, scheduled, delegated or chat app's chat has nobody to see them run. On an SSH host the script
  (`BACKGROUND` in `agent_ssh.rs`) stops the process group when the connection's stdin closes: keep it so, or a lost
  connection leaves the command there. The `shells` event always has the whole list and isn't replayed
  (`AgentOpened::shells` is). Whatever ends a chat in the window asks first (`mayEndShells`).
- **Slash commands are text, never programs** (`commands.rs`): a template from a repository doesn't run its
  `` !`command` `` lines; what it asks for goes to the model as the message's context, and the log keeps what the user
  typed. Ghost chats have none. DevCat's own are in `features/agent/slash.ts`: `window` ones run in the chat's window and
  are never sent, `message` ones (`/init`, `/review`, `commands::built_in`) are the user's message. The user's command of
  the same name wins, in the list and in `start_turn`.
- **Editing a message forks the chat** (`agent_fork`, `Session::fork`): the original stays as it was. Not for ghost
  chats (a copy would outlive them), not while the agent works, and not from the phone dispatcher.
- **The permission mode is live** (`LivePolicy`, `agent_policy`): the harness reads it before every step and call, never
  once a turn. The user's switch sets it; a message queued for a running turn may only make it stricter
  (`tighten`), since it can come from a phone or a chat app.
  A switch also settles what waits: an approval the new mode doesn't ask for goes through (never one with a warning,
  a confirm or a hook's "ask"), and a waiting plan starts.
- **A plan is a tool call, not a guess** (`plan_ready`, `Agent::put_plan`): declared only in plan mode with someone there
  to answer (`Approver::takes_plans`: not helpers, jobs, delegates or chat apps, which answer with the plan). Starting it
  switches the mode and goes on in the same turn; a card starts Ask first or Auto-edit only, never Full access. The chat
  reads what became of it from the result's text (`PLAN_STARTED`…, `planOutcome` in model.ts): change both.
- **Effort is only sent when the user chose it** (`LlmConfig::effort`): Auto sends nothing, because servers that don't
  reason may refuse the field. `None` in `agent_send` keeps the chat's choice (phone, jobs, chat apps).

## Bots (`src-tauri/src/bots/`, `src/features/bots/`, `mobile/src/screens/bots.tsx`)

Agents that work by themselves in a project, each with rules, AI accounts in order, and a chat. (Not the chat-app bots of
`integrations/`, which Settings calls "Chat apps".) Keep these rules:

- **One process works them**: `devcat bots` (`host.rs`; one per data folder, `bots/owner.lock`), started at login by
  `service.rs`, so bots go on with DevCat closed. The app, `devcat serve`, `devcat mcp` and `devcat bot <tool>` only ask it
  (`client.rs`: 127.0.0.1, a random port and token in `bots/host.json`, 0600). `engine.rs`, `telegram.rs` and `store.rs`
  run only there. Never write the bots' files from another process.
- **Nothing of the engine waits for the keychain.** macOS asks the user before an updated DevCat may read it, and on a
  computer nobody sits at that stays open for hours. So never read a secret with the store locked or for `state`: Telegram's
  tokens are read in the background (`telegram::learn`), only for bots that have it on. `host.rs` `watch` ends a process that
  hangs for two minutes, and the login service starts it again. A window gives up on a look after 15 s (`client::patience`)
  and keeps showing the bots it last heard of (`logic.ts` `remembered`).
- **Three lists say who may ask what** (`bots/mod.rs`): `WINDOW`, `DEVICE_READ` and `DEVICE_WRITE` (phones, paired
  computers; writing needs Full). How a bot is set up (accounts, mode, hours, Telegram, its rules by hand, its old program)
  is for the computer's window only. A full-access device may also set topics up
  (`topic_save`, `topic_delete`), set when Telegram reminds (`remind`: on, minutes and hours, nothing else of Telegram) and delete
  a bot (a computer with only `devcat serve` has no window). A full-access phone may say yes to a card the Admin made. Of the bots on other computers
  a device gets names, roles and states only (`others`), no ids. A device names a project,
  never a folder, and may attach only files it may read.
- **A bot's rules** are Claude Code's permission rules (`rules.rs`). Order: never, then the danger floor, then ask, then
  the mode. `rules::guard` says how far a kind of agent can be held: Claude Code and the DevCat Agent ask DevCat
  before each tool (`claude/bot.rs`, `--permission-prompt-tool stdio`); opencode and Antigravity get a refuse list, and the
  bot asks with `bot_run`; the rest run in their own careful mode unless the user set `full_access`. A new kind starts as
  `Guard::None` until a real run showed that its deny list holds.
- **Only the user changes what a bot is told.** The Admin's `bot_draft` and `bot_change` make cards; nothing counts
  before the user's yes, in the window or on a full-access phone, never through Telegram, another bot or another
  computer. Each change is in the history with undo.
- **Work from another bot or computer is a task, never a setting**: it has the five parts of `Handover`, a hop limit, and
  the receiving bot's own rules. `sync.rs` talks only with a computer paired with Full access; each piece has an
  id and is done once.
- **`Scope::bot`** gives a bot the project's connections as the folder has them, the project's memory and its bot tools; no
  rooms, SSH sessions, page review or anything only the window can answer.
- **Topics** (`topics.rs`, `topics.json`): group chats about one subject, made by the user or by the Admin when the user asks
  (`bot_topic`), never by DevCat itself (0.46 did: those have no `made` and are shown apart). One holds its name, what it's
  about, its bots and task ids, never copies of messages: the chat is made of the bots' own chats (`topics::chat`, `logic.ts`
  `talk`, which shows a task, its answer and a message to several (`data.msg`) once). Bots write there with `bot_message`, only
  in topics they are in, within the hop limit; one sent with `answer: false` wakes nobody with its answer. What follows from a
  task stays in its topic (`carry`). The same topic on two computers is one by its name; work from another computer makes it
  there (`join`). Deleting one leaves the bots' chats.
- **A deleted topic stays deleted, on every computer** (`topics::Gone`, `topics-deleted.json`): the others with bots of the project
  get a "topicGone" piece (`sync.rs`), and `join` doesn't make one again that was made before the deletion (`since`; an older DevCat
  doesn't send it, and then it isn't made). Only the user making one of that name again (`Engine::back`) ends that.
- **The user's words go to the agent as they are** (`asked`): nothing in front says who or what device wrote them. What the agent
  can't know stays before them, only when there is some (`Engine::message`: the topic, what changed, what was set aside). One that is a
  slash command (`command`, also after `@names`) goes alone (`Turn::bare`), or the agent takes it for text; what it did is said when it
  ends without an answer (`claude/bot.rs` `Command`). Only the user's own message is ever a command.
- **What a bot is told counts at once.** Claude Code repeats the instructions a conversation began with until it's compacted, so
  `claude/bot.rs` passes `--system-prompt-snapshot off` (when `--help` has it). So `Engine::instructions` must be the same words as
  long as nothing of it changes (no time, no status: those are in `now`), or each turn pays for the whole conversation again. The
  conversation is told once what changed (`news`, `Bot::knows`), and a bot that works starts its task again (`Engine::again`).
- **Stop is a stop** (`Engine::stop`): what it does ends and what waits for it is dropped, the user's messages too. Who gave it the
  work isn't woken, only told with its next turn (`data.later`), and answers to what the bot itself had given don't wake it until
  something new came for it. `halt` ends only what it does (switched off, or given back to its old program); `stop_all` is for the
  process ending, and goes on later.
- **Who a topic's message is for** (`logic.ts` `toWhom`, the same on the phone and the computer): the bots it names with `@`, else the
  one that is picked. A bot on a computer the window or phone can't reach itself gets it through the one they talk to
  (`Engine::pass_on`, `state.passes`): a "message" piece of `sync.rs` with `user`. There it's work from a computer
  (`From::passed_on`): it never answers a card, but it is answered even when nothing is new (`From::wrote_user`). Message and answer
  are kept in the Admin's chat with `data.passed`, for the topic only: they wake nobody, and the Admin's own chat leaves them out.
  The answer is notified where the user wrote, not on the bot's computer.
- **A notification** (`Engine::note`) has the action and the bot as its title ("Approval · Otto in Checkout") and only the message as its
  text, never the computer's name. `open` names the entry (`botId`, `item`, `topic`): the tap and Telegram's button use it.
- **Nothing happened means nothing is said.** A run the user didn't ask for that found nothing ends with `NOTHING_NEW`
  (`devcat_remote_client::nothing_new` also knows the usual ways to say it, as the whole text only): no entry, no notification, no
  Telegram, and a plan's "It's time for" is written with the first thing told (`Running::opening`). The window and the phone hide
  what an older DevCat wrote (`logic.ts` `withoutQuiet`, `watch.rs`). What the user asks is always answered.
- **What waits for the user** is in `state.waiting` (bot, topic, entry), for the phone's **Needs review**. A state without it is from
  0.47 or older: such a computer knows neither Cancel nor reminders, so the window and the phone don't offer them there.
- **The user is asked once** (`asked_already`). A question, or an approval of the very same command, that waits in a topic isn't
  asked again by another bot of it, nor one a bot asked already; an answer to a question reaches every bot that had it too
  (`data.also`). One the user cancelled isn't asked again for a day, unless they write to the bot themselves. An approval still counts
  only for the bot and the call it was given to.
- **Cancel** (`{decision: "cancel"}`, state `cancelled`) sets a card aside: nothing runs and no task starts because of it. A
  tool call that waits live is refused, never allowed.
- **Reminders** (`telegram::remind`, `TelegramSettings::remind`): what waits is said again on the bot's linked Telegram every few minutes
  (5, from 08:00 to 22:00, unless the user chose otherwise), with a button to its place. One message, which replaces the last one and is
  deleted once all is answered. Never with `sendQuestions` off.
- **An agent that a bot's agent starts** is a part of the same task: `Ev::Agent` / `AgentEnd` / `Of`, steps with `agent` (its id),
  put together by `logic.ts` `helpers`. What it says is never the bot's answer. Claude Code's may work on in the background
  after a `result`, and ask: `RunState` keeps stdin open until none is left (`agents`), not for background commands, which
  may never end.
- **Handing a chat over** (`hand_over`): the window or phone reads the chat with `ai_conversation` (its checks hold: Full access,
  secrets hidden, no SSH folder) and sends the text. It's a message of the user, never something an agent can start;
  the folder and branch in it are text for the bot, not a path DevCat opens.
- **What bots do reaches other devices as `bots-event`**, which must be in `FORWARDED` (`remote/mod.rs`) and `BROADCAST_EVENTS`
  (`remote/server.rs`); a test holds them together. A computer with 0.46.0 or older sends none, so the window and the phone ask
  it again while a chat is open (`tells` in both stores).
- **A request is in words** (`rules::purpose`, `logic.ts` `request`): the agent's own `description` of a command, which its instructions
  say must be the whole truth. The exact command stays with it, folded, and the danger floor and rules look at the command only.
  Without words, the command is shown open.
- **The chat is a summary**: tool calls and output go to the task's log (`bots/logs/`), shown by Details, never to the
  chat, a phone's notification or Telegram.
- **Screenshots and PDFs** (`browser.rs`) use an installed browser, headless, with an empty profile per page: never the
  user's profile, cookies or logins. Files a bot shows must be in its folder or the temporary folder, and not secret-like.
- **Notifications** go through the engine's `Tell` (all / needs me / off, per bot), then `notify::bot` →
  `integrations::deliver`. Chat-app channels get only what needs the user.
- **A bot that ran before DevCat** (`find.rs`): looking and connecting change nothing. Only the user's click stops a
  program or gives the work back; never both at once. Command lines are shown without secrets.
- **The background DevCat after an update** (`serve_bg.rs`): the service restarts itself once its program changed on disk and
  nothing runs in it (`Update`, `busy`). `background_old` / `background_restart` are the window's; keep them out of the phone
  dispatcher.
- `node --experimental-strip-types --test scripts/bots.test.mjs` checks the text rules the window and phone share
  (`src/features/bots/logic.ts`; keep window code out of it, the phone imports it). `cargo test --lib bots` the rest;
  `real_picture_and_pdf` needs a browser (`-- --ignored`).

## Chat apps and notification channels (`integrations/`)

`src-tauri/src/integrations/` puts DevCat in the user's chat apps: notification webhooks (Discord, Slack, plain) next
to the phones' own notifications, and bots (Telegram long polling, Discord gateway) that run from this computer. A
chat is *linked* to a folder (its project and memory), a DevCat Agent connection and `Perms` (notify, approve,
requests, files, connections, auto-edit), with a one-time code from DevCat (`/link CODE`) **and** the user's OK in
DevCat (`LinkPrompt`). What comes from a chat app is someone on another device, so keep these rules:

- **Only a linked chat, and in it only the people its link lists** (`bridge::linked`, and the same check on every
  button press). Strangers get no answer beyond the `/start` hint in a private chat.
- **Decided per message, from the link as it is now** (`Perms`): a button made earlier re-checks the link and, for
  files, the folder, size and secrets again (`text::sendable`). Files leave only from the link's folder, never key
  / password files (`text::secret_like`).
- **What can't be undone is confirmed on the computer**: a call with `Tool::confirm` (dropping a database) gets a
  message, never buttons; the harness refuses a plain allow for it anyway.
- **Ghost chats are never sent** (`bridge::on_agent`), and **DevCat connections are off for a link** unless the user
  turns them on (their rows would go to the chat app): `agent::open(…, connections)`.
- **The "Open in DevCat" link never pairs anything** (`remote::place_link`, also under a bot's Telegram messages): it opens a place
  (what the notification's `open` names) only on a phone or browser already paired with this computer, and holds ids and a
  folder after a `#`, never a code, key or text. It goes to `open.html` (`mobile/public/`), which hands over to
  `devcat://open?…` (`lib/links.ts`). Never send a pairing link or code to a chat app.
- Tokens and webhook URLs live in the keychain (`secrets`), not in `integrations.json`. Integration commands are
  desktop-only: keep them out of the phone dispatcher. A link's folder is on this computer (no `ssh://`), like the
  phone: no SSH workbench, rooms or memory sync through a chat app.

## Phone notifications

The computer decides what to notify ("finished", "needs you": the rules in `notify/mod.rs`) and `integrations::deliver`
sends it to the channels and linked chats, and to paired phones through `notify::to_phones` (event `agent-notify`, and
`notify_recent` for a phone that was offline). DevCat Mobile shows them itself (`mobile/src-tauri/src/watch.rs`);
there's no push service and no server. A title starts with what it is ("Finished · storefront", "Approval · …"). On Android they
are the keepalive plugin's (`showNote`): two channels with DevCat's own sounds (`mobile/scripts/notification-sounds.py`), and a tap opens
a `devcat://open?…` link; `tauri-plugin-notification` never says there what was tapped. On Android the app stays running in the background only while the user's
"Stay connected" is on (a foreground service in `mobile/src-tauri/plugins/keepalive`). Anything new that should
notify goes through `deliver`, so phones and channels follow the same rules, and ghost chats never reach it.

## Shared memory

Every coding agent shares one memory (`src-tauri/src/memory/`): markdown files in `<data>/memory/` with the
frontmatter Claude Code's memory uses, per place (every project, a DevCat project, or a repository in no project).
The tools (`memory/tools.rs`: `memory_search`, `memory_read`, `memory_save`, `memory_forget`, `handoff_write`,
`handoff_take`) are built into the DevCat Agent and served by `devcat mcp`, and both start sessions with
`memory::brief`. Keep one implementation, as for connections. "Sync Claude memory to all agents"
(`memory/claude.rs`) copies `~/.claude/projects/*/memory` in one way only: nothing is written into Claude's
folder. With the user's consent DevCat keeps a marked block in `~/.codex/AGENTS.md` and `~/.gemini/GEMINI.md`
(`memory/rules.rs`) and changes nothing else in those files. Memory reads and writes files on the computer, so it
stays out of the phone dispatcher too, and agents on SSH hosts don't get it (they can't run the local `devcat mcp`).

Memory sync (`memory/sync/`) shares the memory folder between the user's own computers (desktop and `devcat serve`)
over its own iroh endpoint (ALPN `devcat/memory-sync/1`, its own key in `<data>/memory-sync/`), paired with a
one-time code plus approval. Every paired computer reads and writes everything; there are no roles or per-entry
encryption yet, so don't use it to share memory between people. It isn't a phone feature either: a paired phone must
not pair computers or start syncs through the dispatcher. Incoming files go through `plan::clean_incoming` (the same
scrubber and `MAX_BODY` as saving); keep it that way for any new file kind.

## To do lists

The To do list (`src-tauri/src/todos/`) is one list per place, named the way memory names places (a DevCat project,
else the repository): `<data>/todos/<key>.json`, written whole and renamed into place. `todo_write` / `todo_list`
(`todos/tools.rs`) are served by `devcat mcp` and built into the DevCat Agent as `project_todo_write` /
`project_todo_list`, since there `todo_write` is the chat's checklist and the model provider refuses two tools of one
name (`Registry::add` keeps the first of a name) (not to unattended ticket runs or room
agents); every change sends `devcat://todos` and the sidebar (`src/features/todos/`) reloads. A file that isn't
valid JSON is moved aside on the next write, never overwritten. Like memory, it's desktop only: not in the phone
dispatcher.

It is off until the user turns it on in the To do panel (`todos::enabled`, one switch for every project, in
`<data>/todos/.settings.json`, read on each use because `devcat mcp` is another process): keeping the list costs an
agent tokens. Off, no agent is offered the tools (`tools::for_scope`, `for_agent`), a tool an agent still holds
refuses to run, and `devcat mcp` says nothing about the list. Anything new that offers or mentions the list to an
agent checks the switch too. `todo_write` answers with what it changed, never the whole list: every answer stays in
the agent's context.

## Rooms

Rooms (`crates/rooms`, `src-tauri/src/rooms.rs`, `docs/rooms-architecture.md`) are for sharing with *other people*,
so what comes from a room is untrusted input. Keep these rules:

- **One set of room tools.** The room agent's tools (`rooms_agent.rs`: `spec_of`, `make`, `tools_for`) are also
  what this user's coding agents get (`rooms_tools.rs`: the same tools with a `room` input, for DevCat Agent chats
  and `devcat mcp`). A new room tool goes in `rooms_agent.rs` and both get it.
- **Coding agents only where the user turned it on**, per room (`Prefs::coding_agents`, local, never shared), with
  the room agent's limits (editors' tools for editors, `room_edit` only where the owner allows agent edits). Their
  writes are `Kind::Fetch` in a chat, so they ask: the text goes to other people.
- **Claude Code as the room agent has no shell** (`rooms_agent.rs` `run_claude`, `claude/headless.rs`
  `locked_args`): `--tools ""`, built-ins denied by name, `--strict-mcp-config` with only `devcat mcp --room <id>`
  (`Scope::room`: that room's agent tools, nothing else), none of the user's settings, hooks or plugins, and
  `dontAsk` with exactly the room tools allowed. An instruction not to use Bash isn't enough: keep the tools
  absent, and keep `Scope::room` offering nothing beyond the room tools.
- **Neither has Hermes Agent** (`rooms_hermes.rs`): a `HERMES_HOME` made for the run and deleted after it, with DevCat's
  `config.yaml` alone (one MCP server, `devcat mcp --room <id>`, `-t mcp-devcat`, tool search and every built-in
  toolset off), an environment built from a list (the chosen provider's key, never `HERMES_*`), and the user's `auth.json`
  linked in. Hermes fills in `@file:` / `@url:` in a prompt without any tool, so `inert` breaks them, and `${NAME}`
  in any text of `config.yaml` with that variable's value (a key), so room text there goes through `literal`. Of the
  user's `model` section only checked values go in (`rooms_hermes_model.rs`): `api_mode: codex_app_server` and some
  providers start another agent with its own tools, so a new one is added to its lists, never let through. `hermes chat`
  leaves its work to a background gateway, so DevCat starts that gateway itself and ends its process group and what it
  started. In a new home an installed Hermes also downloads a Python environment and plugins, in a detached process:
  lazy installs are off, and the user's `installs` folder is linked in. Hermes updates itself, so `check` first runs
  each version against a model DevCat plays and refuses it if it offers anything but the room's tools or sends a
  variable's value; the version is read again right before the chat. Change the way
  a run is started only together with that check, and run `DEVCAT_TEST_HERMES=<hermes> cargo test
  --no-default-features --lib real_hermes -- --ignored` against a real one.
- **A room linked to a project lends the room agent that project's memory, read-only** (`rooms_memory.rs`,
  `Prefs::folder` / `Prefs::project`, local, never shared; no `ssh://` folder). Its turn lists that place's
  memories (`memory::place_brief`: never the ones for every project, they're about the user), and it gets
  `memory_search` / `memory_read` for that place only (`memory::tools::read_only_for`) unless the user chose
  "brief only". It never gets `memory_save` / `memory_forget`: `memory_propose` leaves a proposal the user saves
  or dismisses in the window. No files of the folder either.
- **Nothing copies this computer's files into a room from an agent.** Sharing files and folders is a person's act
  in the window (`room_paths_add`, `room_file_add_bytes`); don't add a tool for it. Likewise nothing from a room is
  written on the computer (skills, memory, notes, files) without a person looking at it and confirming.
- **`devcat mcp` reaches the rooms through the app** (`agent_bridge.rs`, the one channel for every tool: 127.0.0.1,
  a fresh token in `<data>/agent-bridge.json`); `devcat mcp` can't open the rooms itself (one iroh key, one writer of
  the document), and `devcat serve` leaves them to the app (`mcp_server::tools_for`). Keep requests token-checked
  and loopback-only.
- **Root container names never contain `/`**: Loro panics when it imports a change to such a root (in the window and
  in Rust). Files in folders use `doc.rs` `root_part` (`/` → `%2F`, `%` → `%25`), and the window the same
  (`replica.ts` `rootPart`). Any new per-file container must go through it.
- **A room is deleted from a DevCat only on proof**: a member list the owner signed without that DevCat
  (`Room::wipe`, from `adopt`). Never on a peer's word: a `Denied { removed }` without a signed list only marks it
  read-only. And never send document changes to a peer that isn't a reader in the newest list.
- **Who shared, moved and took out what** goes in the room's `activity` (`doc.log`, or `rename` for moves); a new
  way into or out of a room records itself there. Who *edited* comes from the document's history (`doc.edits`):
  an agent's changes must be committed with `commit_by` so they show as the agent.
- **A room's GitHub** (`rooms_github.rs`, registered through `rooms_agent.rs` like every room tool): the
  repository and switches are local `Prefs::github` (Read, Write: off by default), the token is in the keychain
  (`room-github-token:<room>`), never in `room.json`, a prompt, a tool result or the room. Every post on GitHub
  goes through `rooms_github::confirm`: the user sees the exact text (secrets scrubbed) in the window and nothing is
  posted without their OK (no window: refused). Only the configured API host is called, without redirects.
- Rooms are desktop-only, like the SSH workbench: keep them out of the phone dispatcher.

## Moving the setup to another computer

Settings → Export setup / Import setup (`src-tauri/src/setup_transfer/`, `src/features/setupTransfer/`, design in
`docs/superpowers/specs/2026-11-30-settings-transfer-design.md`) writes connections, projects, bookmarks, saved
queries, network profiles, notes and quick commands, **with their passwords and copies of the files they name**, into
one `.devcat` file sealed with a passphrase (Argon2id + XChaCha20-Poly1305, `bundle.rs`). Keep these rules:

- **The user's act in the window only.** No agent tool, `devcat mcp` call, phone dispatcher command, chat-app or room
  action may export or import: the file holds every secret. Secrets never pass through the webview (it sends paths,
  the passphrase and choices), and nothing unencrypted is written to disk.
- **Paths are resolved where they were written** (`files.rs`): the exporting computer expands `~`, `KUBECONFIG`, jar
  folders and a kubeconfig's relative paths, so the importing one never has to parse another OS's paths beyond a file
  name. Imported files go to `<data>/imported/<sha>/` (0600); `~/.ssh` files only where no file of that name exists.
- **Nothing starts by itself after an import**: `autoConnect` is forced off, and VPNs or sessions the import changes
  are disconnected first. Replace never deletes projects (memory and ticket boards are filed under them).
- **A keychain that refuses a password is reported** (`keyring_failures`), never counted as imported.

## Page review

The Review tab (`src-tauri/src/review/`, `src/features/review/`) shows a web page (a dev server, a deployed site or a
local `.html`) in a native child webview named `review-<id>`, with `inspector.js` injected. **The reviewed page is
untrusted**: anyone's code can run in it. Keep these rules:

- **The page webview gets no capability except one command**: the remote-scoped `plugin:devcat-review|msg`
  (`channel.rs`), checked against the calling webview's label and top-level URL, then the per-review secret. Accepted
  risk: a page that patches `fetch` can read the secret and forge notes, but only in its own review.
- **No plugin page scripts that act on clicks.** A plugin's `js_init_script` goes into every webview, the review's
  too, and runs before the inspector: the opener plugin's link-click script took every `target="_blank"` / Ctrl
  click there and did nothing with it. It stays off (`open_js_links_on_click(false)`, `lib.rs`).
- **`capabilities/default.json` matches `webviews`, not `windows`**: a capability matched by window reaches the child
  webviews too, and with it every DevCat command. Keep it that way.
- **Never serve review content from a custom URI scheme.** Tauri treats a page from a scheme the app registered as a
  local origin with full IPC. Local files go through the loopback file server (`serve.rs`: 127.0.0.1, an unguessable
  review id in the path, Host check, no CORS, no dotfiles or secret-like files). An `.html` on an SSH host goes
  through the same server: its review folder is the `ssh://` URI, and `remote.rs` reads each file over one `ssh` per
  review, which the host checks again (folder resolved with `pwd -P`, must stay inside without passing a hidden
  folder, no symlinked files). Keep both checks for any new way of reading review files.
- **Refuse local targets** (`channel::is_local_target`: every scheme but http(s) and the inert `about:` / `data:` /
  `blob:`, any `*.localhost` host, and the app's dev URL) when a review starts and on every navigation.
- **Everything from the inspector is data** (`intake.rs`, `MAX_NOTES` in `review/mod.rs`): lengths capped, control characters stripped,
  backticks escaped (`format.rs`). Nothing is saved until Finish, and Finish saves exactly the text the user saw
  (`rev` must match), through `notes::save_checked`.
- **The inspector stays inert on other sites**: it acts only on the review's own site, never on a page that merely
  embeds it. The site is the origin the review started on, plus the redirects nearly every site makes on load:
  `http` → `https` and adding or removing `www.` (`channel::same_site`, `sameSite` in `inspector.js`; same port, never
  another host or a downgrade). Don't widen it further (subdomains, other hosts): an address on another site typed in
  the tab starts a new review instead (`review_nav` returns `false`). So DevCat calls into the page (`webview::call`: notes, highlight) only
  while the webview's top-level URL is the review's own (`channel::may_tell_page`): another site could define
  `window.__devcatReview` itself and read the notes.
- **Images on notes come from the user, never the page** (`images.rs`): added in DevCat's notes list, checked by
  their bytes (PNG, JPEG, GIF, WebP; `MAX_BYTES`), kept as files in `<data>/review-images/<review id>/`, and named in
  the text by path, never inlined. Sending a review to an agent on an SSH host (`review_text_for`) copies only files
  `images::refs` finds under that folder, so text can't make it upload anything else. Unnamed images go at close and
  at start (`images::prune`).
- **Agents reach the page only through the review tools** (`agent_tools/review.rs`, `review/agent.rs`), offered only
  where `Scope::review` (the same chats as `Scope::ssh`: a chat of this computer's window, `devcat mcp`; never a phone's,
  a chat app's, a scheduled, delegated, unattended, room or ghost chat), and only for reviews of a project the folder
  sees (`in_reach`). DevCat asks the page (`__devcatReview.agent` / `run`) and the page answers with a `result`
  message, matched by a random request id. Every request checks `may_tell_page`, and the script checks the origin again
  where it runs. Reading is `Kind::Query`, every action `Kind::Exec`: a new action is never a read. An approval of one
  is answered at the computer (`agent::AT_COMPUTER`, `Tool::at_computer`): a phone or chat app may only deny it, and a
  mode it sets or sends with a message (`Mode::away`: `agent::policy_from_away`, `send_from_away`) never stands in for
  that yes, nor does the chat's own mode once one of them answered in that turn (`spoken_to_from_away`). Anything new that sets a chat's mode from elsewhere goes through those two.
- **What the page says is data**: an agent gets it through `agent::page_data` (marked, between lines the page can't
  know), without credentials (`redact.rs`), its errors and notes on a value too, all capped; an arrow in a page's value is
  escaped (`page` in `format.rs`), since what is after a note's → is the user's; notes of a page that isn't on this
  computer are given as unchecked (`Target::on_this_computer`); values of secret fields don't leave the page (`isSecretField`). What an agent
  types is never in a tool's `summary` (it goes into the MCP activity log). An agent's requests never return the secret.
- **Console and network** (`review/telemetry.rs`): `inspector.js` wraps `console.*`, `fetch` and `XMLHttpRequest` and
  sends batches (`telemetry`). A hook calls the original with the page's own arguments and never throws or changes what
  the page gets. The log is per review, in memory, capped, and cleaned **when it comes in** (`redact`, sensitive headers,
  the review's secret), so the drawer (`LogDrawer.tsx`) and the agents see the same. DevCat's own IPC requests are skipped.
  Windows uses the same hooks, not DevTools Protocol events.
- **Screenshots** (`review/capture.rs`) are taken by the webview, only while it shows the review's own site (checked
  before and after). A whole page is taken screen by screen (`tile` / `untile` in `inspector.js`).
- **`github_attach_image`** (`github_images.rs`) publishes data. DevCat's own dialog asks about the picture
  (`Tool::asks_itself`, event `github-image-confirm`), so no policy, rule, hook, phone or chat app answers for the user.
  With no window that can show it (`devcat serve`, only ghost chat windows) nothing goes up.
  The one way past the dialog is "Always upload to this repository" (`github_images/always.rs`): turned on by the user
  only, by window commands (that dialog, Settings → GitHub images; never in `remote/dispatch.rs`, `mobile/`,
  `devbridge.rs` or a tool), and kept in the keychain, so an edited file doesn't turn it on and the setup export doesn't
  carry it. **When DevCat isn't sure, it asks.** It counts for one repository, by the host, name and id GitHub answers
  at that very upload, and only while its `visibility` is `private`. An agent's also needs the project folder's
  `origin` to be that repository (against mistakes: an agent that can edit the folder's git config can change it);
  the user's own "Copy as GitHub image link…" doesn't. It needs the user at the computer (`ToolCtx::away` false): a
  DevCat Agent turn that a phone or a chat app sent a message to, or answered a question, plan or approval of
  (`agent::answer_from_away`, `plan_from_away`, `approve_from_away`), asks, and `devcat mcp` asks unless its agent carries
  `DEVCAT_AT_COMPUTER` (`agent_bridge::AT_COMPUTER`: set only by `claude::pty::open` from the window and
  `claude::runner::start` for a window, removed everywhere else). So an agent in a terminal outside DevCat, or behind
  an MCP client that doesn't pass the variable on (Codex), always asks. What a phone or another
  computer types into a terminal of the window can't be told from the user's own typing, and what is started from such a
  terminal and outlives it (a tmux server, an editor) keeps the variable.
  The window lists what went up this way until the user closes the list (`github_image_seen`), with **Remove**, which
  refuses a file a later upload got too. With 20 not yet closed (`UNSEEN_MAX`) the next one asks.
  Headless, unattended, scheduled, room, phone, chat-app and ghost chats don't have the tool. The bytes read are the
  bytes shown and uploaded, cleaned (`clean.rs`); a token goes only to its own host (`ask_gh`: `gh` would give an
  Enterprise token of the environment for any host). Tests use `tickets/mock_github.rs`, never GitHub.
- **A review linked to an agent session** (`Review::link`, `useReviewLink.ts`): a page can forge notes (its scripts see the
  inspector's messages), and a linked note becomes a prompt. So they go by themselves only for a page on this computer
  (`onThisComputer`), while its tab is on screen, and ten at most; else the user clicks Send. The message says what is page
  content. Text goes into Claude Code's terminal only when it's idle, shows no question and its prompt is surely empty
  (`session.ts` `deliver`, `claude/screen.ts`): a typed digit or Enter would answer a permission prompt, or send the
  user's unfinished text. A tab the *page* opens is never linked.
- **macOS** (`review/macos.rs`): the page is placed below the title bar with `macos::place`, not Tauri's `set_position`
  (which counts from the top of the window). Ask a review page's address with `webview::url_of`, never `Webview::url`:
  wry panics when a page never loaded, and that quits the app. WebKit doesn't always say that a page from its
  back-forward cache has finished, so `watch_load` asks.
- **Anything DevCat draws over the page must hide it** (`overlay.ts`): the page is a native view above DevCat's own. A new
  popover is `fixed`, or it is added to `OWN_RECT`.
- **Desktop only**, like the SSH workbench and rooms: keep `review_*` out of `src-tauri/src/remote/dispatch.rs`,
  `mobile/` and the browser build.

## Terminals and a window that stops answering

An event to a window is queued without limit while the window doesn't answer, so nothing that streams may rely on it:

- **A local terminal tab says what it has** (`pty_ack`, `features/terminal/outputAcks.ts`), and `claude/flow.rs` keeps
  the rest bounded. Terminal output goes through `Flow::push`, never straight to `events::emit`. A program never waits
  for a window that stopped getting further, and output that is left out is named on the screen.
- **A page may be loaded again at any time** (`page_crash.rs`): what its window started and must survive is found again
  by the window's label (`page_recover`, `features/terminal/recover.ts`). What a new page can't show again ends in
  `page_crash::gone`.
- **Closing a window ends its terminals only if its page answers** (`page_crash::on_close`). If the page does not
  answer, an OS dialog asks first, and **Keep running** hands the terminals to a new window. The terminals live in the
  app's process: a quit ends them, and so does a crash of DevCat itself, unless they run in the terminal host.
- **The terminal host** (`claude/host/`, off by default, `<data>/terminal-host.json`) is this program run as
  `--terminal-host <folder>`; it keeps the terminals when DevCat dies. `pty.rs` sees a hosted terminal as a local one
  (`Started`), so new terminal code works for both; what the host itself must do goes through `host/server.rs`.
  Raise `PROTOCOL` when a message changes, and never change the greeting (`Hello` to `Welcome`): any DevCat must be able
  to end any host. Whoever reaches the host runs programs as the user: keep the owner-only socket or pipe, the user
  check and the proof of the token, and add no phone command for it. A host must never stay without terminals or
  without a DevCat that can find it: a quit ends the one `host.json` names, attached or not, and one that is taken over
  late is said to the page (`terminals-adopted`), or its terminals have no tab. Its tests run real processes: `cargo test --lib claude::host`.
- **The memory guard only warns** (`memory_guard.rs`): it never ends a process by itself, and checks pid and start time
  again before it ends the one the user chose. Desktop only: keep it, `pty_ack`, `page_recover` and `page_adopted` out of the phone
  dispatcher.

## Animations that run for a long time

A "working" label or a spinner can stay on screen for hours, and the window draws every frame of it (160 times a
second on a 160 Hz screen). An animation the GPU can't run on its own makes the page restyle and repaint on every
one of those frames: about 10% of a CPU core for a single spinner in WebView2. So an endless animation:

- **animates only `opacity` or `transform`.** Not `background-position` (the old "working" shimmer), `left`,
  `width`, `height` or colors; moving `left` also lays the page out again on every frame.
- **is never on an `<svg>`.** WebView2 runs a spinning svg on the main thread. Spin icons with `<Spin icon={…}>`
  (`components/ui`), which turns a span around the icon; `Spinner` uses it. Don't put `animate-spin` on an icon.
- **runs on the page, not in JavaScript.** No `requestAnimationFrame` loops or fast timers for something that
  should keep moving.

To check one, read Chromium's counters for the page over CDP (`Performance.getMetrics`): while it shows,
`RecalcStyleCount` should barely rise.
