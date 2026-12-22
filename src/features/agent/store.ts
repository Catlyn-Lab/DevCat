// DevCat Agent chats: one per AI workspace tab. The backend runs the turn and reports through
// `agent-event`; this store turns the session log (on open) and the live events into a list of
// items the chat view draws: user messages, answers, tool steps and turn summaries.
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { api, errMsg } from "../../lib/api";
import { useProviders } from "../claude/providers";
import { basename, chatTabTitle } from "../claude/open";
import { carryTabColor } from "../claude/tabColorsStore";
import { useTabs } from "../../store/tabs";
import { WINDOW_LABEL } from "../../lib/windows";
import type { AiProvider, AgentModel, AgentDecision, AgentLiveEvent, AgentPlanAnswer, AgentPolicy } from "../../lib/types";
import { CHECKPOINT, ZERO, applyAll, contextWindow, itemsFromLog, lastContext, type ChatView, type ToolStatus } from "./model";
import { confirmDialog } from "../connections/dialogs";

export { contextWindow, type Item, type ToolStatus } from "./model";

export interface Chat extends ChatView {
  sessionId: string | null;
  /** The DevCat Agent connection (for its model list). */
  providerId: string;
  model: string;
  providerName: string;
  opening: boolean;
  policy: AgentPolicy;
  /** Files attached to the message being written (paths). */
  attachments: string[];
  /** Run its commands in the OS sandbox (where there is one: see `useSandbox`). */
  sandbox: boolean;
  /** How hard the model thinks (see `EFFORTS`). */
  effort: Effort;
}

/** How hard the model thinks: `auto` leaves it to the provider (nothing is sent). */
export type Effort = "auto" | "low" | "medium" | "high" | "xhigh" | "max";
export const EFFORTS: { id: Effort; label: string; hint: string }[] = [
  { id: "auto", label: "Auto", hint: "the model's own default" },
  { id: "low", label: "Low", hint: "quick answers, little reasoning" },
  { id: "medium", label: "Medium", hint: "some reasoning" },
  { id: "high", label: "High", hint: "careful reasoning" },
  { id: "xhigh", label: "Extra high", hint: "more reasoning (Claude 4.7 and later; High elsewhere)" },
  { id: "max", label: "Max", hint: "as much as it takes (slow, costs more)" },
];

const KEY_POLICY = "devcat.agent.policy";
const KEY_SANDBOX = "devcat.agent.sandbox";
const KEY_EFFORT = "devcat.agent.effort";

const savedEffort = (): Effort => {
  try {
    const e = localStorage.getItem(KEY_EFFORT);
    return EFFORTS.some((x) => x.id === e) ? (e as Effort) : "auto";
  } catch {
    return "auto";
  }
};

const savedSandbox = () => {
  try {
    return localStorage.getItem(KEY_SANDBOX) === "1";
  } catch {
    return false;
  }
};

/** Whether this computer has the OS sandbox (asked once). */
export const useSandbox = create<{ available: boolean | null; reason: string | null }>(() => ({ available: null, reason: null }));
let sandboxAsked = false;
export function loadSandbox() {
  if (sandboxAsked) return;
  sandboxAsked = true;
  api.agentSandbox().then((s) => useSandbox.setState(s), (e) => useSandbox.setState({ available: false, reason: errMsg(e) }));
}

function savedPolicy(): AgentPolicy {
  try {
    const p = localStorage.getItem(KEY_POLICY);
    return p === "auto-edit" || p === "bypass" ? p : "ask";
  } catch {
    return "ask";
  }
}

const emptyChat = (): Chat => ({ sessionId: null, providerId: "", title: "", model: "", providerName: "", busy: false, opening: true, error: null, items: [], usage: ZERO, policy: savedPolicy(), context: null, attachments: [], contextTokens: 0, sandbox: savedSandbox(), effort: savedEffort() });

export const useAgent = create<{ chats: Record<string, Chat> }>(() => ({ chats: {} }));

function patch(tabId: string, f: (c: Chat) => Partial<Chat>) {
  useAgent.setState((s) => {
    const c = s.chats[tabId] ?? emptyChat();
    return { chats: { ...s.chats, [tabId]: { ...c, ...f(c) } } };
  });
}

const tabOfSession = (sessionId: string) => Object.entries(useAgent.getState().chats).find(([, c]) => c.sessionId === sessionId)?.[0];

// Streamed text arrives in many small events: apply them once per frame, all at once, so the
// chat redraws at most ~60 times a second however fast the model writes.
const queued = new Map<string, AgentLiveEvent[]>();
let frame = 0;
function flush() {
  frame = 0;
  const batch = [...queued.entries()];
  queued.clear();
  for (const [tabId, events] of batch) patch(tabId, (c) => applyAll(c, events));
}

