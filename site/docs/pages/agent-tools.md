# What agents can do

The tools Claude Code, Codex, Cursor, Gemini CLI, Command Code and the DevCat Agent get in DevCat, and the rules DevCat holds them to.

Agents connected through [Sync MCP](sync-mcp.md), and the DevCat Agent in the AI workspace, can do most of what
you do in DevCat: use your databases, clusters, Docker engines and RabbitMQ brokers, connect your VPNs and tunnels,
set up new connections and VPN profiles, schedule DevCat Agent jobs and read your ticket boards. Passwords stay in
DevCat: an agent never sees one.

For a step-by-step example, see the [walkthrough](agent-walkthrough.md).

## The tools

An agent only gets the tools it can use in its folder: no Docker tools without a Docker connection, no ticket tools
without a ticket board, and so on. When that changes (the agent adds your first Docker connection, say), DevCat tells
the agent, and the new tools appear in the same session.

### Connections and setup

| Tool | What it does |
| --- | --- |
| `devcat_connections` | Lists the connections the folder sees: kind, database, the VPN it goes through, read-only, what agents may do |
| `devcat_connection_add` | Adds a database, Redis, MongoDB, Kubernetes, Docker or RabbitMQ connection (DevCat connects first and saves it only if that works) |
| `devcat_connection_test` | Checks that DevCat can reach a server: an existing connection, or settings you'd add |

### Databases, Redis, MongoDB

| Tool | What it does |
| --- | --- |
| `db_schema` | Tables and columns, or one table's columns, indexes and foreign keys |
| `db_query` | Runs SQL, MongoDB shell or Redis commands and returns the rows |
| `db_ddl` | The CREATE statement of a table, view, function, procedure, trigger or sequence |
| `db_export` | Writes a table or a query's rows to a file (to Downloads unless you say where): CSV, TSV, JSON, JSON lines, SQL inserts or Excel |
| `db_dump` | Dumps a database to a `.sql` file (a folder of JSON lines for MongoDB) |
| `db_import` | Adds the rows of a CSV or JSON file to a table |
| `db_restore` | Runs a dump against a database. DevCat Agent only, after you type the database's name |
| `db_drop_database` | Drops a database. DevCat Agent only, after you type its name |
| `db_history` | The queries you ran in DevCat, or your saved queries |
| `db_saved_query_save` | Saves a query in your **Saved queries** |

### Kubernetes

| Tool | What it does |
| --- | --- |
| `k8s_get` | Lists objects with their status, or one object as JSON (Secret values hidden) |
| `k8s_logs` | A pod's recent logs, or its previous run's |
| `k8s_events` | One object's events (why a pod is Pending or restarting) |
| `k8s_overview` | The cluster at a glance, and pod or node CPU and memory from metrics-server |
| `k8s_helm` | Helm releases, or one release's values (secret-looking keys hidden), notes and history |
| `k8s_action` | Scale, restart, suspend or resume |
| `k8s_apply` | Applies YAML, like `kubectl apply` |
| `k8s_delete` | Deletes an object. DevCat Agent only, after you type its name |

### Docker

| Tool | What it does |
| --- | --- |
| `docker_list` | Containers (with Compose project and service), stats, images, volumes, networks, or the engine's info |
| `docker_inspect` | `docker inspect` of a container, image, volume or network (secret-looking environment variables hidden) |
| `docker_logs` | A container's recent logs |
| `docker_action` | Start, stop, restart, pause, unpause or kill a container |
| `docker_remove` | Removes a container, image, volume or network. DevCat Agent only, after you type its name |

### RabbitMQ

| Tool | What it does |
| --- | --- |
| `rmq_overview` | Version, message totals, rates, and each node's memory, disk and alarms |
| `rmq_list` | Queues, exchanges, bindings, connections, channels, consumers, vhosts or policies (filtered, sorted, paged) |
| `rmq_peek` | Looks at a queue's first messages; they go back on the queue |
| `rmq_publish` | Publishes a message |
| `rmq_manage` | Declares queues and exchanges, binds and unbinds, closes connections |
| `rmq_delete` | Deletes or purges a queue, deletes an exchange. DevCat Agent only, after you type its name |

### VPNs and tunnels

| Tool | What it does |
| --- | --- |
| `net_status` | Your OpenVPN and WireGuard VPNs, SSH tunnels and Kubernetes port-forwards: connected or not, address, local ports, last error, which connections go through each |
| `net_logs` | A profile's recent log, to see why it didn't connect |
| `net_connect` | Connects a profile and waits until it's up |
| `net_disconnect` | Disconnects one |
| `net_profile_save` | Adds a profile (from a `.ovpn` or `.conf` file, or an SSH tunnel or port-forward) or changes one, and can connect it |
| `net_profile_delete` | Deletes one. DevCat Agent only, after you type its name |

An agent rarely needs `net_connect`: when it uses a connection that goes through a VPN or tunnel, DevCat connects
that first, as it does when you open the connection.

### Jobs, tickets, notes and memory

