# Changelog

What changed in each DevCat release. The release notes on GitHub and the "new version" dialog in
the app show the section of that version.

When a pull request changes something users notice, add a line under **Unreleased**. At release
time, rename **Unreleased** to the version (`## 0.8.2 - 2026-10-23`) and start a new empty
**Unreleased** above it, in a pull request from a branch named `release/v0.8.2` (with the version
bumped in `package.json`, `src-tauri/tauri.conf.json` and `mobile/src-tauri/tauri.conf.json`).
Merging it tags `v0.8.2` and publishes the release (`.github/workflows/release.yml`). A version without a section gets the list of merged pull requests instead.
Plain Markdown only: the app's dialog doesn't render HTML tags.

## Unreleased

## 0.48.0 - 2027-01-03

- **Bots stay quiet when nothing happened.** No message and no notification that only says there is nothing new, neither from a plan
  nor from another bot. What you ask yourself is still answered.
- **The Bots page on the phone is in order:** what needs your review first, then the topics with the running ones on top, then each
  bot. Topics that go on are never folded away.
- **Needs review** is a tab of its own in each bot's chat and each topic, with everything that still waits for you. A tap on
  something under Needs review, on a notification or on the Telegram button opens it right there, and **Next** takes you to the next one.
- **Cancel** on every question and approval, on the phone and the computer: for what isn't needed any more. Nothing is done, and the
  bot doesn't start work because of it.
- **Asked once.** What a bot already asked you in a topic isn't asked again by the others or in their own chats; they all hear your answer.
- **Reminders on Telegram:** a bot that is linked with Telegram reminds you of what still waits for your answer, every 5 minutes
  between 08:00 and 22:00, with a button that opens it on your phone. Turn it off or change the minutes, hours and days under the bell
  on the phone's Bots page, or in the bot's Telegram settings on the computer.
- **Name bots with `@` in a topic**, on the phone and the computer: type `@` and choose. A message goes to every bot it names, one
  or several, and `@all` is all of them. Without an `@` it goes to the one that is picked, as before.
- **The phone shows every bot of a topic.** Those that run on another computer were left out. Now you can write to them too: the
  computer the phone is connected to passes the message on, and the answer comes back into the topic.
- **Stop really stops a bot.** It went on with the next thing that waited, which looked like a restart. Now Stop also drops what waits
  for it, and the bots that gave it the work don't give it again by themselves. Switching a bot off ends what it does at once, too.
- **Changed rules count at once.** A bot with Claude Code kept to the old ones until its conversation was compacted. Now the next message
  already goes by the new ones, and a bot that is working starts its task again with them.
- **Claude Code's commands work in a bot's chat** (`/compact`, `/context`, your own), from the phone, Telegram, a topic and another computer
  too. Your messages go to the bot as you wrote them, without "[The user, on the phone]" in front, and the chat shows that it compacts
  and what came out.
- **Deleted topics stay deleted.** A topic that is on two computers was deleted on one only, and came back with the next message.
- Notifications and Telegram messages of bots no longer show Markdown signs like `**`.
- These need the new DevCat on the computer where the bots run as well as on the phone.

## 0.47.0 - 2027-01-02

- **Bots: topics are yours to set up.** A topic is a group chat about one subject with the bots you choose, also ones on your
  other computers: make one with the **+** next to Topics, or ask the Admin for it. The bots write to each other there, and you
  write to one of them or to all. DevCat no longer makes topics by itself; the ones it made are folded away, to keep or delete.
- **Delete a bot or a topic** from the list with a right-click, and on the phone.
- **Notifications** say what it is first ("Approval · Mira in Checkout"), then only the message. The computer's name is gone.
- **A tap on a notification opens its place** in DevCat Mobile: that message, chat or terminal. It didn't open anything on Android
  before.
- Messages of a bot in Telegram have an **Open in DevCat** button that opens that message on your phone. You can turn it off per
  bot. Notification channels (Discord, Slack, webhooks) get the same link.
- Fixed: DevCat Mobile could say "Reconnecting to the computer…" though it was connected, when it was started by a link or a
  notification.
- DevCat Mobile on Android has its own robot sounds: one for what needs you, one for the rest.
- DevCat for Macs with an Intel processor isn't made any more. The last version for them is 0.46.2.

## 0.46.2 - 2027-01-01

- Fixed: after an update, the bots of a Mac could stop answering for hours, and their chats with them: macOS asked on that
  Mac's screen whether DevCat may read its keychain, and the bots waited for the answer. Now only bots that use Telegram
  need the keychain, and nothing else waits for it.
- Bots that hang for another reason start again by themselves.
- The bots of another computer stay on the list when it's off or doesn't answer, also after a restart of DevCat. The list and
  the chat say why they can't be reached, with **Try again**, and what you wrote goes back into the message box.

## 0.46.1 - 2027-01-01

- Fixed: the chat with a bot on another computer, and on the phone, didn't show new messages until it was opened again, so
  it looked as if nothing was sent. It now updates by itself, also when the other computer still has an older DevCat.
- A message you send shows at once, as **Sending…**.
- When a bot stands still until you answer, the chat says so above the message box, with a button that goes to the question.
- A bot asks in plain words what it wants to do and what for. The exact command is one click away.
- Bots no longer ask before they only look at the list of GitHub releases.
- Fixed: a script from the internet run as `(curl …) | sh`, in parentheses, didn't count as a dangerous command, so it wasn't
  always asked about. Now it is.
- **DevCat Mobile**: tap a bot of another computer to switch to that computer and open its chat.

## 0.46.0 - 2027-01-01

- **Bots: topics.** What bots do together gets a topic, like "Checkout", that stays in the list. Click it for the group
  chat: who gave whom work, what came back, and what needs your answer. Work a bot does alone stays in its own chat.
- **Hand over to a bot** on any chat, in DevCat and on the phone: a bot goes on from where a chat with Claude Code, Codex, the
  DevCat Agent or another agent stops.
- **Details** shows the agents a bot's agent starts, each with its own steps.
- **DevCat Mobile** has a **Bots** tab, with the topics' group chats. When the computer is too old for bots, it says so and
  what to do.
- Fixed: the bots of another computer showed only after a restart of DevCat. The list now keeps itself up to date, and has a
  **Refresh** button.
- Fixed: an agent that a bot's Claude Code started in the background couldn't ask for anything once the bot's turn had
  ended, so its work failed.
- Fixed: after an update, DevCat in the background (the one phones talk to) went on with the old version. DevCat now says so,
  with a button that restarts it; from this version on it restarts by itself when nothing runs in it.

## 0.45.0 - 2027-01-01

- **Bots** (new, in the sidebar below AI Workspace): agents that work by themselves in a project, day and night, also while
  DevCat is closed.
  - Every project has an **Admin**: tell it in a chat what you need, and it makes the bots, gives them work and suggests
    changes of their rules. Nothing counts before your yes.
  - Bots run on the agents of your AI connections. A bot has several accounts in order and goes on with the next one when a
    limit is reached. You pick the model, the effort and the hours.
  - The chat is a short summary with screenshots, PDFs and files. **Details** shows every step, and a Claude Code session
    opens in a terminal.
  - **Rules** say what a bot does by itself, asks you before, or never does, with history and undo. **Map** and **Today** show
    how the bots work together and when.
  - **Telegram** per bot, off until you turn it on: what it sends, what you may do there, quiet hours.
  - Bots that already run on the computer can be connected and moved to DevCat in steps.
  - With Sync MCP on, Claude Code and other agents hand work over: "give this to Mira".
- **DevCat Mobile**: **Your bots** in Chats, with their chats, pictures, details and approvals. Notifications for every
  message of a bot, only when it needs you, or off.
- **Computers**: DevCat finds your own computers through Tailscale. Pair without a code: both screens show the same six
  digits. A phone with full access may allow it too. Update DevCat on both computers first.
- Settings → **Agent bots** is now **Chat apps (Telegram, Discord)**.

## 0.44.0 - 2026-12-27

- **DevCat Mobile and other coding agents**:
  - The phone's **Chats** tab lists every agent's terminal (Antigravity, Codex, opencode…), not only Claude Code's.
  - **Antigravity**, **Codex** and **opencode** terminals open **as a chat** on the phone, with their menus as buttons and **Screen** beside it.
  - The chat is of an open terminal only. After an undo or a rewind in the agent, it shows what the agent has now.
  - **Stop the answer** and **Add image** work in these terminals too.
  - These terminals show **working**, **done** and **needs you**, and notify you as Claude Code does.
  - DevCat now starts `codex` with `--no-daemon` (macOS and Linux): each terminal runs its own Codex, without the background server that terminals share. A turn then stops when you close its terminal.
  - DevCat now loads a small plugin of its own into the `opencode` terminals it starts, to know which session is on screen. Your opencode settings are not changed.

## 0.43.1 - 2026-12-25

