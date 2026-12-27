// `pnpm mobile:check-claude`: Claude Code's stream-json and transcript entries become chat items.
import { applyClaude, continueTranscript, emptyChat, fromTranscript, keepSent, notSent, readEarlier, readNext, sending, sentDuring, withPage, withRunInfo, withSent, type ClaudeChatState, type Have, type ReadPage } from "./claudechat.ts";
import { runHolds } from "./follow.ts";
import { agentEntries, agentState, cardOf, listShown, noSuchCommand, onPhoneClock, ordered, pollAfter, sessionLife, stateText, summaryText, wroteText, type Life, type SubAgent } from "./subagents.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}
const run = (msgs: Record<string, unknown>[], c: ClaudeChatState = emptyChat()) => msgs.reduce(applyClaude, c);

// streamed text, then the full message: one answer, the full text
let c = run([
  { type: "system", subtype: "init", session_id: "S1", model: "claude-sonnet", permissionMode: "default" },
  { type: "stream_event", event: { type: "message_start", message: { id: "M1" } } },
  { type: "stream_event", event: { type: "content_block_start", index: 0, content_block: { type: "text" } } },
  { type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "Hel" } } },
  { type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "lo" } } },
]);
eq([c.sessionId, c.model, c.mode], ["S1", "claude-sonnet", "default"], "init");
eq(c.items.map((i) => i.kind === "answer" && [i.text, i.streaming]), [["Hello", true]], "streaming");
c = run([
  { type: "stream_event", event: { type: "content_block_stop", index: 0 } },
  { type: "assistant", message: { id: "M1", content: [{ type: "text", text: "Hello there" }], usage: { input_tokens: 10, cache_read_input_tokens: 90, output_tokens: 5 } } },
  { type: "assistant", message: { id: "M1", content: [{ type: "tool_use", id: "T1", name: "Bash", input: { command: "ls" } }] } },
], c);
eq(c.items.map((i) => i.kind), ["answer", "tool"], "one answer, one tool");
eq(c.items[0].kind === "answer" && c.items[0].text, "Hello there", "the full message wins");
eq(c.contextTokens, 105, "context");
const t = c.items[1];
eq(t.kind === "tool" && [t.name, t.input?.command, t.status], ["shell", "ls", "running"], "Bash reads as shell");

// a permission prompt, answered: the run goes on, the tool finishes
c = run([{ type: "control_request", request_id: "R1", request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "ls" }, tool_use_id: "T1", permission_suggestions: [{ type: "addRules" }] } }], c);
eq(c.asks.map((a) => [a.requestId, a.tool, a.toolUseId, a.suggestions.length]), [["R1", "Bash", "T1", 1]], "ask");
c = run([{ type: "control_cancel_request", request_id: "R1" }], c);
eq(c.asks.length, 0, "cancelled");
c = run([{ type: "user", message: { content: [{ type: "tool_result", tool_use_id: "T1", content: [{ type: "text", text: "a\nb" }] }] } }], c);
eq(c.items[1].kind === "tool" && [c.items[1].status, c.items[1].output], ["done", "a\nb"], "tool result");

// a helper's steps go under its card, its text doesn't show
c = run([
  { type: "assistant", message: { id: "M2", content: [{ type: "tool_use", id: "T2", name: "Task", input: { description: "look", prompt: "find x" } }] } },
  { type: "assistant", parent_tool_use_id: "T2", message: { id: "M3", content: [{ type: "text", text: "inner" }, { type: "tool_use", id: "T3", name: "Read", input: { file_path: "/a.ts" } }] } },
], c);
const helper = c.items[c.items.length - 1];
eq(helper.kind === "tool" && [helper.name, helper.helper], ["subagent", [{ name: "read", input: { path: "/a.ts" } }]], "helper steps");

// the turn ends: not busy, an end row; an interrupted one reads "stopped"
c = run([{ type: "result", subtype: "success", is_error: false, duration_ms: 1200, usage: { input_tokens: 3, output_tokens: 4 }, total_cost_usd: 0.01 }], c);
const end = c.items[c.items.length - 1];
eq([c.busy, end.kind === "end" && end.end, end.kind === "end" && end.tokens], [false, "answered", 7], "result");
c = run([{ type: "result", subtype: "error_during_execution", is_error: true }], { ...c, interrupted: true });
const stopped = c.items[c.items.length - 1];
eq(stopped.kind === "end" && [stopped.end, stopped.error], ["stopped", null], "interrupted");