// Events are numbered (`seq`) per chat: ones that arrive while a chat opens wait for it, and ones
// it already got from `agentOpen` (or before) are skipped.
type Numbered = { event: AgentLiveEvent; seq?: number };
const lastSeq = new Map<string, number>();
const opening = new Map<string, Numbered[]>();

function queue(tabId: string, sessionId: string, events: Numbered[]) {
  const list = queued.get(tabId) ?? [];
  for (const e of events) {
    if (e.seq !== undefined) {
      if (e.seq <= (lastSeq.get(sessionId) ?? 0)) continue;
      lastSeq.set(sessionId, e.seq);
    }
    list.push(e.event);
  }
  queued.set(tabId, list);
  frame ||= requestAnimationFrame(flush);
}

let listening: Promise<unknown> | null = null;
function ensureListening() {
  listening ??= listen<{ sessionId: string; event: AgentLiveEvent; seq?: number }>("agent-event", (ev) => {
    const { sessionId, event, seq } = ev.payload;
    const early = opening.get(sessionId);
    if (early) return void early.push({ event, seq });
    const tabId = tabOfSession(sessionId);
    if (tabId) queue(tabId, sessionId, [{ event, seq }]);
  });
  return listening;
}

/** Open the chat of a tab: resume `sessionId` (running or saved) or start a new session.
 *  `connId`: the connection the chat is about (opened from it). `ghost`: a ghost chat, tied to this
 *  window (closing it deletes the chat). */
export async function openChat(tabId: string, cwd: string, providerId: string, sessionId: string | null, connId: string | null = null, ghost = false): Promise<string | null> {
  await ensureListening();
  patch(tabId, () => ({ opening: true, error: null }));
  const early: Numbered[] = [];
  if (sessionId) opening.set(sessionId, early);
  try {
    const o = await api.agentOpen(cwd, providerId, sessionId, connId, ghost ? WINDOW_LABEL : null);
    lastSeq.set(o.sessionId, o.seq ?? 0);
    // A turn still running: its events so far come after the log.
    patch(tabId, (c) => applyAll({
      ...c, sessionId: o.sessionId, providerId, title: o.title, model: o.model, providerName: o.providerName, busy: o.busy, opening: false,
      items: itemsFromLog(o.events), usage: o.usage, context: o.context, contextTokens: lastContext(o.events), shells: o.shells ?? [],
    }, o.live ?? []));
    // then what was sent while it opened (minus what `live` already had)
    if (early.length) queue(tabId, o.sessionId, early);
    return o.sessionId;
  } catch (e) {
    patch(tabId, () => ({ opening: false, error: errMsg(e) }));
    return null;
  } finally {
    if (sessionId && opening.get(sessionId) === early) opening.delete(sessionId);
  }
}

export async function closeChat(tabId: string) {
  // Forget the chat right away, so a chat opened again in the same tab (a remount) is never
  // wiped out by this close finishing later.
  const c = useAgent.getState().chats[tabId];
  useAgent.setState((s) => {
    const { [tabId]: _, ...rest } = s.chats;
    return { chats: rest };
  });
  if (c?.sessionId) {
    lastSeq.delete(c.sessionId);
    await api.agentClose(c.sessionId).catch(() => {});
  }
}

/** Run a command the user typed (`!command`) in the chat's folder. False when it didn't start. */
export async function runCommand(tabId: string, command: string): Promise<boolean> {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId) return false;
  try {
    await api.agentRunCommand(c.sessionId, command, c.sandbox && useSandbox.getState().available === true);
    return true;
  } catch (e) {
    patch(tabId, () => ({ error: errMsg(e) }));
    return false;
  }
}

/** `mentions`: the paths the text names with `@`: they go to the model with it. `typed`: the user sends
 *  the chat box; else (a review's notes) the files waiting there stay for their own message. */
