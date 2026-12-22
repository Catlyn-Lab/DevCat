// `pnpm check:agent`: how a DevCat Agent chat's log and live events become what the chat shows
// (features/agent/model.ts), for the parts a long turn leans on: a step that's tried again, a
// summary that fails, a pause at the step limit, what DevCat told the agent itself.
// Runs under plain Node (type stripping): no node:* imports, no @types/node.
import { escape, nextPolicy, numberKey, tooSoon } from "./keys.ts";
import { ZERO, applyAll, approvalTitle, byRule, describe, fmtBytes, writing, alwaysAllow, hookLabel, itemsFromLog, planOutcome, planStart, retryLabel, toBlocks, whyAsks, type ChatView, type Item, type ToolItem, alwaysThinks } from "./model.ts";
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
