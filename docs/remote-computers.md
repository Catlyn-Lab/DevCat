# Remote computers: a terminal on another computer, as a desktop tab (design)

Status: PR 1 built (pair, open a terminal or Claude Code there, reconnect, revoke); PR 2 built (running-terminals list, attach UI, resize-follow, path badge), together with any coding agent (every terminal AI connection of the computer, not only Claude Code). PR 3 built (files of the Mac open on the PC; the Mac's notifications on the PC). PR 4 built (the workspace in the sidebar, past sessions of every agent, a closed tab ends its program); the plan sections of PR 1 and PR 2 below describe the dialogs it replaced. Scope: a **remote terminal mirror**, plus those two.

## Why

"PC to my Mac, or Mac to my PC": agents and terminals run on one computer while the other only drives
them, so the driving computer stays free (for a game, say). Both computers are the user's own, usually on
one Tailscale tailnet; the iroh relay works too.

DevCat Mobile already does this for a phone: it pairs with a computer (code + Allow), opens terminals there
(`pty_open`), types into them (`pty_write`), resizes them and gets their output (`pty-output`). This design
makes desktop DevCat a second kind of client of that same protocol, and shows the remote terminal in a
normal terminal tab labelled with the computer's name.

## User flows

**Pair, once.** On the computer that will do the work (say the Mac): DevCat → Mobile → turn remote access on,
click "New code", then "Copy link". On the driving computer (the PC): sidebar → **Computers** → "Add a
computer", paste it (`PairLink::parse` takes the app, browser and hosted forms). The Mac shows the usual prompt, "Allow
akbarharyadi (windows)?", with Full / Read-only. The PC now lists "akbars-macbook-pro" under Computers, with
a dot: online, connecting, offline. The Mac lists the PC among its paired devices, where it can be renamed,
set to read-only or removed, like a phone.

**Open a terminal there.** Computers → the Mac: pick a folder (the Mac's DevCat
projects and recent Claude Code folders first, then browse; the path is the Mac's) and what to run:
a shell, or a coding agent: any of the Mac's AI connections that run in a terminal (Claude Code, Antigravity,
Codex, Gemini, Cursor, opencode, a custom one…; not the built-in DevCat Agent, which has no CLI). A terminal tab opens in the focused
pane, titled `zsh · akbars-macbook-pro`, with a computer badge. Keys, paste, resize and output work as in a
local tab; the program runs on the Mac. The Mac's window shows it too, as a background tab (what #268 does
for a phone's terminal).

**Work there as in the AI Workspace.** Computers → the Mac opens its workspace in the sidebar (it replaces the
"New terminal…" and "Running terminals" dialogs):

- The folder, with the Mac's projects, its folders with Claude history and "Browse folders". The PC remembers it.
- The connection for new chats: the Mac's AI connections and accounts that run in a terminal.
- **New chat** and **Terminal**.
- **Permissions**, for new and resumed chats: the choice is added to the agent's arguments when it starts there.
  **Default** adds nothing: the Mac's own setting applies. A resumed Codex chat is different: on **Default** it keeps
  the permissions it had last, Bypass included. Plan, Auto and Auto-accept edits are Claude Code's only.
  **Bypass permissions** asks first and lasts until DevCat closes on the PC.
- **Running**: the Mac's terminals (its own tabs, phones', this PC's). A click shows one in a tab.
- **Sessions**: the past sessions of every coding agent in that folder. A click resumes one with a connection of its
  own agent. If the session already runs in a terminal there, the click shows that terminal.

**Past sessions of every agent, and copy.** `ai_sessions(cwd)` lists them and `ai_conversation(kind, cwd, sessionId)`
gives one as Markdown (user and assistant text only). The AI Workspace uses the same commands and the same list.

| Agent | What DevCat reads | Resume |
|---|---|---|
| Claude Code | `~/.claude/projects` | `--resume <id>` |
| DevCat Agent | DevCat's own chats | opens in DevCat; from another computer it can only be read |
| Codex | `$CODEX_HOME/sessions` | `resume <id>` |
| Antigravity CLI | `~/.gemini/antigravity-cli`, and the folder of each account | `--conversation <id>` |
| opencode | `opencode.db` | `--session <id>` |
| Command Code | `~/.commandcode/projects` | `--resume <id>` |
| Gemini CLI | `~/.gemini/tmp/<project>/chats` | `--resume <id>` |
| Copilot CLI | `~/.copilot/session-state` | `--resume=<id>` |
| Hermes | `state.db` | `--resume <id>` |
| Aider | `.aider.chat.history.md` in the folder | not possible for one past chat |
| Cursor, a custom command | nothing: the store is not documented or not known | – |

The Gemini, Copilot, Hermes and Aider readers follow those tools' published source or types, not files of a real
install. The history of the Antigravity app (not the CLI) is not read. A copied conversation or resume command goes
to the clipboard of the computer the user sits at. An older DevCat on the Mac has no `ai_sessions`: the list then
shows Claude Code's sessions and says to update DevCat there.

**Close a tab.** Closing the tab ends the program on the Mac. The PC asks first ("End on <computer>", "Keep running",
"Cancel") when the program works or waits for an answer, when the Mac's window or another device started it, when
another device or tab shows it, or when the Mac doesn't answer. **Detach** in the tab menu closes the tab and leaves
the program running. A quit, a window close, "Move to new window", a lost connection and a crash never end it.
With a read-only pairing, or while the Mac is offline, only the tab closes.

**Offline and reconnect.** The tab keeps its screen and prints a dim line, `[connection to
akbars-macbook-pro lost, reconnecting…]`. Programs on the Mac keep running: terminals don't stop when a
client goes away (`remote::Backend::disconnected`). The client retries (1 s, doubling to 30 s) while a remote
tab is open. On reconnect the tab re-attaches (`pty_attach`: the scrollback, then output past its `end`)
and goes on. If the program ended meanwhile: `[ended while disconnected]`. A computer that can't be reached
can't get new tabs ("akbars-macbook-pro is offline").

**Revoke.** Removing the PC on the Mac closes its connection; the next connect gets `Denied` ("isn't
paired"). The PC marks the computer "Removed by akbars-macbook-pro", its tabs print that and stop
reconnecting, and "Pair again" starts the flow over. "Forget" on the PC only deletes the PC's side; the
dialog says to remove it on the Mac too.

**Notifications.** Not in PR 1 or PR 2. PR 3 shows the Mac's "finished" and "needs you" notes on the PC
(see "Notifications on the driving computer" below).

## Architecture

### Reuse the phone protocol and dispatcher (recommended), not a new channel

The PC connects to the Mac as a phone does: ALPN `devcat/remote/1`, `Hello` → `Welcome`, `Call` → `Result`,
`Event`s (`crates/remote-proto`). Reasons:

- **Nothing new to secure on the Mac.** Pairing, approval, the device list, revoke, full / read-only, the
  activity log and every refusal in `src-tauri/src/remote/dispatch.rs` already exist and were reviewed for
  phones. A new channel would need all of that again.
- **It already reaches the Mac over Tailscale.** `remote::reachable_addrs` lists the tailnet address
  (100.x) next to the LAN ones, and the relay is used when nothing direct works.
- **The terminal calls are already there**: `pty_open` (with `providerId` for any AI connection that runs in a terminal), `pty_attach`,
  `pty_detach`, `pty_write`, `pty_resize`, `pty_close`, `agents` (running terminals), and the events
  `pty-output` ({ id, data, end }), `pty-exit`, `pty-lagged`.

The rejected option, a desktop-to-desktop channel of its own (like memory sync's `devcat/memory-sync/1`),
would only pay off for features the phone dispatcher must refuse (SSH workbench, rooms); those are out of
scope and stay refused (see Security).

### Client side (the PC)

- **`crates/remote-client`**: move the phone's client (`mobile/src-tauri/src/client.rs`, `Machine` and the
  machine list from `mobile/src-tauri/src/store.rs`) into a crate both apps use. It has no Tauri code
  already (it reports through a `Sink` closure). The iroh TLS feature stays the app's choice (the phone uses
  `tls-ring`, the desktop `tls-aws-lc-rs`), so the crate depends on iroh without TLS features.
- **`src-tauri/src/computers.rs`** (desktop module): one `Client` with its **own key** in
  `<data>/computers/key` (0600), not the host key in `<data>/remote/`. Two iroh endpoints with one id would
  fight over discovery and the relay; a host "reset identity" must not unpair the PC from its computers;
  and the Mac can revoke the PC-as-client without touching the PC-as-host. `Hello` sends the computer's name
  (`remote::this_computer`) and its platform (`windows` / `macos` / `linux`), which is how the Mac tells a
  computer from a phone (no protocol change).
- **Tauri commands**: `computers_list`, `computers_pair(link)`, `computers_forget(id)`,
  `computers_call(id, cmd, args)`. `computers_call` has its own allowlist: `pty_open`, `pty_attach`,
  `pty_detach`, `pty_write`, `pty_resize`, `pty_close`, `agents`, `home_dir`, `list_projects`,
  `claude_projects`, `claude_sessions`, `ai_sessions`, `ai_conversation`, `fs_list` (folder picker, folders only in
  the UI), `ai_providers_list`, and for file paste `paste_dir`, `fs_upload`, `fs_upload_cancel`. A bug or a
  bad page in this window then can't drive anything else the Mac would allow.
- **Events**: the Mac's events arrive as one window event, `computer-event` { computer, event, payload },
  and connection state as `computer-conn`. Never re-emitted under their own names: a remote `pty-output`
  must not reach the local terminals' listener (`src/features/claude/pty.ts`), and a remote
  `remote-pty-opened` must not open a local tab.

### Tabs and TerminalPane

- **Tab**: the `terminal` spec gets `computer?: string` (the Mac's endpoint id). With it, `cwd` is a path on
  that computer and `attach` a pty id there. The tab key is `term@<computer>/<pty id>` once the pty exists.
  Project focus (`Workspace.tsx`, `sidebar/workspace.ts`) never matches a remote `cwd` to a local project:
  remote tabs stay visible in focus mode, under the computer.
- **Adapter**: `src/features/terminal/ptyBackend.ts`, an interface TerminalPane calls instead of `api.pty*`
  and `subscribePty`: `open`, `attach`, `write`, `resize`, `close`, `subscribe`. `localPty` wraps today's
  calls (no behaviour change); `remotePty(computer)` wraps `computers_call` and an event bus keyed by
  `<computer>/<pty id>`. TerminalPane's attach mode from #268 (snapshot, then output past `end`) is the
  re-attach path for reconnects and `pty-lagged`.
- **Writes stay in order**: the Mac runs each call in its own task (`server.rs` `session`), so two quick
  `pty_write`s can arrive swapped. `remotePty` keeps one write in flight per pty and joins keys typed
  meanwhile into the next one: ordered, and fewer calls on a slow path.
- **Pasting and dropping files and images works in a remote tab** (added with PR 2; PR 1 had it off). The
  file is on this computer and the program runs on the other one, so a local path would be the wrong
  machine (AGENTS.md, "files land on the wrong machine"). Instead the tab copies the file to the other
  computer the way DevCat Mobile does: `paste_dir` (its temp paste folder), then `fs_upload` in 1 MB pieces
  (`fs_upload_cancel` when a piece fails), and types the path *there* into the terminal with the same
  quoting and bracketed paste as a local paste, so Claude Code shows `[Image #1]`
  (`src/features/terminal/remoteUpload.ts`). The three calls are in the `computers_call` allowlist. The host
  has no new endpoint: a read-only device is refused as for a phone, and the tab prints the error. The file
  names get a time stamp, so two files of one name don't meet. Files dragged from DevCat's own Files tree
  arrive as paths, not bytes, so this computer reads them: the Tauri command `computers_read_local`
  (`computers.rs`, `read_local`) gives a piece of a file (offset, length, up to 4 MB) and the tab sends it the same way.
  It is not a call to the other computer and not in `CALLS`. It refuses `ssh://` paths, relative paths,
  folders, anything that is not a regular file, keys and credentials (`remote::paths::check`) and files over
  512 MB (DevCat Mobile's own transfer limit; its uploads have no other limit). A refusal shows as a toast.
- **A path printed in a remote tab opens a copy of the other computer's file** (PR 3, see "Opening a file of
  the other computer" below). The tab does not look for the file on this computer, and does not offer
  "Open with default app" from the click.
- **Still off in a remote tab**, because they'd act on the wrong computer: file names with spaces
  (`nameCandidates` checks that the file is there with `fsStamp`, a local check) and SSH-session features.
  Text paste and OSC 52 copy stay: the clipboard *should* be this computer's.

### Changes on the Mac (host) side

Small and additive:

- `pty_attach` in the dispatcher also returns `end` (the desktop command does; the phone ignores it), so a
  re-attach doesn't repeat output.
- PR 2: forward `pty-resize` to clients attached to that pty, so an attached tab follows the owner's size.
- Terminal size with several viewers (0.38): the computer that shows a terminal keeps its size. A terminal
  another computer starts has the origin `computer:<name>` (before: `phone:<name>`, so a phone took it for
  its own and resized it to its screen). A phone may resize only a terminal it started itself
  (`dispatch::may_resize`; any other gets `{ "resized": false }`, which phones since PR #170 read); it shows
  the others at their size, with smaller text or sideways scroll, and follows `pty-resize`. An attached
  tab here sends its fitted size when it opens, its pane changes, it gets focus or a key is typed; the
  host's window gets its own size back when the tab leaves or the computer disconnects (`restore_size`,
  the device that resized it last), and a resize in the host's window wins over an older device size
  (`window_resized`). `pty_attach` takes an optional `redraw: true` (not from a read-only device): after
  the client shows the whole snapshot, the host gives the pty one row less for 150 ms and then its size
  back (one row more on Windows: ConPTY drops the top line when it gets fewer rows), so the program draws its screen again (`pty::redraw_soon`, at most once per 2 s). A tab that started a terminal also follows `pty-resize` (no echo back) and claims its size on focus, key, paste and pane change; the size to put back is kept for every device that did not start the terminal. A closed connection does not restore a terminal that a live connection of the same device shows. Older clients
  send none of this and get what they got before.
- Wording: refusals and the pairing prompt (`PairPrompt.tsx`, "Allow this phone…") say "phone"; say
  "device", or "computer" when the platform is windows / macos / linux, with its icon in DevCat → Mobile's list.

## Security

- **A paired desktop is a full-access phone.** It can start any program in any folder of the Mac and type
  into any terminal there, including the Mac's own. That is the feature. Pair it **Full**; read-only
  refuses `pty_open` / `pty_write` / `pty_resize` (`dispatch::WRITES`), so a read-only PC can only watch
  (attach), and the UI says so.
- **The PC's key is the credential.** Stored 0600 in the PC's DevCat data folder, which the PC's own
  phones can't read either (`remote/paths.rs` denies DevCat's data). A lost or untrusted PC = remove it
  on the Mac.
- **What the Mac keeps refusing** (unchanged, every client): SSH-session folders in `pty_open` (the Mac types
  their saved passwords), `ssh://` folders for chats, private folders (`.ssh`, `.aws`, DevCat's data),
  passwords (`get_connection` isn't exposed), "can't be undone" confirmations, ghost chats of others.
- **AGENTS.md rules that stay**, all of them, because nothing here needs them lifted: the SSH workbench
  (saved passwords, port forwards bound on the Mac, transfers as window events), rooms (one identity per
  computer, untrusted members), memory sync (its own channel and pairing), page review (an untrusted page
  in the Mac's webview), the agent bridge (127.0.0.1 on the Mac by design), setup export / import (every
  secret, the user's act in the window). A remote terminal is a shell; it doesn't widen any of these.
- **Past conversations need Full access.** `ai_sessions` and `ai_conversation` were added to the
  dispatcher for this feature. A paired computer or phone with Full access may call them; a Read-only device is
  refused on the Mac (`dispatch::FULL_ONLY`). They refuse SSH folders and hide secrets before the text leaves the Mac.
- **Secrets don't cross** beyond what the user prints in the terminal, as on a phone. The Mac's activity log
  records `pty_open` / `pty_close` with the PC's name (keystrokes aren't logged, `NOT_AUDITED`).
- **On the Mac**, "Stay awake while phones are paired" (DevCat → Mobile) keeps it reachable; that's the
  user's choice, worth a hint in the pairing dialog.

- **Copy connections from here…** (#18): `connections_share` is new on the host, for a computer paired Full only. It
  sends definitions without any secret, on the user's click, and the user ticks what is imported. The rules are in
  AGENTS.md, "Remote computers" (`src-tauri/src/conn_share.rs`).

## Performance

- Keys are tiny `pty_write` calls; output comes back batched every ~12 ms / 16 KB (`claude/pty.rs`).
  Echo time is about one round trip: a few ms on a LAN or a direct tailnet path, 20-60 ms across the
  internet direct, often 80-250 ms through a public relay. The tab badge shows the path and RTT
  (`ConnPath`, as DevCat → Mobile does), so "slow" has a visible reason.
- A client that falls behind 4 MB of output (`MAX_QUEUED_OUTPUT`) is detached and told `pty-lagged`; the
  tab re-attaches and redraws from the scrollback instead of the Mac buffering without bound.
- The driving computer only draws xterm.js; the CPU work stays on the Mac.

## Plan

### PR 1: pair with a computer and open a terminal or Claude Code there

- `crates/remote-client` (moved from the mobile app, which then uses it), `computers.rs`, the four
  commands, the `computer-event` / `computer-conn` events.
- Sidebar **Computers**: add (pairing link), list with state, rename, forget; "New terminal…" with the
  folder picker and Shell / Claude Code (the Mac's Claude Code connections).
- `terminal` tab with `computer`, `ptyBackend.ts` (`localPty`, `remotePty`), ordered writes, reconnect and
  re-attach, `pty-lagged`, wrong-machine features off.
- Host: `pty_attach` returns `end`; "device" wording.

Acceptance:
- PC and Mac on one tailnet: pair once (code + Allow on the Mac); the PC lists the Mac as online; the Mac
  lists the PC as a paired device.
- From the PC, a shell in a Mac folder opens in a tab named with the Mac's name; `pwd`, `uname`, `ls` show
  the Mac; resizing the tab rewraps `htop`; pasting 5,000 lines arrives in order.
- Claude Code opens the same way with a chosen Claude Code connection of the Mac and runs there.
- Pull the network for 30 s: the tab says it lost the connection, then re-attaches without repeated output;
  the program kept running.
- Remove the PC on the Mac: its tabs say so and stop retrying; nothing opens until it pairs again.
- A read-only pairing can't open or type (the UI says why); an SSH-session folder is refused.
- Local terminals behave exactly as before (the local adapter path), image paste is off only in remote tabs.
- `cargo test` for the client crate (pair, call, event, revoke against the host's `TestBackend`), the mobile
  app still builds, and a check of the write queue (order, joining).

### PR 2: the remote's running terminals, attach

- Computers → a computer → "Running terminals" (`agents` → `terminals`), with folder, program and who started
  it; open one in attach mode. Closing it detaches (`pty_detach`, the Mac restores its size).
- Host forwards `pty-resize` to attached clients; the tab follows.
- Path badge (direct / relay, RTT) on remote tabs.

Acceptance:
- A terminal started in the Mac's window shows in the list; attaching shows its screen and live output;
  typing from the PC reaches it; closing the PC's tab leaves it running on the Mac at its own size.
- A terminal the PC opened, after a PC restart, can be found in the list and attached again.
- The badge switches from relay to direct when the path does.

### PR 3: opening a file of the other computer

Status: built.

**What.** Two ways to show a file of the Mac in the PC's DevCat window:

1. **An agent on the Mac calls `devcat_open_file`.** The file opens in the Mac's window as before. The Mac
   also sends it to the computer that drives it, where it opens in a file tab titled
   `report.md · akbars-macbook-pro`. DevCat on the PC doesn't come to the front for it: the user may be
   in a game.
2. **The user clicks a path printed in a remote terminal tab.** The PC fetches the Mac's file and opens it
   in the same kind of tab. Before PR 3 this was off, because the tab looked for the path on the PC.

**Why.** The user drives the Mac from the PC and does not sit at the Mac. An agent on the Mac that "opens"
a report shows it on a screen nobody looks at. A path in the output of a remote tab is a path on the Mac,
so a local lookup opens the wrong file or nothing.

**Which computer gets it.** The Mac sends the file to one client only: a computer (platform `windows`,
`macos` or `linux`, never a phone or a browser) that made a call in the last hour, the one with the most
recent call (`server::Client::last_call`, `remote::driving_computer`). Calls are typing, resizing and
opening terminals, so this is the computer the user uses now. Pings do not count. A computer that is only
connected (the PC's DevCat connects to its computers at start) gets nothing. If no computer qualifies,
the tool works as before.

**Also, not instead.** The Mac's own window opens the file too, as before. The Mac can't tell where the
user sits: the user may be at the Mac while the PC still has a tab open. A tab on the Mac costs nothing.
When the Mac has no window (`devcat serve`, or the window is closed), the file goes to the driving computer
only, and the tool succeeds if one qualifies.

**What the agent is told.** One line, with no file content, as before: `Opened <path> in DevCat, and sent it
to <name>, the computer the user drives this one from: it opens there as a read-only copy.` If the file
can't go there (a private folder, over the size limit), the line says so with the reason. The agent can't
know if the PC opened it: the Mac sends an event and doesn't wait.

**How the PC gets the bytes.** No new command on the Mac. The PC reads the file with the dispatcher's
`fs_download` (1 MB pieces), which a read-only device may already use. The PC's Rust code does the fetch,
not the window: the window asks with the Tauri command `computers_open_file(id, path)`, and an agent's file
arrives as the event `open-file` ({ path, name, size }), which the Mac sends to that one client only (it is
not in `BROADCAST_EVENTS`). The PC writes the copy to `<data>/computers/files/<hash of computer and
path>/<name>` (a new file, then a rename), so a second open of one file replaces the copy and keeps one
tab. Each file's copy has a part file of its own while it downloads, so two fetches of one file don't mix. The
folder is `<data>/computers/files/<hash of computer>/<hash of path>/`. Copies older than a day are deleted at
the next fetch and when DevCat starts, the oldest go first when all copies together pass 1 GB, and "Forget"
on a computer deletes its copies. The copy is marked as from the internet (`Zone.Identifier` on Windows,
`com.apple.quarantine` on macOS), and the tab has no "Copy file" or "Open with default app" for it. It has a "Download" button instead (also on the no-preview card): it saves the copy, which is already on the PC, to a path the user picks in a Save dialog (`fs_save_copy`). The default name is the copy's name. The tab shows the Mac's path and the
computer's name, opens read-only (a banner says that edits are not saved to the Mac), and Refresh fetches
the file again. Saving back to the Mac is out of scope.

**Security.**

- `computers::CALLS` does not change: `fs_download` stays out of it. The window can't read files of the
  Mac through `computers_call`.
- `computers_open_file` reads a file of the Mac only if the Mac announced that path to this PC with
  `open-file`, or the pairing is **Full**. A Full pairing can already run any program there
  (`pty_open`), so a click adds no reach. On a **Read-only** pairing, a click on a path in the output is
  refused with a message, and only the files an agent sent can open (and refresh).
- The Mac checks every read again: `fs_download` refuses private folders (`remote::paths::check`: `.ssh`,
  `.aws`, DevCat's data and the rest). The Mac also checks the file before it sends `open-file`: a regular
  file, not in a private folder, 50 MB at most (`REMOTE_OPEN_MAX`). The PC refuses a file over 50 MB from
  the first piece, and stops if more bytes arrive than that.
- The PC accepts `open-file` from a paired computer only (the client only connects to those), at most 10
  in a minute from one computer. More are dropped, so an agent in a loop can't fill the window with tabs.
- The copy is in DevCat's data folder, which the PC's own phones can't read (`paths::check` on the PC).
  The file name comes from the Mac: the PC keeps only the last part of it and drops control characters, invisible
  Unicode format characters (such as U+202E), and names Windows keeps for devices (`COM¹`, `CONIN$`), so
  the copy can't land outside its folder or show a false name.
- The copy opens like a local file in the file tab, with the same viewers. The tab's folder (`root`) is the
  copy's own folder: an `.html` copy shows in the sandboxed preview frame (`HtmlPreview`). Scripts stay off for a
  copy, whatever the global Scripts switch says, and the switch is hidden in a copy's tab. Its relative assets
  come only from that folder (`fs_html_assets` stays inside `root`), so the page can't pull other files of the
  PC into the frame. A relative link in the page opens nothing (it would be a path of the PC); `https:` links
  open in the browser.

**Two-machine test.** Pair the PC with the Mac (Full). In a Mac terminal tab on the PC, run `ls -l
README.md`, and click `README.md`: a tab `README.md · <Mac>` opens read-only. Ask Claude Code on the Mac
to open a PDF with `devcat_open_file`: it opens on the PC and the Mac, and the tool names the PC. Set the
pairing to Read-only on the Mac: a click is refused, an agent's file still opens. Open `~/.ssh/id_ed25519`
from the agent: the Mac's window opens it, and the line says that it wasn't sent.

### PR 3: notifications on the driving computer

**What.** When an agent on the Mac finishes or needs the user, the PC shows a notification of its OS (a
Windows toast), titled `akbars-macbook-pro · dev-cat: finished`, with the Mac's text ("The agent finished
after 3m 12s.", or what Claude asks). On Windows, a click brings DevCat to the front and shows that terminal:
the open tab, else a new tab attached to it (`pty_attach`).

**Why.** The user plays a game on the PC while agents work on the Mac, and wants to know when work is done
without looking at DevCat.

**How.**

- **No new host code for the note itself.** The Mac already decides what to notify (`notify::on_change`:
  "finished" after `minSeconds`, "needs you", the Mac's settings) and sends `agent-notify` to every
  connected device (`BROADCAST_EVENTS`), the PC included. The PC ignored it until now. Now
  `computers::on_note` shows it (`notify::desktop`).
- **"Only when away" on the Mac** (`notify::audience`): the Mac's DevCat window can be the active app with
  nobody in front of it. While a computer drives the Mac (`remote::driving_computer`: it typed there in the
  last hour: `pty_write`, `pty_open` or `pty_resize`, not `fs_download` or a tab's automatic `pty_attach`),
  and the Mac's window is the active app, the Mac sends the note to the computers only. Phones, channels
  (Slack, Discord, webhooks) and linked chats get nothing then.
- **The PC's own settings apply** (DevCat → Mobile → Notifications on the PC): "finished" off or "needs you"
  off drops those notes; "only when away" drops a note while a DevCat window of the PC is the active app (the
  user sees the tab). A full-screen game is another app, so the note shows. "Send a test" on the Mac shows on
  the PC whatever the settings, as on a phone.
- **Once per note.** Each note carries the Mac's `boot` and `seq`; the PC shows a (computer, boot, seq) once.
  The PC is a device of the Mac, not a phone of it, so a note to the PC's own phones never comes back here.
- **Windows**: `tauri-winrt-notification` (a toast with a click handler, under the installed app's id; a build
  run from `target\` uses PowerShell's id, as `tauri-plugin-notification` does). **macOS and Linux**:
  `notify-rust`; a click does what the OS does, DevCat doesn't hear of it. Not `tauri-plugin-notification`:
  its page script goes into every webview, the review's too (AGENTS.md, "Page review"). A click on a toast in
  the Windows notification center after DevCat restarted only starts DevCat.
- **Focus Assist.** Windows turns on "Do not disturb" by itself while a game runs full screen (Settings →
  System → Notifications → "Turn on do not disturb automatically" → "When playing a game"). Then the toast
  goes to the notification center without a banner or sound. DevCat doesn't change this: it is the user's OS
  setting. To see DevCat's notes during a game, add DevCat under "Set priority notifications" → Apps, or turn
  that rule off.

**Agents that aren't Claude Code tabs.**

- **Claude Code started by hand in a DevCat shell.** DevCat gives Claude Code its hooks with `--settings` only
  when DevCat starts it. A shell tab now also gets `DEVCAT_HOOK_URL` (its terminal's address on the hook
  listener; local shells on macOS and Linux). Claude Code typed by hand there reports only if the user's own
  settings (`~/.claude/settings.json`) have DevCat's hook. DevCat doesn't write it there by itself: it would
  change every Claude Code run on that computer, and Claude Code's settings are the user's. The user adds this
  once (the same command DevCat uses, so Claude Code runs it once where both have it; outside DevCat the
  address is empty and the hook does nothing):

  ```json
  {
    "hooks": {
      "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "curl -s -m 3 -X POST -H 'content-type: application/json' --data-binary @- \"$DEVCAT_HOOK_URL\" >/dev/null 2>&1 || true", "timeout": 5 }] }],
      "Stop": [{ "hooks": [{ "type": "command", "command": "curl -s -m 3 -X POST -H 'content-type: application/json' --data-binary @- \"$DEVCAT_HOOK_URL\" >/dev/null 2>&1 || true", "timeout": 5 }] }],
      "Notification": [{ "matcher": "", "hooks": [{ "type": "command", "command": "curl -s -m 3 -X POST -H 'content-type: application/json' --data-binary @- \"$DEVCAT_HOOK_URL\" >/dev/null 2>&1 || true", "timeout": 5 }] }],
      "PostToolUse": [{ "matcher": "", "hooks": [{ "type": "command", "command": "curl -s -m 3 -X POST -H 'content-type: application/json' --data-binary @- \"$DEVCAT_HOOK_URL\" >/dev/null 2>&1 || true", "timeout": 5 }] }]
    }
  }
  ```

  If a hook still comes twice (a changed command), one "finished" and one "needs you" go out
  (`hooks::apply` ignores a second `Stop` after a finished turn and the same question twice).
- **Inside tmux.** A tmux server keeps the environment it started with, so `claude` in a tmux pane doesn't
  get the address of the DevCat tab that shows tmux. Add `set -ga update-environment DEVCAT_HOOK_URL` to
  `~/.tmux.conf`: tmux then copies the address of the terminal that attaches into new windows and panes.
  Panes that were open before keep the old address (start `claude` there again). The note then belongs to the
  DevCat tab that attached tmux, and a click opens that tab. If that tab was closed, the click says the
  terminal ended.
- **Other coding agents** (Codex, Gemini, Antigravity, Cursor, opencode and the others in
  `notify::AGENT_CLIS`) have no hooks. When such a program ends by itself in a DevCat terminal (not when the
  user closes the tab), the Mac sends "app: codex ended" ("finished" settings, `minSeconds`).

**Security.** No new call on the Mac. The note text is what the Mac already sends to phones (a title and up to
1,000 characters). The PC shows at most 200 + 500 characters, and a click only opens a terminal tab of that
computer through the existing calls (`agents`, `pty_attach`). `DEVCAT_HOOK_URL` in a shell holds a token of that
terminal only (an HMAC of its pty id under the app's secret; 127.0.0.1 only). A program in that shell can send
fake hook calls for its own terminal, which change only that agent's status and notes. It can't do it for
another terminal. The PC drops more than 20 notes a minute from one computer.

**Two-machine test.** Pair the PC (Full). Start a game or another full-screen app on the PC. In a remote
Claude Code tab, give a task that takes over 30 s: a toast "<Mac> · <folder>: finished" shows (or waits in
the notification center under Do not disturb). Click it: DevCat shows the tab. Close that tab, click the next
toast: a new tab attaches to the terminal. Turn "finished" off on the PC: no toast. Run `claude` by hand in a
Mac shell tab after adding the hook: the toast shows too. Run `codex` for over 30 s and exit it: "codex ended".

## Possible later work (out of scope)

Remote files as tabs (the dispatcher's `fs_*`), DevCat Agent and Claude Code chat views of a remote
(`agent_*`, `claude_*`, the phone's chat), a remote sessions sidebar, reopening remote tabs after a
restart.

## Open questions

1. Closing a remote tab the PC opened: stop the program on the Mac (as a local tab does) or leave it running
   to attach later? **Decided:** it stops it, with "Detach" in the tab menu to leave it running.
2. Should the Mac open a background tab for each terminal the PC starts (today's behaviour for phones), or
   not for computers? **Decided:** yes, as for phones (#268).

## Appendix: issue drafts (not filed)

### Remote computers: pair with another computer's DevCat and open a terminal there as a tab

**What**

Run terminals and Claude Code on another of my computers (PC ↔ Mac, same tailnet or through the relay)
while this one only drives them. DevCat Mobile already does this for phones (pairing, `pty_*` calls,
`pty-output` events); the desktop has no client for it. Design: `docs/remote-computers.md`.

**Expected**

- Sidebar → Computers → "Add a computer": paste the pairing link from the other computer, which asks
  "Allow …?" (Full / Read-only) as for a phone.
- Computers lists each paired computer with online / connecting / offline; rename, forget.
- "New terminal…" on a computer: pick a folder there and Shell or Claude Code (that computer's Claude Code
  connections); a normal terminal tab opens, named with the computer, running there.
- Keys, paste, resize and output live; writes arrive in order.
- Connection lost: the tab says so, retries, re-attaches without repeated output; the program keeps running.
- Removed on the other computer: tabs say so and stop retrying.
- Image / file paste and opening printed paths are off in remote tabs.

**Notes**

- Move `mobile/src-tauri/src/client.rs` (+ `Machine` from `store.rs`) into `crates/remote-client`; desktop
  `src-tauri/src/computers.rs` with its own key in `<data>/computers/`; commands `computers_list`,
  `computers_pair`, `computers_forget`, `computers_call` (own allowlist: `pty_*`, `agents`, `home_dir`,
  `list_projects`, `claude_projects`, `fs_list`, `ai_providers_list`); events `computer-event` /
  `computer-conn` (never re-emitted as `pty-output`).
- `src/features/terminal/ptyBackend.ts`: TerminalPane talks to `localPty` or `remotePty(computer)`; the
  `terminal` tab spec gets `computer`. Reuses TerminalPane's attach mode (#268).
- Host: dispatcher `pty_attach` also returns `end`; "This device" wording.
- SSH folders: refused by the host as for phones. Phone / browser: unchanged (they use the moved crate).
  Agent tools: none. Security: a paired desktop is a full-access phone; nothing in AGENTS.md's desktop-only
  list is opened up.

### Remote computers: list another computer's running terminals and attach to one

**What**

After PR 1 the PC can open terminals on the Mac, but not show ones already running there (started in the
Mac's window, by a phone, or by this PC before a restart). Design: `docs/remote-computers.md`.

**Expected**

- Computers → a computer → "Running terminals": folder, program, who started it.
- Clicking one opens a tab in attach mode: its screen so far, then live output; typing works with Full access.
- Closing that tab detaches; the program keeps running and gets its own size back on the Mac.
- The tab follows size changes made on the Mac.
- Remote tabs show the connection path (direct / relay) and round-trip time.

**Notes**

- `agents` → `terminals` (`claude::pty::list`), `pty_attach` / `pty_detach`, `dispatch::restore_size`.
- Host: forward `pty-resize` to clients attached to that pty (`server.rs` `Client::event`).
- Badge from `ConnPath` in the client crate's state.
- Depends on PR 1. No change for SSH folders, the phone or agent tools.