export async function send(tabId: string, text: string, mentions: string[] = [], typed = true): Promise<boolean> {
  const c = useAgent.getState().chats[tabId];
  // while it works too: the message goes in before its next step
  if (!c?.sessionId || (!text.trim() && !(typed && c.attachments.length))) return false;
  try {
    // the window decides when the conversation gets summarized
    const provider = useProviders.getState().providers.find((p) => p.id === c.providerId);
    const models = provider ? await connectionModels(provider) : [];
    // where there's no sandbox, a saved "on" doesn't stop the chat
    const sandbox = c.sandbox && useSandbox.getState().available === true;
    // the mode as it is now: it may have been switched while the models were listed
    const sendIt = () => api.agentSend(c.sessionId!, text.trim(), useAgent.getState().chats[tabId]?.policy ?? c.policy, c.model || null, typed ? c.attachments : [], contextWindow(c.model, models).tokens, sandbox, c.effort, mentions);
    try {
      await sendIt();
    } catch (e) {
      // ended elsewhere (a phone, or a scheduled job's next run): open it again and send
      const tab = useTabs.getState().tabs.find((t) => t.id === tabId);
      // (a closed ghost chat is gone for good)
      if (!errMsg(e).startsWith("This chat is closed") || !tab || tab.type !== "claude" || tab.ghost) throw e;
      if (!(await openChat(tabId, tab.cwd, c.providerId, c.sessionId, tab.connId ?? null))) throw e;
      await sendIt();
    }
    if (typed) patch(tabId, () => ({ attachments: [] }));
    return true;
  } catch (e) {
    patch(tabId, () => ({ error: errMsg(e) }));
    return false;
  }
}

/** Stop the agent; its background commands go on unless `shells`. */
export function stop(tabId: string, shells = false) {
  const c = useAgent.getState().chats[tabId];
  if (c?.sessionId) void api.agentStop(c.sessionId, shells).catch(() => {});
}

export async function answer(tabId: string, toolUseId: string, decision: AgentDecision) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId) return;
  // show it at once; the backend confirms with toolCall / toolResult
  patch(tabId, (x) => ({ items: x.items.map((i) => (i.kind === "tool" && i.id === toolUseId ? { ...i, request: null, status: decision.decision === "deny" ? "denied" : "running" } : i)) }));
  await api.agentApprove(c.sessionId, toolUseId, decision).catch((e) => patch(tabId, () => ({ error: errMsg(e) })));
}

export function setSandbox(tabId: string, sandbox: boolean) {
  try { localStorage.setItem(KEY_SANDBOX, sandbox ? "1" : "0"); } catch { /* private mode */ }
  patch(tabId, () => ({ sandbox }));
}

export function setEffort(tabId: string, effort: Effort) {
  try { localStorage.setItem(KEY_EFFORT, effort); } catch { /* private mode */ }
  patch(tabId, () => ({ effort }));
}

/** The mode the chip shows and the next message brings. */
function keepPolicy(tabId: string, policy: AgentPolicy) {
  try { localStorage.setItem(KEY_POLICY, policy); } catch { /* private mode */ }
  patch(tabId, () => ({ policy }));
}

export function setPolicy(tabId: string, policy: AgentPolicy) {
  keepPolicy(tabId, policy);
  // a running turn follows at once; otherwise the next message brings it
  const c = useAgent.getState().chats[tabId];
  if (c?.sessionId && c.busy) void api.agentPolicy(c.sessionId, policy).catch((e) => patch(tabId, () => ({ error: errMsg(e) })));
}

/** Answer the model's question (ask_user). */
export async function answerQuestion(tabId: string, toolUseId: string, text: string) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId || !text.trim()) return;
  patch(tabId, (x) => ({ items: x.items.map((i) => (i.kind === "tool" && i.id === toolUseId ? { ...i, status: "running", question: null } : i)) }));
  await api.agentAnswer(c.sessionId, toolUseId, text.trim()).catch((e) => patch(tabId, () => ({ error: errMsg(e) })));
}

/** Answer the model's plan (plan_ready). Starting it switches the running turn's mode (the harness
 *  does), and the chip follows; no message is sent. */
export async function answerPlan(tabId: string, toolUseId: string, reply: AgentPlanAnswer) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId) return;
  const show = (from: ToolStatus, to: ToolStatus) => patch(tabId, (x) => ({ items: x.items.map((i) => (i.kind === "tool" && i.id === toolUseId && i.status === from ? { ...i, status: to } : i)) }));
  show("plan", "running");
  try {
    await api.agentPlan(c.sessionId, toolUseId, reply);
    if (reply.choice === "start") keepPolicy(tabId, reply.policy);
  } catch (e) {
    // it didn't get there: the card comes back (a result that did arrive stays)
    show("running", "plan");
    patch(tabId, () => ({ error: errMsg(e) }));
  }
}