// a resumed session: the user's own words (not Claude Code's wrappers), answers, tools
const h = fromTranscript([
  { type: "user", sessionId: "S9", message: { role: "user", content: "<command-name>/clear</command-name>" } },
  { type: "user", message: { role: "user", content: [{ type: "text", text: "fix it" }, { type: "image", source: {} }] } },
  { type: "assistant", message: { id: "A1", role: "assistant", content: [{ type: "text", text: "On it" }, { type: "tool_use", id: "X", name: "Edit", input: { file_path: "/p/a.ts", old_string: "a", new_string: "b" } }] } },
  { type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "X", content: "" }] } },
  { type: "user", isMeta: true, message: { role: "user", content: "meta" } },
]);
eq(h.items.map((i) => i.kind), ["user", "answer", "tool"], "transcript items");
eq(h.items[0].kind === "user" && [h.items[0].text, h.items[0].attachments.length], ["fix it", 1], "user text and image");
eq(h.items[2].kind === "tool" && [h.items[2].name, h.items[2].input?.path, h.items[2].status], ["edit", "/p/a.ts", "done"], "Edit reads as edit");
eq(h.sessionId, "S9", "session id");

// an empty thinking block (only its signature streams): the answer shows once, not twice
let e = run([
  { type: "stream_event", event: { type: "message_start", message: { id: "M7" } } },
  { type: "stream_event", event: { type: "content_block_start", index: 0, content_block: { type: "thinking", thinking: "" } } },
  { type: "stream_event", event: { type: "content_block_delta", index: 0, delta: { type: "signature_delta", signature: "sig" } } },
  { type: "stream_event", event: { type: "content_block_stop", index: 0 } },
  { type: "assistant", message: { id: "M7", content: [{ type: "thinking", thinking: "", signature: "sig" }] } },
  { type: "stream_event", event: { type: "content_block_start", index: 1, content_block: { type: "text", text: "" } } },
  { type: "stream_event", event: { type: "content_block_delta", index: 1, delta: { type: "text_delta", text: "Fi" } } },
  { type: "stream_event", event: { type: "content_block_delta", index: 1, delta: { type: "text_delta", text: "xed" } } },
  { type: "stream_event", event: { type: "content_block_stop", index: 1 } },
  { type: "assistant", message: { id: "M7", content: [{ type: "text", text: "Fixed" }] } },
]);
eq(e.items.map((i) => i.kind === "answer" && [i.text, i.streaming]), [["Fixed", false]], "empty thinking block");
// the same when the empty thinking block comes with the final message (nothing streamed for it)
e = run([
  { type: "assistant", message: { id: "M8", content: [{ type: "thinking", thinking: "" }, { type: "text", text: "Done" }] } },
]);
eq(e.items.map((i) => i.kind === "answer" && i.text), ["Done"], "empty thinking block, not streamed");

// reconnecting: the run's own state, with the prompts still waiting
const r = withRunInfo(h, { sessionId: "S9", model: "opus", permissionMode: "plan", busy: true, pendingPermissions: { R2: { subtype: "can_use_tool", tool_name: "Write", input: { file_path: "/x" } } } });
eq([r.model, r.mode, r.busy, r.asks.map((a) => a.tool)], ["opus", "plan", true, ["Write"]], "run info");

// a session followed from its transcript: new entries go on from the items there, which keep their keys
let live = fromTranscript([
  { type: "user", message: { content: "Run the tests" } },
  { type: "assistant", message: { id: "L1", content: [{ type: "tool_use", id: "LT", name: "Bash", input: { command: "npm test" } }] } },
]);
const before = live.items.map((i) => i.key);
live = continueTranscript(live, [{ type: "user", message: { content: [{ type: "tool_result", tool_use_id: "LT", content: "" }] } }]);
eq(live.items.map((i) => i.key), before, "the same items");
eq(live.items[1].kind === "tool" && live.items[1].status, "done", "the result finishes a call read earlier");
// a message sent from the phone shows at once, and once when the transcript has it
live = withSent(live, "And the docs", false);
live = continueTranscript(live, [{ type: "assistant", message: { id: "L2", content: [{ type: "text", text: "Tests pass." }] } }]);
eq(live.items.map((i) => i.kind), ["user", "tool", "user", "answer"], "sent message stays until it's written");
live = continueTranscript(live, [{ type: "user", message: { content: "And the docs" } }]);
eq(live.items.map((i) => (i.kind === "user" ? i.text : i.kind)), ["Run the tests", "tool", "answer", "And the docs"], "shown once");

