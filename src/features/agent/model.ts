// DevCat Agent chats without the window: how a session log and the live `agent-event`s become the
// items a chat draws, and how those items read (step rows, folded runs of steps). Shared by the
// desktop chat (./AgentChat.tsx) and the phone / browser version (mobile/src/screens/agentchat.tsx),
// so nothing here may import Tauri.
import { AppWindow, Bot, Boxes, ClipboardList, Database, DatabaseBackup, DatabaseZap, FileDown, FilePen, FilePlus, FileText, FolderSearch, GitBranch, Globe, ListTodo, MessageCircleQuestion, MousePointerClick, NotebookPen, Plug, ScrollText, Search, SquareTerminal, StickyNote, Wrench, History, BookOpen, ImageUp } from "lucide-react";
import type { AgentShell, AgentApprovalRequest, AgentBlock, AgentContext, AgentDecision, AgentLiveEvent, AgentModel, AgentPolicy, AgentQuestion, AgentSessionEvent, AgentUsage } from "../../lib/types";

/** `plan`: its plan waits for the user (`plan_ready`, the text is `input.plan`). */
export type ToolStatus = "pending" | "approval" | "question" | "plan" | "running" | "done" | "error" | "denied";

export type Item =
  /** `queued`: sent while the agent worked, not read yet; `during`: read by a turn that was under way. */
  | { kind: "user"; key: string; text: string; attachments: string[]; queued?: boolean; during?: boolean; here?: boolean }
  | { kind: "answer"; key: string; text: string; thinking: string; streaming: boolean; thinkingMs: number | null; thinkingStart: number | null }
  /** `helper`: for a `subagent` call, the tool calls its helper made (live only; they're in the
   *  helper's own session). `live`: the last lines a running command printed so far. `mine`: a command the user ran from the chat box. */
  | { kind: "tool"; key: string; id: string; name: string; input: Record<string, unknown> | null; status: ToolStatus; output: string; request: AgentApprovalRequest | null; question?: AgentQuestion | null; helper?: HelperStep[]; progress?: ToolProgress | null; live?: string; mine?: boolean;
      /** Images the call brought (`data:` URLs), and `unseen` when the model couldn't take them. */
      images?: string[]; unseen?: boolean;
      /** Claude Code on the phone: when the call started, on the phone's clock (`lib/steptime.ts`). */
      since?: number }
  | { kind: "end"; key: string; end: "answered" | "stepLimit" | "stopped" | "error"; error: string | null; elapsedMs: number | null; tokens: number }
  /** The conversation before it was summarized (automatically, or `/compact`). `error`: why it
   *  failed. */
  | { kind: "compacted"; key: string; state: "running" | "done" | "failed"; summary: string; tokensBefore: number; error?: string }
  /** A hook's message: its `systemMessage`, a failure, or why a Stop hook sent the agent on. With
   *  the event `HARNESS`: what DevCat itself told the agent. */
  | { kind: "hook"; key: string; event: string; text: string }
  /** The model's step is being tried again (live only: it goes when the step comes through). */
  | { kind: "retry"; key: string; attempt: number; of: number; reason: string };

export type ToolItem = Extract<Item, { kind: "tool" }>;
/** A call the model is still writing (`input` is null until it's whole). */
export type ToolProgress = { input: Record<string, unknown>; bytes: number; preview: string };
export type HelperStep = { name: string; input: Record<string, unknown> | null };

/** The tool that puts a plan to the user in plan mode (the harness answers it). */
export const PLAN_READY = "plan_ready";

/** What became of a plan, from `plan_ready`'s result: the mode it was started in, or what the user
 *  wanted changed (empty: they didn't say). Null: no answer (stopped, or not offered here). The
 *  texts are the harness's `PLAN_STARTED`, `PLAN_KEPT` and `PLAN_COMMENT` and the sentences after
 *  them (crates/harness/src/agent.rs, `put_plan`): change both. */
export function planOutcome(output: string): { started: AgentPolicy } | { kept: string } | null {
  if (output.startsWith("The user started the plan.")) {
    const how = output.slice(0, 200);
    return { started: how.includes("Edits in the project run without asking") ? "auto-edit" : how.includes("Nothing asks.") ? "bypass" : "ask" };
  }
  const kept = "The user wants to keep planning.";
  if (!output.startsWith(kept)) return null;
  const said = `${kept} What they said: `;
  if (!output.startsWith(said)) return { kept: "" };
  const end = output.lastIndexOf("\n\nRevise the plan with that");
  return { kept: output.slice(said.length, end < 0 ? undefined : end) };
}

/** The mode a live event says a plan was started in (also from a phone, or by the mode menu), so
 *  the chip can follow. */
export function planStart(items: Item[], e: AgentLiveEvent): AgentPolicy | null {
  if (e.type !== "toolResult" || !items.some((i) => i.kind === "tool" && i.id === e.id && i.name === PLAN_READY)) return null;
  const o = planOutcome(e.content);
  return o && "started" in o ? o.started : null;
}

/** The tool that hands a question to a helper (the harness runs it: crates/harness/src/agent.rs). */
export const SUBAGENT = "subagent";

/** The "hook" that is DevCat itself (the harness's `NOTE`): what it told the agent in the user's
 *  place, such as that its answer was empty or cut off. */
export const HARNESS = "DevCat";

/** Who a hook note is from: "Stop hook", or "DevCat told the agent". */
const PERMISSIONS = "Permissions";
export const hookLabel = (event: string) => (event === PERMISSIONS ? event : event === USER_SHELL ? "You ran" : event === HARNESS ? "DevCat told the agent" : event === CHECKPOINT ? "Undo" : event === LEARNED ? "Learned" : event === IMAGES ? "Images" : `${event} hook`);

/** The `hook` event of what the agent saved to memory looking back over the chat. */
export const LEARNED = "Learned";

/** The `hook` event of what DevCat says about saving the files before the agent changes them. */
export const CHECKPOINT = "Checkpoint";

/** Why a step is tried again, in a few words (`reason` is the harness's error text). */
export function retryLabel(reason: string) {
  const r = reason.toLowerCase();
  if (/\b429\b|rate.?limit/.test(r)) return "The provider is rate-limiting";
  if (/\b5\d\d\b|overloaded|unavailable/.test(r)) return "The provider is busy";
  return "The connection to the model broke";
}

/** How a turn that didn't finish reads in the log (`interrupted`), as the end the chat shows. */
function endOf(reason: string): Extract<Item, { kind: "end" }>["end"] {
  if (reason.startsWith("Stopped by")) return "stopped";
  // the harness's "Stopped after N steps": a pause, not a failure
  if (/^Stopped after \d+ steps/.test(reason)) return "stepLimit";
  return "error";
}

/** What the live events change in a chat. */
export interface ChatView {
  title: string;
  busy: boolean;
  error: string | null;
  items: Item[];
  usage: AgentUsage;
  context: AgentContext | null;
  /** Input tokens of the last model call: how much of the context window the conversation fills. */
  contextTokens: number;
  /** Its commands in the background. */
  shells?: AgentShell[];
  /** The permission mode, when a queued message tightened it or a plan was started. */
  policy?: AgentPolicy;
  /** Messages it didn't read (it stopped), back for the chat box. */
  draft?: string | null;
  /** The part of `draft` that was sent from elsewhere (a phone, a chat app). */
  draftElsewhere?: string | null;
}