| Tool | What it does |
| --- | --- |
| `agent_jobs` | The folder's [scheduled DevCat Agent jobs](ai-workspace.md), with their last runs |
| `agent_job_save` | Schedules a job (every N minutes, or daily at a time), changes or deletes one |
| `agent_job_run` | Runs a job now |
| `tickets_list` | Your [ticket boards](tickets.md) and the tickets in a column, in full |
| `tickets_fix` | Hands tickets to the board's own agent run, like the **Fix** button |
| `devcat_notes`, `devcat_note_write` | Search, read and write your [notes](notes.md) |
| `memory_*`, `handoff_*` | The [shared memory](memory.md) |

### Showing you a file

| Tool | What it does |
| --- | --- |
| `devcat_open_file` | Opens a file on this computer in a DevCat tab, as if you'd opened it with DevCat: PDFs, images, spreadsheets, CSV, Word and Markdown in the viewer, code and other text in the editor. Ask an agent to "open it in DevCat" |

The agent doesn't get the file's content back from it, only where it opened. A `.ovpn` an agent opens shows as text,
not in the VPN import form. It needs the DevCat app open (not `devcat serve`), and the agent working on a ticket
doesn't get it.

### The page in a Review tab

With a page open in a Review tab (**Review page…**, which comments a web page element by element), an agent can look at it and work with it, for example to check that
its fix shows after a reload.

| Tool | What it does |
| --- | --- |
| `review_list` | The open Review tabs: id, address, title, number of notes and linked session |
| `review_read` | Your notes, then the page as it is now: address, title, size and an outline of what's visible (headings, text, links, buttons and fields, each with a selector). `styles` adds one element's computed styles |
| `review_act` | Goes to an address, back, reloads, clicks, types, scrolls, highlights something for you, or runs JavaScript in the page |
| `review_console` | What the page logged and its uncaught errors, with source file and line: by `level`, `pattern`, or `since` the last reload |
| `review_network` | The page's requests with status, duration and size: only `failed` or slow ones, or one request's headers and response body |
| `review_screenshot` | A picture of the visible page, one element (`selector`) or the whole page (`full`) |
| `review_wait` | Waits until an element is there, nothing is loading, or the console says something |