// the user's own words, without Claude Code's wrappers
const said = (content: string) => fromTranscript([{ type: "user", message: { content } }]).items.map((i) => i.kind === "user" && i.text);
eq(said('<pasted_content id="1">\nError: boom\n</pasted_content>\nfix this'), ["Error: boom\nfix this"], "pasted text shows");
eq(said("<bash-input> git status</bash-input>"), ["! git status"], "a ! command");
eq(said("<task-notification>\n<task-id>x</task-id></task-notification>"), [], "a notification isn't the user's");

// sent with an image: the transcript's copy has its marker
live = continueTranscript(withSent(emptyChat(), "fix this", false), [{ type: "user", message: { content: [{ type: "text", text: "[Image #1] fix this" }, { type: "image" }] } }]);
eq(live.items.length, 1, "once, with its image");
// read again: what the transcript lacks stays, what it has isn't doubled
const again = [{ type: "user", message: { content: "One" } }];
eq(keepSent(fromTranscript(again), withSent(withSent(emptyChat(), "One", false), "Two", false)).items.map((i) => i.kind === "user" && i.text), ["One", "Two"], "sent messages after reading again");
const yes = [{ type: "user", message: { content: "yes" } }];
eq(keepSent(fromTranscript([...again, ...yes]), withSent(fromTranscript(yes), "yes", false)).items.length, 3, "an older message with the same words isn't the one just sent");
eq(keepSent(fromTranscript([...again, ...yes, ...yes]), withSent(fromTranscript(yes), "yes", false)).items.length, 3, "the one just sent arrived");

// a call's time is its entry's, to show how long it runs
const at = new Date(Date.now() - 60_000).toISOString();
const run1 = fromTranscript([{ type: "assistant", timestamp: at, message: { id: "R", content: [{ type: "tool_use", id: "since-1", name: "Bash", input: { command: "make" } }] } }]);
eq(run1.items[0].kind === "tool" && run1.items[0].since, Date.parse(at), "started at its entry's time");
// a message sent while a step runs doesn't start a new turn: the step goes on
const meanwhile = withSent(run1, "still there?", true);
eq(meanwhile.items[1].kind === "user" && meanwhile.items[1].during, true, "sent during the turn");
const after = withSent(emptyChat(), "go", true).items[0];
eq(after.kind === "user" && after.during, false, "sent while nothing runs");
// and a second one, though the step is no longer last
eq(sentDuring(meanwhile.items, true), true, "a second message during the step");
// steps run side by side: the last one is done, another still runs
const calls = fromTranscript([
  { type: "user", message: { content: "Check both" } },
  { type: "assistant", message: { id: "P", content: [{ type: "tool_use", id: "p1", name: "Bash", input: { command: "make" } }, { type: "tool_use", id: "p2", name: "Bash", input: { command: "ls" } }] } },
  { type: "user", message: { content: [{ type: "tool_result", tool_use_id: "p2", content: "" }] } },
]);
eq(sentDuring(calls.items, true), true, "one of two still runs");
// a step a killed run left running: nothing works when the next message is sent, so it starts a turn
const dead = withSent(run1, "go on", false).items;
eq(dead[1].kind === "user" && dead[1].during, false, "after a killed run");
// and the dead step isn't the new turn's, whatever runs later
eq(sentDuring(dead, true), false, "a dead step before the turn's message");