export const ZERO: AgentUsage = { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0 };

export const POLICIES: { id: AgentPolicy; label: string; hint: string }[] = [
  { id: "plan", label: "Plan", hint: "Look around and propose a plan; nothing is edited or run until you start it" },
  { id: "ask", label: "Ask first", hint: "Ask before every file edit and command" },
  { id: "auto-edit", label: "Auto-edit", hint: "Edit files in the project without asking; ask before commands" },
  { id: "bypass", label: "Full access", hint: "Never ask: edits and commands run right away" },
];

export const SUGGESTIONS = ["Explain how this project is organized", "Find and fix failing tests", "Review my uncommitted changes for bugs"];

/** What to ask a ghost chat (no project: a fresh conversation). */
export const GHOST_SUGGESTIONS = ["Explain a concept to me", "Help me draft a message", "Think through a decision with me"];

/** What to ask a chat opened from a connection, by the connection's kind (`AgentContext.focusKind`). */
export function focusSuggestions(kind: string | null | undefined): string[] {
  if (kind === "kubernetes") return ["What's unhealthy in this cluster?", "Which pods restarted recently, and why?", "Summarize the deployments in each namespace"];
  if (kind === "redis") return ["What kinds of keys are in here?", "Which keys take the most memory?", "Find keys without an expiry"];
  if (kind === "mongodb") return ["Explain how these collections fit together", "Dump this database to a file", "Export a collection to JSON"];
  return ["Explain how these tables fit together", "Dump this database to a file", "Export a table to CSV"];
}

let seq = 0;
const key = () => `i${++seq}`;

/** The event of the note that a model can't see images. */
export const IMAGES = "Images";

/** What the chat says when the model didn't take images. */
const imagesNote = (blind?: boolean): Item => ({ kind: "hook", key: key(), event: IMAGES, text: blind === false ? "The provider refused an image: the model got a short note in its place." : "This model can't see images: it got a short note in their place." });

/** The `data:` URL of an image block. */
const imageUrl = (b: AgentBlock) => (b.type === "image" ? `data:${b.media_type};base64,${b.data}` : null);

/** Items for a session log (an opened or resumed chat). */
export function itemsFromLog(events: AgentSessionEvent[]): Item[] {
  const items: Item[] = [];
  const tools = new Map<string, ToolItem>();
  for (const e of events) {
    if (e.event === "user" && e.hook === USER_SHELL) items.push(ranByUser(e.text, e.context ?? []));
    else if (e.event === "user" && e.hook) items.push({ kind: "hook", key: key(), event: e.hook, text: e.text });
    else if (e.event === "user") items.push({ kind: "user", key: key(), ...splitAttachments(e.text) });
    else if (e.event === "assistant") addBlocks(items, tools, e.content);
    else if (e.event === "tool_results") {
      for (const r of e.results) if (r.type === "tool_result") finishTool(tools.get(r.tool_use_id), r.content, !!r.is_error);
      e.results.filter((r) => r.type === "image").forEach((r, n) => {
        const t = tools.get(e.image_of?.[n] ?? "");
        const url = imageUrl(r);
        if (t && url) t.images = [...(t.images ?? []), url];
      });
    } else if (e.event === "images_unseen") {
      for (const id of e.calls ?? []) {
        const t = tools.get(id);
        if (t) t.unseen = true;
      }
      items.push(imagesNote(e.blind));
    } else if (e.event === "approval" && !e.allowed) {
      const t = tools.get(e.tool_use_id);
      if (t) t.status = "denied";
    } else if (e.event === "compacted") {
      items.push({ kind: "compacted", key: key(), state: "done", summary: e.summary, tokensBefore: e.tokens_before });
    } else if (e.event === "interrupted") {
      const end = endOf(e.reason);
      items.push({ kind: "end", key: key(), end, error: end === "error" ? e.reason : null, elapsedMs: null, tokens: 0 });
    }
  }
  return items;
}

/** The "hook" of a command the user ran (`!command`), and what the model is told before its output: the
 *  harness's `USER_SHELL` and `USER_RAN` (crates/harness/src/agent.rs). */
export const USER_SHELL = "Shell";
const USER_RAN = "The user ran this command themselves in the chat's folder (you didn't). What it printed:\n";

function ranByUser(text: string, context: string[]): ToolItem {
  const said = context[0] ?? "";
  const output = said.startsWith(USER_RAN) ? said.slice(USER_RAN.length) : said;
  // (the log has no flag for it: the last line says how it ended)
  const failed = /^(\(exit code -?\d+\)|\(killed by a signal\)|Stopped by the user\.|Timed out after .*|Not run: .*|Couldn't .*)$/.test(output.trimEnd().split("\n").pop() ?? "");
  return { kind: "tool", key: key(), id: `ran-${seq}`, name: "shell", input: { command: text.replace(/^!/, "") }, status: declined(output) ? "denied" : failed ? "error" : "done", output, request: null, mine: true };
}

/** Context used by the last model call in a session log. */
export function lastContext(events: AgentSessionEvent[]): number {
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (e.event === "assistant") return e.usage.input_tokens + e.usage.output_tokens;
    if (e.event === "compacted") return Math.round(e.summary.length / 4);
  }
  return 0;
}

/** Context window of a model: what the provider's model list says, else a guess from its name.
 *  `exact` = known (listed, or a model in the table). */
export function contextWindow(model: string, listed: AgentModel[] = []): { tokens: number; exact: boolean } {
  const fromList = listed.find((x) => x.id === model)?.context;
  if (fromList) return { tokens: fromList, exact: true };
  const m = model.toLowerCase();
  const known: [RegExp, number][] = [
    [/claude.*\[1m\]|gpt-4\.1|gemini|glm-5\.[2-9]|glm-[6-9]|deepseek-v4|kimi-k3/, 1_048_576],
    [/gpt-5|o3|o4/, 400_000],
    [/kimi|moonshot/, 256_000],
    [/claude|glm-4\.[67]|glm-5/, 200_000],
    [/glm-4\.5|deepseek|gpt-4o|qwen3-coder/, 128_000],
    [/qwen3|llama|gemma|mistral/, 32_000],
  ];
  const hit = known.find(([re]) => re.test(m));
  return hit ? { tokens: hit[1], exact: true } : { tokens: 128_000, exact: false };
}

/** Claude models whose thinking can't be turned off, so "Thinking off" would be untrue. As
 *  `thinking_off` in the harness (crates/harness/src/llm/anthropic.rs); Sonnet 5.5 can skip the
 *  thinking before an answer. */
export function alwaysThinks(model: string): boolean {
  const m = model.toLowerCase();
  if (!m.includes("claude")) return false;
  if (m.includes("fable") || m.includes("mythos")) return true;
  const v = /claude-(opus|sonnet)-(\d+)(?:[-.](\d{1,2})(?!\d))?/.exec(m);
  if (!v) return false;
  const version = Number(v[2]) * 100 + Number(v[3] ?? 0);
  return version >= 505 && !(v[1] === "sonnet" && version === 505);
}