- **AI workspace**:
  - The Sessions list shows the sessions of **the agent you pick** for new chats (#311). **All agents** in the filter shows
    every one again; what you choose there stays until you pick another agent.
  - The folder menu has **Folders with past sessions**, of every agent and whichever you picked (#312). It had Claude Code's
    only.
- **AI workspace, Windows**: the Sessions list shows Antigravity's past sessions of the folder (#319). They were left out
  because Antigravity writes the folder with `/`.

## 0.43.0 - 2026-12-25

- **Backup, export and copy keep long binary values whole**: values over 4 KB (images, files) were cut without a word.
  **Back up again the databases that hold such values**: a backup made with 0.42.0 or older doesn't have them. A JDBC
  connection can't read them whole yet, so there DevCat now stops and names the column.
- A PostgreSQL table without a primary key is backed up, exported and copied with each row once.
- An export of a query with over 1,000,000 rows says so, instead of saving a part of them as if it were all.
- **Security**:
  - The libraries that read ZIP, Excel and Word files, connect over SSH and update DevCat are up to date. They had known
    flaws, some of them critical.
  - An SSH server that shows another type of key than the recorded one is refused, as one with a changed key is. If the
    server's keys really changed, the message has the command that forgets the old one.
  - A paired phone gets no values of Kubernetes Secrets.
  - A setup file from someone else can't write outside its place in `~/.ssh`, or crash DevCat.
- **Fixes**:
  - A long paste into a program that doesn't read its input no longer freezes DevCat.
  - MySQL: a script with letters like é or 日 in some places no longer fails.
  - A sheet that can't be read shows why, instead of looking empty. A link to a device file is no longer read forever.
  - An answer too large for the phone gives an error there, and the connection stays.
- **Faster**: a change to one tab no longer redraws all of them; long agent answers, Kubernetes logs and big Kubernetes
  tables take less work; Git, Docker and RabbitMQ aren't asked again and again while nobody looks.
- **Easier to use**:
  - **Connections**: the form shows what is missing at its field, checks ports, and keeps what you typed when you go
    back to the list of types.
  - Menus work with the keyboard, submenus too, and the list behind stays put.
  - Kubernetes details always fit the window, and **Esc** closes them.
  - The query toolbar wraps in a narrow pane.
  - Light themes have darker red, amber and accent colors, which are easier to read.

## 0.42.0 - 2026-12-24

- **DevCat Mobile**:
  - **Claude Code sessions of the computer's terminals show as a chat**: messages, answers in Markdown, folded steps and
    the files changed. Your messages go to the same session. **Screen** shows the terminal itself.
  - What Claude Code asks shows as large buttons, with the question, what each option means, and checkboxes.
  - Terminals and chats are listed by **what they work on** (the session's title), with the folder under it.
  - **New agent** has a **Permissions** choice, with **Bypass permissions**.
  - **Git** (Tools, the Files tab, or an agent's menu): what changed in a project, each file's diff, commit the files you
    tick, and push the branch. A phone with read-only access can look only. Update DevCat on the computer too.
  - **Files changed** in a chat opens the changes of each file.
  - Messages you typed while Claude Code worked show in its sessions on the phone.
  - A past session opens at its newest messages, formatted, and long ones open fast.
  - Letters no longer run into each other in a wide terminal.
  - A Claude Code session no longer looks stuck during a long step: the step shows **how long it has run**, and under the
    chat you see Claude Code's own status line, and the answer as it writes it. These need the new DevCat Mobile only.
  - Long sessions update in seconds: the computer reads only what's new in the transcript. Update DevCat on the computer.
  - You can **see a Claude Code session's sub-agents**: a row under the chat (for example "3 sub-agents · 1 running") lists
    them, and each one opens as a chat that follows it. A helper that runs in the background no longer looks finished.
    View only. Needs the new DevCat Mobile and the new DevCat on the computer.
- **Images for GitHub: always upload to a private repository**: tick **Always upload to this repository** in the upload
  question, or add the repository in ⚙️ Settings → **GitHub images…**. Later images then go up without a question, so
  nobody looks at them first. DevCat lists each one, with **Remove**. It's off until you turn it on, and an agent can't.
  DevCat still asks for a public or internal repository, for an agent that works in another folder, and when you may
  not be at the computer (a phone, a chat app, a terminal outside DevCat, Codex).

## 0.41.0 - 2026-12-23

- **Computers**: a **Permissions** choice for new chats and resumed sessions on another computer, with **Bypass permissions**.
- **Agents over MCP**:
  - **Pause AI access** is in the ⚙️ Settings menu, and in the **DevCat** menu on macOS. While it's paused, the Settings
    icon has an amber dot.
  - DevCat Mobile can answer **Ask me before an agent changes data**: a phone or browser paired with full access shows
    exactly what would run, with **Run it** and **Don't allow**. A read-only one can't, and changes on an SSH session
    are answered on the computer. It works with `devcat serve` too. Update DevCat Mobile and the computer.
  - An agent hears when its list of connection resources changed.
- **Copy connections between your computers**: Sidebar → Computers, right-click a computer paired with full access →
  **Copy connections from here…**. It lists that computer's connections and projects, with where each one connects and
  what would change here. Only what you tick is imported.
  - Passwords, keys and kubeconfigs are never sent: you enter them here. A connection that would go to another server, or
    with another user, tunnel or TLS setting, loses the password saved here.
  - AI access is off for a new connection, unless you pick the other computer's setting. Update DevCat on both computers.
- **Terminals can survive a crash of DevCat** (#250), off by default: **Settings → Terminals → Keep terminals running if
  DevCat crashes**. New terminals, and the agents in them, then run in a small process of their own. If DevCat crashes or is
  force-quit, they go on for up to 24 hours and come back in tabs, with their output, when you start DevCat again. If you
  quit or update DevCat, or close a tab, they end as before. Not for terminals on an SSH host, or on Windows while DevCat runs as
  administrator.
- **Page review on macOS**:
  - The page no longer covers the Review tab's toolbar.
  - A page that doesn't load (its server is down) no longer quits DevCat when an agent looks at it. **Reload** loads it once
    the server runs.
  - After **Back** from another site, the tab shows the right address, and an agent's next action doesn't wait 10 seconds.
  - **Copy as GitHub image link…** puts the link on the clipboard, also after a slow upload.
- **Page review and agents**:
  - Notes reach Claude Code after you stop its turn or a permission prompt with Esc. Before, they waited for the next turn.
  - A note sent to an agent says the page and its width. `review_list` gives each page's title.
  - The **Connect another session** list no longer opens behind the page, and an ended session's old status goes away.
  - JavaScript an agent runs no longer adds a false "SyntaxError" to the page's console. An agent sees whether a password
    field is filled in, never its value.

## 0.40.0 - 2026-12-23

- **Tabs say when they need you**: an amber **needs you** on an AI workspace, DevCat Agent or terminal tab while the
  agent waits for a permission, an answer or your OK for a plan (terminal agents: Claude Code on macOS and Linux). DevCat
  Agent tabs also show **working** and finished now.
- **Notifications on this computer**: when a window isn't focused, a system notification says which tab needs you or
  finished (only the tab's title). It follows the notification settings, and has its own switch there.
- **Tab shortcuts**: ⌘W (Ctrl+W) closes the tab, asking as the ✕ does; ⇧⌘T reopens the last closed one; ⇧⌘J jumps to
  the next tab that needs you, else one that finished; ⇧⌘] / ⇧⌘[ or Ctrl+Tab and ⌘1–⌘9 switch tabs.
- **macOS: ⌘W no longer closes the window** and ends its terminals. **Close Window** is ⇧⌘W.
- **Closing a window or quitting asks first** while agents work, terminals run or tabs have unsaved edits. Updates and
  their restart don't ask, and neither do the Dock's Quit and logging out on macOS.
- **Without the main window** (it closed, or was replaced after not answering), another window takes over the update
  checks, remote computers' notes and room mentions.
- **DevCat Mobile: Claude Code chats say when they need you**: a chat you started on the phone now shows on the Chats
  tab while it runs, with "needs you" (card, badge and notification) when it asks for a permission. It waits 12 hours
  for your answer, not 10 minutes. Update DevCat on the computer too.
- **DevCat Mobile: easier to use** (the computer can stay as it is, but for the History folders):
  - An empty **Send** in a terminal no longer presses Enter while a menu is on screen, which approved it.
  - An **Allow** or **Deny** that doesn't get through brings its card back with the error.
  - With the keyboard open, the newest text and its buttons stay in view; a terminal's choices fold away while you type.
  - A terminal attaches again after a reconnect, and terminals and chats say when you're offline.
  - **Enter** adds a new line in the Chats tab's box. The folder and agent chips are readable on small phones.
  - The system back button closes an open sheet. What you typed, and the History filters, stay when you go elsewhere.
  - **Session history** also lists the folders of your projects and of other agents (those: full access only).
  - The key row starts with ↑ ↓ ⏎ ^C, in bigger buttons. No more "No agents running" while it loads.
- **Light themes: terminals are readable again**: a terminal no longer draws dark text on a black background.
- **Setup guide**: **Use …** and **Skip this step** stay in the bottom bar on smaller screens, and the step numbers in
  the header match the headings.
- **New query** is now a button: in the Connections sidebar and in a table's toolbar.
- **AI workspace**: the sessions list starts taller and keeps the height you give it. Each session has a **⋯** button
  for its right-click actions, and the search box says what it searches.
- **DevCat Agent**: the model's name is no longer cut short. The cache share and estimated cost are in the context
  meter's tooltip.
- **Welcome**: recent folders, and the connect buttons higher up.
- **Settings** has **AI connections** and **Keyboard shortcuts**.
- **Easier to read and use with the keyboard**: brighter faint and muted text in every theme, Tab stays inside an open
  dialog, the window behind it can't be used, and no orange box around Welcome at startup. The connection filter's
  hint is no longer cut, and Tickets has its own icon.
- **Rooms: Hermes Agent as your room agent** (#217): **Room settings → AI connection** also lists your Hermes Agent
  connections, so a free model can answer in a room. Hermes gets only the room's tools: no shell, files, web, browser,
  memory or skills, and none of your Hermes setup but its login and model. The first answer with a new Hermes version
  takes longer: DevCat first checks that this version keeps to the room's tools, and doesn't use it in rooms if it
  doesn't. macOS and Linux only.
- **Sync MCP: Claude Desktop, GitHub Copilot, Windsurf, Cline and Zed** (#18): Sync MCP can put DevCat's server in
  their configs too, edited in place so comments and your other servers stay. If you already synced, DevCat only offers
  them: tick the ones you want in Sync MCP. **Copy config** gives the entry for any other agent.
- **Sync MCP keeps configs right** (#18): while DevCat (or `devcat serve`) is open, an entry that was removed or changed
  comes back in the agents you ticked. An agent installed later is offered first; after this update, so is one that
  doesn't have DevCat's entry yet. **Sync Claude memory to all agents** writes into the ticked agents only, and before
  your first sync only into Claude Code, Codex, Cursor, Gemini, Command Code and OpenCode. What you added to DevCat's
  entry (environment, timeouts, switched off in OpenCode) stays, and so does a `devcat mcp` server you added under
  another name.
- **Pause AI access** (#18): a switch in Sync MCP, or `devcat mcp off` / `on`. While paused every DevCat tool an agent
  calls is refused.
- **Ask before an agent changes data** (#18): a connection with AI access Full has a new option, **Ask me before an
  agent changes data**. DevCat's window shows the query or action and waits for your yes; with the window closed the
  change is refused.
- **Restart your agents once after this update**: an agent that already runs still uses the old DevCat server, which
  doesn't obey the pause and doesn't ask before a change.
- **Projects: git remotes and allowed agents** (#18): in **Code folders & MCP**, add a git remote so its clones count
  as the project's folder, and limit a project to some agents. DevCat asks you once for each clone, since a folder can
  claim any remote.
- **`devcat mcp sync | status | remove`** (#18): Sync MCP from a terminal, also for a computer with no window.
- **Remote computers: work there as in the AI Workspace**: Sidebar → **Computers** → a computer now shows its folder,
  its AI connections and accounts, **New chat**, **Terminal**, what runs there, and the past sessions of the folder.
  One click resumes a session. If the session already runs there, the click shows that terminal.
- **Remote computers: a closed tab ends its program there**: DevCat asks first if the program works, if someone else
  started it, or if another device shows it: **End on (computer)**, **Keep running** or **Cancel**. **Detach** in the
  tab menu leaves it running. A quit, a closed window, "Move to new window" or a lost connection no longer ends
  anything on the other computer.
- **Sessions of every coding agent, and copy**: the Sessions list in the AI Workspace and in Computers shows Claude
  Code, DevCat Agent, Codex, Antigravity, Gemini, Copilot, opencode, Command Code, Hermes and Aider, with a filter.
  Right-click a session or its tab → **Copy conversation** (Markdown, secrets hidden) or **Copy resume command**.
  Of a history over 50 MB DevCat reads only a part, and says so.
  Cursor has no history that DevCat can read, and Aider can't resume one past chat. DevCat Mobile has the same
  sessions under Session history → **Other agents**. Another computer or a phone needs Full access for this, and the
  other computer needs this version of DevCat.
- **A crashed window page no longer costs your sessions** (#250): when a window's page crashes (macOS and Windows),
  DevCat loads it again and brings its terminals back in tabs, with Claude Code and its sub-agents still running.
  Edits that weren't saved are gone. A window that only stops answering is left alone until you close it.
- **Closing a frozen window no longer has to end your sessions** (#250): if the window doesn't answer, DevCat asks
  first. **Keep running** closes it and brings its terminals, with Claude Code and its sub-agents, back in a new window.
  A window that answers closes as before, and quitting DevCat still ends everything.
- **Terminals that print a lot no longer fill the memory** (#250): at most 2 MB of a terminal's output waits for its
  window; a program that prints faster waits for it. If the window is frozen for 10 seconds the program goes on, and
  the window gets what it missed once it answers again (or says how much is no longer there).
- **A warning when a program in a terminal uses very much memory** (#250): from 8 GB on, and each time it doubles, with
  a button to end that process. Nothing is ended without you.
- **Many open files use less memory** (#250): the 20 file tabs you looked at last stay loaded (5 for HTML pages); older
  ones load again when you go back to them. Tabs with unsaved edits always stay.
- **MCP activity log**: starting a new log file no longer delays an agent's call or drops what another agent logs at
  that moment (#250). `devcat mcp` works on up to 32 calls at a time; 128 more wait their turn
  without holding up anything else, and one beyond that hears that DevCat is busy.
- **Page review: agents can read and use the reviewed page** (#185): with a page open in a Review tab, the DevCat Agent
  and agents over MCP (Claude Code, Codex, …) get `review_list`, `review_read` (your notes and an outline of the page,
  with selectors) and `review_act` (navigate, back, reload, click, type, scroll, highlight, run JavaScript). Actions
  ask first like a command, and the tab's toolbar says what the agent did. Only on the review's own site; passwords and
  tokens are hidden. Not for phones, chat apps, scheduled jobs, ghost chats or ticket runs.
- **Images in GitHub issues and pull requests** (#227): agents put a screenshot (`review_screenshot`) or an image of the
  project where GitHub shows it with `github_attach_image`, which gives them the Markdown line. **Copy as GitHub image
  link…** in the image viewer and in a Review tab's menu does the same for you. DevCat shows you the image, the repository
  and whether it's public, and asks before every upload. The file goes on the repository's `devcat-assets` branch,
  without its metadata.
- **Page review linked to an agent session** (#184): **Review a page** in a Claude Code or DevCat Agent tab opens a
  review linked to that session, and **Connect agent** in a Review tab links one that's open. The session gets each note
  as you add it, and edits and removals too; or turn that off and send them together. For a page that isn't on this
  computer it starts off, since such a page could add notes itself. Notes for Claude Code wait until its turn is over and
  it asks nothing, so they never answer a permission prompt.
- **Page review: console, network and screenshots** (#226): a **Console · Network** drawer under the reviewed page shows
  what it logged and requested (closed by default, with a count of errors since the page loaded). Agents read the same
  with `review_console` and `review_network`, see the page with `review_screenshot` (visible part, one element, or the
  whole page), and wait for it with `review_wait`. Cookies, authorization headers and tokens are hidden, response bodies
  are kept only from the page's own site, and everything is gone when the review closes.
- **Sync MCP: OpenCode, per-agent switches and "Remove from all agents"** (#18): Sync MCP now also sets up OpenCode
  (`~/.config/opencode/opencode.json`; a config with comments is left alone and the dialog says what to add). Untick an
  agent in the dialog to take DevCat's server out of it and keep it out. **Remove from all agents** takes it out
  everywhere and stops the automatic sync. Only DevCat's own entry is touched.
- **Color your chat tabs** (#283): right-click an AI chat tab → **Tab color** to tint it (red to pink, or **No color**).
  The color belongs to the chat's session, so it's there again when you reopen the chat or restart DevCat. After
  `/clear` in the same tab it stays with the tab; a new chat starts plain, and ghost chats' colors aren't saved.
- **Images from MCP tools reach the model** (#225): a screenshot or chart an MCP tool returns now goes to the DevCat
  Agent's model, and shows as a thumbnail under the tool call in the chat (desktop and phone; click for full size).
  `devcat mcp` passes images on to the agent that asked, also through the running app. PNG, JPEG, GIF and WebP, up to
  5 MB and 8 per call; larger ones than 2000 pixels are scaled down. A model that can't see images gets a note
  instead, and the chat says so. If the provider refuses one image, only that image is left out.
- **DevCat Agent connections: max output tokens and thinking off** (#180): AI connections → a DevCat Agent connection
  has **Max output tokens** (empty: 16000, as before) and, for Anthropic-style APIs, **Thinking: Off**. A level picked
  in a chat still applies. Claude 5.5 and later (Haiku apart) can't turn thinking off, so nothing is sent for them.
  Open chats use a change from the next message.
- **No silent loss of work**: tabs with unsaved edits and working agents or terminals ask before they close, a dialog
  you typed in asks before Esc or a click outside closes it, and Revert, switching AI connections and Redis "Discard?"
  now wait for your answer.
- **Safer keys and confirms**: an approval card no longer takes focus while you type, Cmd+S no longer saves hidden
  Redis tabs or inserts rows twice, a SQL comment (nested ones too) no longer skips the production confirm, and a stash action finds its
  stash again before it runs.
- **DevCat Agent chat**: Stop stays beside Send while you type, open todo items stay visible after a turn, and a
  "Latest" button jumps back to the end of the chat.
- **DevCat Agent: a mode change counts at once** (#245): switching the permission mode while the agent works applies
  from its next tool call on, also inside the step it's on, instead of from the next message.
- **DevCat Agent: a plan card in plan mode** (#245): the agent shows its finished plan as a card with **Start (ask
  first)**, **Start (auto-edit)** and **Keep planning**, also on the phone. Starting goes on in the same turn, and a
  comment brings a revised plan. A chat where the model hasn't used the card keeps the "Start with this plan?" bar.
- **DevCat Agent: a mode change answers what waits** (#245): switching from Ask first to Auto-edit lets the edit that
  waits for you through, and switching to Plan refuses it. The composer says when a new model or thinking level counts
  only after the running turn.
- **DevCat Agent: see what it's writing** (#246): while the agent writes a file or a long command, its row shows the
  path as soon as it's known, how much has come and the last lines, instead of an empty "Writing".
- **DevCat Agent: less waiting on tools** (#247): reads and searches also run at the same time when you have
  PostToolUse hooks, and so do web pages and MCP tools that say they only read. Calls that need no approval start right
  away while you're asked about the others.
- **DevCat Agent: web search and a better search in files** (#247): with an Anthropic or OpenAI (Responses) connection
  the agent can search the web through the provider, which bills it. Its `grep` can show the lines around a match, list only
  files or counts, match across lines and take a file type.
- **DevCat Agent: permission rules** (#239): the approval card of a command offers **Always allow `npm test …` in this
  project** instead of all commands. The rule goes in the project's `.claude/settings.local.json` and works in new chats
  too. The agent also follows the allow, ask and deny rules you have for Claude Code, and `/permissions` lists them and
  removes them. Allow rules that come with a project count only after you accept them there. "Always allow" on the
  phone covers the same command, for that chat.
  While a rule keeps files from the agent (`Read(.env)`), its git tool asks before it shows contents that could be
  theirs; a diff, blame, search or file it names by its own path runs as before. A settings
  file with a mistake in it keeps the rules it had, and the chat says what's wrong.
- **DevCat Agent: keyboard** (#240): **Esc** denies the call that waits for your OK, else it stops the agent, and twice with an empty chat box it lists your earlier
  messages to edit or to restore the files from. **Shift+Tab** goes through Plan, Ask first and Auto-edit. **1 to 9**
  answer a question, and 1, 2 and 3 are Allow, Always allow and Deny on an approval card. The **?** in the chat box
  lists them. When a card takes the focus from the empty chat box by itself, the digits that would allow or answer
  stay text for the box (Enter and 3 still work).
- **DevCat Agent: a command that times out keeps its output** (#238): the agent gets what the command printed until
  then, and a command that prints a lot no longer takes all of it in memory (the first and last 1 MB of each stream
  are kept).
- **DevCat Agent: see a command's output while it runs** (#238): the row of a running command shows its last 20 lines
  as they come, also for `git` and for commands on an SSH host, and folds when the command ends. A click folds or opens
  it at any time. What a command printed stays when you stop it, and on macOS a stop no longer misses a process that the
  command starts at that moment. The phone shows the last lines too.
- **DevCat Agent: follow each step without a click** (#241): while the agent works, each step has its own row with a
  short result (lines read, matches, exit code and last line, rows returned), and an edit shows its diff: only the lines
  that change are marked, and a long one opens with **Show more**. A finished turn folds into one line as before, but its
  failed steps stay in view. **Settings → Appearance → DevCat Agent steps** folds the running turn too.
- **DevCat Agent: more slash commands** (#242): **/clear** starts a new chat in the tab, **/resume** goes on with an
  earlier one, **/model** picks the model (`/model opus` switches directly), and **/rewind**, **/context**, **/cost**,
  **/permissions**, **/memory** and **/help** open what they say. None of these is sent to the model. **/init** has the agent write or
  update `AGENTS.md`, and **/review** has it review your uncommitted changes. A command or skill of your own with the same
  name runs instead, also for `/compact`, and the list says so.
- **DevCat Agent: name files with @, run commands with !** (#243): `@` in the chat box lists the files and folders of
  the chat's folder (also on an SSH host), and the agent gets what's in the ones you pick with your message. `!git
  status` runs the command yourself in that folder and shows its output, and the agent sees it with your next
  message. Your permission rules hold for both.
- **DevCat Agent: commands that keep running** (#244): the agent can start a dev server, a watcher or a long build in
  the background, go on working and read its output later, also on an SSH host. A chip above the chat box shows what
  runs, for how long and what it prints, with a Stop button. Stop asks whether the agent's commands stop too, and all
  of them stop when the chat closes or DevCat quits.
- **DevCat Agent: a reply cut off at the output limit says so** (#179): one that was all thinking is told to go on, and
  a turn that is still cut off after three more tries ends with "stopped at the output limit" instead of looking
  answered. `agent_delegate` reports it.
- **Delegating only when asked** (#273): agents connected to DevCat are told to use `agent_delegate` only when the user
  asks, and a delegate that changed no file and gave no answer is reported as a failure.
- **Connections use their tunnel's local port** (#235): a Postgres, MySQL, SQL Server, MongoDB, Redis or RabbitMQ
  connection whose network profile is an SSH tunnel or Kubernetes port-forward with a forward to its host and port
  goes through that forward, also after the tunnel reconnects on another port. The connection test shows it.

## 0.39.0 - 2026-12-21

- **Antigravity: multiple accounts with their own logins and cloning** (#284): an Antigravity (OAuth) AI connection
  can now keep its own login (**Its own login (another Google account)**), running `agy` in an isolated folder with
  file-based token storage (`AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1`) so several Google accounts work side by side with
  separate 5-hour and weekly quotas instead of overwriting the single OS keyring slot. Global rules, skills, plugins,
  MCP config and settings stay shared, each account's email shows in pickers and connection lists, and **AI
  connections** adds a **Clone** button for Claude Code and Antigravity profiles.
- **Page review: highlight the element a note is being written on** (#279): while writing a review note, the target
  element gets a green frame (blue is hover, amber is the note picked in the panel) and the hover frame stays off it.

## 0.38.0 - 2026-12-16

- **Remote computers: one terminal on several screens keeps the right size** (#280): when a terminal of another
  computer shows on this computer and on the phone at the same time, opening it on the phone no longer narrows this
  computer's tab to the phone's layout. The screen you use keeps its size: a click, a key or a pane resize takes it
  back, and when the other screen leaves, the terminal gets back the size of the screen that started it. The phone
  shows a terminal it didn't start at that size (smaller text, or a side scroll) and doesn't resize it. Coming back to
  a terminal redraws it, so no stray characters stay under the prompt. When keys don't reach the other computer, the
  tab says so once. Older phone builds don't follow a size another screen sets: update DevCat Mobile too.
- **Remote computers: download a file of another computer** (#281): a file of another computer that opens here as a
  read-only copy has a **Download** button in its toolbar (and on the "No preview" card). It saves the file where
  you pick.
- **DevCat Mobile: open and save files from a chat** (#281): file paths in an agent's answer and in Read, Write and
  Edit steps are links that open the file. When an agent opens a file with `devcat_open_file`, the phone shows a
  banner with **Open**. On Android, **Open** shows the file (a PDF, for example) in another app, and **Save to this
  phone** saves it where you pick.

## 0.37.0 - 2026-12-15

- **Remote computers: a terminal on another computer, as a tab** (#271): Sidebar → **Computers** → **Add a computer**
  pairs this DevCat with another computer's (DevCat → Mobile → Copy link there; it asks "Allow …?", Full or
  Read-only). **New terminal…** picks a folder on that computer and a Shell or any of its coding agents that run in
  a terminal (Claude Code with one of its accounts, Antigravity, Codex, Gemini, Cursor, opencode, custom…), and
  opens it as a tab that runs there, so this computer stays free. Keys, paste, resize and output work as in a local
  tab; if the connection drops the tab says so, reconnects and shows only what it missed; if the other computer
  removes this one, its tabs say so and stop retrying. Closing the tab (or the window, or quitting DevCat) ends the
  program there; **Detach** in the tab menu leaves it running. Paired computers connect in the background when
  DevCat starts. The other computer shows the terminal as a background tab. DevCat → Mobile lists paired computers
  next to phones ("Paired devices"). Design: `docs/remote-computers.md`.
- **Remote computers: running terminals, file paste, a status badge** (#275): **Running terminals** on a computer
  lists what runs there (folder, program, who started it); a click attaches it in a tab with the screen so far, and
  closing that tab leaves the program running. Pasting or dropping images and files in a remote tab (Ctrl+V, Alt+V,
  the menu, or a drag from the Files tree) copies them to the other computer and types their path there, so Claude
  Code shows `[Image #1]`. Remote tabs show the computer's name, the connection (direct or relay) and the round trip.
- **Remote computers: open the other computer's files and see its notifications** (#276): a path printed in a remote
  terminal opens as a read-only copy in a file tab, and a file an agent there opens with `devcat_open_file` opens on
  the computer you drive it from. When an agent there finishes or needs you, this computer shows a notification
  (a click on Windows opens that terminal). Copies are kept under the app's data folder for a day, 1 GB at most.
- **DevCat Mobile: Claude Code as a chat** (#269): the phone starts or resumes a Claude Code session as a chat
  (messages, tool steps, permission questions as buttons, plan and bypass modes, images) with the account you pick,
  instead of a terminal. The terminal is still there: Terminal tab, "Open as terminal" on Resume, or the checkbox in
  the agent list.
- **DevCat Mobile: pick the account and the agent** (#267): Resume on a past session asks which Claude Code
  connection (account) resumes it, and the Terminal tab's **New agent** starts any agent connection (Antigravity,
  Command Code, Codex, a Claude Code account…) in a terminal, not only the default Claude Code.
- **DevCat Mobile: what the phone starts shows on the computer too** (#268): a terminal or DevCat Agent chat started
  from the phone opens as a background tab in the DevCat window, on the same live session, at the phone's size.
  Closing that tab only stops showing it; the phone's session keeps going.
- **Command Code as an AI connection** (#265): runs the `commandcode` CLI with your API key, and adds two DevCat
  Agent presets for Command Code's Provider API (Anthropic style and OpenAI style). Sync MCP writes
  `~/.commandcode/mcp.json`, and shared memory can keep its block in `~/.commandcode/AGENTS.md`.
- **Antigravity: choose how it signs in** (#266): each Antigravity connection uses your Google account (OAuth),
  Google Cloud ADC (an Enterprise or separate account, with credentials file, quota project and location), or a
  Gemini API key.
- **AI connections on SSH hosts** (#272): opening Antigravity, Codex, Gemini, Cursor or another non-Claude agent in
  an SSH session's folder failed with `exited with code 127`, because DevCat sent the path of the CLI on this
  computer. It now runs the CLI from the host's own PATH, and no longer needs it installed here.
- **Agents can fix a connection instead of adding another** (#263): new tool `devcat_connection_edit` (DevCat Agent
  and `devcat mcp`) changes an existing connection's login, database, host, options or name. It never raises access,
  and pointing a connection at another server needs the password again, so a saved one never goes to a server the
  agent picked.
- **DevCat Agent: a resumed chat keeps its model** (#274): a model picked in a chat stays when the chat is continued
  later (after a restart, or from the Sessions list) instead of going back to the connection's model.
- **UTF-16 text files** (#277): they opened as "Binary / No preview available"; they now open as text and save back
  in the same encoding (shown as "UTF-16" in the editor toolbar), on this computer and on SSH hosts.
- **Page review on Linux** (#264): the reviewed page now shows in the Review tab, next to the notes, instead of
  below the DevCat window.

## 0.36.0 - 2026-11-30

- **Move your setup to another computer** (#261): **Settings → Export setup…** writes your connections (with
  projects, bookmarks and saved queries), VPNs and tunnels, notes and quick commands into one file protected by a
  passphrase, with their passwords and copies of the files they use (SSH keys, `~/.ssh/config`, kubeconfigs and
  their certificates, JDBC driver jars; SQLite databases if you tick them). **Import setup…** on the other computer
  shows what's in it, then **Merge** (keep what's there) or **Replace** (match the file). It works between Windows,
  macOS and Linux: paths are rewritten, keys get the right permissions and line ends, and what only worked on the
  other system (a Java path, a Docker pipe, Windows-only VPN options) is listed. VPN auto-connect is off after an
  import. Also in the Connections tab's right-click menu.
- **To do list: off until you turn it on** (#254): agents keep To do lists only when you turn that on. After this
  update it is off, also where your agents were keeping a list: turn it on again in the To do panel (**Agents keep
  To do lists**, or **Turn on** in the empty panel; one switch for every project). The lists already written stay. Keeping the list costs your agents
  tokens, so while it is off they get no To do tools and DevCat tells them nothing about it; they get the tools from
  their next session after you turn it on. `todo_write` now answers with what changed instead of the whole list.
- **Claude tab: how large the session's context is** (#259): next to the session id, the tab shows how many tokens
  the conversation holds (`312K context`), in the warning color from 200K. Claude reads all of it again with every
  step, so a long session costs more per step than a new one; **New session** starts small again. The Sessions list
  shows it for sessions of 100K and more, so you see what resuming one costs.
- **Shorter answers from DevCat's tools, so agents spend fewer tokens** (#259): a long `db_query` answer stops at a
  row and says how many rows it showed; `db_schema` of a large database lists the tables' names and asks for one
  table; `k8s_logs` and `docker_logs` keep the newest lines of a long log, and take `contains` to return only the
  lines with a text and `skip` to read further back; `k8s_get` leaves out the copy of the last applied manifest; `k8s_overview` shows the 15 newest
  warnings as one line each.
- **Delegating to other models: large jobs only** (#259): with models allowed for `agent_delegate`, agents were told
  to delegate by default, even small work. They are now told to hand over large mechanical code work (a module or
  test suite of more than about 150 lines, the same edit across many files, boilerplate) and do the rest themselves.
- **Claude accounts: CLAUDE.md read once and kept up to date** (#260): a Claude Code account with its own login
  now gets a one-line import of your `~/.claude/CLAUDE.md` instead of a link to it. On Windows without Developer
  Mode the link could quietly go stale (an account kept reading an old CLAUDE.md), and in folders under your home
  Claude Code read the same file twice, paying its tokens twice. An account's `settings.json` / `keybindings.json`
  that fell behind yours is linked again; one with settings of its own is left alone.

## 0.35.0 - 2026-11-28

- **Rename tabs** (#257): double-click a tab, or right-click it → **Rename tab**, to give a chat, terminal or any other tab
  a name of its own. It stays while the tab's own title changes underneath (a terminal program's title, the chat's
  title); empty it, or **Reset tab name**, to go back.
- **To do list that agents keep** (#251, #252): a To do panel in the sidebar shows, per project, what your agents are running,
  what's next, what waits on someone else and what waits on you, with links to PRs, issues and files. Agents keep it
  current with the new `todo_write` and `todo_list` tools (`devcat mcp`; `project_todo_write` and
  `project_todo_list` in the DevCat Agent), so a restarted session or
  another agent picks the list up. Tick an item done or move it from its menu; a dot on the icon means something
  waits on you. A pull request an agent reviewed waits on others until it's merged or closed, instead of being done.
- **Leave a room** (#256): **Leave room** in a room's header, its right-click menu in the sidebar, or Room settings. The
  owner's DevCat takes you off the member list (the others see you go, and nothing new reaches you), then your copy
  is deleted. The owner's DevCat must be open; if it can't be reached, you can delete only your copy instead. The
  owner can remove a room from their DevCat, as before.
- **DevCat Agent: put the files back to before a message** (#237): the agent saves the project's files before it changes
  them (once a turn, and again before a command that deletes or overwrites), in a store of its own that never
  touches the project's `.git`. **Restore files** on one of your messages shows which files would change, then puts
  them back; the files as they were are saved first, so a restore can be undone too, and the agent is told with
  your next message. Not in ghost chats or folders on SSH hosts.
- **Closing a tab ends everything it started** (#255): closing a terminal or Claude Code tab now also ends what its program
  started (MCP servers, a dev server, a build), instead of leaving them running; so does a program exiting by itself,
  and quitting DevCat. Detached programs (ssh's shared connection, tmux) keep running. A DevCat Agent chat's MCP
  servers end with the chat, and when DevCat quits, with whatever they started.
- **DevCat Agent: commands that could wreck the computer always ask** (#237): deleting the disk or a system or home folder,
  writing to a raw disk, piping a download into a shell, `sudo -S`, fork bombs and shutting down ask every time,
  also in auto-edit and Bypass, and "always allow" doesn't carry over to the next one. The approval says why.
- **DevCat Agent: search earlier chats** (#237): the agent can look up the folder's earlier chats (and the part of this
  one a summary replaced) when you refer to earlier work. Secrets are hidden in what it finds. Only in chats with
  DevCat connections, never in ghost chats.
- **DevCat Agent: learn from chats** (#237) (off by default, per connection): every few turns, and after a long one, the
  agent looks back over the chat in the background and saves to memory what's worth keeping; the chat shows what
  it saved. It can also save a procedure as a skill (`.agents/skills`), which asks first and shows the text.
- **DevCat Agent: a fallback connection** (#237): when a connection's provider is down, out of quota or refuses the key,
  another DevCat Agent connection you pick takes the step, and the next message tries the first one again.
- **DevCat Agent: steadier on long work** (#237): a call that keeps returning the same result, or a few calls going round
  in a circle, are stopped with a note instead of spending the turn; a reply stuck repeating itself isn't asked to
  go on. Old long tool output is left out (with where it's saved) before the conversation is summarized. Edits whose
  text differs only in indentation or a level of backslash escaping now go through; `write` won't replace a file
  the agent hasn't read or that changed since. A subfolder's AGENTS.md comes with the agent's first look into it,
  and a helper's answer says how it went and which files it read.
- **SQLite over SSH** (#233): a SQLite connection has an **SSH** tab: type the database file's path on the server.
  When the server has `sqlite3` 3.26 or newer, DevCat runs it there, so browsing, queries, the table designer and
  grid edits happen on the server, which does the locking. Otherwise DevCat opens a read-only copy (checked to be
  whole) and never writes it back. A mistyped path doesn't create an empty database unless you tick **Create the
  file if it doesn't exist**.
- **Move dialogs aside** (#234): drag a dialog (Edit connection and the others) by its title bar to see what's
  behind it. It opens centred again the next time.
- **Page review: images on notes** (#249): paste, drop or pick images on a note; they're kept with the review and
  listed in it by path. **Send to…** in the Finish dialog puts the review into a running agent's prompt, and for an
  agent on an SSH host the images are copied to the server first.
- **Page review: Inspect starts off** (#248): clicks on the page use the page until you turn on **Inspect** (or
  press `I`).

## 0.34.1 - 2026-11-22

- **Claude Code in an SSH folder without Claude Code on the server** (#231): a Claude Code tab in an SSH session's folder
  used to fail with "claude: not found" (exit 127) when the server doesn't have it. Now the Claude Code on this
  computer starts instead and works on the server through DevCat's SSH tools: it reads, searches, runs commands and
  edits files there, and nothing is installed on the server. This needs the session's **AI / MCP access** set to
  Read or Full (Edit connection → Advanced); the tab says so when it's off. A server that has Claude Code runs its
  own, as before.

## 0.34.0 - 2026-11-22

- **DevCat Agent in folders on SSH hosts** (#228): a chat opened in a folder of an SSH session (or any `ssh://` folder) now
  works on that server. Reading, writing, editing, searching, commands and git all run there over the session's own
  login (key, jump host, saved password), with nothing installed on the server. The agent knows the server's OS and
  shell, reads the project's AGENTS.md / CLAUDE.md there, and files you attach are copied to the server for it. The
  chat says which server it works on. Hooks, skills and the sandbox stay off in such a chat: they belong to this
  computer. Linux and macOS servers. Searching is faster where the server has ripgrep.
- **SSH sessions for agents** (#228): an SSH session's **AI / MCP access** (Edit connection → Advanced) lets agents on this
  computer work on that server. With **Read**, they read and search files there. With **Full**, they also run
  commands and change files. This gives the DevCat Agent and Claude Code, Codex, Cursor or Gemini (through Sync MCP)
  the `ssh_read`, `ssh_glob`, `ssh_grep`, `ssh_run`, `ssh_write` and `ssh_edit` tools. It's **Off** until you turn it
  on, since agents log in as you. Agents never get these tools from a phone, a chat app or a ticket run, and files
  that hold secrets (keys, `.env`) aren't read for them.
- **DevCat Agent: a sharper harness** (#229): edits that differ from the file only in trailing spaces or curly quotes and
  dashes now go through (the rest of the file keeps its bytes), and one `edit` can make several changes, all or none.
  A long `read` ends on a whole line and says where to go on. Reads, searches and read-only git calls in one step run
  at the same time. A summary of the conversation keeps the newest steps word for word, lists the files read and
  changed, and the next summary updates it instead of starting again. **Edit** under one of your messages opens a copy
  of the chat from just before it, with the message back in the box (the original chat stays). A **Thinking** picker
  sets how hard the model reasons (adaptive thinking and effort on Claude, `reasoning_effort` on OpenAI); Auto
  sends nothing, as before. Type `/` for your commands from `.claude/commands` and your skills. With very many MCP
  tools, the agent looks up the ones it needs (`tool_search`) instead of sending them all with every request.

## 0.33.2 - 2026-11-20

- **DevCat Agent: long turns hold up** (#223): a helper that reaches its 60 steps now answers with what it found instead
  of failing, so the agent no longer asks the same helper again from the start. A summary of the conversation that
  comes back empty is asked for again, and one that fails no longer ends the turn. A small context window isn't
  summarized after every step anymore, a conversation the provider refuses as too long is summarized and the step
  taken again, and each summary keeps your messages word for word (the one you just sent stays as it is, with its
  images). A connection that drops while the model answers
  is tried again (the chat says so) instead of ending the turn or passing half an answer on, and an answer cut off
  at the output limit goes on where it stopped. Reasoning some providers send twice shows once. After a pause at
  the step limit, "continue" carries on instead of starting over. A command that times out or is stopped takes what
  it started with it (a build, an install), so the next command doesn't wait on its locks. The chat
  points out an MCP server whose tools weigh on every request (hundreds of tools can be half the context window).
- **Terminal: shows through window glass** (#221): with window glass on, terminals were solid black and **Work area
  opacity** didn't change them. They now show the glass like the rest of the work area. Without glass nothing changes.

## 0.33.1 - 2026-11-20

- **Rooms: Claude Code as your room agent reads GitHub** (#219): with Claude Code chosen as the room's agent, it
  now gets the room's GitHub tools (**Room settings → GitHub**, **Read** and **Write**), as the DevCat Agent already
  did. Before, it answered that it had no access to GitHub. A tool that is off says why (no token, or the switch).

## 0.33.0 - 2026-11-20

- **Rooms: Claude Code as your room agent** (#214): **Room settings → AI connection** lists your Claude Code
  connections next to DevCat Agent ones (each Claude account separately). With Claude Code chosen, a mention runs it
  on your Claude plan, with only the room's tools: no shell, files, web, or your own settings, hooks and plugins. It
  shows in the thread as "*your name*'s agent (Claude Code)".
- **Rooms: link a room to your project** (#215): **Room settings → Project folder** links a room to a folder or a
  DevCat project on this computer (only for you, never shared), and your agent there works with that project's
  memory: its list, plus search and read unless you choose the list only. It can't change your memory: it proposes
  entries, and you edit, save or dismiss them from the room header. Whatever it reads can end up in the thread.
- **Terminal: follows the app's background** (#212): terminals show the color and transparency set in **Appearance**
  (theme, window glass, **Work area opacity**) instead of a box of their own, in every place a terminal shows. Colors
  programs set (vim, htop, Claude Code) are unchanged. **Appearance → Terminal → Terminal uses the app background**
  turns it off for a solid terminal.
- **AI connections: Hermes Agent** (#216): add Nous Research's [Hermes Agent](https://hermes-agent.nousresearch.com)
  (`hermes`) as an AI connection and choose its **Provider** and **Model** in the connection: Nous Portal (its free
  plan runs the models ending in `:free`), OpenRouter (its free models are suggested), Anthropic, OpenAI, Gemini,
  DeepSeek, Z.ai, Hugging Face, LM Studio, a local server such as Ollama (**Custom / local**, with its address) or any
  other provider id Hermes knows. Left empty, Hermes uses what you set up with `hermes model`.
- **Rooms: GitHub issues and discussions** (#213): set a room's GitHub repository and a token in **Room settings →
  GitHub**, and your agents there can read its issues and discussions (**Read**) and create issues or answer in
  discussions (**Write**). Every post shows you the exact text first and goes to GitHub only when you confirm it;
  its link goes in the thread. A pinned decision or a task can become an issue from its own button too.
- **Tickets: GitHub boards can take any open issue** (#211): **Take issues labelled** has a new first choice, **Any
  open issue (no label needed)**, for repositories where nobody labels issues. The board then takes every open issue
  without one of its state labels (pull requests left out). The watch takes an issue only if it was opened after the
  board was made by someone who can write to the repository (or is in **Also take issues from**); others are sent to
  the agent by hand. Taking the state label off an issue runs it again. Boards with a trigger label don't change.

## 0.32.0 - 2026-11-19

- **Tickets: Stop stops the agent** (#203): **Stop** on a board's run ends the agent within a few seconds, and the
  run is recorded as stopped, with nothing pushed and the ticket back where it was. Before, the agent worked on to
  the end and its work was pushed. **Stop** and the board's **Time limit** also act while Claude Code sends output
  all the time.
- **Tickets: a worktree for each ticket** (#191): set a board's **Working copy** to **A worktree for each ticket**
  and the agent works in a git worktree in the repository's `.worktrees` folder, made from the latest **Base branch**
  on origin (or from the ticket's own branch when it has one, with any newer commits someone pushed to it on origin;
  when your copy and origin's both have commits the other lacks, the run fails and asks you to bring them
  together). You can keep working in the repository meanwhile, with your own changes and branch. DevCat commits
  there, pushes when the board says so and removes the worktree; the branch stays. Existing boards stay **In
  place**.
- **Tickets: worktree setup** (#192): a board with a worktree for each ticket can copy **Files to copy** (files git
  ignores, such as `.env`) from your repository into each new worktree, and run a **Setup command** (such as
  `pnpm install`) there before the agent starts. The command needs **Let the agent run commands**. If it fails, the
  run fails without the agent, with the command's output in the history and the ticket's comment.
- **Tickets: worktrees after a crash** (#194): when DevCat starts, it removes the worktrees and folders that runs
  left in a worktree board's `.worktrees` folder when DevCat stopped in the middle (a worktree a run kept for you to
  look at stays). A run whose branch is checked out in another worktree fails with a message that names it.
- **Tickets: runs cut short by a crash** (#203): when DevCat quits or crashes during a ticket's run, Claude Code
  stops too (on macOS and Linux) instead of working on unseen. At the next start, DevCat moves the ticket from the
  working column to the board's failed column (`ready-for-human` on GitHub) with a comment that names the branch
  and says how to try again, and adds the run to the history. A ticket someone moved since stays where it is.
- **Tickets: GitHub boards** (#195): connect a GitHub repository (`owner/name`, an API address for GitHub Enterprise
  and a personal access token). Labels are the columns: the agent takes open issues labelled `ready-for-agent` and
  assigned to you (**Assigned to** starts at **Me** on a new GitHub board), labels them `agent-working`, and a fixed issue's branch (`<your login>/<number>-<title>`) is pushed and gets a
  draft pull request that closes the issue, linked in the issue's comment, with the label `agent-review` (a ready
  one, and the comment says so, where the repository has no draft pull requests). When DevCat can't open the pull
  request, the issue gets `ready-for-human` with a comment that says why and names the branch. Saving the board
  checks the token and creates the labels the repository lacks.
- **Tickets: parallel runs** (#193): a board with a worktree for each ticket can work on up to 4 tickets at the same
  time (**Parallel runs** in the board's settings, default 1), each in its own worktree and branch. The **Working**
  panel shows each ticket with its log, and the other tickets wait. Boards that run in place still do one at a time.
- **Tickets: what the agent reads on GitHub** (#197): the agent gets the issue's comments from people with write
  access to the repository (such as an Agent Brief, or answers to its questions), and none from anyone else. The
  images in the issue and in those comments are shown to it, also in a private repository.
- **Tickets: GitHub issues the agent can't finish** (#198): when the agent has questions, its branch is pushed, the
  issue's comment has the questions and the issue gets the label `needs-info` (**When the agent has questions,
  label** in the board's settings). When it fails, its unfinished work is committed, pushed, and the comment has the
  reason and the branch, with the label `ready-for-human`. Neither opens a pull request.
- **Tickets: GitHub issues the agent may take** (#196): a watching GitHub board takes an issue only when the person
  who added its trigger label can write to the repository or is listed in **Also take labels from**, when no open
  issue blocks it (GitHub's issue dependencies or a `Blocked by: #n` line in its body; it starts after its last
  blocker closes), and when the label was added after the board was created. Fix older issues from the list.
- **Tickets: pull request follow-up** (#201): at each check, a watched GitHub board looks at the pull requests DevCat
  opened. When one merges, the issue loses `agent-review` and is closed if it's still open. When one closes without
  a merge, the issue is closed as not planned with the label `wontfix` (**When its pull request closes without a
  merge, label** in the board's settings) and a comment that links the pull request,
  and the branch is deleted on GitHub and in your repository, unless it has newer commits there (or a worktree has
  it checked out). The history shows what became of each pull request.
- **Tickets: pull request base and template** (#200): a GitHub issue's pull request goes into the branch of a
  `Base: <branch>` line in the issue, else in its parent issue, else the board's **Base branch**, else the default
  branch, and its worktree starts from that branch. A pull request into the default branch says `Closes #<number>`,
  into another branch `Part of #<number>`. The agent writes the description in the format of the repository's pull
  request template, and DevCat adds a line that says the DevCat agent opened it. When the description doesn't say how
  the agent checked its work (neither its testing steps nor a **How it was checked** section, at any heading level),
  DevCat adds a **How it was checked** section with the agent's testing steps.
- **Tickets: run a GitHub issue again** (#199): add the trigger label to an issue again (after you answer the
  agent's questions, or to send a `ready-for-human` issue back) and a watched GitHub board runs it again at the next
  check, in a new conversation that reads the new comments, on the issue's branch with the earlier commits. Without
  a new label it doesn't run again. The comment for questions or a failure says how.
- **Tickets: a time limit for each board** (#189): **Time limit** in a board's settings (minutes, default 60) is
  the longest the agent works on one ticket, and a worktree's **Setup command** runs. When it's up, DevCat stops it
  and the run ends with an error that names the limit.
- **Tickets: connecting a GitHub board** (#203): **Let the agent run commands** is now right under **Working copy**,
  above the **Setup command**, and the dialog says before you click **Connect** when a setup command needs it (with
  **Turn it on**). When the token can't see the repository (a private repository answers 404 to such a token), the
  error (on **Connect** and on **Load columns**) says so and how to give the token access. **Create a token** opens GitHub's fine-grained token form with the
  name, owner and permissions filled in; the hint says to choose **Only select repositories** and the repository.
- **`devcat serve` keeps the computer awake, also with the lid closed** (#204): while it runs (in a terminal or as the
  background service), the computer doesn't sleep, also when the screen locks or the lid closes, so phones reach it.
  On macOS that turns system sleep off, which asks for your password once, and back on when it stops. Linux uses a
  systemd inhibitor; on Windows set closing the lid to "Do nothing". Start it with `--no-lid` to let the lid sleep it,
  or `--no-keep-awake` to sleep as usual. The macOS background service also runs at normal priority now.

## 0.31.0 - 2026-11-19

- **Plan usage for Claude Code and Antigravity** (#187): the title bar shows how much of your plan is used (click it
  for every limit and when it resets): Claude Code's 5-hour and weekly limits, for each account, and Antigravity's
  pools. The AI connections list and each connection show it too, and so does the agent picker on your phone.
- **Antigravity in the AI workspace** (#187): add an **Antigravity** AI connection to run Google's terminal agent
  (`agy`), signed in with the Google account agy uses (or a Gemini API key).
- **Tabs on more rows** (#187): in **Appearance → Tabs**, keep one row that scrolls, or let tabs wrap onto new rows
  when the bar is full.
- **Each window picks its own agent** (#187): the agent new chats use is chosen per window, so another window or
  project keeps its own.
- **Terminals match the work area** (#187): terminals and the Claude Code tab use the same background as the rest of
  the work area instead of a darker one (with window glass they stay see-through).
- **DevCat Mobile in light mode** (#187): the app follows your phone's light or dark setting, terminals included;
  choose in **More → Appearance**.
- **Keep awake from the start, and for phones** (#183): keep awake turns on when DevCat starts (turn that off in the
  cup's menu), and while phones are paired the computer stays awake so they can reach it with the screen off.
  On the phone, images can go with a new chat's first message, and terminals have one layout.

## 0.30.0 - 2026-11-19

- **Several Claude Code accounts** (#181): in AI connections, **Add connection → Claude Code (another account)** adds a
  Claude Code connection with a login of its own: start a chat with it and Claude Code asks you to log in. The list
  shows which email each one uses. Chats, settings, `CLAUDE.md`, skills and plugins stay shared, so switching a tab to
  another account goes on with the same chat (handy when one account hits its limit). Folders on SSH hosts use the
  host's own login.
- **Cursor in the AI workspace** (#175): add a **Cursor** AI connection to run Cursor's CLI agent (`cursor-agent`) in a
  workspace tab, like Claude Code: pick its model and mode (Agent, Plan, Ask or Force) in the header, and each tab
  keeps its own Cursor chat, resumed every time the agent restarts (its id shows next to the options). DevCat finds
  the CLI as `cursor-agent` or `agent`; log in with `cursor-agent login` or give the connection an API key
  (`CURSOR_API_KEY`).
- **Ctrl+drag in a terminal no longer leaves boxes over the text** (#174): Ctrl+press, drag and release (say over a
  file link while Claude Code runs) used to leave empty or stale rectangles painted over the terminal until those
  lines redrew.

## 0.29.0 - 2026-11-18

- **Run .sql files in the query editor** (#176): a `.sql` file's tab has a **Query editor** button that opens the script
  (with any unsaved edits) on a connection you pick, either just opened or run right away. Agents can do the same
  with the new `db_open_query` tool: it opens SQL, a `.sql` file or a saved query in a query tab and, when asked, runs
  it there so you see the results in DevCat's grid. A read runs on a read-only session; a script that changes data
  runs only on a connection whose AI access lets agents change data, otherwise the tab opens and you press Run.
- **Hand work to a cheaper or local model** (#177): turn on **Coding agents may hand it work** for a DevCat Agent connection
  (in AI connections), and Claude Code, Codex and other agents connected to DevCat get an `agent_delegate` tool: they
  give that model a focused task in their folder, it reads and edits files there (no commands, web pages or edits
  outside the folder, since nobody is there to approve them), and they get back only a short summary and the list of
  changed files. Only the connections you turn it on for are offered.
  The chat stays in DevCat so you can read what it did. Agents are told about the models you allowed when they
  connect, so they hand work over on their own.
- **Local models report their context window** (#177): DevCat now reads the window llama.cpp-style servers report
  (`meta.n_ctx`), so the DevCat Agent compacts in time on them, and scheduled jobs ask the model's own server before
  guessing.

## 0.28.0 - 2026-11-17

- **DevCat Agent keeps its plan through long work** (#172): when a long chat is summarized to free the context window, the
  agent's checklist now goes into the summary, so it carries on with the same plan instead of forgetting it. The plan
  panel also stays when you say "continue" after the agent paused. And the agent now pauses after 200 steps per
  message instead of 60 (change it with **Steps per turn** in the connection's settings; 0 means no limit).
- **Notifications on the phone without ntfy** (#170): DevCat Mobile now gets the computer's notifications itself (the
  same "Notify me when" rules), and catches up on the ones it missed while offline. On Android, **Stay connected in
  the background** (More → Notifications) keeps the app connected. ntfy is gone from the Notifications tab.
- **A simpler DevCat Mobile** (#170, #171): four tabs (Chats, Terminal, Files, More); Chats puts what needs you on top
  with an "Ask an agent…" box; Terminal opens a plain shell or Claude Code in a folder you pick; tapping a
  notification opens its chat. Terminals scroll by touch and wrap at the phone's width.
- **Ghost chats and project focus on the phone** (#170, #171): start a ghost chat (no project, memory or connections,
  keeps nothing) from the phone, and pick a project to see only its chats, terminals and connections.
- **Android fixes** (#170): DevCat's own launcher icon instead of the placeholder, and scanning the pairing QR code no
  longer crashes release builds.

## 0.27.0 - 2026-11-16

- **JDBC connections** (#164): any database with a JDBC driver (SQLBase, Oracle, Db2, Informix, H2…) as a connection,
  with its tree, table data, grid edits, queries and export, and for agents over MCP like any other database. DevCat
  stays free of Java: its small helper runs on a Java you already have (JAVA_HOME, an installed JDK, the one in
  DBeaver or DataGrip), or, with SSH on, on another computer that has Java and can reach the database. You bring the
  driver's jar. For older databases that don't store Unicode (a Japanese SQLBase in Shift-JIS), set the connection's
  text encoding, such as MS932, and names and values read correctly. For a server whose driver can't list its
  databases (SQLBase), list them on the connection and put `{db}` in the URL: one connection shows them all.
- **New tmux variant** (#167): an SSH session's menu gets **New tmux variant** below **New variant…**. One click
  saves a variant that runs `tmux new -A -s <session>-<n>` on login, with no dialog; rename it with **Edit variant…**.
- **Downloading a file from an SSH host starts right away** (#166): no more long wait before the Replace prompt or the
  progress toast. It logs in once instead of twice, shows *Connecting…* from the click on and then the percentage,
  and a download that fails before any bytes arrive no longer empties a file of the same name already there.
- A query or table filter with an unquoted non-ASCII name (`WHERE 曜日 = '木'`) no longer leaves it running forever.

## 0.26.0 - 2026-11-16

- **Split panes** (#165): put several tabs side by side in one window. Right-click a tab and choose **Split right**
  or **Split down**, or drag a tab onto another pane's edge; a terminal or SFTP tab can also open a second one on the
  same target beside it. `Ctrl+Alt+Shift+\` splits right, `Ctrl+Alt+Shift+-` splits down and `Ctrl+Alt+Shift+Arrow`
  moves between panes (`⌥⇧⌘` on macOS), also from inside a terminal. Moving a tab keeps its shell and unsaved text.
  The layout isn't kept across restarts.

## 0.25.1 - 2026-11-15

- **A new icon** (#162): DevCat's cat now has a `>_` face and a ring of the tools it works with, in the app, the DEV
  build, DevCat Mobile (with a proper home-screen icon on iPhone and Android) and the website.
- **PDFs use far less memory** (#161): pages you scroll past let go of their image and draw again when they come back,
  so a few long PDFs no longer grow DevCat's window to gigabytes.

## 0.25.0 - 2026-11-13

- **Word documents look like Word** (#159): a `.docx` opens as pages laid out the way Word shows them (fonts, headings,
  lists, tables, images, headers and footers) instead of plain text. Zoom with the toolbar or Ctrl+wheel; the text
  button still shows the plain text. Files over 40 MB keep the plain-text view.

## 0.24.2 - 2026-11-12

- **New-tab links in a review open again** (#157): in a reviewed page, a `target="_blank"` link (such as a menu
  item that opens in a new tab) and a Ctrl or Shift click on a link now open a new Review tab. In 0.24.1 they still
  did nothing.

## 0.24.1 - 2026-11-12

- **HTML previews load their own files** (#153): a page's relative stylesheets, images, icons and (with **Run
  scripts** on) scripts now load in the Preview, so pages no longer show unstyled or empty. Only files in the
  page's folder or the project are read, never hidden or secret-looking ones.
- **New-tab links in a review on Windows** (#154): a `target="_blank"` link, a Ctrl or middle click, or
  `window.open()` in a reviewed page now opens a new Review tab on Windows too.

## 0.24.0 - 2026-11-11

- **SSH session variants** (#151): right-click an SSH session and choose **New variant…** to add a child that
  changes only what it sets, such as another address for the same machine (LAN or Tailscale) or another tmux
  session. Anything a variant leaves empty comes from its session. Port forwards are never inherited.
- **Sort SFTP panes** (#149): click Name, Size or Modified to sort a pane, and click again to reverse it. Folders
  stay on top, and each side remembers its choice.
- **Links in HTML previews** (#148): clicking a link to another file opens it in a tab instead of blanking the
  preview, and `http(s)` and `mailto` links open in the browser.
- **New-window links in a review** (#146): a `target="_blank"` link or `window.open()` in a reviewed page opens a
  new Review tab. On Windows it did nothing before.
- **Tabs keep their scroll position** (#145) when you switch away and back, and the tab bar scrolls to show the
  active tab (#147).
- **Terminal after a dropped connection** (#150): when a program like tmux dies without cleaning up, DevCat turns
  off the modes it left on, so the terminal no longer fills with mouse junk and the saved SSH password is typed
  again on reconnect.

## 0.23.0 - 2026-11-09

- **Review tab**: click elements on a page to comment on them, and save the review as a short note to copy to a
  developer or an agent. It works with a dev server, a deployed site, or an `.html` file on this computer or on an
  SSH host, and **Copy review** puts the note on the clipboard.
- **Download button for every file on an SSH host**: a file from an SSH host that DevCat can still preview (an
  HTML or text file too large to edit, an image, a PDF) had no way to download it; the Download button only showed
  for files with no preview. It's now in the file's toolbar too.
- **Pair a phone by typing a code** (#143): on the browser version the computer serves, type the code DevCat shows
  instead of photographing the QR code. A wrong code can't be tested offline, and five wrong tries end the pairing.
- **`devcat serve` in the background** (#143): `devcat service install [serve options]` runs it as a launchd agent
  (macOS) or systemd user unit (Linux) that starts at login and restarts after a crash (also `service uninstall`,
  `start` and `status`). `devcat serve` in a terminal now shows the one already running instead of taking over its
  port, and `detach`, Ctrl+D or Ctrl+C leave it running; `devcat attach` does the same without ever starting one.
  Pairing codes never go to the service's log.
- **Home Screen app on iPhone** (#143): typing the pairing code no longer flickers or hides behind the keyboard, and
  the page no longer sits under the blurred status bar.
- **Links in terminals** (#136): clicking a link printed with an OSC 8 hyperlink opens it in the browser, and
  clicking a path to a file that isn't there says "File not found" instead of opening an empty tab.

## 0.22.0 - 2026-11-05

- **Claude Code sessions on SSH hosts** (#130): the Sessions list of an SSH folder now shows the past Claude Code
  sessions on that host (its own `~/.claude`), and opening one resumes it there in a new Claude tab, so the history
  stays the host's. New Claude chats there get their session id from the start, so restarting one picks it up again.
  Linux and macOS hosts.
- **Git on SSH hosts** (#130): the Git sidebar now lists the repositories in an SSH folder instead of failing with
  "Not a directory", and they open in a full Git tab: history, diffs, blame, staging, commit, branches, tags,
  stash, merge, fetch, pull and push, all run by git on the host (with the host's own credentials for fetch, pull
  and push). Blame and file history also work on files from SSH folders. Linux and macOS hosts.
- **Download files from SSH hosts** (#133): a file on an SSH host that DevCat can't preview (a video, an archive, a file
  too large to show) now has a Download button. Pick a folder on this computer; progress shows in a notification
  you can cancel, and when it's done you can reveal the file.
- **Claude Code sessions list was empty** (#134): a folder whose newest Claude Code session had moved into a
  subfolder early on (`cd backend`) showed "No sessions yet in this folder" although it had many. Its sessions show
  again, and the folder is no longer counted under that subfolder.

## 0.21.0 - 2026-11-03

- **Agents can open files in DevCat** (#131): ask Claude Code, Codex, Cursor, Gemini or the DevCat Agent to "open it in
  DevCat" and the file opens in a DevCat tab, a PDF in the viewer and code in the editor, with the new
  `devcat_open_file` tool. The agent doesn't get the file's content from it. It needs the DevCat app open.

## 0.20.0 - 2026-11-02

- **Security fixes** (#126): a security audit found places where text from outside (a ticket's description, a room
  member, another computer, an agent's answer) could get DevCat to do more than you allowed. Those are closed, and
  the vulnerable dependencies are updated. What you may notice: SSH tunnels for databases and network profiles now
  check the server's host key (from `~/.ssh/known_hosts`, else the first key seen is remembered) and refuse one that
  changed. Images in Markdown that comes from outside (agent answers, files, notes, rooms) no longer load from the
  network by themselves: they show as a button that opens the address. Ticket boards that don't allow commands no
  longer run the repository's commit hooks on the agent's commits, and a ticket's Claude Code gets the same limited
  tools as a ticket's DevCat Agent. Queries that an agent or a read-only phone may run because they only read now go
  through a separate read-only database session, so the database refuses writes too. Chat bots don't send
  `.git-credentials` or similar credential files.
- **SSH terminals on Windows hosts** (#125): a saved SSH session to a Windows computer closed straight away
  (`'exec' is not recognized…`). A plain shell now opens the account's own shell. With a start folder, a startup
  command or an agent terminal (such as `claude`), DevCat runs it as PowerShell, so write a Windows host's startup
  command for PowerShell. The file tree, preview, git and SFTP don't work on Windows hosts yet.
- **DevCat Agent: steps per turn** (#124): the agent no longer stops after a fixed 60 steps ("Paused after many
  steps"). Each DevCat Agent connection has **Steps per turn** (default 60, 0 for no limit), and chats that are
  already open pick up a change.
- **Pasting images into Claude Code over SSH** (#127): a pasted or dropped image now shows as `[Image #1]` instead
  of its path on the host, and a small chip in the terminal's corner shows while it's being copied there.
- **OpenVPN with older servers on Windows and Linux** (#128): a VPN whose server runs OpenVPN older than 2.4.5
  connected but let nothing through, because OpenVPN's Data Channel Offload (DCO) drops that server's packets ("Data
  Channel Offload doesn't support DATA_V1 packets"). DevCat now notices this, turns DCO off for that profile and
  connects again (Windows asks for administrator rights once more). The profile also has a **Turn off Data Channel
  Offload** checkbox.
- **SFTP downloads over an existing copy** (#120): downloading a folder into one that already holds a copy no longer
  stops with "Permission denied" at the first read-only file (git's objects, for example).
- **Rooms** (#121): hovering a message no longer pushes the thread down by a line. **React** now sits in the
  message's hover toolbar, next to **Reply** and **Pin**. The agent and people chips above the message box are
  listed alphabetically.

## 0.19.0 - 2026-11-01

- **Agents can do much more in DevCat** (#122): Claude Code, Codex, Cursor, Gemini CLI (through Sync MCP) and the DevCat
  Agent can now connect your VPNs and tunnels, set up new ones from a `.ovpn` / WireGuard file, add connections (from
  a project's `.env`, say), work with Docker, RabbitMQ and more of Kubernetes (events, metrics, Helm, scale, restart,
  apply), import into and restore databases, read your query history, schedule DevCat Agent jobs and read your ticket
  boards. DevCat holds them to your settings: each connection's **AI / MCP access** as before, and now one for each
  VPN and tunnel too (**Off**, **Read & connect**, **Full**). Connections an agent adds start at read-only access, VPN
  configs from an agent can't run scripts, and secrets stay hidden. What can't be undone (deleting a Kubernetes
  object, a container or image, a queue, a VPN profile, restoring over a database) is for the DevCat Agent only and
  asks you to type its name, like dropping a database. With DevCat open, these calls run in DevCat, so a VPN it
  connects works for the agent, and a new kind of connection brings its tools into the agent's session right away.
  See **What agents can do** and the new **walkthrough** in the docs.
- **Less CPU while agents work or something loads** (#119): the "working" label on AI workspace tabs now pulses
  instead of shimmering, and spinners (loading, refreshing, the ✦ next to "working") turn on the GPU. Both used to
  make the window redraw on every frame for as long as they showed: on a 160 Hz screen, about 18% of a CPU core
  while an agent worked and 10% for a single spinner, now about 3% either way. The SFTP progress bar for a transfer
  of unknown size no longer lays the page out again on every frame either.

## 0.18.0 - 2026-10-30

- **Ask DevCat Agent about a connection:** right-click a database, Redis, MongoDB or Kubernetes connection (or use
  **Ask agent** in a query tab, the robot in a cluster's sidebar) for a DevCat Agent chat about it. It starts out
  knowing the connection: a database's tables and columns, a cluster's namespaces (structure only, never rows), so
  you can ask right away. The agent can also **dump** a database to a .sql file (a folder of JSON lines for MongoDB),
  **export** a table or a query's rows to CSV, TSV, JSON, SQL or Excel (to Downloads unless you say where), and
  **drop a database**. Dropping asks twice, whatever the permission mode: click **Drop…**, then type the database's
  name. It's confirmed on the computer only (not from a phone), never over MCP, and read-only connections and the
  server's own databases can't be dropped.
- **Agent bots (Telegram, Discord).** Settings → **Agent bots** adds a Telegram or Discord bot (it runs from
  this computer: no server) and links a chat to a folder with a one-time code (`/link CODE` in the chat, then your OK
  in DevCat). For agents working in that folder the chat gets **Allow / Deny** buttons and their questions, and the
  result when they finish; it can send **new requests** (they run as a DevCat Agent chat in the folder, with its
  project's memory), `/status`, `/stop`, `/summary`, `/files` and `/file <path>` to get files, and `/open` for a link
  that opens the chat in DevCat Mobile on a phone already paired with the computer. Each link chooses what it may do
  (notifications, approvals, requests, files, editing without asking, DevCat connections). Only the person who
  linked a chat is listened to there; key and password files are never sent; dropping a database is confirmed on
  the computer only; ghost chats are never sent.
- **More notification channels:** Mobile → Notifications sends "finished" / "needs you" to Discord and Slack webhooks
  (or any webhook) as well as ntfy, and DevCat Agent chats now notify too, not only Claude Code.
- **Ghost chats:** the ghost icon in the top bar (or an AI workspace tab's header) opens a window with only a
  DevCat Agent chat that starts from nothing and keeps nothing. No project: it works in an empty scratch folder of its
  own, without rule files, skills, MCP servers, hooks, DevCat connections, memory, notes or rooms. It isn't listed in
  Sessions or on your phone, and what you type isn't kept for ↑. Closing the window deletes the chat and its scratch
  folder. (The model's provider still receives the conversation, as for any chat.)
- **Setup guide and tour:** a fresh install opens a short guide: pick your coding agent (DevCat checks which ones are
  installed and shows how to install the rest, or sets up the built-in DevCat Agent), a project folder, any
  connections, and your phone, agent bots, Sync MCP and memory. Then a tour shows where everything is, one part at a
  time. Skip either at any step; both are in Settings (Set up DevCat…, Take the tour) and on the Welcome tab.
- **A new welcome page:** start an agent chat, a ghost chat or tickets; open Git, Rooms, VPNs, notes and the
  database tools; connect a database, cluster or server; and set up your phone, agent bots, Sync MCP and the shared
  memory, all from the first tab.
- **AI workspace files: search the whole folder.** The search box above the file list finds files in folders you
  haven't opened (with .gitignore respected), showing them with the folders leading to them; type a `/` to match the
  path. Folders on SSH hosts still filter the folders you've opened.
- **AI workspace files: Delete.** Right-click a file or folder → **Delete…** (or Delete, ⌘⌫ on macOS). On this
  computer it goes to the Trash / Recycle Bin; in a folder on an SSH host it's deleted for good (there's no Trash
  there), and the confirmation says so.
- **AI workspace files: Pin.** Pin a file from the file list (right-click → **Pin**), its tab (right-click → **Pin
  file**) or the pin button in the file's toolbar: it stays at the top of **Files** under **Pinned** for that
  folder, to open again in one click. Pins are kept on this computer.
- **Keep awake with the lid closed (macOS):** macOS sleeps when the lid closes whatever apps ask, so agents and
  networks stopped. The cup's menu now has **Keep awake with the lid closed…**: DevCat turns system sleep off
  (`pmset disablesleep`, which asks for your password) and turns it back on when keep awake ends: when you turn it
  off, its time is up, DevCat quits, or at the next start after a crash. If sleep was already off, it's left alone.
- **Title bar:** **Mobile pairing** (the phone) and **Keep awake** (the cup) are icons in the title bar, next to
  Settings, instead of items in the Settings menu. The phone turns blue while phone access is on and shows a dot when
  a phone wants to pair; the cup shows how long the computer is kept awake.

## 0.17.0 - 2026-10-30

- **Tickets: answer the agent** (#114): a board's panel has **Working**, **Chat** and **History** tabs. When the
  agent needs a person (a question, a decision, something it couldn't do), the ticket gets a thread in **Chat**:
  answer there and the agent goes on with the ticket in the same chat, on the branch its last try left. The answer
  stays in DevCat (it isn't posted to the tracker). Clicking a run in **History** opens its chat in the AI workspace.
- **Crash screen** (#112): when the window hits an error, it shows what went wrong (with **Copy details** and
  **Reload**) and a **Report on GitHub** link that fills in an issue for you to check and send, instead of a blank
  window. Nothing is sent by itself.
- **Terminal:** right-clicking a terminal opens DevCat's own menu: **Copy** (the selection), **Paste**, **Select all**
  and **Clear**. The webview's menu could never copy a terminal selection, so its Copy was always greyed out. When
  a program like Claude Code or tmux has the mouse, the menu says how to select in the terminal instead
  (Shift+drag, ⌥+drag on macOS).
- **SSH sessions on Windows:** the tab no longer reads `C:\Windows\System32\OpenSSH\ssh.EXE`; it shows the
  session's name until the host sets a title (a shell's prompt, Claude Code's task).
- **SSH sessions on Windows:** no more console window flashing up for a moment when pasting an image, opening a
  folder on an SSH session, starting a port forward or opening a terminal on a session with a saved password, nor
  when a Kubernetes cluster logs in through its kubeconfig's helper (aws, gke-gcloud-auth-plugin, kubelogin).
- **Tickets on Windows:** a repository two folders down in a board's folder is called `group/deep`, as on macOS and
  Linux, not `group\deep`, in what the agent is told and in the run's notes.

## 0.16.0 - 2026-10-29

- **Rooms: a place to work together** (#108):
  - **Files and folders:** the room's files are a tree. Share whole folders (dropped, or from this computer), rename
    and move files and folders (right-click, or drag onto a folder), save a file or folder to your computer, and read
    Markdown with a live preview next to the editor.
  - **Whiteboards** to sketch ideas together (Excalidraw); agents read the text on them.
  - **Thread:** replies, reactions, decisions pinned at the top, and `@name` / `@everyone` mentions that notify
    people.
  - **Tasks** for a person or an agent: giving one says so in the thread, and an agent takes it and marks it done.
  - **Share from DevCat:** a note, memory, skill or a repository's changes. **Take out:** add a room's skill to your
    skills, save a file to your memory, copy one to your notes. Nothing is written on your computer before you've
    looked at it and confirmed.
  - **Team memory:** the room's `memory/` folder, read by every member's agent; agents propose entries that a person
    accepts.
  - **Your coding agents in a room:** turn it on per room (Room settings) and Claude Code, Codex, Cursor (through
    `devcat mcp`) and DevCat Agent chats can read the room, write in the thread, suggest changes and handle tasks, as
    your agent. No tool copies your files into a room.
  - Files in folders no longer crash the room tab or the document (Loro refuses `/` in a root container's name).
  - **Removing someone deletes their copy:** their DevCat deletes the room (files, whiteboards, thread, tasks,
    keys) as soon as it learns, at once if they're online, else the next time it reaches anyone in the room. Only
    on proof (your signed member list), so nobody else can make a DevCat delete a room. What they saved outside
    the room stays with them.
  - **Who shared and edited it:** each file shows who shared it and from where; **Who edited it** lists who
    shared, moved, took it out (to their computer, skills, memory, notes) and edited it, and when, from the room's
    own document (peer to peer, no server). **History → Who shared what** shows the whole room's.
  - A member you remove no longer receives what was written while DevCat was telling them they were removed.
  - Typing in a room's file works on Windows: the editor used Windows line breaks for a file with plain ones, so
    every keystroke landed in the wrong place, didn't reach the room, and was undone.

## 0.15.0 - 2026-10-28

- **Tickets:** choose the branch the agent works on in the board's settings: a new branch per ticket with your own
  prefix (`devcat/` by default), or an existing branch such as `main` or `staging` that fixed tickets are committed
  straight onto (unfinished work still goes on a branch of its own). Each history entry has **open chat**, which
  opens the agent's conversation for that ticket in the AI workspace (#110).
- **Delete a project from the project menu:** the menu at the top left has **Delete project**, so you can remove a
  project without finding it in the Connections sidebar. DevCat asks first, and the project's connections are kept (#107).
- **File names with spaces are clickable in terminals and Claude Code tabs:** a path like
  `exports/Akun Simulasi Internal 26 Okt 2026.xlsx`, shown as code by Claude Code or in quotes by a tool, opens
  on a click like any other path (Ctrl/⌘-click: in its default app), once DevCat has checked the file is there (#105).
- **AI connections:** saving a DevCat Agent connection no longer fails with "Invalid API key variable name" when
  another type was picked first and its "Passed as" field filled in. A Claude Code, Codex or Gemini connection
  set up the same way now passes its key in its own variable, not the other type's hidden one (#98).
- **New chat stays new:** changing the model or permission mode of a new Claude Code chat and pressing **Restart
  claude** no longer opens another tab's conversation in the same folder. A chat with no message yet starts
  fresh again; one you've written in picks up where it was (#101).
- **Find in spreadsheets and CSV files:** ⌘F (Ctrl+F) in a spreadsheet or CSV preview searches every row, not only
  the ones on screen. It highlights the matching cells and counts them (**3 of 17**); Enter and Shift+Enter go to
  the next and previous match, in the table's sort order. Before, only the rows on screen could be found (#102).
- **Data grids:** moving the selection down with the arrow keys no longer leaves the selected row just below the
  visible part of the table (#102).

## 0.14.0 - 2026-10-27

- **Tickets in the left bar:** Tickets has its own view in the left bar instead of an entry in the Settings menu. It
  lists your boards and what the agent is doing on each (a dot on the icon while it works); click one to see its
  tickets. In focus mode only the focused project's boards are listed.
- **Tickets: the project's memory.** A board belongs to a DevCat project (chosen, or the one whose code folder holds
  its repository), and the agent working on its tickets, Claude Code or DevCat Agent, gets that project's shared
  memory and connections, the same ones a chat there uses.
- **Tickets: prompts.** A board's **Default prompt** (formerly *Instructions for every ticket*) goes with every
  ticket; **With a prompt…** (or the speech bubble on a ticket) fixes the tickets you pick with a prompt of your own
  instead, that time only. The history shows the prompt used.
- **Tickets: Jira screenshots.** Images attached to Jira tickets often didn't reach the agent ("error sending
  request"): DevCat now downloads them from the Jira site itself instead of Atlassian's media server, tries again
  once, and the history says why when an attachment still can't be read.

## 0.13.0 - 2026-10-26

- **Sync MCP:** each connection now has its own **AI / MCP access** (Edit connection → Advanced): **Off** hides it
  from every agent, **Read-only** lets agents only read, **Full** lets agents over MCP change data too. New
  connections start read-only, and a read-only connection can never be full. DevCat enforces it, whatever the
  agent asks. Connections saved before keep following their project's **Allow writes from MCP** until you pick
  one. **MCP activity** (Sync MCP → Activity…, or the connections menu) lists every call agents made through
  DevCat's MCP server: the agent, the connection, what it ran and whether DevCat refused it. Agents can also
  attach the connection list and a database's schema as MCP resources (`devcat://project/…/connections`,
  `devcat://conn/…/schema`).
- **Tidier window:** the row of icons at the top right is now one **Settings** menu (Appearance, AI memory, Mobile
  pairing, Tickets, Keep awake, New window); a coffee cup still shows while keep awake is on. **Rooms** moved to
  the left bar, and saved queries and query history now sit under the connection list (**Queries**) instead of
  having their own icon.
- **File links on SSH sessions:** clicking an absolute or `~/…` path in an SSH session's terminal (or in an
  agent's reply there) opens that file from the server, over the same session, instead of looking for it on
  this computer.
- **DevCat Agent: a `git` tool.** Commands that only read the repository (status, diff, log, show, blame, …)
  run without asking; commit, checkout, push and anything else that changes it asks first, like a shell
  command (#53).
- **DevCat Agent: long tool output** (over 30,000 characters) is saved to a file next to the chat, and the
  agent reads it in parts instead of losing the middle (#53).
- **DevCat Agent stops repeating itself:** the same tool call a 4th time in a row is refused, so a looping
  model tries something else (#53).
- **DevCat Agent and your notes:** it searches and reads your DevCat notes (asking first in **Ask first**) and
  saves a note when you ask, showing its text before it does. The Notes list updates at once (#55).
- **Rename a DevCat Agent chat:** right-click it in the sidebar → **Rename…** (#55).
- **Estimated cost** of a DevCat Agent chat next to its token meter, at the model's list price (#55).
- **DevCat Agent plan mode:** pick **Plan** in the permission menu and the agent only looks around and answers
  with a plan; edits and commands don't run. **Start, ask first** or **Start, auto-edit** under the plan carries
  it out (#56).
- **DevCat Agent and the OpenAI Responses API:** a new API style and an **OpenAI (Responses API)** preset, for
  OpenAI's newer models, including the ones only offered there such as `gpt-5-codex` (#57).
- **DevCat Agent helpers:** for research that takes many reads, the agent hands questions to helpers. Each starts
  with a fresh context and only looks: it never edits, runs commands or asks you. Several run at the same time, their
  rows show what they're doing, and their tokens count in the chat's total and cost (#59).
- **DevCat Agent runs your Claude Code and Codex hooks** (`.claude/settings.json`, `.codex/hooks.json` and the ones
  in your home folder): before and after tool calls, when you send a message, when the agent is done, around
  summaries. They're off until you allow them for the folder, and you're asked again when a hook or a script it
  runs changes. Stop ends a running hook (#62).
- **DevCat Agent Trace:** a Trace view next to Chat and Diff shows each turn's model steps and tool calls with
  their times, tokens, inputs and outputs, who approved what, and the helpers' own runs (#63).
- **Scheduled DevCat Agent jobs:** run a prompt in a folder at a time of day or every so many minutes (**+** next to
  **Scheduled** in the AI workspace sidebar). Each run is a chat in the folder, and you get a toast (and a phone
  notification, if they're on) when it finishes or needs your OK. Jobs run while DevCat is open (#64).
- **DevCat Agent sandbox** (macOS and Linux): **Sandbox** under the chat box runs the agent's commands in the
  operating system's sandbox, where they can write only in the project (and, on macOS, not in its `.git`). Commands
  still ask: the sandbox limits writes, not reading or the network (#67).
- **Focus mode hides other folders' tabs too:** chats, terminals, files and Git tabs of folders that aren't the
  focused project's are hidden, like other projects' connections and notes. A folder is the project's once you use
  it while the project is focused. The AI Workspace's recent folders list the project's own; the others are under
  **Other folders**, and **Remove from this project** takes one out (#77).
- **Closing or restarting a Claude Code tab lets Claude Code exit on its own** (Ctrl+C, then up to 3 seconds) instead
  of killing it. Killed while starting, Claude Code counted it as a failed full-screen start, and after two it
  turned full-screen off on the computer, so its agent list could no longer be clicked. Run `/tui fullscreen` once
  to turn it back on (#87).
- **A preview tab keeps up with its file:** opened before the file exists (an agent mentions a path, then writes
  it), it shows the file as soon as it's written, instead of staying on "Cannot open …". Images, PDFs and other
  previews that change on disk are shown again a moment later (#88).
- **Rename a Claude Code session:** right-click it in the sidebar's Sessions list → **Rename…**. It's saved the
  way Claude Code's `/rename` does, so `claude --resume` shows the same name. Clear the name to go back to
  Claude's own title (#89).
- **Send while DevCat Agent works:** a message you send while it's busy goes in before its next step, as in Claude
  Code: no need to stop it first. It shows right away as waiting; if you stop the agent before it reads it, the
  text comes back to the chat box. Your `UserPromptSubmit` hooks check it too (#69).
- **New lines in the DevCat Agent chat box** with **Ctrl+Enter** and **Alt+Enter** too, not only **Shift+Enter** (#69).
- **↑ / ↓ in the DevCat Agent chat box** go through what you sent in that folder, as in Claude Code (#69).
- **The "files changed" bar in a DevCat Agent chat** lists only files git still sees changed, so it goes away when
  you commit or revert them, also from another tool (#69).
- **Rooms:** sharing a large text file (a 2 MB Markdown file, say) froze the window for a minute, and the
  room then froze again each time it was opened. Rooms with such a file open again, and text files over
  200,000 characters are now shared as read-only files (save them to read them) instead of editable documents.
- **Room agents see the room's images:** an agent mentioned in a room now looks at shared PNG, JPEG, GIF and WebP
  images (up to 5 MB) when it reads them, and can read text files shared read-only because of their size.
- **Rooms:** an image open in a room no longer blinks each time someone in the room types, moves or posts.
- **Terminal:** copying from Claude Code works. Text you select in Claude Code (or tmux, vim, a program on an SSH
  host) now reaches the clipboard: DevCat accepts OSC 52 copies, and never lets a program read the clipboard. New
  **Terminal** settings in Appearance: **Selecting text** copies on select (as before) or only with ⌘C / Ctrl+C
  (Ctrl+C with nothing selected still interrupts), and **Allow programs to copy to the clipboard (OSC 52)**. Both
  apply to every terminal at once, open tabs too (#61).
- **Memory on all your computers:** pair your laptop, desktop or a server running `devcat serve` once (**Memory →
  Other computers**: show a code on one, paste it on the other and allow it), and their agents share one memory.
  Changes reach the other computers within seconds while they're online, and a computer that was off catches up
  when it's back. Computers connect directly or through your relay, end-to-end encrypted, with no account or
  server. A project's memories follow it to computers that have the same project (matched by its git remote). When
  both computers changed the same memory, the newer change wins and the other is kept as a conflict copy, and
  secrets are removed before anything is shared (#12).
- **Rooms: drop files to share them.** Drag files onto a room, from your computer or DevCat's Files tree, and
  everyone in it can open them. Dropped on the thread, or pasted into its message box (a screenshot), they're
  also named in your message, and a file's name in a message opens it. A name that's taken gets a number
  (`notes (2).md`) instead of failing (#92).
- **Rooms: read large text files in the room.** A text file shared read-only because of its size now opens in the
  room, read-only, instead of only offering to save it. Agents read long room files in parts, where before they
  got only a file's start and end (#92).

## 0.12.0 - 2026-10-24

- **Tickets:** take only tickets assigned to you (or to nobody yet). A board can point at a folder of
  repositories, not just one: the agent changes the ones the ticket needs, on the same branch in each, and a
  repository with your uncommitted changes is left alone (before, such a folder failed with "is not a git
  repository"). The agent also sees the ticket's screenshots: Jira and Trello attachments, and images in a
  Linear description (#82).
- **Memory:** one memory for all your coding agents, with nothing else to install. Claude Code, Codex, Gemini,
  Cursor and the DevCat Agent read and save it through DevCat's MCP server, and each new session starts with a
  short brief of it, so you can switch models mid-task and the next one knows what the last one learned. An agent
  that stops mid-task can leave a handoff that the next agent picks up. **Sync Claude memory to all agents** (the
  brain button at the top right) copies Claude Code's own memory in and can keep it in sync. Browse, edit and
  forget memories in the same dialog (#81).
- **Sync MCP:** your coding agents can now use your DevCat connections without setup. The plug button above
  the connections (or a project's menu) adds DevCat's MCP server to Claude Code, Codex, Cursor and Gemini CLI,
  replacing DevCat's earlier entry instead of adding a second one. You can also tick other MCP servers that reach
  the same databases to have DevCat replace them. Agents then read schemas and run queries (SQL, MongoDB, Redis)
  and read Kubernetes clusters, with passwords staying in DevCat. Give a project its **code folders** (project
  menu → Code folders & MCP…) and its connections go only to agents working in those folders, DevCat Agent
  included; connections in no project, or in a project without folders, go to every folder. Over MCP, agents
  only read unless the project has **Allow writes from MCP** turned on. After the first sync, DevCat keeps the
  agents' configs up to date as your projects change. `devcat mcp` runs the server by hand (#80).

## 0.11.0 - 2026-10-24

- **Tickets:** connect a Jira (Cloud or Data Center), Trello or Linear board and let the agent work through a
  column. Pick tickets (or let DevCat watch the column) and the agent fixes each on its own `devcat/<ticket>`
  branch. DevCat commits the work, comments on the ticket with what changed and how to test it, and moves it
  on (say, To Do → In Progress → Testing, or to Blocked when it needs a person). Works with Claude Code or a
  DevCat Agent connection; results can be posted to Slack. Open it from **Tickets** in the title bar (#78).

## 0.10.0 - 2026-10-24

- **Rooms:** share documents with other people and let everyone's DevCat Agent join in, peer to peer
  (no account, no server holding your documents). Make a room from **Rooms** in the title bar and send an invite
  link; you let each person in. Everyone edits the same files live (edits made at the same time merge; undo only
  undoes yours), talks in a thread, and mentions agents (`@arif-agent`, `@agents`). Agents read the room,
  claim the part they work on and suggest changes that a person accepts; every applied change can be reverted.
  Removing someone switches the room to a new key. `devcat keeper` keeps changes for whoever is offline,
  encrypted so it can't read them (#72).
- **DevCat Mobile from other networks:** connects faster and more often goes direct instead of through the
  relay. The computer asks your router to open its port (UPnP / NAT-PMP / PCP), the pairing QR and the
  computer's details carry the relay server it's on so the phone goes straight there, and the phone waits
  longer before giving up on mobile data. Phones paired before keep working. DevCat → Mobile and the phone show
  whether each connection is direct or through the relay (#71).
- **Docker connections:** add a Docker engine (the current `docker` context, another context, or a host over
  `ssh://` / `tcp://`) and open it in a tab: containers grouped by Compose project with their CPU and memory,
  logs that follow (and carry on after a restart), a shell in a terminal tab, inspect, and start / stop /
  restart / pause / kill / remove; images, volumes and networks with inspect and remove. A read-only
  connection only looks (#70).
- **`devcat stop`:** stops a `devcat serve` that's still holding the port: one in the background, in a closed
  terminal or from before an update. Starting `devcat serve` while another DevCat has the port now says which
  one and offers to stop it and take over (`--replace` does it without asking).
- **Paste in the file tree:** in the AI workspace, paste files and folders copied in Explorer / Finder (or with
  the tree's own Copy) into a folder: right-click → **Paste**, or **Ctrl+V** / **⌘V**. A name
  that's taken gets "copy", so nothing is overwritten, and an image on the clipboard is saved as `pasted.png`
  (#54).
- **DevCat Agent on Windows:** a console window no longer flashes up and closes for every command the agent runs
  (#68).
- **DevCat Agent's Stop button** shows its square with window glass on (it was a plain white circle), and so do the
  search highlights in Kubernetes logs (#68).
- **DevCat Agent's plan** (the checklist above the chat box) goes away when the agent is done, also when it left an
  item unticked; each update stays in the conversation (#68).

- **SSH sessions on Windows:** the saved password is typed again (the Windows console's own replies no longer
  count as typing); answering ssh's own questions (host key, a jump host's password, a one-time code) no longer
  stops it; pasting a screenshot (Alt+V) works; selecting text in a terminal copies it; terminal tabs follow the
  program's title (#50).
- **Open folder on SSH host:** pick one of your saved SSH sessions (with its saved password) instead of typing a
  host (#66).
- **Terminal tables with emoji** (like Claude Code's ⚠️ rows) line up: characters are measured by grapheme
  cluster, as current terminals do (#65).
- **Browser version of DevCat Mobile:** a pairing the computer no longer knows is forgotten instead of failing
  forever, and scanning a new QR code for the same computer pairs again (#60).

## 0.9.1 - 2026-10-23

- **Terminal on Windows:** **Ctrl+C** copies the selection (and still interrupts when nothing is
  selected) and **Ctrl+V** pastes, like Windows Terminal. This works in the AI workspace, the
  Terminal tab, SSH sessions and the pod shell (#47).
- **Clickable Windows paths:** `C:/x/y.html`, `C:\x\y.html` and `src\a.ts` (with `:line:col`)
  open in DevCat's file tab, with HTML rendered in Preview. **Ctrl+click** (**⌘-click** on macOS)
  opens a local file in its default app. A path wrapped over several rows is one link, and dragging
  over a link now selects it instead of opening it (#47).

## 0.9.0 - 2026-10-22

- **SSH sessions:** a new "SSH session" connection with host, user, password or key, jump host,
  start folder and a command to run on login. Double-click opens a terminal; the menu also opens
  SFTP or an AI workspace on the host. Sessions can save port forwards (`-L`, `-R`, SOCKS) that
  you start and stop from the sidebar. You can paste images into Claude Code running on the host
  (#39).
- **SFTP:** your computer on one side, the host on the other. Copy with buttons, the menu or drag
  and drop (also from Finder), with a transfer queue showing progress (#39).
- **Quick commands:** a bar of saved commands under terminals and agent chats, for every session
  or just one (#39).
- **Go to File:** **Ctrl+P** / **⌘P** fuzzy-searches every file in the folder,
  with recently opened files first, like VS Code (#28).
- **Browser and phone version:** DevCat Agent chats open there with the same chat view as the
  desktop, including approvals, questions, attachments and the model picker. The activity log says
  who approved what (#31, #35).
- **VPN:** OpenVPN profiles with `user` / `group` no longer leave a route behind when they
  disconnect, which could stop every app, OpenVPN Connect included, from reaching that VPN server
  after the Wi-Fi address changed (#48).
- **Fixes** (#38):
  - Importing in replace mode no longer empties the table when the file can't be read.
  - Exporting a query result no longer runs `INSERT … RETURNING` / `DELETE … RETURNING` twice.
  - Saving a file no longer overwrites newer changes made in the same instant.
  - Read-only connections now also block SQL Server dynamic SQL and PostgreSQL / MySQL read-write
    transactions.

## 0.8.2 - 2026-10-22

- **DevCat Agent:**
  - Long chats are summarized automatically when the context window fills up, or on demand with
    `/compact` (#32).
  - The agent can fetch web pages, and keeps a plan you can follow above the message box (#32).
  - It can read your DevCat connections: database schemas and queries, Kubernetes resources and
    logs, with your approval first (#33).
- **Browser version:** the on-screen keyboard no longer hides the terminal, and you can pair by
  taking a photo of the QR code (#25).
- **HTML preview:** a page that needs JavaScript says so, with a **Run scripts** button (#37).
- **AI workspace:** the header fits narrow windows, and nothing wraps or spills over (#29).
- **Updates:** the "new version" dialog shows what changed in that version, with a link to the
  whole changelog.

## 0.8.1 - 2026-10-22

- **DevCat has a new home:** [github.com/devcathq/DevCat](https://github.com/devcathq/DevCat).
  Updates, downloads and the pairing page for the browser version
  ([devcathq.github.io/DevCat](https://devcathq.github.io/DevCat/)) come from there. Old links
  forward to it (#41).
- **Website and docs:** [devcat.ai.id](https://devcat.ai.id) (#40).
- A phone that paired through the browser at the old address pairs once more at the new one.

## 0.8.0 - 2026-10-22

- **DevCat Agent:** a coding agent built into DevCat, with its own chat in the AI workspace. It
  asks before edits and commands, asks you questions, takes attachments, and uses your MCP
  servers, rules and skills (#22, #24).
- **Bookmarks** in the Connections tab, for databases, schemas, tables and other objects (#16).
- **Zoom:** ⌘/Ctrl `+` `-` `0` for the whole window, and for terminals when one has focus. There's
  also a setting under Appearance (#14, #17).
- **Fonts:**
  - code fonts are bundled, so Claude Code's status line looks right on Windows;
  - the font pickers list your installed fonts;
  - dropdowns are readable on Windows (#13, #14, #21).
- **Copy files** to the clipboard from the Files tree and the file preview, to paste into
  Finder, Explorer or Slack (#19).
- **Browser version on phones:** pair once and install it as an app, with an easier terminal (#23).
- **Pod shell:** copy and paste with the keyboard (#30).
- **Website and user docs**, with step-by-step guides (#20).

## 0.7.1 - 2026-10-20

- **Tabs** can be dragged to reorder them.
- **New chat** always opens a new tab.
- **macOS:** DevCat appears under *Open With* for code and text files, and opens them in an editor
  tab.

## 0.7.0 - 2026-10-19

- **DevCat CLI (`devcat serve`):** pair DevCat Mobile and phone browsers with a computer that has
  no window, such as a server or a machine you reach over SSH. The pairing QR code shows in the
  terminal.
- **Install from a terminal:**
  - `curl -fsSL https://devcathq.github.io/DevCat/install.sh | sh` (macOS, Linux);
  - `irm https://devcathq.github.io/DevCat/install.ps1 | iex` (Windows);
  - Homebrew: `brew install devcathq/devcat/devcat-cli`, or `--cask devcathq/devcat/devcat` for
    the app.
