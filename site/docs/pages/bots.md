# Bots

Agents that work by themselves in a project, day and night, also while DevCat is closed.

A bot is one of your coding agents (Claude Code, opencode, Antigravity, Codex, the DevCat Agent and others) with a
name, a responsibility, its own rules, and a chat. Open **Bots** in the sidebar, right below AI Workspace, or
**Chats → Your bots** in DevCat Mobile.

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
for one, in DevCat or on the phone (More → Notifications → Your bots).

## Telegram, per bot

A bot's page → **Telegram**: turn it on with a token from @BotFather and link your chat with a one-time code. Choose what
it sends, what you may do from there, quiet hours, and special instructions for its messages. Nobody can change a
bot's rules from Telegram.

## Give work to a bot from Claude Code

With [Sync MCP](sync-mcp.md) on, tell Claude Code, Codex or another agent in that project: "give this to Mira". It hands
over five things: the task, what's done, what's left, when it's finished, and the branch. The bot says back what it
understood before it starts. "What became of it?" works too.

Bots share the project's [memory](memory.md) with your other agents.

## Several computers

Computers paired with **Full** access (sidebar → **Computers**) show each other's bots. A bot can give work to a bot on
the other computer, and answers come back. If a computer is off, the work waits.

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