const ATTACHED = "\n\nAttached files:\n";

/** A logged user message carries its attachment list in the text: show them as chips again. */
function splitAttachments(text: string): { text: string; attachments: string[] } {
  const i = text.lastIndexOf(ATTACHED);
  if (i < 0) return { text, attachments: [] };
  const attachments = text.slice(i + ATTACHED.length).split("\n").map((l) => l.replace(/^- /, "").replace(/ \([^)]*\)$/, "").trim()).filter(Boolean);
  const rest = text.slice(0, i);
  return { text: rest === "See the attached files." ? "" : rest, attachments };
}

function addBlocks(items: Item[], tools: Map<string, ToolItem>, content: AgentBlock[]) {
  const text = content.filter((b) => b.type === "text").map((b) => (b as { text: string }).text).join("");
  const thinking = content.filter((b) => b.type === "thinking").map((b) => (b as { text: string }).text).join("");
  if (text.trim() || thinking.trim()) items.push({ kind: "answer", key: key(), text, thinking, streaming: false, thinkingMs: null, thinkingStart: null });
  for (const b of content) {
    if (b.type !== "tool_use") continue;
    const t: ToolItem = { kind: "tool", key: key(), id: b.id, name: b.name, input: b.input, status: "done", output: "", request: null };
    tools.set(b.id, t);
    items.push(t);
  }
}

/** A result saying the call was declined: by the user, a rule of theirs, or a PermissionRequest hook in their place. */
export const byRule = (content: string) => content.startsWith("Not run: the user's permission rule");
const declined = (content: string) => byRule(content) || content.startsWith("The user declined") || content.startsWith("Not run: a PermissionRequest hook declined");

function finishTool(t: ToolItem | undefined, content: string, isError: boolean) {
  if (!t) return;
  t.output = content;
  t.status = t.status === "denied" || declined(content) ? "denied" : isError ? "error" : "done";
}

