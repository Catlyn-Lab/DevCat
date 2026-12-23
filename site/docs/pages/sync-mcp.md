# Sync MCP

Let Claude Code, Codex, Cursor and your other coding agents use your DevCat connections, with the access you choose for each one.

DevCat has its own MCP server, `devcat mcp`. Agents connected to it can list your connections, read schemas, run
queries (SQL, MongoDB, Redis), work with Kubernetes, Docker and RabbitMQ, connect and set up your VPNs and tunnels,
add connections, and schedule DevCat Agent jobs: see [What agents can do](agent-tools.md) for every tool, and the
[walkthrough](agent-walkthrough.md) for an example. Passwords stay in DevCat: the agent never sees a password or a
connection string.

## Set it up

1. Click the plug button above the connections (or **Sync MCP…** in a project's menu).
2. DevCat lists the agents it found and what it will change in each one's config. Only DevCat's own `devcat`
   entry is added or replaced; other servers and settings are left alone, and each file is backed up once
   (`<file>.devcat-bak`).
3. Optionally tick other MCP servers that reach one of your databases, to have DevCat replace them.
4. Click **Sync**, then start a new agent session.

After the first sync, DevCat keeps the agents' configs up to date as your projects change, and repairs the entry
when DevCat moves (after an update, say). While DevCat (or `devcat serve`) is open it watches the configs: an entry
that was removed or changed comes back. DevCat writes only into the agents you ticked: one you install later, or one
that a new version of DevCat supports, is offered first. What you add to DevCat's entry (environment variables,
timeouts) stays, and so does a `devcat mcp` server you added yourself under another name. Connections are read on every call, so a new connection reaches the agents
right away, without syncing again.

To leave an agent out, untick it in the dialog and click **Sync**: DevCat takes its own entry out of that agent and
doesn't add it back. **Remove from all agents** takes it out of every agent and stops the automatic sync, until you
click **Sync** again. Your other servers and settings stay.