/** Attach files to the message being written: paths, or files dropped / pasted (saved first). */
export async function attach(tabId: string, files: (string | File)[]) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId) return;
  const paths: string[] = [];
  for (const f of files) {
    if (typeof f === "string") paths.push(f);
    else {
      try {
        paths.push(await api.agentAttach(c.sessionId, f.name || "pasted", await toBase64(f)));
      } catch (e) {
        patch(tabId, () => ({ error: `${f.name}: ${errMsg(e)}` }));
      }
    }
  }
  patch(tabId, (x) => ({ attachments: [...x.attachments, ...paths.filter((p) => !x.attachments.includes(p))] }));
}

export function unattach(tabId: string, path: string) {
  patch(tabId, (x) => ({ attachments: x.attachments.filter((p) => p !== path) }));
}

function toBase64(f: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(f);
  });
}

/** Model for this chat's next messages. */
export function setModel(tabId: string, model: string) {
  patch(tabId, () => ({ model }));
}

const modelLists = new Map<string, Promise<AgentModel[]>>();
/** Models of a DevCat Agent connection, with their context windows (asked once per window and connection). */
export function connectionModels(provider: AiProvider): Promise<AgentModel[]> {
  if (!provider.agent) return Promise.resolve([]);
  let p = modelLists.get(provider.id);
  if (!p) {
    p = api.agentModels(provider.agent, provider.id, null).catch(() => []);
    modelLists.set(provider.id, p);
  }
  return p;
}

export function dismissError(tabId: string) {
  patch(tabId, () => ({ error: null }));
}

/** Put a message back in the chat box to write it again. */
export function writeAgain(tabId: string, text: string) {
  patch(tabId, () => ({ draft: text, draftElsewhere: null }));
}

/** The chat box took the unsent messages back. */
export function clearDraft(tabId: string) {
  patch(tabId, () => ({ draft: null, draftElsewhere: null }));
}

/** Allow the hooks of a chat's folder as the chat shows them (`digest`); the chat's context updates
 *  when they're on, or with the hooks as they are now when they changed meanwhile. */
export async function trustHooks(tabId: string, digest: string) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId) return;
  try {
    await api.agentTrustHooks(c.sessionId, digest);
  } catch (e) {
    patch(tabId, () => ({ error: errMsg(e) }));
  }
}

/** Go back to one of the user's messages (`key`: its item) to write it again: the tab shows a new
 *  chat with the conversation before it, and the message in the chat box. The chat it came from is
 *  kept as it was (in Sessions). */
export async function editMessage(tabId: string, key: string) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId || c.busy) return;
  const at = c.items.findIndex((i) => i.key === key);
  const it = c.items[at];
  if (!it || it.kind !== "user") return;
  const nth = c.items.slice(0, at).filter((i) => i.kind === "user" && !i.queued && i.text === it.text).length;
  if (!(await mayEndShells(tabId, "Edit this message?", "Stop & edit"))) return;
  // (the chat may have moved on while that was asked: a phone's message, another chat in the tab)
  const now = useAgent.getState().chats[tabId];
  if (now?.sessionId !== c.sessionId || now.busy) return;
  try {
    const id = await api.agentFork(c.sessionId, it.text, nth);
    const old = c.sessionId;
    // the same tab goes on under the new chat: its color comes along
    carryTabColor(old, id);
    // the tab's chat changes (AgentChat opens it); what was written comes back to the chat box
    // (no session until the new one is open: a message sent meanwhile mustn't go to the old one)
    patch(tabId, () => ({ draft: it.text, draftElsewhere: null, attachments: it.attachments, sessionId: null, opening: true }));
    useTabs.getState().update(tabId, { sessionId: id } as never);
    lastSeq.delete(old);
    await api.agentClose(old).catch(() => {});
  } catch (e) {
    patch(tabId, () => ({ error: errMsg(e) }));
  }
}

/** Show another chat in this tab: a new one (`/clear`), or a saved one (`/resume`). The one it had is
 *  kept, in Sessions (a ghost chat isn't). */
async function switchChat(tabId: string, sessionId: string | null, title: string | null) {
  const c = useAgent.getState().chats[tabId];
  const tab = useTabs.getState().tabs.find((t) => t.id === tabId);
  if (!c?.sessionId || c.busy || !tab || tab.type !== "claude") return;
  if (!(await mayEndShells(tabId, sessionId ? "Go on with another chat?" : "Clear the chat?", "Stop & go on"))) return;
  const old = c.sessionId;
  // (no session until the other one is open: a message sent meanwhile mustn't go to the old one)
  patch(tabId, () => ({ ...emptyChat(), providerId: c.providerId, providerName: c.providerName, attachments: c.attachments, policy: c.policy, sandbox: c.sandbox, effort: c.effort }));
  lastSeq.delete(old);
  await api.agentClose(old).catch(() => {});
  if (sessionId) {
    // the tab's color comes along (a chat with a color of its own keeps that one)
    carryTabColor(old, sessionId);
    useTabs.getState().update(tabId, { sessionId, ...(title && !tab.connId ? { title: chatTabTitle(tab.cwd, title) } : {}) } as never);
    return;
  }
  const id = await openChat(tabId, tab.cwd, c.providerId, null, tab.connId ?? null, !!tab.ghost);
  if (!id) return;
  carryTabColor(old, id);
  // the model picked for this chat stays, as in Claude Code
  if (c.model) patch(tabId, () => ({ model: c.model }));
  useTabs.getState().update(tabId, { sessionId: id, ...(tab.connId || tab.ghost ? {} : { title: `${basename(tab.cwd)} · ${c.providerName}` }) } as never);
}