/** Apply one live event to a chat's items (a new array; items that change are replaced). */
export function apply(c: ChatView, e: AgentLiveEvent): Partial<ChatView> {
  const items = [...c.items];
  const last = items[items.length - 1];
  const now = Date.now();
  const toolIdx = (id: string) => items.findIndex((i) => i.kind === "tool" && i.id === id);
  const setTool = (id: string, f: (t: ToolItem) => Partial<ToolItem>) => {
    const i = toolIdx(id);
    if (i >= 0) items[i] = { ...(items[i] as ToolItem), ...f(items[i] as ToolItem) };
  };
  switch (e.type) {
    case "turnStart":
      items.push({ kind: "user", key: key(), text: e.text, attachments: e.attachments ?? [] });
      return { items, busy: true, error: null };
    case "shells":
      return { shells: e.shells };
    case "userCommand":
      items.push({ kind: "tool", key: key(), id: e.id, name: "shell", input: { command: e.command }, status: "pending", output: "", request: null, mine: true });
      return { items, busy: true, error: null };
    case "userCommandEnd":
      return { items: items.map((i): Item => (i.kind === "tool" && i.mine && (i.status === "pending" || i.status === "running" || i.status === "approval") ? { ...i, status: "error", request: null, output: i.output || (i.live ?? ""), live: undefined } : i)), busy: false, error: e.error };
    case "queued":
      items.push({ kind: "user", key: key(), text: e.text, attachments: e.attachments ?? [], queued: true, here: !!e.here });
      return e.policy ? { items, policy: e.policy } : { items };
    case "userMessage": {
      // the oldest one waiting is the one it read (or a hook refused: it goes, the hook's note says why)
      const i = items.findIndex((x) => x.kind === "user" && x.queued);
      if (i >= 0 && e.blocked) items.splice(i, 1);
      else if (i >= 0) items[i] = { ...(items[i] as Extract<Item, { kind: "user" }>), queued: false, during: true };
      return { items };
    }
    case "context":
      return { context: e.context };
    case "question":
      if (toolIdx(e.question.toolUseId) < 0) items.push({ kind: "tool", key: key(), id: e.question.toolUseId, name: "ask_user", input: { question: e.question.question }, status: "question", output: "", request: null, question: e.question });
      else setTool(e.question.toolUseId, () => ({ status: "question", question: e.question }));
      return { items };
    case "plan": {
      const { toolUseId: id, plan } = e.plan;
      if (toolIdx(id) < 0) items.push({ kind: "tool", key: key(), id, name: PLAN_READY, input: { plan }, status: "plan", output: "", request: null });
      else setTool(id, (t) => ({ status: "plan", input: { ...t.input, plan } }));
      return { items };
    }
    case "thinking":
    case "text": {
      if (last?.kind === "answer" && last.streaming) {
        const a = { ...last };
        if (e.type === "thinking") a.thinking += e.text;
        else {
          if (a.thinkingStart && a.thinkingMs === null) a.thinkingMs = now - a.thinkingStart;
          a.text += e.text;
        }
        items[items.length - 1] = a;
      } else {
        const thinking = e.type === "thinking" ? e.text : "";
        items.push({ kind: "answer", key: key(), text: e.type === "text" ? e.text : "", thinking, streaming: true, thinkingMs: null, thinkingStart: thinking ? now : null });
      }
      return { items };
    }
    case "toolStart":
      if (last?.kind === "answer" && last.streaming && last.thinkingStart && last.thinkingMs === null) items[items.length - 1] = { ...last, thinkingMs: now - last.thinkingStart };
      if (toolIdx(e.id) < 0 && e.id) items.push({ kind: "tool", key: key(), id: e.id, name: e.name, input: null, status: "pending", output: "", request: null });
      return { items };
    case "toolInput":
      setTool(e.id, (t) => (t.input === null ? { progress: { input: e.input, bytes: e.bytes, preview: e.preview } } : {}));
      return { items };
    case "retry": {
      // What this step streamed so far is void: it comes again. Take it out (the half-written
      // answer, calls that only started), and say that it's trying again. Messages the user sent
      // meanwhile wait at the end: they stay, and what's void is right before them.
      for (let i = items.length - 1; i >= 0; i--) {
        const it = items[i];
        if (it.kind === "user" && it.queued) continue;
        if (!((it.kind === "answer" && it.streaming) || (it.kind === "tool" && it.status === "pending" && it.input === null) || it.kind === "retry")) break;
        items.splice(i, 1);
      }
      items.push({ kind: "retry", key: key(), attempt: e.attempt, of: e.of, reason: e.reason });
      return { items };
    }
    case "step": {
      // it came through: a note that it was tried again has done its job
      for (let i = items.length - 1; i >= 0; i--) if (items[i].kind === "retry") items.splice(i, 1);
      // The finished step: close the streamed answer, or add it when nothing was streamed.
      const streamed = items.findIndex((i) => i.kind === "answer" && i.streaming);
      if (streamed >= 0) {
        const a = items[streamed] as Extract<Item, { kind: "answer" }>;
        items[streamed] = { ...a, streaming: false, thinkingMs: a.thinkingMs ?? (a.thinkingStart ? now - a.thinkingStart : null) };
      } else {
        const tmp: Item[] = [];
        addBlocks(tmp, new Map(), e.content.filter((b) => b.type !== "tool_use"));
        items.push(...tmp);
      }
      for (const b of e.content) {
        if (b.type !== "tool_use") continue;
        if (toolIdx(b.id) >= 0) setTool(b.id, () => ({ input: b.input, name: b.name, progress: null }));
        else items.push({ kind: "tool", key: key(), id: b.id, name: b.name, input: b.input, status: "pending", output: "", request: null });
      }
      return { items, usage: plus(c.usage, e.usage), contextTokens: e.usage.input_tokens + e.usage.output_tokens || c.contextTokens };
    }
    case "helperTool":
      setTool(e.id, (t) => ({ helper: [...(t.helper ?? []), { name: e.name, input: e.input }] }));
      return { items };
    case "helperStep":
      // a helper's tokens count for the chat, not for its context
      return { usage: plus(c.usage, e.usage) };
    case "hook":
      items.push({ kind: "hook", key: key(), event: e.event, text: e.message });
      return { items };
    case "approval":
      setTool(e.request.toolUseId, () => ({ status: "approval", request: e.request, input: e.request.input }));
      return { items };
    case "toolCall":
      setTool(e.id, (t) => ({ status: t.status === "question" || t.status === "plan" ? t.status : "running", request: null, input: e.input }));
      return { items };
    case "toolProgress":
      setTool(e.id, (t) => (t.status === "running" ? { live: lastLines((t.live ?? "") + e.chunk) } : {}));
      return { items };
    case "compacting":
      items.push({ kind: "compacted", key: key(), state: "running", summary: "", tokensBefore: e.tokens_before });
      return { items };
    case "compacted": {
      const i = items.map((x) => x.kind === "compacted" && x.state === "running").lastIndexOf(true);
      const done = { kind: "compacted" as const, key: i >= 0 ? items[i].key : key(), state: "done" as const, summary: e.summary, tokensBefore: e.tokens_before };
      if (i >= 0) items[i] = done;
      else items.push(done);
      return { items, usage: plus(c.usage, e.usage), contextTokens: Math.round(e.summary.length / 4) };
    }
    case "compactFailed": {
      const i = items.map((x) => x.kind === "compacted" && x.state === "running").lastIndexOf(true);
      if (i >= 0) items[i] = { ...(items[i] as Extract<Item, { kind: "compacted" }>), state: "failed", error: e.message };
      return { items };
    }
    case "toolResult":
      setTool(e.id, (t) => ({
        output: e.content,
        live: undefined,
        ...(e.images?.length ? { images: e.images.map(imageUrl).filter((u): u is string => !!u) } : {}),
        request: null,
        question: null,
        status: t.status === "approval" || declined(e.content) ? "denied" : e.is_error ? "error" : "done",
      }));
      // the plan was started elsewhere: a chip still on Plan follows
      const started = c.policy === "plan" ? planStart(items, e) : null;
      return started ? { items, policy: started } : { items };
    case "imagesRefused": {
      // only those no model had: earlier ones it (or a model before it) may well have seen
      const marked = items.map((i): Item => (i.kind === "tool" && i.images && e.calls?.includes(i.id) ? { ...i, unseen: true } : i));
      marked.push(imagesNote(e.blind));
      return { items: marked };
    }
    // the files were saved before a change: the user can put them back from their message
    case "checkpoint":
      return {};
    case "reviewed":
      items.push({ kind: "hook", key: key(), event: LEARNED, text: `Looking back over this chat, the agent saved to memory: ${e.saved.join(", ")}.` });
      return { items };
    case "turnEnd": {
      // what it didn't read goes back to the chat box
      const unsent = e.unsent?.map((t) => splitAttachments(t).text) ?? [];
      const draft = unsent.length ? unsent.join("\n\n") : null;
      // those of them this computer's window didn't send (when in doubt: not its own)
      const own = items.flatMap((i) => (i.kind === "user" && i.queued && i.here ? [i.text] : []));
      const elsewhere = unsent.filter((t) => { const at = own.indexOf(t); if (at >= 0) own.splice(at, 1); return at < 0; }).join("\n\n");
      const closed = items.filter((i) => !(i.kind === "user" && i.queued) && i.kind !== "retry").map((i): Item => (i.kind === "answer" && i.streaming ? { ...i, streaming: false }
        : i.kind === "tool" && (i.status === "pending" || i.status === "running" || i.status === "approval" || i.status === "question" || i.status === "plan") ? { ...i, status: "error" as const, request: null, question: null, output: i.output || (i.live ?? ""), live: undefined }
        : i.kind === "compacted" && i.state === "running" ? { ...i, state: "failed" }
        : i));
      const tokens = e.usage.input_tokens + e.usage.output_tokens;
      closed.push({ kind: "end", key: key(), end: e.end, error: e.error, elapsedMs: e.elapsedMs, tokens });
      return { items: closed, busy: false, usage: e.usage, title: e.title, ...(draft ? { draft, draftElsewhere: elsewhere || null } : {}) };
    }
  }
}

/** Lines of a running command's output a chat shows. */
export const LIVE_LINES = 20;

/** The end of what a running command printed, as a terminal would leave it: without color codes, and
 *  a line written over (`\r`, a progress bar) only as it was last. */
export function lastLines(text: string, max = LIVE_LINES): string {
  // (one more: the last one may be empty, right after a line break)
  const end = text.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "").replace(/\r\n/g, "\n").split("\n").slice(-max - 1);
  return end.map((l) => (l.length > 1 ? l.replace(/^[^]*\r(?=[^\r])/, "") : l).slice(-2_000)).join("\n");
}

const plus = (a: AgentUsage, b: AgentUsage): AgentUsage => ({ input_tokens: a.input_tokens + b.input_tokens, output_tokens: a.output_tokens + b.output_tokens, cache_read_tokens: a.cache_read_tokens + b.cache_read_tokens });

/** Apply several events in order. */
export function applyAll<C extends ChatView>(c: C, events: AgentLiveEvent[]): C {
  return events.reduce<C>((acc, e) => ({ ...acc, ...apply(acc, e) }), c);
}

// ------------------------------------------------------------------ how items read

export const str = (v: unknown) => (typeof v === "string" ? v : "");

/** The changes an `edit` call makes: its `edits`, or the one `old_string` / `new_string`. */
export function editChanges(input: Record<string, unknown> | null): { before: string; after: string }[] {
  const i = input ?? {};
  if (Array.isArray(i.edits)) return i.edits.filter((e) => e && typeof e === "object").map((e) => ({ before: str((e as Record<string, unknown>).old_string), after: str((e as Record<string, unknown>).new_string) }));
  return [{ before: str(i.old_string), after: str(i.new_string) }];
}
const lines = (s: string) => (s ? s.replace(/\n$/, "").split("\n").length : 0);