// ---- sub-agents (lib/subagents.ts): whether one still runs, the list's order and words
const T = 1_700_000_000_000;
const MIN = 60_000;
const sub = (more: Partial<SubAgent> = {}): SubAgent => ({ id: "a", startedMs: T - 5 * MIN, writtenMs: T - 5_000, ...more });
const alive: Life = { live: true, since: T - 60 * MIN };
const gone: Life = { live: false };
const unknown: Life = { live: null };
eq(agentState(sub({ finished: true }), alive, T), "finished", "marked finished");
eq(agentState(sub({ finished: true, writtenMs: T - 90 * MIN }), gone, T), "finished", "whatever else");
eq(agentState(sub({ stopped: true }), alive, T), "stopped", "stopped or interrupted");
eq(agentState(sub(), alive, T), "running", "a live Claude Code and a fresh write");
eq(agentState(sub({ writtenMs: T - 9 * MIN }), alive, T), "running", "a long command writes nothing");
eq(agentState(sub({ writtenMs: T - 11 * MIN }), alive, T), "quiet", "but not for ever");
eq(agentState(sub(), gone, T), "stopped", "its Claude Code is gone");
eq(agentState(sub({ writtenMs: T - 2 * MIN }), { live: true, since: T - MIN }, T), "stopped", "written before this Claude Code started");
eq(agentState(sub(), unknown, T), "running", "not known to be alive, wrote a moment ago");
eq(agentState(sub({ writtenMs: T - 2 * MIN }), unknown, T), "quiet", "not known to be alive, quiet");
eq(agentState(sub({ writtenMs: null }), alive, T), "quiet", "no time at all");

const word = (a: SubAgent, life: Life, online = true) => stateText({ a, state: agentState(a, life, T) }, T, online);
eq(word(sub(), alive), "Running · 5m 00s", "running");
eq(word(sub(), alive, false), "Was running when last seen", "offline nothing counts");
eq(word(sub({ startedMs: null }), alive), "Running", "no start");
eq(word(sub({ finished: true, writtenMs: T - 4 * MIN - 20_000 }), alive), "Finished · ran 40s", "finished");
eq(word(sub({ stopped: true, startedMs: null }), alive), "Stopped", "stopped");
eq(word(sub({ writtenMs: T - 12 * MIN, startedMs: T - 20 * MIN }), alive), "Last wrote 12m ago", "quiet");
eq(wroteText({ a: sub(), state: "running" }, T), "wrote 5s ago", "when it wrote");
eq(wroteText({ a: sub(), state: "quiet" }, T), "", "not twice");

const list = [sub({ id: "old-done", finished: true, startedMs: T - 30 * MIN }), sub({ id: "new-done", finished: true, startedMs: T - MIN }), sub({ id: "run", startedMs: T - 20 * MIN })];
eq(ordered(list, alive, T).map((x) => x.a.id), ["run", "new-done", "old-done"], "running first, then newest");
eq([summaryText(1, 0), summaryText(3, 1)], ["1 sub-agent", "3 sub-agents · 1 running"], "the row");
eq([pollAfter(true, false), pollAfter(false, true), pollAfter(false, false)], [5000, 5000, 20000], "slower when nothing runs");
const moved = onPhoneClock({ nowMs: T, total: 1, agents: [sub()] }, T + 3 * 60 * MIN).agents[0];
eq([moved.writtenMs, moved.startedMs], [T + 180 * MIN - 5_000, T + 175 * MIN], "the computer's times on the phone's clock");
eq(noSuchCommand("'claude_subagents' isn't available from a paired device"), true, "an older computer");
eq(noSuchCommand("Session s1 not found"), false, "not every failure");

// an agent's own entries as a chat: its task is shown apart, and what it hands back is its answer
const own = (type: string, parentUuid: string | null, content: unknown) => ({ type, parentUuid, isSidechain: true, message: { id: `${type}-${parentUuid}`, role: type, content } });
const mine = [
  own("user", null, "Count the files"),
  own("assistant", "1", [{ type: "tool_use", id: "sa-1", name: "Bash", input: { command: "ls | wc -l" } }]),
  own("user", "2", [{ type: "tool_result", tool_use_id: "sa-1", content: "" }]),
  own("assistant", "3", [{ type: "tool_use", id: "sa-2", name: "SubagentHandback", input: { message: "There are **4** files." } }]),
  own("user", "4", [{ type: "tool_result", tool_use_id: "sa-2", content: "" }]),
  own("user", "5", [{ type: "text", text: "[Request interrupted by user for tool use]" }]),
];
eq(fromTranscript(mine).items, [], "a side chain isn't the session's");
const theirs = fromTranscript(agentEntries(mine, "Count the files")).items;
eq(theirs.map((i) => i.kind), ["tool", "answer"], "its steps and report, without the task or the mark of a stop");
eq(theirs[1].kind === "answer" && theirs[1].text, "There are **4** files.", "the report");
eq(mine[0].isSidechain, true, "the entries read stay as they are");
// the computer sent no task (it isn't in the file's first lines): its entry is the only place it shows
eq(fromTranscript(agentEntries(mine, null)).items.map((i) => i.kind === "user" ? i.text : i.kind), ["Count the files", "tool", "answer"], "no prompt: the entry stays");
// another kind of entry is first: the task has one before it, and still shows once
const forked = [own("user", "0", [{ type: "text", text: "Count the files, all of them" }]), ...mine.slice(1)];
eq(fromTranscript(agentEntries(forked, "Count the files, all of them")).items.map((i) => i.kind), ["tool", "answer"], "found by what it says");
eq(fromTranscript(agentEntries(forked, "Count the files…")).items.map((i) => i.kind), ["tool", "answer"], "also a task that was cut");