/** Before a chat ends: its background commands end with it. */
export async function mayEndShells(tabId: string, title: string, confirmLabel: string): Promise<boolean> {
  const n = useAgent.getState().chats[tabId]?.shells?.filter((s) => s.state === "running").length ?? 0;
  return !n || confirmDialog({ title, message: `${n === 1 ? "A command runs" : `${n} commands run`} in the background of this chat. ${n === 1 ? "It stops" : "They stop"} when the chat ends.`, confirmLabel, danger: true });
}

/** `/clear`: a new chat in this tab. */
export const clearChat = (tabId: string) => switchChat(tabId, null, null);

/** `/resume`: go on with a saved chat in this tab, or in the tab that has it open. */
export async function resumeChat(tabId: string, sessionId: string, title: string) {
  const open = tabOfSession(sessionId);
  if (open) return useTabs.getState().activate(open);
  await switchChat(tabId, sessionId, title);
}

/** Put the chat folder's files back to how they were before one of the user's messages (`key`: its
 *  item), after showing what that changes. The agent is told with the next message. */
export async function restoreFiles(tabId: string, key: string) {
  const c = useAgent.getState().chats[tabId];
  if (!c?.sessionId || c.busy) return;
  const at = c.items.findIndex((i) => i.key === key);
  const it = c.items[at];
  if (!it || it.kind !== "user") return;
  const nth = c.items.slice(0, at).filter((i) => i.kind === "user" && !i.queued && i.text === it.text).length;
  const note = (text: string) => patch(tabId, (ch) => ({ items: [...ch.items, { kind: "hook", key: `restore-${Date.now()}`, event: CHECKPOINT, text }] }));
  try {
    const preview = await api.agentRestore(c.sessionId, it.text, nth, true);
    if (preview.files.length === 0) {
      note("The files are as they were before that message already: nothing to put back.");
      return;
    }
    const verb = { added: "deleted (added since)", modified: "put back", deleted: "brought back" } as const;
    const shown = preview.files.slice(0, 40).map(([p, s]) => `${p} — ${verb[s]}`).join("\n");
    const more = preview.files.length > 40 ? `\n… and ${preview.files.length - 40} more` : "";
    const ok = await confirmDialog({
      title: `Put ${preview.files.length} file${preview.files.length === 1 ? "" : "s"} back?`,
      message: "The project's files go back to how they were before this message: what the agent (and you) changed in them since is undone. The chat stays as it is, and the files as they are now are saved first, so this can be undone too.",
      code: shown + more,
      confirmLabel: "Put back",
      danger: true,
    });
    if (!ok) return;
    const done = await api.agentRestore(c.sessionId, it.text, nth, false);
    note(`Put ${done.files.length} file${done.files.length === 1 ? "" : "s"} back to how they were before “${it.text.slice(0, 60)}${it.text.length > 60 ? "…" : ""}”. The agent hears it with your next message.`);
  } catch (e) {
    patch(tabId, () => ({ error: errMsg(e) }));
  }
}

/** Rename a saved chat; its open tab and chat take the new name. */
export async function renameChat(sessionId: string, title: string) {
  await api.agentRename(sessionId, title);
  const name = title.trim().split(/\s+/).join(" ");
  const chats = useAgent.getState().chats;
  const tabs = useTabs.getState();
  for (const t of tabs.tabs) {
    if (t.type !== "claude" || (t.sessionId !== sessionId && chats[t.id]?.sessionId !== sessionId)) continue;
    const focus = t.connId ? chats[t.id]?.context?.focus : null;
    tabs.update(t.id, { title: focus ? `${focus} · ${name.slice(0, 28)}${name.length > 28 ? "…" : ""}` : chatTabTitle(t.cwd, name) } as never);
    if (chats[t.id]) patch(t.id, () => ({ title: name }));
  }
}