/** Lines an edit adds and removes, as its diff shows them (worked out once per call). */
const changed = new WeakMap<object, { plus: number; minus: number }>();
function editSize(input: Record<string, unknown> | null) {
  let n = input && changed.get(input);
  if (!n) {
    const rows = editChanges(input).flatMap((c) => diffRows(c.before, c.after));
    n = { plus: rows.filter(([s]) => s === "+").length, minus: rows.filter(([s]) => s === "-").length };
    if (input) changed.set(input, n);
  }
  return n;
}
export function basename(p: string): string {
  const parts = p.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] || p;
}

/** `path` relative to the project folder when it's inside it (the rows stay short). */
export function rel(path: string, cwd?: string) {
  if (!cwd || !path) return path;
  const base = cwd.replace(/[\\/]+$/, "");
  const fold = (s: string) => s.replace(/\\/g, "/").toLowerCase();
  if (fold(path) === fold(base)) return ".";
  return fold(path).startsWith(fold(base) + "/") ? path.slice(base.length + 1) : path;
}

/** A size as a row shows it: "840 B", "12 KB", "1.4 MB". */
export function fmtBytes(n: number) {
  return n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${Math.round(n / 1024)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** The size of a call that's still being written, once there's enough of it to say so. */
export const writing = (t: ToolItem) => (t.input === null && t.status === "pending" && t.progress && t.progress.bytes >= 1024 ? fmtBytes(t.progress.bytes) : null);

/** The agent's checklist in a `todo_write` call. */
export type Todo = { content: string; status: "pending" | "in_progress" | "completed" };
export const todoList = (input: Record<string, unknown> | null): Todo[] => (Array.isArray(input?.todos) ? (input.todos as Todo[]).filter((t) => t && typeof t.content === "string") : []);

/** The `git` tool's arguments. */
const gitArgs = (input: Record<string, unknown> | null) => (Array.isArray(input?.args) ? input.args.map(String) : []);

/** How a tool step reads: icon, verb, target and changed lines. */
/** Whether a `shell` call starts a command that goes on in the background. */
export const inBackground = (input: Record<string, unknown> | null) => [input?.background, input?.run_in_background].some((v) => v === true || v === "true");

/** "2 running", or what became of them. */
export function shellsLabel(shells: AgentShell[]) {
  const n = shells.filter((s) => s.state === "running").length;
  if (n) return `${n} running`;
  return shells.length === 1 ? `Background command ${shells[0].state === "stopped" ? "stopped" : "ended"}` : `${shells.length} background commands ended`;
}

export function describe(name: string, input: Record<string, unknown> | null, status: ToolStatus, cwd?: string) {
  const done = status === "done" || status === "error" || status === "denied";
  const i = input ?? {};
  switch (name) {
    case "read": return { icon: FileText, verb: done ? "Read" : "Reading", target: rel(str(i.path), cwd) };
    case "write": return { icon: FilePlus, verb: done ? "Wrote" : "Writing", target: rel(str(i.path), cwd), plus: lines(str(i.content)), minus: 0 };
    case "edit": return { icon: FilePen, verb: done ? "Edited" : "Editing", target: rel(str(i.path), cwd), ...editSize(input) };
    case "glob": return { icon: FolderSearch, verb: done ? "Found files" : "Finding files", target: str(i.pattern) };
    case "grep": return { icon: Search, verb: done ? "Searched" : "Searching", target: str(i.pattern) };
    case "skill_save": return { icon: BookOpen, verb: done ? "Saved the skill" : "Saving the skill", target: str(i.name) };
    case "chat_search": return { icon: History, verb: done ? "Searched earlier chats" : "Searching earlier chats", target: str(i.query) || (i.session ? "reading one" : "listing them") };
    case "tool_search": return { icon: Search, verb: done ? "Looked for tools" : "Looking for tools", target: str(i.query) };
    case "shell": if (inBackground(input)) return { icon: SquareTerminal, verb: done ? "Started in the background" : "Starting in the background", target: str(i.command) };
      return { icon: SquareTerminal, verb: done ? "Ran" : "Running", target: str(i.command) };
    case "shell_output": return { icon: SquareTerminal, verb: done ? "Read the output of" : "Reading the output of", target: str(i.id) };
    case "shell_stop": return { icon: SquareTerminal, verb: done ? "Stopped" : "Stopping", target: str(i.id) };
    case "git": return { icon: GitBranch, verb: done ? "Ran" : "Running", target: `git ${gitArgs(i).map((a) => (/^$|\s/.test(a) ? `"${a}"` : a)).join(" ")}` };
    case "ask_user": return { icon: MessageCircleQuestion, verb: done ? "Asked" : "Asking", target: str(i.question) };
    case SUBAGENT: return { icon: Bot, verb: done ? "Asked a helper" : "Asking a helper", target: str(i.description) || str(i.prompt).split("\n")[0] };
    case "web_fetch": return { icon: Globe, verb: done ? "Fetched" : "Fetching", target: str(i.url) };
    case PLAN_READY: return { icon: ClipboardList, verb: done ? "Proposed a plan" : "Writing the plan", target: "" };
    // Claude Code's WebSearch and ExitPlanMode, in its chat on the phone (mobile/src/lib/claudechat.ts)
    case "web_search": return { icon: Globe, verb: done ? "Searched the web" : "Searching the web", target: str(i.query) };
    case "exit_plan": return { icon: ListTodo, verb: done ? "Proposed a plan" : "Proposing a plan", target: "" };
    case "devcat_connections": return { icon: Database, verb: done ? "Listed connections" : "Listing connections", target: "" };
    case "db_schema": return { icon: Database, verb: done ? "Read the schema of" : "Reading the schema of", target: [str(i.connection), str(i.table)].filter(Boolean).join(" · ") };
    case "db_query": return { icon: Database, verb: done ? "Queried" : "Querying", target: `${str(i.connection)}: ${str(i.query).replace(/\s+/g, " ")}` };
    case "db_dump": return { icon: DatabaseBackup, verb: done ? "Dumped" : "Dumping", target: [str(i.connection), str(i.database)].filter(Boolean).join(" · ") + (i.path ? ` → ${rel(str(i.path), cwd)}` : "") };
    case "db_export": return { icon: FileDown, verb: done ? "Exported" : "Exporting", target: `${str(i.connection)}: ${str(i.table) || str(i.query).replace(/\s+/g, " ")}` };
    case "db_drop_database": return { icon: DatabaseZap, verb: done ? "Dropped database" : "Dropping database", target: `${str(i.database)} on ${str(i.connection)}` };
    case "k8s_get": return { icon: Boxes, verb: done ? "Got" : "Getting", target: `${str(i.connection)}: ${[str(i.kind), str(i.name)].filter(Boolean).join(" ")}${i.namespace ? ` -n ${str(i.namespace)}` : ""}` };
    case "k8s_logs": return { icon: ScrollText, verb: done ? "Read logs of" : "Reading logs of", target: `${str(i.connection)}: ${str(i.namespace)}/${str(i.pod)}` };
    case "devcat_notes": return i.id
      ? { icon: StickyNote, verb: done ? "Read a note" : "Reading a note", target: str(i.id) }
      : { icon: StickyNote, verb: done ? "Searched notes" : "Searching notes", target: [str(i.query), str(i.project)].filter(Boolean).join(" · ") };
    case "devcat_open_file": return { icon: AppWindow, verb: done ? "Opened in DevCat" : "Opening in DevCat", target: rel(str(i.path), cwd) };
    case "review_list": return { icon: MousePointerClick, verb: done ? "Listed page reviews" : "Listing page reviews", target: "" };
    case "review_read": return { icon: MousePointerClick, verb: done ? "Read the reviewed page" : "Reading the reviewed page", target: str(i.styles) };
    case "review_console": return { icon: MousePointerClick, verb: done ? "Read the page's console" : "Reading the page's console", target: str(i.pattern) || str(i.level) };
    case "review_network": return { icon: MousePointerClick, verb: done ? "Read the page's requests" : "Reading the page's requests", target: typeof i.id === "number" ? `#${i.id}` : str(i.pattern) };
    case "review_screenshot": return { icon: MousePointerClick, verb: done ? "Took a screenshot of the page" : "Taking a screenshot of the page", target: str(i.selector) || (i.full === true ? "whole page" : "") };
    case "github_attach_image": return { icon: ImageUp, verb: done ? "Attached an image to GitHub" : "Attaching an image to GitHub (DevCat may ask you first)", target: str(i.image) };
    case "review_wait": return { icon: MousePointerClick, verb: done ? "Waited for the page" : "Waiting for the page", target: str(i.selector) || str(i.console_pattern) || "network" };
    case "review_act": return { icon: MousePointerClick, ...pageAction(i, done) };
    case "devcat_note_write": return { icon: NotebookPen, verb: done ? (i.id ? "Updated a note" : "Saved a note") : "Saving a note", target: noteTitle(str(i.body)) };
    case "todo_write": {
      const todos = todoList(i);
      return { icon: ListTodo, verb: "Updated the plan", target: todos.length ? `${todos.filter((t) => t.status === "completed").length}/${todos.length} done` : "" };
    }
    // the project's To do list (src-tauri/src/todos), not the chat's plan
    case "project_todo_write": return { icon: ListTodo, verb: done ? "Updated the To do list" : "Updating the To do list", target: "" };
    case "project_todo_list": return { icon: ListTodo, verb: done ? "Read the To do list" : "Reading the To do list", target: str(i.group) };
    default:
      if (name.startsWith("mcp__")) {
        const [, server, tool] = name.split("__");
        return { icon: Plug, verb: done ? "Used" : "Using", target: `${server} · ${tool}` };
      }
      return { icon: Wrench, verb: name, target: "" };
  }
}

/** What `review_act` does with the reviewed page: "Clicked `.save`". */
function pageAction(i: Record<string, unknown>, done: boolean): { verb: string; target: string } {
  const on = str(i.selector) || (typeof i.n === "number" ? `note ${i.n}` : "");
  switch (str(i.action)) {
    case "navigate": return { verb: done ? "Went to" : "Going to", target: str(i.url) };
    case "back": return { verb: done ? "Went back on the page" : "Going back on the page", target: "" };
    case "reload": return { verb: done ? "Reloaded the page" : "Reloading the page", target: "" };
    case "click": return { verb: done ? "Clicked" : "Clicking", target: on };
    case "type": return { verb: done ? "Typed into" : "Typing into", target: on };
    case "scroll": return { verb: done ? "Scrolled to" : "Scrolling to", target: on || `${Number(i.y) || 0} px` };
    case "highlight": return { verb: done ? "Highlighted" : "Highlighting", target: on };
    case "eval": return { verb: done ? "Ran JavaScript in the page" : "Running JavaScript in the page", target: str(i.js).replace(/\s+/g, " ") };
    default: return { verb: done ? "Used the page" : "Using the page", target: "" };
  }
}

/** What an action on a reviewed page would type or run, whole: its approval shows it. */
export function pageActionText(input: Record<string, unknown> | null): string {
  const i = input ?? {};
  return str(i.action) === "eval" ? str(i.js) : str(i.action) === "type" ? str(i.text) : "";
}

/** What a helper is doing, under its card: "4 steps · Reading src/lib/api.ts". */
export function helperProgress(steps: HelperStep[], cwd?: string) {
  const last = steps[steps.length - 1];
  if (!last) return "";
  const d = describe(last.name, last.input, "running", cwd);
  return `${steps.length} ${steps.length === 1 ? "step" : "steps"} · ${d.verb} ${d.target}`.trim();
}

/** What a chat's tokens cost at a model's list price (US dollars); null without a price. Cached
 *  input is part of `input_tokens`, at the cache price when there is one. */
export function chatCost(u: AgentUsage, price: AgentModel["price"]): number | null {
  if (!price) return null;
  const cached = Math.min(u.cache_read_tokens, u.input_tokens);
  return ((u.input_tokens - cached) * price.input + cached * (price.cacheRead ?? price.input) + u.output_tokens * price.output) / 1_000_000;
}

export function fmtTokens(n: number) {
  return n >= 1_000_000 ? `${(n / 1_000_000).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n);
}

export function fmtDuration(ms: number) {
  const s = Math.max(1, Math.round(ms / 1000));
  return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

/** A step the conversation folds away: a tool call that needs nothing from the user (helpers stay
 *  in view: they run side by side, and their answers matter), or reasoning that came without an
 *  answer. */
function isStep(it: Item) {
  // (a plan stays in view, waiting or settled; so does what the user ran)
  if (it.kind === "tool") return !it.mine && it.name !== SUBAGENT && it.name !== PLAN_READY && !(it.status === "approval" && it.request) && !(it.status === "question" && it.question);
  // a hook's note folds in with the steps around it, except a Stop hook sending the agent on
  if (it.kind === "hook") return !isStopHook(it.event);
  // shown while it's the last thing that happened (the step in progress), folded away after
  if (it.kind === "retry") return true;
  return it.kind === "answer" && !it.text.trim();
}

export const isStopHook = (event: string) => event === "Stop" || event === "SubagentStop";

export type Block = { kind: "item"; item: Item; n: number } | { kind: "steps"; items: Item[]; last: number };

/** Where the last turn starts: the message that began it (not one sent while it ran). After a turn that
 *  ended, its end: a command the user runs since isn't part of it. */
export function turnStart(items: Item[]): number {
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "end" || (it.kind === "user" && !it.queued && !it.during)) return i;
    if (it.kind === "tool" && it.mine) return i - 1;
  }
  return -1;
}

/** Runs of two or more steps become one foldable group; everything else shows as it is, and so does
 *  each step from item `open` on (the turn that's running, unless the user wants it compact). */
export function toBlocks(items: Item[], open = Infinity): Block[] {
  const out: Block[] = [];
  let run: { items: Item[]; start: number } | null = null;
  const flush = () => {
    if (!run) return;
    if (run.items.length > 1) out.push({ kind: "steps", items: run.items, last: run.start + run.items.length - 1 });
    else out.push({ kind: "item", item: run.items[0], n: run.start });
    run = null;
  };
  items.forEach((it, n) => {
    if (n < open && isStep(it)) {
      if (run) run.items.push(it);
      else run = { items: [it], start: n };
    } else {
      flush();
      out.push({ kind: "item", item: it, n });
    }
  });
  flush();
  return out;
}

/** `git` subcommands that only read the repository (the harness decides what asks: tools/git.rs;
 *  this only sorts them for the summary line). */
const GIT_READS = new Set(["status", "diff", "log", "show", "blame", "grep", "ls-files", "rev-parse", "describe", "shortlog", "merge-base"]);

/** The "Always allow …" button of an approval card: the words around what it covers, and the answer
 *  it gives. For a command that's its first words (the harness's rules, never all commands); null
 *  when it isn't offered. `parts`: each thing it covers, all of them to be shown. `here`: the app
 *  may keep the rules for the project (a phone can't). */
export function alwaysAllow(name: string, req: AgentApprovalRequest, here: boolean): { what: string; parts: string[]; code: boolean; where: string; decision: AgentDecision } | null {
  if (req.warning || req.rule || req.confirm != null) return null;
  if (name !== "shell" && name !== "git") return { what: allowAllLabel(name), parts: [allowAllLabel(name)], code: false, where: "in this chat", decision: { decision: "allow-for-session" } };
  if (!req.always?.rules.length) return null;
  const parts = req.always.rules.map((r) => r.replace(/^Bash\(([\s\S]*)\)$/, "$1").replace(/:\*$/, " …"));
  const saves = here && req.always.saves;
  return { what: parts.join(", "), parts, code: true, where: saves ? "in this project" : "in this chat", decision: { decision: saves ? "allow-rule" : "allow-for-session" } };
}

/** Why a call asks whatever the chat's mode (`AgentApprovalRequest.rule`). */
export const whyAsks = (rule: string) => `Asks in every mode because ${rule}.`;

/** What "Always allow … in this chat" covers for a tool: the whole tool, for the rest of the chat. */
export function allowAllLabel(name: string) {
  if (name === "devcat_notes") return "reading notes";
  if (name === "devcat_note_write") return "saving notes";
  if (name === "web_fetch") return "fetching pages";
  if (name === "web_search") return "web searches";
  if (name === "db_query") return "queries";
  if (name === "db_dump") return "dumps";
  if (name === "db_export") return "exports";
  if (name.startsWith("k8s_")) return "cluster reads";
  if (name === "review_act") return "every action on reviewed pages, JavaScript too,";
  if (name.startsWith("review_")) return "reading reviewed pages";
  if (name.startsWith("mcp__")) return "this tool";
  return "edits";
}

/** The question on an approval card: what the call is about to do. */
export function approvalTitle(name: string, kind: AgentApprovalRequest["kind"], input: Record<string, unknown> | null) {
  const i = input ?? {};
  if (name === "web_search") return "Search the web?";
  if (name === "db_query") return kind === "query" ? `Read from ${str(i.connection)}?` : `Run this on ${str(i.connection)}? It may change data`;
  if (name === "db_dump") return `Dump ${str(i.database) || str(i.connection)} to a file?`;
  if (name === "db_export") return `Export from ${str(i.connection)} to a file?`;
  if (name === "db_drop_database") return `Drop the database ${str(i.database)} on ${str(i.connection)}? This can't be undone`;
  if (name === "devcat_notes") return "Read your DevCat notes?";
  if (name === "devcat_note_write") return i.id ? "Change a DevCat note?" : "Save a new DevCat note?";
  if (name === "review_act") return str(i.action) === "eval" ? "Run this JavaScript in the reviewed page, as you signed in there?" : "Do this in the reviewed page, as you signed in there?";
  if (name === "review_screenshot") return "Take a screenshot of the page in the Review tab?";
  if (name === "review_console" || name === "review_network") return "Read what the page in the Review tab logged and requested?";
  if (name === "review_wait") return "Watch the page in the Review tab?";
  if (name === "review_read") return "Read the page in the Review tab?";
  if (kind === "query") return `Read from ${str(i.connection)}?`;
  if (kind === "exec") return inBackground(input) ? "Run this command in the background? It goes on until it's stopped or the chat closes" : "Run this command?";
  if (kind === "fetch") return "Fetch this page?";
  if (kind === "edit-outside") return "Edit a file outside the project?";
  return `${name === "write" ? "Write" : "Edit"} ${basename(str(i.path))}?`;
}

/** A note's title: its first non-empty line without Markdown markers. The same as `noteTitle` in
 *  features/notes/store.ts, which this file can't import (it uses Tauri; this one is shared with the phone). */
function noteTitle(body: string) {
  const line = body.split("\n").map((l) => l.replace(/^\s*(#{1,6}\s+|[-*+]\s+(\[[ xX]\]\s+)?|>\s*)/, "").trim()).find(Boolean);
  return line ? line.slice(0, 120) : "Untitled note";
}

/** "read 6 files · 14 searches · ran 3 commands · 2 failed" for a group of steps. */
export function summarize(items: Item[]) {
  const reads = new Set<string>(), edits = new Set<string>();
  let searches = 0, commands = 0, gitReads = 0, noteReads = 0, noteWrites = 0, tools = 0, fetches = 0, webSearches = 0, queries = 0, failed = 0, thinkingMs = 0, hookNotes = 0;
  for (const it of items) {
    if (it.kind === "answer") thinkingMs += it.thinkingMs ?? 0;
    if (it.kind === "hook") hookNotes++;
    if (it.kind !== "tool") continue;
    if (it.status === "error") failed++;
    const target = str(it.input?.path) || str(it.input?.pattern);
    if (it.name === "read") reads.add(target);
    else if (it.name === "edit" || it.name === "write") edits.add(target);
    else if (it.name === "glob" || it.name === "grep") searches++;
    else if (it.name === "shell") commands++;
    else if (it.name === "git") {
      if (GIT_READS.has(gitArgs(it.input)[0])) gitReads++;
      else commands++;
    }
    else if (it.name === "web_fetch") fetches++;
    else if (it.name === "web_search") webSearches++;
    else if (it.name === "db_query" || it.name === "db_schema" || it.name === "k8s_get" || it.name === "k8s_logs") queries++;
    else if (it.name === "devcat_notes") noteReads++;
    else if (it.name === "devcat_note_write") noteWrites++;
    else if (it.name === "devcat_connections") continue;
    else if (it.name !== "todo_write") tools++;
  }
  const n = (k: number, one: string, many = `${one}s`) => `${k} ${k === 1 ? one : many}`;
  const parts = [
    reads.size && `read ${n(reads.size, "file")}`,
    edits.size && `edited ${n(edits.size, "file")}`,
    searches && n(searches, "search", "searches"),
    gitReads && n(gitReads, "git lookup"),
    noteReads && n(noteReads, "note lookup"),
    noteWrites && `saved ${n(noteWrites, "note")}`,
    commands && `ran ${n(commands, "command")}`,
    webSearches && n(webSearches, "web search", "web searches"),
    fetches && `fetched ${n(fetches, "page")}`,
    queries && n(queries, "query", "queries"),
    tools && `used ${n(tools, "tool")}`,
    hookNotes && n(hookNotes, "hook message"),
  ].filter(Boolean) as string[];
  if (!parts.length && thinkingMs) parts.push(`thought for ${fmtDuration(thinkingMs)}`);
  return { text: parts.join(" · "), failed, explored: !edits.size && !commands && !tools && !queries && !noteWrites };
}

/** Files a chat changed, with lines added / removed. */
export function editedFiles(items: Item[]) {
  const m = new Map<string, { plus: number; minus: number }>();
  for (const it of items) {
    if (it.kind !== "tool" || it.status !== "done" || (it.name !== "edit" && it.name !== "write")) continue;
    const d = describe(it.name, it.input, it.status);
    const f = m.get(d.target) ?? { plus: 0, minus: 0 };
    m.set(d.target, { plus: f.plus + (d.plus ?? 0), minus: f.minus + (d.minus ?? 0) });
  }
  return [...m.entries()];
}

/** The edited files git still sees changed (what the Diff view shows): files outside the
 *  repository, or committed or reverted since, drop out. `git` is the folder's status. */
export function stillChanged(files: [string, { plus: number; minus: number }][], git: { isRepo: boolean; root?: string | null; files: { path: string }[] } | null, cwd: string) {
  if (!git?.isRepo || !git.root) return [];
  const norm = (p: string) => {
    const s = p.replace(/\\/g, "/").replace(/\/+$/, "");
    return /^[a-z]:\//i.test(s) ? s.toLowerCase() : s;
  };
  const root = norm(git.root);
  const changed = new Set(git.files.map((f) => norm(`${root}/${f.path}`)));
  const base = norm(cwd);
  // in a folder on an SSH host the agent writes the host's paths (`/srv/app/x`, `~/x`): on the
  // same `ssh://dest[:port]` (lib/remotePath.ts, not imported here: the phone's build shares this file)
  const host = /^ssh:\/\/[^/]+/.exec(cwd)?.[0];
  const onHost = (p: string) => (host && (p.startsWith("/") || p.startsWith("~")) ? `${host}${p.startsWith("/") ? p : `/${p}`}` : p);
  return files.filter(([p]) => {
    p = onHost(p);
    const abs = /^([a-z]:)?[\\/]/i.test(p) || p.startsWith("ssh://") ? norm(p) : norm(`${base}/${p}`);
    return changed.has(abs);
  });
}

/** More cells than this (lines before × lines after) aren't compared line by line. */
const MAX_DIFF = 1_000_000;

/** Lines of a diff for an edit (`before` → `after`): removed `-`, added `+`, and ` ` for the ones
 *  that stay. */
export function diffRows(before: string, after: string): (readonly ["-" | "+" | " ", string])[] {
  const split = (s: string) => (s ? s.replace(/\n$/, "").split("\n") : []);
  const a = split(before), b = split(after);
  const rows: (readonly ["-" | "+" | " ", string])[] = [];
  let start = 0, endA = a.length, endB = b.length;
  while (start < endA && start < endB && a[start] === b[start]) rows.push([" ", a[start++]]);
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB--; }
  const n = endA - start, m = endB - start;
  if (n && m && n * m <= MAX_DIFF) {
    // the longest run of lines both have, from the end
    const w = m + 1;
    const common = new Uint32Array((n + 1) * w);
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) common[i * w + j] = a[start + i] === b[start + j] ? common[(i + 1) * w + j + 1] + 1 : Math.max(common[(i + 1) * w + j], common[i * w + j + 1]);
    let i = 0, j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && a[start + i] === b[start + j]) { rows.push([" ", a[start + i]]); i++; j++; }
      else if (i < n && (j === m || common[(i + 1) * w + j] >= common[i * w + j + 1])) rows.push(["-", a[start + i++]]);
      else rows.push(["+", b[start + j++]]);
    }
  } else {
    for (let i = start; i < endA; i++) rows.push(["-", a[i]]);
    for (let j = start; j < endB; j++) rows.push(["+", b[j]]);
  }
  for (let i = endA; i < a.length; i++) rows.push([" ", a[i]]);
  return rows;
}

const count = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;

/** What came of a step, in a few words under its row: "120 lines", "3 matches", "Exit 1 · …". Empty
 *  when the row says it all. */
export function resultLine(t: ToolItem): string {
  if (t.status !== "done" && t.status !== "error") return "";
  const out = t.output.trimEnd();
  if (!out) return "";
  const all = out.split("\n");
  const said = all.filter((l) => l.trim() && !/^\(.*\)$/.test(l.trim()));
  if (t.name === "shell" || t.name === "git") {
    const code = /^\(exit code (-?\d+)\)$/.exec(all[all.length - 1])?.[1];
    const last = lastLines(said[said.length - 1] ?? "", 1).trim();
    return [code ? `Exit ${code}` : "", last || (code ? "" : "No output")].filter(Boolean).join(" · ").slice(0, 300);
  }
  if (t.status === "error") return all[0].slice(0, 300);
  switch (t.name) {
    case "read": {
      const part = /\(showing lines (\d+)-(\d+) of (\d+)/.exec(all[all.length - 1]);
      if (part) return `Lines ${part[1]}–${part[2]} of ${part[3]}`;
      const n = all.filter((l) => /^\s*\d+\t/.test(l)).length;
      if (n) return count(n, "line");
      return said.length ? (/^\s*\d+\t/.test(said[0]) ? "" : said.length === 1 ? said[0].slice(0, 300) : count(said.length, "entry", "entries")) : out === "(empty file)" ? "Empty file" : "Empty folder";
    }
    case "glob": {
      if (out.startsWith("No ")) return out.replace(/\.$/, "");
      const more = Number(/^\(and (\d+) more/.exec(all[all.length - 1])?.[1] ?? 0);
      return `Found ${count(said.length + more, "file")}`;
    }
    case "grep": {
      if (out.startsWith("No ")) return "No matches";
      const total = /^\((\d+) (matches|files) in all/.exec(all[all.length - 1]);
      if (total) return `${Number(total[1]).toLocaleString("en-US")} ${total[2]}`;
      const mode = str(t.input?.output_mode);
      if (mode === "files") return count(said.length, "file");
      if (mode === "count") return `${count(said.reduce((n, l) => n + Number(/: (\d+)$/.exec(l)?.[1] ?? 0), 0), "match", "matches")} in ${count(said.length, "file")}`;
      return count(said.filter((l) => /:\d+: /.test(l)).length || said.length, "match", "matches");
    }
    case "db_query": {
      const rows = /^\((\d+ rows?)\b(?:.*?(\d+ ms)\)$)?/.exec(all[all.length - 1]);
      return rows ? [rows[1], rows[2]].filter(Boolean).join(", ") : all[0].slice(0, 300);
    }
    case "web_fetch": return fmtBytes(out.length);
    // the row, the diff or the panel above the chat box shows it
    case "edit": case "write": case "todo_write": case SUBAGENT: return "";
    default: return said.length > 1 ? `${said[0].slice(0, 200)} … ${count(said.length, "line")}` : (said[0] ?? out).slice(0, 300);
  }
}