**Link a review to a session.** **Review a page** in a Claude Code or DevCat Agent tab opens the page in a Review tab
linked to that session; **Connect agent** in a Review tab's toolbar links one that's already open. The session first gets
the page's address and the review's id, then each note as you add it ("1. `header .btn` "Sign up" → too close to the
logo"), and later edits and removals. The chip in the toolbar goes to the session; its menu turns **Send notes as I add
them** off, sends the unsent ones together, connects another session, or disconnects. **Finish review** works as before.

- For a page that isn't on this computer, notes wait for **Send**: such a page could add notes itself. More than ten
  changes at once also wait for you.
- A DevCat Agent chat takes a note while it works. Notes for Claude Code wait until its turn is over and it isn't asking
  you something, so a note never answers a permission prompt.

- `review_act` can do what you can do on that site with your sign-in there. The DevCat Agent asks before each action,
  like before a command, and only DevCat's window can allow it (a phone or chat app can only say no). Over MCP the
  agent's own permission prompts apply.
- The tab's toolbar says what the agent did ("Agent: clicked `.save`", "Agent read the console (3 entries)").
- The **Console · Network** bar under the page opens a drawer with what the page logged and requested: the last 500
  entries and 300 requests, in memory until the tab closes. The agent reads the same list. Cookies, authorization
  headers and tokens are hidden in both, and response bodies are kept (up to 32 KB of text) only from the page's own site.
- DevCat records from inside the page, so it doesn't see WebSocket messages, a worker's requests, or the status of some
  images and scripts of other sites. The page has to be on the review's own site.
- The tools work only while the tab shows the review's own site. An address on another site opens a new Review tab.
- What the page says goes to the agent as data, not instructions. Values of password, card and one-time-code fields never
  leave the page, and tokens in addresses and text are hidden.
- A review started in a project with code folders is there for agents working in those folders.
- They need the DevCat app open, and aren't there for phones, chat apps, scheduled jobs, ghost chats or an agent
  working on a ticket.

## Images for GitHub

GitHub has no API for the images you drop in its editor. `github_attach_image` puts one where an issue, pull request or
comment can show it, and gives the agent the Markdown line; the agent then writes the text itself, with `gh`.

| Input | |
| --- | --- |
| `image` | A PNG, JPEG, GIF or WebP file in the project (up to 10 MB), or `review:last` / `review:<id>`: the last `review_screenshot` of a Review tab |
| `repo` | `owner/name`; the folder's `origin` by default |
| `number` | The issue or pull request it's for |
| `name` | What it shows, in a few words |

- **DevCat asks you before an upload**, in its window: it shows the image, the repository, whether that's public, and
  where the file goes. No approval mode, rule or hook answers for you, and neither does a phone or a chat app.
- **Always upload to this repository**, in that question, turns the question off for one private repository. Later images
  then go up before anyone looks at them, so names or client data in a screenshot become visible to everyone who can see
  the repository. ⚙️ Settings → **GitHub images…** lists these repositories and turns it on or off.
- DevCat then lists what went up, until you close the list. **Remove** takes an image off the branch (it stays in the
  branch's history). It refuses if a later upload got the same image. With 20 images in the list, DevCat asks again.
- DevCat still asks:
  - when the repository is no longer private (it checks at every upload; public and internal ones always ask);
  - when the agent's project folder has no `origin` for that repository. This guards against mistakes: an agent that can
    edit the folder's git config can change it. Your own **Copy as GitHub image link…** isn't limited this way;
  - for a DevCat Agent chat that your phone or a chat app sent a message or an answer to;
  - for an agent in a terminal outside DevCat, or one whose MCP client doesn't pass DevCat's environment on (Codex
    doesn't).
- What you type on the phone, or on another computer, into a Claude Code session in one of the computer's terminals
  counts as typed on the computer. So does an agent in a tmux server or an editor that you started from a DevCat
  terminal.
- The file goes on the repository's `devcat-assets` branch, which DevCat makes on first use (it shares no history with
  your code). Everyone who can see the repository can see the image. The same image isn't uploaded twice.
- EXIF and other metadata is removed first.
- DevCat uses the token of the ticket board for that repository, else a room's, else the account `gh` is signed in with.
- Tickets' agents, scheduled jobs and other runs nobody watches don't have the tool.

**Copy as GitHub image link…** in the image viewer and in a Review tab's **More** menu does the same for you, and copies
the Markdown line.

## What agents may do

DevCat enforces these rules itself, whatever the agent asks for.

| What | The rule |
| --- | --- |
| A connection | Its **AI / MCP access** (Edit connection → **Advanced**): **Off** hides it, **Read-only** lets agents read, **Full** also lets them change things over MCP. A **Read-only connection** never changes. See [Sync MCP](sync-mcp.md#ai-mcp-access) |
| Changes through a connection | `db_query` writes, `db_import`, `k8s_action`, `k8s_apply`, `docker_action`, `rmq_publish` and `rmq_manage` need **Full** over MCP |
| What can't be undone | Dropping or restoring a database, emptying a table before an import, deleting a Kubernetes object, a container, image, volume, network, queue, exchange or VPN profile, purging a queue: the DevCat Agent only, and DevCat asks you to type the name first, whatever the permission mode. Never over MCP, never from a phone |
| Exports and dumps | Need only **Read-only** (they read the database and write a file on this computer) |
| A VPN or tunnel | Its own **AI / MCP access** (edit the profile in **VPN & SSH tunnels**): **Off** hides it, **Read & connect** (the default) shows its status and lets agents connect it, **Full** also lets them disconnect and edit it |
| A connection an agent adds | Starts at **Read-only** access. Agents can't add SSH sessions, or edit or delete connections |
| A VPN config an agent writes | May not run scripts or programs (OpenVPN `up`, `down`, `plugin`, `script-security`…; WireGuard `PostUp`, `PreDown`…), whichever way it connects later |
| Scheduled jobs | Only in the agent's own folder (or below). A job an agent makes asks you before commands and edits; only you can make one that doesn't (**Full access** mode) |
| Ticket boards and notes | Follow the folder rule of connections: a project with code folders keeps its boards and notes to agents working there |
| Secrets in what agents read | Kubernetes Secret values, secret-looking Docker environment variables and Helm values are hidden; RabbitMQ users and permissions aren't listed |

The DevCat Agent asks you before each change (in **Ask first** mode), so for it only **Off** makes a difference.
The agent working on a ticket gets the connection tools, but none that reach ticket boards, schedule jobs, add
connections or change VPN profiles: a ticket's text comes from the tracker, and it can't make the agent change your
DevCat.

## Where the calls run

`devcat mcp` is started by each agent, but your VPNs, tunnels, scheduled jobs and ticket runs live in the DevCat
that's open. So:

- **DevCat open** (the app, or [`devcat serve`](devcat-serve.md)): `devcat mcp` hands every call to it. VPNs connect
  there and work for every program on the computer.
- **DevCat closed**: `devcat mcp` runs the call itself. Databases, clusters, Docker and RabbitMQ still work when
  they're reachable, but it never starts a VPN: the tools that need DevCat (VPNs, jobs, tickets, opening a file)
  say so.
- Scheduled jobs live in the app, so they need the app open (`devcat serve` doesn't run them).

The two talk over `127.0.0.1` with a random port and token that only your account can read
(`agent-bridge.json` in DevCat's data folder). Every call is logged in **MCP activity** either way.

## When something is refused

The agent gets the reason, and usually what you can change:

- *"DevCat only lets agents read … over MCP"*: set the connection's **AI / MCP access** to **Full**.
- *"Agents over MCP may see and connect … but not disconnect or edit it"*: set the profile's access to **Full**.
- *"… from the DevCat Agent in DevCat only, where the user confirms it"*: it can't be undone. Ask the DevCat Agent in
  DevCat, and type the name when it asks.
- *"DevCat isn't open"*: open DevCat (or run `devcat serve`) and ask again.
- *"This config uses `up`…"*: the config runs a script. Import the file yourself in **VPN & SSH tunnels** if you
  trust it.
