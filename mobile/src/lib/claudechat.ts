// Claude Code as a chat on the phone: how Claude Code's stream-json messages (a live run, see
// src-tauri/src/claude/runner.rs and remote/claude_chat.rs) and its transcript entries (a resumed
// session's history) become the items the DevCat Agent chat draws (src/features/agent/model.ts).
// Claude Code's tools get the DevCat Agent's names where they do the same thing (Bash → shell,
// Read → read…), so the rows, folded steps and edited-files list read the same.
// No runtime imports but steptime.ts: `pnpm mobile:check-claude` runs claudechat.check.ts with plain node.
import type { HelperStep, Item, ToolItem } from "../../../src/features/agent/model";
import { stepSince } from "./steptime.ts";

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj | null => (v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : null);
const str = (v: unknown) => (typeof v === "string" ? v : "");
const num = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const arr = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);

/** A permission prompt waiting for an answer (`can_use_tool`). */
export interface ClaudeAsk {
  requestId: string;
  /** Claude Code's own tool name (Bash, Edit, AskUserQuestion, ExitPlanMode…). */
  tool: string;
  input: Obj;
  toolUseId: string | null;
  /** Rules Claude Code offers to save with "always allow" (sent back as they are). */
  suggestions: unknown[];
  /** Why it asks (a path outside the project…), when Claude Code says. */
  reason: string | null;
}

export interface ClaudeChatState {
  items: Item[];
  busy: boolean;
  sessionId: string | null;
  model: string;
  mode: string;
  asks: ClaudeAsk[];
  /** Input tokens of the last model call (with the cache): how full the context is. */
  contextTokens: number;
  costUsd: number;
  /** The run ended (stopped, or Claude Code exited); `error` when it failed. */
  ended: { error: string | null } | null;
  /** When the run's program was started, by the computer's clock; null: not told. */
  startedAt: number | null;
  /** Set when the user interrupted: the turn's end reads "Stopped". */
  interrupted: boolean;
  /** Streaming: the message being written and its blocks (index → item key). */
  streamMsg: string | null;
  streamBlocks: Record<number, string>;
  /** Answer items per message id, and how many of them the full message has filled in. */
  answers: Record<string, string[]>;
  filled: Record<string, number>;
}

export const emptyChat = (): ClaudeChatState => ({
  items: [], busy: false, sessionId: null, model: "", mode: "default", asks: [], contextTokens: 0, costUsd: 0, ended: null, startedAt: null, interrupted: false,
  streamMsg: null, streamBlocks: {}, answers: {}, filled: {},
});

let seq = 0;
const key = (p = "c") => `${p}${++seq}`;

/** A Claude Code tool call as the DevCat Agent's: the name and input its rows understand. */
export function asAgentTool(name: string, input: Obj): { name: string; input: Obj } {
  const path = str(input.file_path) || str(input.notebook_path) || str(input.path);
  switch (name) {
    case "Bash": return { name: "shell", input: { command: str(input.command), description: str(input.description) } };
    case "Read": return { name: "read", input: { path } };
    case "Write": return { name: "write", input: { path, content: str(input.content) } };
    case "Edit": return { name: "edit", input: { path, old_string: str(input.old_string), new_string: str(input.new_string) } };
    case "MultiEdit": return { name: "edit", input: { path, edits: arr(input.edits) } };
    case "NotebookEdit": return { name: "edit", input: { path, old_string: "", new_string: str(input.new_source) } };
    case "Glob": return { name: "glob", input: { pattern: str(input.pattern) } };
    case "Grep": return { name: "grep", input: { pattern: str(input.pattern) } };
    case "WebFetch": return { name: "web_fetch", input: { url: str(input.url) } };
    case "WebSearch": return { name: "web_search", input: { query: str(input.query) } };
    case "TodoWrite": return { name: "todo_write", input: { todos: arr(input.todos) } };
    case "Task":
    case "Agent": return { name: "subagent", input: { description: str(input.description), prompt: str(input.prompt) } };
    case "AskUserQuestion": return { name: "ask_user", input: { question: str(obj(arr(input.questions)[0])?.question) } };
    case "ExitPlanMode": return { name: "exit_plan", input: { plan: str(input.plan) } };
    default: return { name, input };
  }
}

