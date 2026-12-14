# Remote computers: a terminal on another computer, as a desktop tab (design)

Status: PR 1 built (pair, open a terminal or Claude Code there, reconnect, revoke); PR 2 built (running-terminals list, attach UI, resize-follow, path badge), together with any coding agent (every terminal AI connection of the computer, not only Claude Code). Scope: a **remote terminal mirror** only, in two PRs.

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

**Open a terminal there.** Computers → the Mac → "New terminal…" asks for a folder (the Mac's DevCat
projects and recent Claude Code folders first, then browse; the path is the Mac's) and what to run:
a shell, or a coding agent: any of the Mac's AI connections that run in a terminal (Claude Code, Antigravity,
Codex, Gemini, Cursor, opencode, a custom one…; not the built-in DevCat Agent, which has no CLI). A terminal tab opens in the focused
pane, titled `zsh · akbars-macbook-pro`, with a computer badge. Keys, paste, resize and output work as in a
local tab; the program runs on the Mac. The Mac's window shows it too, as a background tab (what #268 does
for a phone's terminal).

**Attach to a running one (PR 2).** Computers → the Mac → "Running terminals" lists the Mac's terminals
(its own tabs, phones', this PC's). Clicking one opens it in a tab in attach mode: the screen so far, then
live output. Closing that tab only stops showing it.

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

**Notifications.** Not in this scope: the Mac's own notifications go where they go today.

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
  `claude_projects`, `fs_list` (folder picker, folders only in the UI), `ai_providers_list`, and for file paste
  `paste_dir`, `fs_upload`, `fs_upload_cancel`. A bug or a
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
- **Still off in a remote tab**, because they'd act on the wrong computer: opening a path printed in the
  output (`fsStamp`) and SSH-session features. Text paste and OSC 52 copy stay: the clipboard *should* be this
  computer's.

### Changes on the Mac (host) side

Small and additive:

- `pty_attach` in the dispatcher also returns `end` (the desktop command does; the phone ignores it), so a
  re-attach doesn't repeat output.
- PR 2: forward `pty-resize` to clients attached to that pty, so an attached tab follows the owner's size.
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
- **Secrets don't cross** beyond what the user prints in the terminal, as on a phone. The Mac's activity log
  records `pty_open` / `pty_close` with the PC's name (keystrokes aren't logged, `NOT_AUDITED`).
- **On the Mac**, "Stay awake while phones are paired" (DevCat → Mobile) keeps it reachable; that's the
  user's choice, worth a hint in the pairing dialog.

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

## Possible later work (out of scope)

Remote files as tabs (the dispatcher's `fs_*`), DevCat Agent and Claude Code chat views of a remote
(`agent_*`, `claude_*`, the phone's chat), a remote sessions sidebar, the Mac's notifications on the PC,
reopening remote tabs after a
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