// ---- which runs the phone follows (lib/follow.ts): the computer hears of a detach only when no screen
// holds the run, so that a chat and the agent page over it never leave it unfollowed
const sent: string[] = [];
let due: (() => void)[] = [];
const hold = runHolds((id) => sent.push(id), (f) => due.push(f));
/** The turn of the event loop after a screen changed. */
const settle = () => { const f = due; due = []; f.forEach((x) => x()); };
const chatScreen = hold("run-1");
chatScreen(); // the chat goes...
const agentPage = hold("run-1"); // ...and the agent's page comes in the same commit
settle();
eq(sent, [], "chat to agent page");
agentPage();
const chatAgain = hold("run-1");
settle();
eq(sent, [], "and back");
chatAgain();
eq(sent, [], "not before the next screen had its say");
settle();
eq(sent, ["run-1"], "left for another screen: the computer is told once");
const one = hold("run-2");
const two = hold("run-2");
one();
one();
settle();
eq(sent, ["run-1"], "another screen still holds it, and letting go twice counts once");
two();
settle();
eq(sent, ["run-1", "run-2"], "the last one");

// ---- since when the Claude Code on a session runs: a restarted one doesn't run what the one before did
const restarted = T - MIN; // the computer's clock, as the phone's here
const stale = sub({ writtenMs: T - 2 * MIN });
const row = { sessionId: "s9", busy: false };
const lists = { loaded: true, terms: [], agents: {} };
eq(sessionLife("s9", undefined, { ...lists, runs: [{ ...row, startedAt: restarted }] }), { life: { live: true, since: restarted }, working: false }, "a phone's run, from the list");
eq(agentState(stale, sessionLife("s9", undefined, { ...lists, runs: [{ ...row, startedAt: restarted }] }).life, T), "stopped", "dead with the run before");
eq(agentState(stale, sessionLife("s9", undefined, { ...lists, runs: [row] }).life, T), "running", "a computer that sends no start time: as before");
const info = { sessionId: "s9", busy: false, pendingPermissions: {} };
eq(withRunInfo(emptyChat(), { ...info, startedAt: restarted }).startedAt, restarted, "the chat keeps when its run started");
eq(withRunInfo(emptyChat(), info).startedAt, null, "not told");
eq(sessionLife("s9", "T1", { ...lists, runs: [] }).life, { live: false }, "its terminal is gone and nothing else is on it");
eq(sessionLife("s9", undefined, { ...lists, terms: [{ id: "T1", agent: true, session: "s9", startedAt: 5 }], runs: [] }).life, { live: true, since: 5 }, "a terminal's");

// a message to a chat with no Claude Code: nothing says one runs until it was started
const noRun: ClaudeChatState = { ...emptyChat(), ended: { error: null } };
const onWay = sending(noRun, "me-1", "go on", []);
eq([onWay.busy, onWay.ended, onWay.items.length], [true, { error: null }, 1], "on its way, not live yet");
const back = notSent(onWay, "me-1");
eq([back.busy, back.ended, back.items.length], [false, { error: null }, 0], "it couldn't be started: still not live");
eq(withRunInfo(onWay, { ...info, startedAt: restarted }).ended, null, "started: live");