/** The text of a tool result (`content` is text, or text and image blocks). */
function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  return arr(content).map((b) => (obj(b)?.type === "text" ? str(obj(b)!.text) : obj(b)?.type === "image" ? "[image]" : "")).filter(Boolean).join("\n");
}

/** The user's own words in a text: pasted text without its tags, a `!` command as it was typed, and
 *  nothing for what Claude Code writes itself (`<command-name>`, reminders, task notifications). */
function ownWords(raw: string): string {
  const text = raw.replace(/<\/?pasted_content\b[^>]*>\n?/g, "").trim();
  if (!text.startsWith("<")) return text;
  const shell = /^<bash-input>([\s\S]*?)<\/bash-input>/.exec(text);
  return shell ? `! ${shell[1].trim()}` : "";
}

/** What a user message says, without Claude Code's own wrappers. */
function userText(content: unknown, /** Another agent's message (`ai_transcript`): the words as typed. */ plain: boolean): { text: string; images: number } {
  const words = plain ? (s: string) => s.trim() : ownWords;
  if (typeof content === "string") return { text: words(content), images: 0 };
  let images = 0;
  const parts: string[] = [];
  for (const b of arr(content)) {
    const o = obj(b);
    if (o?.type === "image") images++;
    else if (o?.type === "text") parts.push(words(str(o.text)));
  }
  return { text: parts.filter(Boolean).join("\n").trim(), images };
}

const findTool = (items: Item[], id: string) => items.findIndex((i) => i.kind === "tool" && i.id === id);

function setItem(c: ClaudeChatState, n: number, it: Item) {
  c.items = c.items.slice();
  c.items[n] = it;
}

/** Add an assistant message's blocks (live or from the transcript). */
function addAssistant(c: ClaudeChatState, m: Obj, parent: string | null, at?: unknown) {
  const msgId = str(m.id) || key("m");
  const blocks = arr(m.content).map(obj).filter((b): b is Obj => !!b);
  if (parent) {
    // a helper's steps (Task): under its card, as the DevCat Agent shows its helpers
    const n = findTool(c.items, parent);
    if (n < 0) return;
    const t = c.items[n] as ToolItem;
    const steps: HelperStep[] = blocks.filter((b) => b.type === "tool_use").map((b) => asAgentTool(str(b.name), obj(b.input) ?? {}));
    if (steps.length) setItem(c, n, { ...t, helper: [...(t.helper ?? []), ...steps] });
    return;
  }
  const u = obj(m.usage);
  if (u) c.contextTokens = num(u.input_tokens) + num(u.cache_read_input_tokens) + num(u.cache_creation_input_tokens) + num(u.output_tokens);
  for (const b of blocks) {
    if (b.type === "text" || b.type === "thinking") {
      const text = b.type === "text" ? str(b.text) : "";
      const thinking = b.type === "thinking" ? str(b.thinking) : "";
      // fill in what streamed (it may have missed the start), else add it
      const keys = c.answers[msgId] ?? [];
      const used = c.filled[msgId] ?? 0;
      const n = used < keys.length ? c.items.findIndex((i) => i.key === keys[used]) : -1;
      if (!text.trim() && !thinking.trim()) {
        // An empty block (a thinking block with only its signature) still took its place in the
        // stream: count it, or the next block would fill it and its own item would show twice.
        if (n >= 0) {
          c.filled = { ...c.filled, [msgId]: used + 1 };
          const a = c.items[n] as Extract<Item, { kind: "answer" }>;
          if (!a.text.trim() && !(a.thinking ?? "").trim()) c.items = c.items.filter((_, i) => i !== n);
        }
        continue;
      }
      c.filled = { ...c.filled, [msgId]: used + 1 };
      if (n >= 0) {
        const a = c.items[n] as Extract<Item, { kind: "answer" }>;
        setItem(c, n, { ...a, text: text || a.text, thinking: thinking || a.thinking, streaming: false });
      } else {
        const k = key();
        c.answers = { ...c.answers, [msgId]: [...keys, k] };
        c.filled = { ...c.filled, [msgId]: keys.length + 1 };
        c.items = [...c.items, { kind: "answer", key: k, text, thinking, streaming: false, thinkingMs: null, thinkingStart: null }];
      }
    } else if (b.type === "tool_use") {
      const id = str(b.id);
      if (findTool(c.items, id) >= 0) continue;
      const t = asAgentTool(str(b.name), obj(b.input) ?? {});
      c.items = [...c.items, { kind: "tool", key: key(), id, name: t.name, input: t.input, status: "running", output: "", request: null, since: stepSince(id, at) }];
    }
  }
}

