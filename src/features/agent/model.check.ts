// `pnpm check:agent`: how a DevCat Agent chat's log and live events become what the chat shows
// (features/agent/model.ts), for the parts a long turn leans on: a step that's tried again, a
// summary that fails, a pause at the step limit, what DevCat told the agent itself.
// Runs under plain Node (type stripping): no node:* imports, no @types/node.
import { escape, leftOver, nextPolicy, numberKey, settled, tooSoon } from "./keys.ts";
import { ZERO, applyAll, approvalTitle, byRule, describe, fmtBytes, writing, alwaysAllow, alwaysThinks, diffRows, hookLabel, itemsFromLog, lastLines, planOutcome, planStart, resultLine, retryLabel, shellsLabel, toBlocks, turnStart, whyAsks, type ChatView, type Item, type ToolItem } from "./model.ts";
import { asText, mention, mentionAt, mentionsIn, namedIn, shellCommand, without } from "./mentions.ts";
import { fuzzy } from "../files/fuzzy.ts";
import { allCommands, findModel, whatToDo } from "./slash.ts";
import type { AgentLiveEvent, AgentSessionEvent } from "../../lib/types.ts";

function eq(actual: unknown, expected: unknown, what: string) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}\n  expected ${e}\n  actual   ${a}`);
}

const chat = (): ChatView => ({ title: "", busy: false, error: null, items: [], usage: ZERO, context: null, contextTokens: 0 });
const usage = { input_tokens: 10, output_tokens: 2, cache_read_tokens: 0 };
/** What the chat shows, in a few words per item. */
const shape = (items: Item[]) => items.map((i) => (i.kind === "answer" ? `answer:${i.text}${i.streaming ? "…" : ""}` : i.kind === "tool" ? `tool:${i.name}:${i.status}` : i.kind === "retry" ? `retry:${i.attempt}/${i.of}` : i.kind === "compacted" ? `compacted:${i.state}${i.error ? `:${i.error}` : ""}` : i.kind === "end" ? `end:${i.end}` : i.kind));
const play = (events: AgentLiveEvent[]) => applyAll(chat(), events);

// --- a call the model is still writing: its path and size, until the whole call is there
{
  const write = (bytes: number, input = {}): AgentLiveEvent => ({ type: "toolInput", id: "w1", input, bytes, preview: "x" });
  const tool = (v: ChatView) => v.items.find((i) => i.kind === "tool") as ToolItem;
  let w = play([{ type: "turnStart", text: "write it" }, { type: "toolStart", id: "w1", name: "write" }, write(12)]);
  eq([describe("write", tool(w).progress!.input, "pending").target, writing(tool(w))], ["", null], "nothing to say yet");
  w = applyAll(w, [write(12_300, { path: "src/foo.ts" })]);
  eq([describe("write", tool(w).progress!.input, "pending").target, writing(tool(w))], ["src/foo.ts", "12 KB"], "the path and the size so far");
  eq(shape(applyAll(w, [{ type: "retry", attempt: 1, of: 4, reason: "429" }]).items), ["user", "retry:1/4"], "a step tried again takes the half-written call away");
  w = applyAll(w, [{ type: "step", content: [{ type: "tool_use", id: "w1", name: "write", input: { path: "src/foo.ts", content: "x" } }], usage }, write(20_000)]);
  eq([tool(w).progress, writing(tool(w))], [null, null], "whole: the row shows the lines, not the size");
  eq([fmtBytes(840), fmtBytes(1_500_000)], ["840 B", "1.4 MB"], "sizes");
}

// --- a running command: its last lines as they come, gone with the result; kept when it has none
{
  const tool = (v: ChatView) => v.items.find((i) => i.kind === "tool") as ToolItem;
  const call = { type: "tool_use", id: "s1", name: "shell", input: { command: "x" } } as const;
  const out = (chunk: string): AgentLiveEvent => ({ type: "toolProgress", id: "s1", chunk });
  let s = play([{ type: "turnStart", text: "run it" }, { type: "step", content: [call], usage }, out("too early\n"), { type: "toolCall", id: "s1", name: "shell", summary: "x", input: call.input }, out("1\n"), out("2\n3")]);
  eq(tool(s).live, "1\n2\n3", "pieces join up, from when it runs");
  eq(tool(applyAll(s, [out(Array.from({ length: 50 }, (_, n) => `\nline ${n}`).join(""))])).live?.split("\n").length, 21, "only the last lines are kept");
  eq([lastLines("a\r\nb"), lastLines("10%\r20%\r30%"), lastLines("done\r"), lastLines("\x1b[32mok\x1b[0m")], ["a\nb", "30%", "done\r", "ok"], "a progress bar as it is now, no color codes");
  eq([tool(applyAll(s, [{ type: "turnEnd", end: "error", error: "x", usage, title: "", elapsedMs: 1 }])).output, tool(applyAll(s, [{ type: "toolResult", id: "s1", content: "1\n2\nStopped by the user.", is_error: true }])).live ?? null], ["1\n2\n3", null], "what it printed stays when the turn ends without its result");
  s = applyAll(s, [{ type: "toolResult", id: "s1", content: "1\n2\n3", is_error: false }, out("late")]);
  eq([tool(s).output, tool(s).live ?? null], ["1\n2\n3", null], "done: the result, nothing live");
}

// --- a step that's tried again: what it streamed is void, and comes again
const start: AgentLiveEvent[] = [
  { type: "turnStart", text: "fix it" },
  { type: "text", text: "Let me " },
  { type: "toolStart", id: "t1", name: "read" },
];
let c = play([...start, { type: "retry", attempt: 1, of: 4, reason: "the connection closed before the model finished its answer" }]);
eq(shape(c.items), ["user", "retry:1/4"], "the half-written answer and the call that only started go, and the chat says why");
c = applyAll(c, [{ type: "retry", attempt: 2, of: 4, reason: "model provider: 529 Overloaded" }]);
eq(shape(c.items), ["user", "retry:2/4"], "one note, with the latest try");
c = applyAll(c, [
  { type: "text", text: "Let me look." },
  { type: "toolStart", id: "t2", name: "read" },
  { type: "step", content: [{ type: "text", text: "Let me look." }, { type: "tool_use", id: "t2", name: "read", input: { path: "a.txt" } }], usage },
]);
eq(shape(c.items), ["user", "answer:Let me look.", "tool:read:pending"], "it came through: the answer once, and the note is gone");
// a retry before anything was streamed takes nothing away, and earlier steps are never touched
c = applyAll(c, [{ type: "toolCall", id: "t2", name: "read", summary: "a.txt", input: { path: "a.txt" } }, { type: "toolResult", id: "t2", content: "x", is_error: false }, { type: "retry", attempt: 1, of: 4, reason: "model provider: 503 busy" }]);
eq(shape(c.items), ["user", "answer:Let me look.", "tool:read:done", "retry:1/4"], "what finished before stays");
c = applyAll(c, [{ type: "turnEnd", end: "error", error: "model provider: 503 busy", usage, title: "fix it", elapsedMs: 1000 }]);
eq(shape(c.items), ["user", "answer:Let me look.", "tool:read:done", "end:error"], "a turn that ends takes the note with it");
// while it's the last thing that happened it shows under the folded steps, like a step in progress
const blocks = toBlocks(play([...start.slice(0, 1), { type: "toolStart", id: "a", name: "glob" }, { type: "step", content: [{ type: "tool_use", id: "a", name: "glob", input: {} }], usage }, { type: "retry", attempt: 1, of: 4, reason: "x" }]).items);
eq(blocks.map((b) => (b.kind === "steps" ? b.items.map((i) => i.kind) : b.item.kind)), ["user", ["tool", "retry"]], "the note folds in with the steps");

// a message sent while the step streamed waits at the end: what's void before it still goes
c = play([...start, { type: "queued", text: "also the docs" }, { type: "retry", attempt: 1, of: 4, reason: "x" }, { type: "text", text: "Let me look." }, { type: "step", content: [{ type: "text", text: "Let me look." }], usage }]);
eq(shape(c.items), ["user", "user", "answer:Let me look."], "one answer, finished, and no call left pending");

eq([retryLabel("model provider: 429 rate limited"), retryLabel("model provider: 529 Overloaded"), retryLabel("the connection closed before the model finished its answer"), retryLabel("error decoding response body")],
  ["The provider is rate-limiting", "The provider is busy", "The connection to the model broke", "The connection to the model broke"], "why it's tried again, in a few words");

// --- a summary that fails in the middle of a turn: said at once, and the turn goes on
c = play([{ type: "turnStart", text: "go" }, { type: "compacting", tokens_before: 900 }, { type: "compactFailed", message: "model provider: 500 boom" }, { type: "text", text: "Going on." }]);
eq(shape(c.items), ["user", "compacted:failed:model provider: 500 boom", "answer:Going on.…"], "the row stops spinning and says why");
eq(c.busy, true, "the turn is still running");
c = play([{ type: "turnStart", text: "go" }, { type: "compacting", tokens_before: 900 }, { type: "compacted", summary: "S", tokens_before: 900, usage }]);
eq(shape(c.items), ["user", "compacted:done"], "a summary that works is as before");

// --- the log of a chat opened again
const log: AgentSessionEvent[] = [
  { event: "user", text: "port it" },
  { event: "assistant", content: [{ type: "text", text: "Working on it" }], model: "m", usage },
  { event: "user", text: "Your message was cut off at the output limit. Go on exactly where it stopped, without repeating what you already wrote.", hook: "DevCat" },
  { event: "assistant", content: [{ type: "text", text: "…done so far." }], model: "m", usage },
  { event: "interrupted", reason: "Stopped after 200 steps" },
  { event: "user", text: "continue" },
  { event: "interrupted", reason: "Stopped by the user" },
  { event: "user", text: "again" },
  { event: "interrupted", reason: "model provider: 500 boom" },
] as AgentSessionEvent[];
const items = itemsFromLog(log);
eq(shape(items), ["user", "answer:Working on it", "hook", "answer:…done so far.", "end:stepLimit", "user", "end:stopped", "user", "end:error"], "a pause at the step limit reads as a pause, not as an error");
eq(items.filter((i) => i.kind === "end").map((i) => (i.kind === "end" ? i.error : "")), [null, null, "model provider: 500 boom"], "only a failure carries an error");
eq([hookLabel("DevCat"), hookLabel("Stop")], ["DevCat told the agent", "Stop hook"], "what DevCat told the agent isn't a hook of the user's");

// "Always allow": a command by its first words (the harness's rule), never all commands
const always = (name: string, more: object, here = true) => {
  const a = alwaysAllow(name, { toolUseId: "t", tool: name, kind: "exec", summary: "", input: {}, ...more }, here);
  return a && `${a.what} ${a.where} -> ${a.decision.decision}`;
};
const npm = { always: { rules: ["Bash(npm test:*)"], saves: true } };
eq(always("shell", npm), "npm test … in this project -> allow-rule", "kept for the project");
eq(always("shell", npm, false), "npm test … in this chat -> allow-for-session", "a phone allows for the chat only");
eq(always("shell", { always: { rules: ["Bash(rm -rf x)", "Bash(git status:*)"], saves: false } }), "rm -rf x, git status … in this chat -> allow-for-session", "a chain names each command");
eq(alwaysAllow("shell", { toolUseId: "t", tool: "shell", kind: "exec", summary: "", input: {}, always: { rules: ["Bash(cargo check:*)", "Bash(rm -rf a, b)"], saves: true } }, true)?.parts, ["cargo check …", "rm -rf a, b"], "every rule is there to be shown, each by itself");
eq(whyAsks("it can't be checked against your deny rules"), "Asks in every mode because it can't be checked against your deny rules.", "a sentence");
eq([always("shell", {}), always("git", {}), always("shell", { ...npm, warning: "w" }), always("shell", { ...npm, rule: "r" })], [null, null, null, null], "not offered where no rule covers it, or it must ask each time");
eq(always("edit", {}), "edits in this chat -> allow-for-session", "edits stay for the chat");

const ruled = applyAll({ ...chat(), items: [{ kind: "tool", key: "t1", id: "t1", name: "shell", input: { command: "rm x" }, status: "pending", output: "", request: null }] }, [{ type: "toolResult", id: "t1", content: "Not run: the user's permission rule `Bash(rm:*)` refuses it.", is_error: true }]).items[0];
eq(ruled.kind === "tool" && [ruled.status, byRule(ruled.output)], ["denied", true], "a call a rule refuses reads as refused, not as failed");

// the keyboard (keys.ts)
const key = (k: string, more: object = {}) => ({ key: k, shiftKey: false, ctrlKey: false, altKey: false, metaKey: false, ...more });
eq((["plan", "ask", "auto-edit", "bypass"] as const).map(nextPolicy), ["ask", "auto-edit", "plan", "plan"], "Shift+Tab never goes to full access");
eq([numberKey(key("2"), 3, false), numberKey(key("4"), 3, false), numberKey(key("0"), 3, false), numberKey(key("2"), 3, true), numberKey(key("2", { metaKey: true }), 3, false), numberKey(key("2", { shiftKey: true }), 3, false), numberKey(key("2", { isComposing: true }), 3, false)],
  [1, null, null, null, null, 1, null], "a number picks an option that's there, never while typing, composing or with a modifier");
// two quick presses: the second is for the card before, not for the one that came up meanwhile
eq(["1", "3", "Enter", " ", "Escape"].map((k) => [tooSoon(key(k), 1_000, 1_200), tooSoon(key(k), 1_000, 1_500)]), Array(5).fill([true, false]), "a card that just came up doesn't take an answer");
eq([tooSoon(key("a"), 1_000, 1_200), tooSoon(key("Tab"), 1_000, 1_200), tooSoon(key("1", { metaKey: true }), 1_000, 1_200), tooSoon(key("Enter", { ctrlKey: true }), 1_000, 1_200)], [false, false, false, true], "typing, moving and shortcuts go on; Enter presses the button with any modifier");
// nor does the press that opened a confirm or a list answer it, held down or pressed again at once
eq([leftOver(key("Enter"), 1_000, 1_120), leftOver(key("Enter", { repeat: true }), 1_000, 5_000), leftOver(key(" ", { repeat: true }), 1_000, 5_000), leftOver(key("Enter"), 1_000, 1_500), leftOver(key("Tab", { repeat: true }), 1_000, 5_000)],
  [true, true, true, false, false], "a second Enter doesn't confirm /clear, /resume or /model");
eq([settled(null, 9_000), settled(1_000, 1_000), settled(1_000, 1_499), settled(1_000, 1_500)], [false, false, false, true], "a yes counts only once its question could be seen");
const esc = (chat: { busy: boolean; empty: boolean; waiting?: boolean }, last: number, now: number, more: object = {}) => escape(key("Escape", more), chat, last, now);
eq(esc({ busy: true, empty: false }, 0, 1_000), { act: "stop", last: 0 }, "Esc stops the agent, whatever is written");
eq([esc({ busy: true, empty: true, waiting: true }, 0, 1).act, esc({ busy: true, empty: false, waiting: true }, 0, 1).act], ["deny", "deny"], "with a card waiting, Esc refuses that call and the turn goes on");
eq(esc({ busy: false, empty: true }, 0, 1_000), { act: null, last: 1_000 }, "one Esc does nothing when idle");
eq(esc({ busy: false, empty: true }, 1_000, 1_500), { act: "back", last: 0 }, "the second one goes back");
eq(esc({ busy: false, empty: true }, 1_000, 1_700), { act: null, last: 1_700 }, "too late: it's a first one again");
eq(esc({ busy: false, empty: false }, 1_000, 1_100), { act: null, last: 0 }, "not with something written");
eq([esc({ busy: true, empty: true }, 0, 1, { isComposing: true }).act, esc({ busy: true, empty: true }, 0, 1, { keyCode: 229 }).act, esc({ busy: true, empty: true }, 0, 1, { repeat: true }).act], [null, null, null], "the input method keeps its Esc, and a held key counts once");

// --- a plan (plan_ready): the card while it waits, what became of it after, also from the log
{
  const plan = "## Add a cache\n1. Edit orders.ts";
  const started = "The user started the plan. Plan mode is off. Edits in the project run without asking; commands still ask. Carry the plan out now, from its first step, without repeating it.";
  const asked = "The user started the plan. Plan mode is off. The user is asked before each edit and command. Carry the plan out now, from its first step, without repeating it.";
  const tool = (v: ChatView) => v.items.find((i) => i.kind === "tool") as ToolItem;
  const waiting = applyAll({ ...chat(), policy: "plan" }, [
    { type: "turnStart", text: "plan it" },
    { type: "toolStart", id: "p1", name: "plan_ready" },
    { type: "step", content: [{ type: "tool_use", id: "p1", name: "plan_ready", input: { plan } }], usage },
    { type: "toolCall", id: "p1", name: "plan_ready", summary: "Add a cache", input: { plan } },
    { type: "plan", plan: { toolUseId: "p1", plan } },
  ]);
  eq([shape(waiting.items), tool(waiting).input?.plan], [["user", "tool:plan_ready:plan"], plan], "the plan waits, after its call");
  eq(toBlocks(applyAll(waiting, [{ type: "toolStart", id: "r", name: "read" }]).items).map((b) => b.kind), ["item", "item", "item"], "a plan isn't folded into the steps");
  const end: AgentLiveEvent = { type: "toolResult", id: "p1", content: started, is_error: false };
  const go = applyAll(waiting, [end]);
  eq([tool(go).status, go.policy, planStart(go.items, end)], ["done", "auto-edit", "auto-edit"], "started elsewhere: the chip on Plan follows");
  eq(applyAll({ ...waiting, policy: "bypass" }, [end]).policy, "bypass", "a chip the user moved stays");
  eq(planStart([], end), null, "only a plan's own result switches the mode");
  eq(shape(applyAll(waiting, [{ type: "turnEnd", end: "stopped", error: null, usage, title: "t", elapsedMs: 1 }]).items), ["user", "tool:plan_ready:error", "end:stopped"], "stopped: nothing waits");
  eq([planOutcome(asked), planOutcome("The user wants to keep planning. What they said: smaller\nsteps\n\nRevise the plan with that and call `plan_ready` again."), planOutcome("The user wants to keep planning. They didn't say what to change: ask them."), planOutcome("Not answered: stopped by the user.")],
    [{ started: "ask" }, { kept: "smaller\nsteps" }, { kept: "" }, null], "what became of it");
  const log = itemsFromLog([
    { event: "user", text: "plan it" },
    { event: "assistant", model: "m", usage, content: [{ type: "tool_use", id: "p1", name: "plan_ready", input: { plan } }] },
    { event: "tool_results", results: [{ type: "tool_result", tool_use_id: "p1", content: started }] },
  ]);
  eq([shape(log), describe("plan_ready", null, "pending").verb], [["user", "tool:plan_ready:done"], "Writing the plan"], "a saved chat shows the settled plan");
  eq(approvalTitle("web_search", "fetch", { query: "q" }), "Search the web?", "a web search isn't a page fetch");
}

// --- the turn that's running shows each step; a finished one folds; a message sent meanwhile starts no turn
{
  const use = (id: string, name = "read") => ({ type: "tool_use" as const, id, name, input: { path: "a.ts" } });
  const ran = (id: string, is_error = false): AgentLiveEvent[] => [{ type: "toolCall", id, name: "read", summary: "", input: { path: "a.ts" } }, { type: "toolResult", id, content: "     1\tx", is_error }];
  const turn = [{ type: "turnStart", text: "go" }, { type: "step", content: [use("1"), use("2")], usage }, ...ran("1"), ...ran("2")] as AgentLiveEvent[];
  let v = play([...turn, { type: "turnEnd", end: "answered", error: null, usage, title: "", elapsedMs: 1 }]);
  eq(toBlocks(v.items, Infinity).map((b) => b.kind), ["item", "steps", "item"], "a finished turn folds");
  v = applyAll(v, [{ type: "turnStart", text: "again" }, { type: "step", content: [use("3"), use("4")], usage }, ...ran("3"), { type: "queued", text: "also this" }]);
  eq(turnStart(v.items), 4, "one that waits isn't the start of the turn");
  eq(toBlocks(v.items, turnStart(v.items)).map((b) => b.kind), ["item", "steps", "item", "item", "item", "item", "item"], "each step of the running turn on its own, the one before folded");
  v = applyAll(v, [...ran("4"), { type: "userMessage", text: "also this" }]);
  eq(turnStart(v.items), 4, "nor is it once it's read");
  eq(toBlocks(v.items).map((b) => b.kind), ["item", "steps", "item", "item", "steps", "item"], "compact: both fold");
}

// --- what came of a step
{
  const line = (name: string, output: string, input: Record<string, unknown> = {}, status: ToolItem["status"] = "done") => resultLine({ kind: "tool", key: "k", id: "i", name, input, status, output, request: null });
  const cases: [string, string][] = [
    [line("read", "     1\ta\n     2\tb"), "2 lines"],
    [line("read", "    10\ta\n    11\tb\n\n(showing lines 10-11 of 1200: 2 lines asked for; use offset 12 to continue)"), "Lines 10–11 of 1200"],
    [line("read", "src/\nREADME.md"), "2 entries"],
    [line("read", "(empty file)"), "Empty file"],
    [line("glob", "a.ts\nb.ts\n(and 40 more; narrow the pattern)"), "Found 42 files"],
    [line("grep", "No matches."), "No matches"],
    [line("grep", "a.ts:1: x\na.ts-2- y\nb.ts:9: x"), "2 matches"],
    [line("grep", "a.ts:1: x\n(1240 matches in all; showing the first 1)"), "1,240 matches"],
    [line("grep", "a.ts: 3\nb.ts: 1", { output_mode: "count" }), "4 matches in 2 files"],
    [line("shell", "building\nDone in 2s"), "Done in 2s"],
    [line("shell", "(no output)"), "No output"],
    [line("shell", "x\nerror: no such file\n(exit code 2)", {}, "error"), "Exit 2 · error: no such file"],
    [line("shell", "(exit code 1)", {}, "error"), "Exit 1"],
    [line("db_query", "id\n1\n(1 row, 12 ms)"), "1 row, 12 ms"],
    [line("db_query", "id\n(500 rows, the first 20 shown because the answer was getting long: write (all), 3 ms)"), "500 rows, 3 ms"],
    [line("edit", "Edited a.ts (1 replacement)."), ""],
    [line("edit", "`old_string` isn't in the file.", {}, "error"), "`old_string` isn't in the file."],
    [line("shell", "x", {}, "running"), ""],
  ];
  eq(cases.map((c) => c[0]), cases.map((c) => c[1]), "result lines");
}

// --- a diff: the lines that stay, and what's counted
{
  const flat = (a: string, b: string) => diffRows(a, b).map(([s, t]) => s + t);
  eq(flat("a\nb\nc\nd", "a\nB\nc\nnew\nd"), [" a", "-b", "+B", " c", "+new", " d"], "only what changed is marked");
  eq([flat("", "x\ny"), flat("x\n", ""), flat("same", "same")], [["+x", "+y"], ["-x"], [" same"]], "all new, all gone, nothing");
  const d = describe("edit", { path: "a", edits: [{ old_string: "a\nb", new_string: "a\nc\nd" }, { old_string: "x", new_string: "" }] }, "done");
  eq([d.plus, d.minus], [2, 2], "what stays isn't counted");
  const big = Array.from({ length: 3000 }, (_, n) => `l${n}`).join("\n");
  eq(diffRows(big, big.replace(/l/g, "m")).length, 6000, "a huge one isn't compared line by line");
}

// --- slash commands: which there are, what runs here, and what's sent
{
  const folder = [{ name: "review", description: "Ours", argumentHint: "<file>", skill: false }, { name: "deploy", description: "Ship it", argumentHint: "", skill: true }];
  const all = allCommands(folder, false), ghost = allCommands([], true);
  const idle = { busy: false, ghost: false }, busy = { busy: true, ghost: false };
  eq(all.slice(0, 3).map((c) => c.name), ["clear", "compact", "model"], "DevCat's own first");
  eq(all.filter((c) => c.name === "review").map((c) => [c.description, c.replaces ?? false]), [["Ours", true]], "the folder's of the same name wins, once, and says so");
  eq(all[all.length - 1].name, "deploy", "then the folder's");
  eq(ghost.map((c) => c.name).filter((n) => ["resume", "memory", "init", "review"].includes(n)), [], "a ghost chat has none of these");
  eq([whatToDo("/clear", all, idle), whatToDo("/model sonnet 5 ", all, idle), whatToDo("/cost", all, busy)], [{ run: "clear", args: "" }, { run: "model", args: "sonnet 5" }, { run: "cost", args: "" }], "run in the window");
  for (const t of ["/init", "/review a.ts", "/compact keep the plan", "/deploy", "/etc/hosts is wrong", "/unknown", "what does /clear do?"]) eq(whatToDo(t, all, idle), { send: true }, `${t} is sent`);
  eq(["/clear", "/resume", "/rewind", "/compact"].map((t) => "refuse" in whatToDo(t, all, busy)), [true, true, true, true], "not while it works");
  eq(whatToDo("/init", all, busy), { send: true }, "a message can wait for its turn");
  eq(["/resume", "/memory", "/init", "/review"].map((t) => "refuse" in whatToDo(t, ghost, { busy: false, ghost: true })), [true, true, true, true], "typed in a ghost chat: says so");
  eq("refuse" in whatToDo("/clear the cache in redis", all, idle), true, "a sentence doesn't clear the chat");
  eq(whatToDo("/clear", allCommands([{ name: "clear", description: "", argumentHint: "", skill: false }], false), busy), { send: true }, "the user's own /clear is a message");
  const ids = ["claude-sonnet-5", "claude-opus-5", "claude-opus-5-fast"];
  eq([findModel("sonnet", ids), findModel("claude-opus-5", ids), findModel("opus", ids), findModel("gpt", ids)], ["claude-sonnet-5", "claude-opus-5", null, null], "a model by a part of its name, when only one has it");
}

// --- @path: when the list of files shows, and what a message names
{
  const at = (t: string) => mentionAt(t, t.length)?.query ?? null;
  eq([at("@"), at("look at @REA"), at("(@src/ca"), at("a\n@b"), at('@"release no')], ["", "REA", "src/ca", "b", "release no"], "a mention being written");
  eq([at("me@example.com"), at("@a.ts then"), at("run `npx @scope"), at("```ts\n@Inject"), at('@"a b"')], [null, null, null, null, null], "not in a word, after it, in code, or when it's done");
  eq(at("```\n@x\n```\n@REA"), "REA", "after a code block");
  eq(at("it costs `5` @REA"), "REA", "after inline code");
  eq(mentionAt("see @src/a.ts now", 8), { start: 4, query: "src" }, "the cursor decides");
  const known = new Set(["README.md", "src/", "src/a.ts", "docs/release notes.md"]);
  const named = (t: string) => mentionsIn(t, (p) => known.has(p));
  eq(named("summarize @README.md, @src and (@src/a.ts). @README.md again"), ["README.md", "src", "src/a.ts"], "files and folders, once each, without what ends the sentence");
  eq(named("read @\"docs/release notes.md\" and @./src/a.ts"), ["docs/release notes.md", "src/a.ts"], "with a space; with ./");
  eq(named("write to me@README.md, `@README.md`, @someone\n```\n@README.md\n```"), [], "not in a word or code, nor what isn't there");
  eq([mention("a/b.ts"), mention("a b.ts")], ["@a/b.ts", '@"a b.ts"'], "how a path is written");
  eq([fuzzy("rea", "README.md") !== null, fuzzy("rea", "src/a.ts")], [true, null], "@REA finds README.md");
}

// --- !command: only first, and not a Markdown picture
{
  eq(["!git status", "! ls ", "!", "say !ls", " !ls", "![a](b.png)", "![ -f x ] && echo y"].map(shellCommand), ["git status", "ls", "", null, null, null, "[ -f x ] && echo y"], "what's a command");
  // live and from the log it's the same step, never folded, and shown as the user's
  const before: Item[] = itemsFromLog([{ event: "user", text: "hi" }, { event: "assistant", content: [{ type: "text", text: "Hello." }], usage: ZERO }] as unknown as AgentSessionEvent[]);
  const view = { items: before, busy: false, error: null } as unknown as ChatView;
  const events = [
    { type: "userCommand", id: "user-1", command: "git status" }, { type: "toolCall", id: "user-1", name: "shell", summary: "git status", input: { command: "git status" } },
    { type: "toolProgress", id: "user-1", chunk: "clean" },
  ] as AgentLiveEvent[];
  const during = { ...view, ...applyAll(view, events) } as ChatView;
  const run = during.items[during.items.length - 1] as ToolItem;
  eq([during.busy, run.mine, run.status, run.live], [true, true, "running", "clean"], "it runs");
  eq(turnStart(during.items) < during.items.length - 1, true, "the step is in progress");
  const after = applyAll(during, [{ type: "toolResult", id: "user-1", content: "clean", is_error: false }, { type: "userCommandEnd", error: null }] as AgentLiveEvent[]);
  const done = after.items![after.items!.length - 1] as ToolItem;
  eq([after.busy, done.status, done.output], [false, "done", "clean"], "it's done");
  const cut = applyAll(during, [{ type: "userCommandEnd", error: "disk full" }] as AgentLiveEvent[]);
  eq([(cut.items![cut.items!.length - 1] as ToolItem).status, cut.error], ["error", "disk full"], "an end without a result leaves no spinner");
  const told = "The user ran this command themselves in the chat's folder (you didn't). What it printed:\n";
  const log = (out: string) => itemsFromLog([{ event: "user", text: "!git status", hook: "Shell", context: [told + out] }] as AgentSessionEvent[])[0] as ToolItem;
  eq(["clean", "x\n(exit code 1)", "Not run: the user's permission rule `x` refuses it.", "The user declined this call."].map((o) => [log(o).status, log(o).output === o, log(o).mine]),
    [["done", true, true], ["error", true, true], ["denied", true, true], ["denied", true, true]], "read back from the log");
  eq(toBlocks(after.items!).map((b) => b.kind), ["item", "item", "item"], "not folded");
}

// --- what a stopped turn didn't read, back in the chat box: no command, and no files for a phone's
{
  const end = { type: "turnEnd", end: "stopped", error: null, usage, title: "t", elapsedMs: 1, unsent: ["!rm -rf @key", "see @README.md, please", "look at @src/a.ts"] } as AgentLiveEvent;
  const c = play([{ type: "turnStart", text: "go" }, { type: "queued", text: "!rm -rf @key" }, { type: "queued", text: "see @README.md, please" }, { type: "queued", text: "look at @src/a.ts", here: true }, end]);
  eq(c.draftElsewhere, "!rm -rf @key\n\nsee @README.md, please", "what came from elsewhere");
  eq([shellCommand(asText(c.draft!)), asText(c.draft!).trim(), asText("hello")], [null, c.draft, "hello"], "put back as text");
  eq(mentionsIn(c.draft!, without(namedIn(c.draftElsewhere!), () => true)), ["src/a.ts"], "only what was written here names files");
  eq(play([{ type: "turnStart", text: "go" }, { type: "queued", text: "mine", here: true }, { ...end, unsent: ["mine"] } as AgentLiveEvent]).draftElsewhere, null, "one's own");
}

// --- commands in the background
{
  const sh = (id: string, state: "running" | "ended" | "stopped", code: number | null = null) => ({ id, command: "pnpm dev", startedMs: 1, endedMs: state === "running" ? null : 2, state, code });
  const view = { items: [], busy: false, error: null } as unknown as ChatView;
  eq(applyAll(view, [{ type: "shells", shells: [sh("job_1", "running")] }, { type: "shells", shells: [sh("job_1", "stopped")] }]).shells?.map((s) => s.state), ["stopped"], "the last list counts");
  eq([[sh("1", "running"), sh("2", "ended", 1)], [sh("1", "running"), sh("2", "running")], [sh("1", "ended", 1)], [sh("1", "stopped")]].map(shellsLabel), ["1 running", "2 running", "Background command ended", "Background command stopped"], "the chip");
  eq([describe("shell", { command: "pnpm dev", background: true }, "done").verb, describe("shell", { command: "ls" }, "done").verb, describe("shell_stop", { id: "job_1" }, "done").verb], ["Started in the background", "Ran", "Stopped"], "the steps");
  eq([approvalTitle("shell", "exec", { command: "x", background: true }).startsWith("Run this command in the background?"), approvalTitle("shell", "exec", { command: "x" })], [true, "Run this command?"], "the card says it goes on");
}

// --- images a call brought: under that call, live and from the saved log
{
  const png = (data: string) => ({ type: "image" as const, media_type: "image/png", data });
  const tools = (v: { items: Item[] }) => v.items.filter((i): i is ToolItem => i.kind === "tool");
  const live = play([{ type: "turnStart", text: "look" }, { type: "toolStart", id: "s", name: "mcp__browser__take_screenshot" }, { type: "toolStart", id: "r", name: "read" }, { type: "toolResult", id: "s", content: "[image 1×1 png]", is_error: false, images: [png("AAAA")] }, { type: "toolResult", id: "r", content: "x", is_error: false }]);
  eq(tools(live).map((t) => t.images ?? null), [["data:image/png;base64,AAAA"], null], "live: under the call that brought it");
  // a later model that can't see takes a new picture: only that one is marked
  const later = applyAll(live, [{ type: "toolStart", id: "n", name: "shot" }, { type: "toolResult", id: "n", content: "x", is_error: false, images: [png("BBBB")] }]);
  const blind = applyAll(later, [{ type: "imagesRefused", calls: ["n"], blind: true }]);
  eq([tools(blind).map((t) => !!t.unseen), shape(blind.items).slice(-1)[0]], [[false, false, true], "hook"], "a model that can't see them: said, and only the new thumbnail no longer claims it did");
  const saved = itemsFromLog([
    { event: "assistant", model: "m", usage, content: [{ type: "tool_use", id: "a", name: "shot", input: {} }] },
    { event: "tool_results", results: [{ type: "tool_result", tool_use_id: "a", content: "x" }, png("AAAA")], image_of: ["a"] },
    { event: "assistant", model: "m", usage, content: [{ type: "tool_use", id: "b", name: "shot", input: {} }] },
    { event: "tool_results", results: [{ type: "tool_result", tool_use_id: "b", content: "x" }, png("BBBB")], image_of: ["b"] },
    { event: "images_unseen", calls: ["b"], blind: false },
  ]);
  eq([tools({ items: saved }).map((t) => !!t.unseen), saved.filter((i) => i.kind === "hook").map((i) => i.kind === "hook" && i.text.startsWith("The provider refused"))], [[false, true], [true]], "a reopened chat says the same");
  const log = itemsFromLog([
    { event: "assistant", model: "m", usage, content: [{ type: "tool_use", id: "r", name: "read", input: {} }, { type: "tool_use", id: "s", name: "shot", input: {} }] },
    { event: "tool_results", results: [{ type: "tool_result", tool_use_id: "r", content: "x" }, { type: "tool_result", tool_use_id: "s", content: "two" }, png("AAAA"), png("BBBB")], image_of: ["s", "s"] },
  ]);
  eq(tools({ items: log }).map((t) => t.images ?? null), [null, ["data:image/png;base64,AAAA", "data:image/png;base64,BBBB"]], "a saved chat shows them again");
  const old = itemsFromLog([
    { event: "assistant", model: "m", usage, content: [{ type: "tool_use", id: "s", name: "shot", input: {} }] },
    { event: "tool_results", results: [{ type: "tool_result", tool_use_id: "s", content: "x" }, png("AAAA")] },
  ]);
  eq(tools({ items: old }).map((t) => t.images ?? null), [null], "an older log doesn't say which call: it still opens");
}

// --- no "Thinking off" for a model that always thinks
eq(["claude-opus-5-5", "claude-sonnet-5-6", "anthropic/claude-opus-5.6", "claude-fable-5-2", "claude-mythos-5-1", "claude-sonnet-6"].map(alwaysThinks), [true, true, true, true, true, true], "these always think");
eq(["claude-sonnet-5-5", "claude-opus-5", "claude-sonnet-4-20250514", "claude-haiku-5-5", "claude-sonnet-4-6", "glm-5.3", "kimi-k3"].map(alwaysThinks), [false, false, false, false, false, false, false], "these can be asked not to");

console.log("agent model: ok");
