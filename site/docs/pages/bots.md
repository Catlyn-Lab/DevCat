# Bots

Agents that work by themselves in a project, day and night, also while DevCat is closed.

A bot is one of your coding agents (Claude Code, opencode, Antigravity, Codex, the DevCat Agent and others) with a
name, a responsibility, its own rules, and a chat. Open **Bots** in the sidebar, right below AI Workspace, or the
**Bots** tab in DevCat Mobile.

The list keeps itself up to date, with the bots of your other computers too. **Refresh** at its top reads everything
again.

## Your first bot

1. Pick a **project** with a folder, or make one there. Bots always belong to a project, and you see only that
   project's bots.
2. Every project has an **Admin**. Write to it as in any chat: "I need someone who checks the open pull requests every
   morning".
3. The Admin asks what it doesn't know and shows a card with the new bot: what it's responsible for, what it does by
   itself, what it asks you before, and what it never does. Press **Create**, or tell it what to change.

You can also tell the Admin what you want done. It gives the work to the bot that fits.

## The chat and the details

The chat holds the short version: what a bot did, what it needs from you, and its screenshots, PDFs and files.
**Details** on a task shows every step. When Claude Code did the task, you can also open its session in a terminal.

A bot's agent may start agents of its own for parts of a task. The chat says which ones work now. In **Details** each is
a line with its name and whether it still works; click it to see what it did. Claude Code and Codex say when such an
agent starts and ends, and Claude Code shows each of its steps. opencode names one only when it's done.

## Topics: group chats with your bots

A **topic** is a group chat about one subject, like "Checkout" or "Accounting", with the bots you choose. Make one with
the **+** next to **Topics** in the list: its name, what it's about, and its bots, also ones on your other computers. Or ask
the Admin: "make a topic about accounting with Mira and Otto". The Admin is in every topic.

In the group chat you write to the Admin, to one bot, or to **all bots**. The bots write to each other there, give each other
work, and read what was said before. What they ask you shows there too, to answer.

Change the name, purpose or bots with the pencil, and delete a topic with the bin (or a right-click in the list). What was
said stays in each bot's own chat. The same topic on two of your computers shows as one. Work outside a topic stays in the
bots' own chats: DevCat makes no topic by itself. The ones that 0.46 made are folded under **earlier, made by DevCat**, where
you can keep or delete them.

## Delete a bot

Right-click the bot in the list → **Delete**, or its page → **Settings**. On the phone: the bot's chat → **About**. Its chat,
rules and plans go, and it leaves its topics. The Admin always stays.

When a bot needs you it shows a card: a question with its answers, a command to allow, or a change of its rules.

## Rules

A bot's page → **Rules** shows what it does by itself, what it asks before, and what it never does. The Admin may
suggest a change; it counts only after your yes. Every change is in the history, with **Undo**.

New bots work in **Auto** mode: they read, edit and test by themselves and ask before what leaves the computer, like a
push or a deploy. How well the rules hold depends on the agent:

| Agent | "Ask first" | "Never" |
|---|---|---|
| Claude Code, DevCat Agent | It stops and asks you | Refused |
| opencode, Antigravity | Refused, and the bot asks you to run the command | Refused |
| Others | The bot is only told | The bot is only told |

The others work in their own careful mode unless you turn on **Let it run everything** for the bot.

## AI accounts, model and effort

Give a bot several AI accounts in order. When the first has no tokens left, it goes on with the next, and comes back
later. Claude Code accounts share the conversation; another kind of agent gets the end of the chat. Each account has
its model; effort and mode are per bot.

Check that your plan allows this kind of use. An API key works as the last account.

## Day and night

Bots run in a small program of their own. It starts when you log in and again after a crash (macOS and Linux; on
Windows, DevCat starts it). The computer has to be on and awake. **Hours and plans** sets when a bot may start work by
itself, and work it does by the clock.

**Map** shows the bots and who gave work to whom. **Today** shows when each one worked in the last 24 hours.

## Notifications on your phone

Every message of a bot shows on your paired phones. Change that to **Only when it needs me** or **Off** for all bots or
for one, in DevCat or on the phone (More → Notifications → Your bots). The title says what it is, like "Approval · Mira in
Checkout", and a tap opens that message. On Android they have a sound of their own, one for what needs you and one for the
rest (change them in Android's settings for DevCat).

## Telegram, per bot

A bot's page → **Telegram**: turn it on with a token from @BotFather and link your chat with a one-time code. Choose what
it sends, what you may do from there, quiet hours, and special instructions for its messages. Nobody can change a
bot's rules from Telegram.

Each message has an **Open in DevCat** button that opens its place in DevCat Mobile, on a phone paired with this computer.
Anyone else who has the link can open nothing with it. Turn it off under **What it sends there**.

## Hand a chat over to a bot

You worked on something with Claude Code, Codex, the DevCat Agent or another agent, and a bot should go on with it:

- In DevCat, click **Hand over to a bot** at the top of the chat, or right-click its tab or a session in the Sessions
  list, also of another computer.
- In DevCat Mobile, open the chat's menu or a past session and tap **Hand over to a bot**.

Pick the bot, or the Admin, who gives it to the right one. Say what it should do, or leave that empty: then it goes on
from where the chat stops. The bot gets the chat's text (secrets are hidden, tool output is left out), its folder and its
branch. It says back what it understood, then starts.

Stop the chat first if it still changes files, or both work on the same ones. For a bot on another computer, push your
changes first.

## Give work to a bot from Claude Code

With [Sync MCP](sync-mcp.md) on, tell Claude Code, Codex or another agent in that project: "give this to Mira". It hands
over five things: the task, what's done, what's left, when it's finished, and the branch. The bot says back what it
understood before it starts. "What became of it?" works too.

Bots share the project's [memory](memory.md) with your other agents.

## Several computers

Computers paired with **Full** access (sidebar → **Computers**) show each other's bots. A bot can give work to a bot on
the other computer, and answers come back. If a computer is off, the work waits.

A phone talks to one computer at a time. It lists the bots of the others by name; to talk to them, pair the phone with
that computer too. Update DevCat on all of them: an older one has no topics and takes no chats.

**The phone shows no bots?** DevCat in the background of the computer may still be the version from before an update.
DevCat says so in **Bots** and in **Mobile pairing**, with a **Restart it** button. From 0.46 on it restarts by itself when
nothing is running in it.

DevCat finds your own computers through Tailscale: **Computers → Add a computer**. Both screens show the same six
digits; compare them before you allow it.

## Bots you already run

**Find bots on this computer** looks at your login services for programs that look like bots. Nothing changes until you
say so:

1. **Connect** shows the program in DevCat. It goes on as before.
2. **Copy its rules**: the Admin reads its files and suggests its responsibility and rules.
3. **Move the work to DevCat** stops the old program, and DevCat's bot takes over. You can give the work back.

## What is saved where

Everything is in DevCat's data folder on the computer the bot runs on (`bots/`). Telegram tokens are in the keychain.