// ---- what of the list a screen shows: it's drawn again only when that changes
const seen = (more: Partial<SubAgent>, life: Life = alive, now = T) => ordered([sub({ toolUseId: "call-1", ...more })], life, now);
const shows = (more: Partial<SubAgent>, life?: Life, now = T) => listShown(1, seen(more, life, now), now);
const card = (more: Partial<SubAgent>, life?: Life, now = T) => JSON.stringify(cardOf(seen(more, life, now)[0], now));
eq(shows({}) === shows({}, alive, T + 5_000), true, "the same answer a poll later: nothing new");
eq([shows({}) === shows({ writtenMs: T }), card({}) === card({ writtenMs: T })], [false, true], "it wrote: the footer says so, no card does");
eq([card({}) === card({ finished: true }), shows({}) === shows({ finished: true })], [false, false], "finished");
eq(card({}) === card({}, alive, T + 11 * MIN), false, "quiet by now, with the same answer");
const quiet = { writtenMs: T - 12 * MIN };
eq([card(quiet) === card(quiet, alive, T + 5_000), card(quiet) === card(quiet, alive, T + MIN)], [true, false], "a card's 'last wrote 12m ago' goes on by the minute");

// ---- a chat read a page at a time, of a log that can be rewound (opencode's `/undo`, Codex, agy)
const asked = (text: string) => ({ type: "user", isPlain: true, message: { role: "user", content: [{ type: "text", text }] } });
const replied = (id: string, text: string) => ({ type: "assistant", message: { id, role: "assistant", content: [{ type: "text", text }] } });
let log: unknown[] = [];
/** A computer: `marks` false for one from before them. */
const computer = (marks = true): ReadPage => async (from) => {
  const mark = (n: number) => (n ? JSON.stringify(log[n - 1]) : "");
  return { total: log.length, entries: log.slice(from), ...(marks ? { mark: mark(log.length), fromMark: mark(Math.min(from, log.length)) } : {}) };
};
/** A phone: what `useSessionChat` does at each read. */
const phone = (read: ReadPage, size = 300) => {
  const p = {
    have: null as Have | null,
    chat: null as ClaudeChatState | null,
    async poll(): Promise<void> {
      const r = await readNext(p.have, read, size);
      p.have = r?.have ?? null;
      if (!r) return p.poll();
      p.chat = withPage(p.chat, r);
    },
    async earlier(): Promise<void> {
      const r = await readEarlier(p.have!, read, size);
      if (!r) { p.have = null; return p.poll(); }
      p.have = r.have;
      p.chat = keepSent(fromTranscript(r.page.entries), p.chat);
    },
    says: () => (p.chat?.items ?? []).map((i) => (i.kind === "user" || i.kind === "answer" ? i.text : i.kind)),
  };
  return p;
};
const hello = [asked("say hello"), replied("1", "hello")];
const rewound = [...hello, asked("rename the table"), replied("3", "renamed it"), asked("say bye"), replied("4", "bye")];
const undone = ["say hello", "hello", "rename the table", "renamed it", "say bye", "bye"];

log = [...hello, asked("delete the table"), replied("2", "deleted it")];
const locked = phone(computer());
await locked.poll();
// the phone is away while the user undoes and goes on: more entries than it had
log = rewound;
await locked.poll();
eq(locked.says(), undone, "nothing of what was undone stays");
log = [...rewound, asked("more"), replied("5", "sure")];
await locked.poll();
eq(locked.says(), [...undone, "more", "sure"], "and it goes on from there");
// as many as before
log = [...rewound, asked("other"), replied("6", "yes")];
await locked.poll();
eq(locked.says(), [...undone, "other", "yes"], "the same number, other entries");

// an older computer sends no mark: read on as before
log = [...hello];
const older = phone(computer(false));
await older.poll();
log = [...hello, asked("go on"), replied("7", "on")];
await older.poll();
eq([older.says(), older.have?.mark], [["say hello", "hello", "go on", "on"], undefined], "an older computer");

// "Show earlier": of a log that was rewound, only what it has now
log = [...hello, asked("delete the table"), replied("2", "deleted it")];
const scrolled = phone(computer(), 2);
await scrolled.poll();
eq(scrolled.says(), ["delete the table", "deleted it"], "the last page");
log = rewound;
await scrolled.earlier();
eq(scrolled.says(), undone, "Show earlier after a rewind");
await scrolled.poll();
eq(scrolled.says(), undone, "and the next read goes on from it");
// rewound to less than what "Show earlier" would start at: nothing there to show, so from the top
log = rewound;
const short = phone(computer(), 1);
await short.poll();
log = [...hello];
await short.earlier();
eq([short.says(), short.have?.total], [["hello"], 2], "a log that got shorter: from the top");

console.log("Claude Code chat items OK");