/** Tool results in a user message finish their calls. Returns the user's own text, if any. */
function addUser(c: ClaudeChatState, m: Obj, parent: string | null, history: boolean, plain = false) {
  const content = m.content;
  for (const b of arr(content)) {
    const o = obj(b);
    if (o?.type !== "tool_result") continue;
    const n = findTool(c.items, str(o.tool_use_id));
    if (n < 0) continue;
    const t = c.items[n] as ToolItem;
    const output = resultText(o.content);
    // declined on the phone (marked when answered) or elsewhere (Claude Code's own wording)
    const denied = t.status === "denied" || (!!o.is_error && /doesn't want to proceed|Denied from the phone/i.test(output));
    setItem(c, n, { ...t, status: denied ? "denied" : o.is_error ? "error" : "done", output: t.name === "read" ? "" : output.slice(0, 20000) });
  }
  // the user's own messages come back only in the transcript (live, the phone shows what it sent)
  if (history && !parent) {
    const u = userText(content, plain);
    if (u.text || u.images) c.items = [...c.items, { kind: "user", key: key(), text: u.text, attachments: Array.from({ length: u.images }, (_, i) => `image ${i + 1}`) }];
  }
}

/** One stream-json message from the run (`claude-msg`). Returns a new state. */
export function applyClaude(prev: ClaudeChatState, msg: Obj): ClaudeChatState {
  const c: ClaudeChatState = { ...prev };
  const parent = str(msg.parent_tool_use_id) || null;
  switch (str(msg.type)) {
    case "system": {
      if (str(msg.session_id)) c.sessionId = str(msg.session_id);
      if (msg.subtype === "init") {
        c.model = str(msg.model) || c.model;
        c.mode = str(msg.permissionMode) || c.mode;
      } else if (msg.subtype === "compact_boundary") {
        const meta = obj(msg.compact_metadata);
        c.items = [...c.items, { kind: "compacted", key: key(), state: "done", summary: "", tokensBefore: num(meta?.pre_tokens) }];
      } else if (str(msg.permissionMode)) {
        c.mode = str(msg.permissionMode);
      }
      return c;
    }
    case "stream_event": {
      if (parent) return c;
      const e = obj(msg.event) ?? {};
      const idx = num(e.index);
      if (e.type === "message_start") {
        c.streamMsg = str(obj(e.message)?.id) || key("m");
        c.streamBlocks = {};
      } else if (e.type === "content_block_start") {
        const t = str(obj(e.content_block)?.type);
        if ((t === "text" || t === "thinking") && c.streamMsg) {
          const k = key();
          c.streamBlocks = { ...c.streamBlocks, [idx]: k };
          c.answers = { ...c.answers, [c.streamMsg]: [...(c.answers[c.streamMsg] ?? []), k] };
          c.items = [...c.items, { kind: "answer", key: k, text: "", thinking: "", streaming: true, thinkingMs: null, thinkingStart: t === "thinking" ? Date.now() : null }];
        }
      } else if (e.type === "content_block_delta") {
        const k = c.streamBlocks[idx];
        const n = k ? c.items.findIndex((i) => i.key === k) : -1;
        const d = obj(e.delta) ?? {};
        if (n >= 0) {
          const a = c.items[n] as Extract<Item, { kind: "answer" }>;
          if (d.type === "text_delta") setItem(c, n, { ...a, text: a.text + str(d.text) });
          else if (d.type === "thinking_delta") setItem(c, n, { ...a, thinking: a.thinking + str(d.thinking) });
        }
      } else if (e.type === "content_block_stop") {
        const k = c.streamBlocks[idx];
        const n = k ? c.items.findIndex((i) => i.key === k) : -1;
        if (n >= 0) {
          const a = c.items[n] as Extract<Item, { kind: "answer" }>;
          setItem(c, n, { ...a, streaming: false, thinkingMs: a.thinkingStart ? Date.now() - a.thinkingStart : a.thinkingMs });
        }
      }
      return c;
    }
    case "assistant": {
      c.busy = true;
      addAssistant(c, obj(msg.message) ?? {}, parent);
      return c;
    }
    case "user": {
      addUser(c, obj(msg.message) ?? {}, parent, false);
      return c;
    }
    case "result": {
      c.busy = false;
      c.asks = [];
      if (str(msg.session_id)) c.sessionId = str(msg.session_id);
      c.costUsd += num(msg.total_cost_usd);
      const u = obj(msg.usage);
      const ok = msg.subtype === "success" && !msg.is_error;
      const end = ok ? "answered" : c.interrupted ? "stopped" : "error";
      const error = end === "error" ? str(msg.result) || (Array.isArray(msg.errors) ? msg.errors.map(str).join("\n") : "") || str(msg.subtype) : null;
      c.items = [...c.items.map((i) => (i.kind === "answer" && i.streaming ? { ...i, streaming: false } : i)),
        { kind: "end", key: key(), end, error, elapsedMs: num(msg.duration_ms) || null, tokens: num(u?.input_tokens) + num(u?.output_tokens) }];
      c.interrupted = false;
      return c;
    }
    case "control_request": {
      const r = obj(msg.request) ?? {};
      if (r.subtype !== "can_use_tool") return c;
      return { ...c, asks: [...c.asks.filter((a) => a.requestId !== str(msg.request_id)), askOf(str(msg.request_id), r)] };
    }
    case "control_cancel_request":
      return { ...c, asks: c.asks.filter((a) => a.requestId !== str(msg.request_id)) };
    default:
      return c;
  }
}

export function askOf(requestId: string, r: Obj): ClaudeAsk {
  return {
    requestId, tool: str(r.tool_name), input: obj(r.input) ?? {}, toolUseId: str(r.tool_use_id) || null,
    suggestions: arr(r.permission_suggestions), reason: str(r.decision_reason) || str(r.blocked_path) || null,
  };
}

/** A resumed session's history: Claude Code's transcript entries (`claude_transcript`). `base`: the
 *  entries before them, already read (a session that goes on; its items keep their keys). */
export function fromTranscript(entries: unknown[], base: ClaudeChatState = emptyChat()): ClaudeChatState {
  const c = { ...base };
  for (const raw of entries) {
    const e = obj(raw);
    if (!e || e.isMeta || e.isSidechain) continue;
    const m = obj(e.message);
    if (e.isCompactSummary) {
      c.items = [...c.items, { kind: "compacted", key: key(), state: "done", summary: "", tokensBefore: 0 }];
      continue;
    }
    if (e.type === "assistant" && m) addAssistant(c, m, null, e.timestamp);
    else if (e.type === "user" && m) addUser(c, m, null, true, !!e.isPlain);
    if (str(e.sessionId)) c.sessionId = str(e.sessionId);
  }
  return c;
}

/** The key of a message sent from this phone that isn't in the transcript yet. */
const SENT = "sent-";
/** Whether a message sent now is read `during` the turn, so it starts none: Claude Code works, and a
 *  step runs since the message that started the turn. A step left running by a killed run isn't one:
 *  nothing works when the next message is sent. */
export function sentDuring(items: Item[], working: boolean): boolean {
  if (!working) return false;
  for (let n = items.length - 1; n >= 0; n--) {
    const i = items[n];
    if (i.kind === "tool" && i.status === "running") return true;
    if (i.kind === "user" && !i.during) return false;
  }
  return false;
}
/** Show a message at once, before Claude Code writes it to the transcript. `working`: Claude Code
 *  works as it's sent. */
export const withSent = (c: ClaudeChatState, text: string, working: boolean): ClaudeChatState =>
  ({ ...c, items: [...c.items, { kind: "user", key: key(SENT), text, attachments: [], during: sentDuring(c.items, working) }] });

/** Add the entries written since (`fromTranscript`). A message sent from here gives its place to
 *  the transcript's own copy. */
const sameText = (a: string, b: string) => { const plain = (t: string) => t.replace(/\[Image #\d+\]/g, "").replace(/\s+/g, " ").trim(); return plain(a) === plain(b); };

/** After the transcript was read again: the messages of `old` sent from here that it doesn't have
 *  (a computer older than the Git page doesn't send the ones typed while Claude works). */
export function keepSent(c: ClaudeChatState, old: ClaudeChatState | null): ClaudeChatState {
  const mine = (old?.items ?? []).filter((i) => i.kind === "user" && i.key.startsWith(SENT));
  if (!mine.length) return c;
  // only what came after the messages known before: an older "yes" isn't the one just sent
  const words = (s: ClaudeChatState | null) => (s?.items ?? []).flatMap((i) => (i.kind === "user" && !i.key.startsWith(SENT) ? [i.text] : []));
  const known = words(old), now = words(c);
  const from = now.findIndex((_, at) => at + known.length <= now.length && known.every((t, n) => now[at + n] === t));
  const arrived = from < 0 ? now : now.slice(from + known.length);
  const left = mine.filter((i) => {
    const n = arrived.findIndex((t) => i.kind === "user" && sameText(t, i.text));
    if (n >= 0) arrived.splice(n, 1);
    return n < 0;
  });
  return left.length ? { ...c, items: [...c.items, ...left] } : c;
}

export function continueTranscript(c: ClaudeChatState, entries: unknown[]): ClaudeChatState {
  const next = fromTranscript(entries, c);
  const known = new Set(c.items.map((i) => i.key));
  const arrived = next.items.flatMap((i) => (i.kind === "user" && !known.has(i.key) ? [i.text.trim()] : []));
  for (const text of arrived) {
    const n = next.items.findIndex((i) => i.kind === "user" && i.key.startsWith(SENT) && sameText(i.text, text));
    if (n >= 0) next.items = next.items.filter((_, i) => i !== n);
  }
  return next;
}

// ---------------------------------------------------------------- a session read a page at a time (sessionchat.tsx)

/** A page of a session's entries, as `claude_transcript` and `ai_transcript` send it. `mark` and
 *  `fromMark`: which entry the last one is, of all and of the first `from` (`ai_transcript`, from a
 *  computer after DevCat 0.43). */
export interface Page { total: number; entries: unknown[]; /** A sub-agent's task, when asked for (`head`). */ prompt?: string | null; mark?: string; fromMark?: string }
/** What's read of a session: entries `start`..`total` (`total` -1: none yet). */
export interface Have { start: number; total: number; mark?: string }
/** The computer's entries after the first `from`. `head`: the read that opens it. */
export type ReadPage = (from: number, head: boolean) => Promise<Page>;

/** Read what's new after `have` (null: nothing read yet, so the last `size` entries). null: what was
 *  read is no longer the start of the log (written anew, or rewound and gone on): read from the top. */
export async function readNext(have: Have | null, read: ReadPage, size: number): Promise<{ have: Have; page: Page; first: boolean } | null> {
  let h = have;
  if (!h) {
    // how long it is, without its entries
    const { total } = await read(Number.MAX_SAFE_INTEGER, false);
    h = { start: Math.max(0, total - size), total: -1 };
  }
  const first = h.total < 0;
  const from = first ? h.start : h.total;
  const page = await read(from, first);
  if (page.total < from || (!!h.mark && page.fromMark !== h.mark)) return null;
  return { have: { start: h.start, total: page.total, mark: page.mark }, page, first };
}

/** The chat with what `readNext` got. */
export function withPage(c: ClaudeChatState | null, r: { page: Page; first: boolean }): ClaudeChatState | null {
  if (r.first) return keepSent(fromTranscript(r.page.entries), c);
  return r.page.entries.length ? continueTranscript(c ?? emptyChat(), r.page.entries) : c;
}

/** "Show earlier": the entries from further up on, which take the chat's place, so nothing of another
 *  log stays in it. null: the log got shorter, read from the top. */
export async function readEarlier(have: Have, read: ReadPage, size: number): Promise<{ have: Have; page: Page } | null> {
  const start = Math.max(0, have.start - 2 * size);
  const page = await read(start, false);
  return page.total < have.total ? null : { have: { start, total: page.total, mark: page.mark }, page };
}

/** The run's state as `claude_run_info` reports it (on open, and after reconnecting). */
export function withRunInfo(c: ClaudeChatState, info: { sessionId?: string | null; model?: string | null; permissionMode?: string | null; busy: boolean; pendingPermissions: Record<string, unknown>; startedAt?: number | null }): ClaudeChatState {
  const asks = Object.entries(info.pendingPermissions ?? {}).map(([id, r]) => askOf(id, obj(r) ?? {}));
  return { ...c, sessionId: info.sessionId ?? c.sessionId, model: info.model || c.model, mode: info.permissionMode || c.mode, busy: info.busy, asks, ended: null, startedAt: info.startedAt ?? null };
}

/** A message on its way from this phone, shown at once. Whether a Claude Code runs stays as it was:
 *  one that has to be started first says so itself (`withRunInfo`), or it couldn't be. */
export function sending(c: ClaudeChatState, key: string, text: string, attachments: string[]): ClaudeChatState {
  return { ...c, busy: true, items: [...c.items, { kind: "user", key, text, attachments, during: sentDuring(c.items, c.busy) }] };
}

/** It couldn't be sent. */
export const notSent = (c: ClaudeChatState, key: string): ClaudeChatState => ({ ...c, busy: false, items: c.items.filter((i) => i.key !== key) });

/** Claude Code's permission modes, as the phone offers them. */
export const CLAUDE_MODES: { id: string; label: string; hint: string }[] = [
  { id: "default", label: "Ask first", hint: "Ask before edits and commands" },
  { id: "acceptEdits", label: "Accept edits", hint: "Edit files without asking; ask before commands" },
  { id: "plan", label: "Plan", hint: "Look around and propose a plan; nothing changes until you approve it" },
  { id: "bypassPermissions", label: "Bypass", hint: "Never ask: edits and commands run right away" },
];

/** The text of an `AskUserQuestion` prompt's questions. */
export interface ClaudeQuestion { question: string; header: string; multiSelect: boolean; options: { label: string; description: string }[] }
export function questionsOf(input: Obj): ClaudeQuestion[] {
  return arr(input.questions).map(obj).filter((q): q is Obj => !!q && !!str(q.question)).map((q) => ({
    question: str(q.question), header: str(q.header), multiSelect: !!q.multiSelect,
    options: arr(q.options).map(obj).filter((o): o is Obj => !!o).map((o) => ({ label: str(o.label), description: str(o.description) })),
  }));
}