| Agent | Config DevCat edits |
| --- | --- |
| Claude Code | `~/.claude.json` (one entry for every folder, plus one per project code folder) |
| Codex | `~/.codex/config.toml` |
| Cursor | `~/.cursor/mcp.json` |
| Gemini CLI | `~/.gemini/settings.json` |
| Command Code | `~/.commandcode/mcp.json` |
| OpenCode | `~/.config/opencode/opencode.json` (or `opencode.jsonc`; one with comments is left alone, and the dialog shows what to add) |
| Claude Desktop | `claude_desktop_config.json` in Claude's app folder, on Windows also in the folder of a Microsoft Store (MSIX) install (restart Claude Desktop after a sync) |
| GitHub Copilot (VS Code, Copilot CLI) | `~/.copilot/mcp-config.json` |
| Windsurf (Devin Desktop) | `~/.config/devin/mcp_config.json` (`%APPDATA%\devin\` on Windows), and `~/.codeium/windsurf/mcp_config.json` |
| Cline (CLI) | `~/.cline/data/settings/cline_mcp_settings.json` |
| Zed | `~/.config/zed/settings.json` (`%APPDATA%\Zed\` on Windows), under `context_servers` |

The last five are edited in place: your comments and layout stay.

For any other agent, or the Cline extension and VS Code's own `mcp.json`, pick it under **Set up by hand** and click
**Copy config**.

## Pause AI access

Pick **Pause AI access** in the ⚙️ Settings menu (on macOS also in the **DevCat** menu), tick it in the Sync MCP
dialog, or run `devcat mcp off`: every DevCat tool an agent calls is
refused at once, until you resume it there or run `devcat mcp on`. The Settings icon has an amber dot while it's paused.

An agent that already ran when DevCat was updated from a version without the pause still uses the old server. That
one obeys neither the pause nor **Ask me before an agent changes data**: restart such agents once.

## Ask before a change

A connection with AI access **Full** has **Ask me before an agent changes data**. Each change an agent over MCP asks
for then waits for your answer in DevCat's window, or in DevCat Mobile on a phone or browser paired with **full
access**. Both show the agent, the connection and exactly what would run; the first answer counts. No answer within
45 seconds, or neither of them connected (DevCat closed), and it's refused.

A phone paired read-only doesn't see these questions. A change on an SSH session is answered on the computer only.

## From a terminal

`devcat mcp sync`, `status`, `remove`, `off`, `on` and `config --agent <id>` do the same without a window.

## Rooms

The same server gives agents the [rooms](rooms.md) you let them use (**Room settings → Let my coding agents use
this room**): `rooms_list`, then reading a room's files, thread and tasks, writing in its thread, suggesting changes,
and proposing team memory, as your agent. They need the DevCat app open; with it closed, the tools say so.

## Which connections an agent sees

Give a project its **code folders** or **git remotes** (project menu → **Code folders & MCP…**). Its connections
then go only to agents working in those folders, or in a clone of those repositories that you allowed, the DevCat
Agent included. A clone is a folder whose git remote `origin` is one of the project's. DevCat asks you once for each
such folder, because a downloaded folder can claim any remote; the same dialog lists your answers. The worktrees of an
allowed clone are allowed too.
Connections in no project, or in a project with neither, go to every folder.

**Only some agents may reach this project** (same dialog) hides the project's connections, network profiles and
notes from every other agent over MCP. DevCat goes by the name an agent gives itself, so this keeps honest agents
apart; it isn't a barrier against a program that pretends to be another.

## AI / MCP access

Each connection has an **AI / MCP access** setting (Edit connection → **Advanced**):

| Access | What agents can do |
| --- | --- |
| **Off** | Nothing: the connection is hidden from every agent, the DevCat Agent included |
| **Read-only** | Read schemas and run queries that only read. A query that may change data is refused |
| **Full** | Also change data over MCP: INSERT, UPDATE, DELETE, DDL, Redis writes |

- New connections start at **Read-only**.
- A connection marked **Read-only connection** can never be **Full**: DevCat refuses writes over MCP, and its
  driver refuses them as well.
- DevCat enforces the setting itself, whatever the agent asks for.
- Connections saved before this setting existed follow their project's **Allow writes from MCP** (Code folders &
  MCP…) until you pick an access for them.

The DevCat Agent in the AI workspace asks you before each change, so for it only **Off** makes a difference.

VPNs and tunnels have the same setting (edit the profile in **VPN & SSH tunnels**): **Off** hides the profile,
**Read & connect** (the default) lets agents see its status and connect it, **Full** also lets them disconnect and
edit it. See [VPN and tunnels](vpn-tunnels.md#ai-mcp-access).

## DevCat open or closed

With DevCat open (the app, or `devcat serve`), `devcat mcp` hands each call to it: VPNs, tunnels, scheduled jobs
and ticket runs live there, and a VPN DevCat connects works for every program on the computer. With DevCat closed,
`devcat mcp` runs the call itself and never starts a VPN; the tools that need DevCat say so. See
[Where the calls run](agent-tools.md#where-the-calls-run).

## Resources

Besides tools, the server offers MCP *resources* that an agent can attach without a tool call:

- `devcat://project/<project>/connections`: the connections this folder sees, with their access.
- `devcat://conn/<id>/schema`: a database's tables and columns (DevCat connects when the agent reads it).

## Activity

Every tool call agents make through `devcat mcp` is logged: the agent, the connection, what it ran, whether it
worked (refused writes included) and how long it took. Open it with **Activity…** in the Sync MCP dialog, or
**MCP activity…** in the connections menu. The log stays on this computer (`mcp-audit.jsonl` in DevCat's data
folder); **Clear** empties it.

## Run it by hand

`devcat mcp` speaks MCP over stdio. Options:

- `--project auto|none|<id>`: the project whose code folder the agent works in (`auto`, the default), only the
  connections every folder gets (`none`), or one project.
- `--folder <path>`: the folder for `auto`.
- `--data-dir <path>`: DevCat's data folder, if not the app's.
- `--agent <id>`: which agent the config is for (Sync MCP writes it).

Sync MCP edits files on this computer, so it isn't available from DevCat Mobile.

## Your other computers

DevCat keeps the agents of each computer in sync with that computer's own connections. To bring the connections of
another computer over, pair it under **Computers** in the sidebar with **full access**. Then right-click it →
**Copy connections from here…**.

1. DevCat lists its connections and projects. Each one shows where it connects and what it would change here.
2. Tick the ones you want. Nothing is ticked for you, and nothing is copied later by itself.
3. For each connection, keep AI access **Off** or pick what the other computer has.
4. Click **Import**, then enter the passwords.

Passwords, SSH keys and kubeconfigs are never sent. If a connection you already have would go to another host, port,
user, tunnel or TLS setting, DevCat deletes the password saved here and you enter it again. SSH sessions, JDBC
connections, local SQLite files and connection strings with a login are left out, and the list says why. To move
everything with its passwords, use **Settings → Export setup**.
