// A Claude Code session's sub-agents (the Agent / Task tool): what the computer says of them
// (`claude_subagents`, src-tauri/src/claude/subagents.rs), whether one still runs, the words for it,
// and an agent's own transcript made ready for the chat's pieces.
// No runtime imports but steptime.ts: `pnpm mobile:check-claude` checks it with plain node.
import { elapsed } from "./steptime.ts";

export interface SubAgent {
  id: string;
  agentType?: string | null;
  description?: string | null;
  model?: string | null;
  /** The tool call that started it: the step card it belongs to. */
  toolUseId?: string | null;
  finished?: boolean;
  /** Stopped or interrupted, as its own files say. */
  stopped?: boolean;
  startedMs?: number | null;
  writtenMs?: number | null;
}
export interface SubAgentList { nowMs: number; total: number; agents: SubAgent[] }

/** What the phone knows of the Claude Code that runs the session. */
export interface Life {
  /** One runs on it now; false: it's gone; null: not known (it may run outside DevCat). */
  live: boolean | null;
  /** When that one started. */
  since?: number | null;
}

/** `quiet`: nothing says it finished or stopped, and nothing says it runs. */
export type AgentState = "running" | "finished" | "stopped" | "quiet";
export interface Agent { a: SubAgent; state: AgentState }

/** An agent writes nothing while a command of its runs: with the session's Claude Code alive, this
 *  long without a word still reads as running (a command's longest usual time). */
const QUIET = 10 * 60_000;
/** Without knowing of a live Claude Code, only a write this fresh says it runs. */
const FRESH = 60_000;

/** What the phone's lists say of the Claude Code on a session: a terminal of the computer's or a
 *  phone's run that is on it now, and since when. `pty`: the terminal the chat was opened in, which
 *  may be gone since. Times are by the computer's clock; an older computer's runs have none. */
export function sessionLife(sessionId: string | null, pty: string | undefined, lists: {
  loaded: boolean;
  terms: { id: string; agent?: boolean; session?: string | null; startedAt?: number | null }[];
  agents: Record<string, { ptyId: string; sessionId?: string | null; status?: string }>;
  runs: { sessionId?: string | null; busy: boolean; startedAt?: number | null }[];
}): { life: Life; working: boolean } {
  const { loaded, terms, agents, runs } = lists;
  if (sessionId) {
    const status = Object.values(agents).find((a) => a.sessionId === sessionId && terms.some((t) => t.id === a.ptyId));
    const term = status ? terms.find((t) => t.id === status.ptyId) : terms.find((t) => t.agent && t.session === sessionId && !agents[t.id]?.sessionId);
    if (term) return { life: { live: true, since: term.startedAt }, working: status?.status === "working" };
    const run = runs.find((r) => r.sessionId === sessionId);
    if (run) return { life: { live: true, since: run.startedAt }, working: run.busy };
  }
  if (pty && loaded && !terms.some((t) => t.id === pty)) return { life: { live: false }, working: false };
  return { life: { live: null }, working: false };
}

export function agentState(a: SubAgent, life: Life, now: number): AgentState {
  if (a.finished) return "finished";
  if (a.stopped || life.live === false) return "stopped";
  const at = a.writtenMs;
  if (!at) return "quiet";
  // written before the session's Claude Code started: the one that ran it is gone
  if (life.since && at < life.since) return "stopped";
  return now - at < (life.live ? QUIET : FRESH) ? "running" : "quiet";
}

/** The computer's times on the phone's clock. */
export function onPhoneClock(list: SubAgentList, now = Date.now()): SubAgentList {
  const skew = now - list.nowMs;
  const move = (t?: number | null) => (t ? t + skew : t);
  return { ...list, nowMs: now, agents: list.agents.map((a) => ({ ...a, startedMs: move(a.startedMs), writtenMs: move(a.writtenMs) })) };
}

/** Running ones first, then the newest. */
export function ordered(agents: SubAgent[], life: Life, now: number): Agent[] {
  return agents
    .map((a) => ({ a, state: agentState(a, life, now) }))
    .sort((x, y) => Number(y.state === "running") - Number(x.state === "running") || (y.a.startedMs ?? y.a.writtenMs ?? 0) - (x.a.startedMs ?? x.a.writtenMs ?? 0));
}

// The list is asked for every few seconds and most answers say nothing new. A screen draws again only
// for what it shows, so these two say what that is.

/** All that's shown of the list: the row, the list, an agent's page and the step cards. */
export const listShown = (total: number, agents: Agent[], now: number) =>
  JSON.stringify([total, agents.map((h) => [h.a.id, h.a.agentType, h.a.model, h.a.description, h.a.writtenMs, cardOf(h, now)])]);

/** What a step card of the conversation shows of its agent. Not when it last wrote, while it runs:
 *  that changes all the time, and the conversation isn't drawn again for it. */
export const cardOf = (h: Agent, now: number) =>
  [h.a.id, h.a.toolUseId, h.state, h.a.startedMs, h.state === "running" ? "" : stateText(h, now).split(" · ")[0]];

export const summaryText = (total: number, running: number) => `${total} sub-agent${total === 1 ? "" : "s"}${running ? ` · ${running} running` : ""}`;

export function agoText(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s ago`;
  if (s < 3600) return `${Math.floor(s / 60)}m ago`;
  return s < 86_400 ? `${Math.floor(s / 3600)}h ago` : `${Math.floor(s / 86_400)}d ago`;
}

/** "Running · 2m 05s", "Finished · ran 40s", "Stopped", "Last wrote 12m ago". Offline, what was
 *  running is only what was last seen, and no time goes on. */
export function stateText({ a, state }: Agent, now: number, online = true): string {
  const ran = a.startedMs && a.writtenMs ? ` · ran ${elapsed(a.writtenMs - a.startedMs)}` : "";
  if (state === "finished") return `Finished${ran}`;
  if (state === "stopped") return `Stopped${ran}`;
  if (state === "running") return !online ? "Was running when last seen" : a.startedMs ? `Running · ${elapsed(now - a.startedMs)}` : "Running";
  return a.writtenMs ? `Last wrote ${agoText(now - a.writtenMs)}` : "Not known if it runs";
}

/** When it last wrote, where [`stateText`] doesn't say it. */
export const wroteText = ({ a, state }: Agent, now: number) => (state !== "quiet" && a.writtenMs ? `wrote ${agoText(now - a.writtenMs)}` : "");

/** How long until the list is asked for again: soon while something runs or could start. */
export const pollAfter = (running: boolean, working: boolean) => (running || working ? 5_000 : 20_000);

/** A computer whose DevCat has no sub-agent commands says this. */
export const noSuchCommand = (message: string) => /isn't available from/.test(message);

type Obj = Record<string, unknown>;
const obj = (v: unknown): Obj | null => (v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : null);

/** Claude Code's own mark of a stop: nobody typed it. */
const interrupted = (content: unknown) => (Array.isArray(content) ? content : [content]).some((b) => {
  const text = typeof b === "string" ? b : obj(b)?.text;
  return typeof text === "string" && text.startsWith("[Request interrupted by user");
});

/** Whether a user entry's content is the task `prompt` (which the computer may have cut, with "…"). */
function isTask(content: unknown, prompt: string): boolean {
  const said = typeof content === "string" ? content : (Array.isArray(content) ? content : []).flatMap((b) => (obj(b)?.type === "text" ? [String(obj(b)!.text)] : [])).join("\n");
  return said === prompt || (prompt.endsWith("…") && said.startsWith(prompt.slice(0, -1)));
}

/** An agent's own entries for the chat (`fromTranscript`): they are the conversation here, not a
 *  side chain; the mark of a stop goes (the page says "Stopped"); and the report it hands back with a
 *  tool is its answer. `prompt`: the task the computer sent, which is shown above them, so its entry
 *  goes too (the first one, or the one that says it, when another kind of entry is before it). Without
 *  one the entry stays: it's the only place the task shows. */
export function agentEntries(entries: unknown[], prompt: string | null): unknown[] {
  return entries.flatMap((raw) => {
    const e = obj(raw);
    const m = obj(e?.message);
    if (!e || (e.type === "user" && (interrupted(m?.content) || (!!prompt && (e.parentUuid === null || isTask(m?.content, prompt)))))) return [];
    const content = m && e.type === "assistant" && Array.isArray(m.content)
      ? m.content.map((b) => {
          const o = obj(b);
          const report = o?.type === "tool_use" && o.name === "SubagentHandback" ? obj(o.input)?.message : null;
          return typeof report === "string" ? { type: "text", text: report } : b;
        })
      : null;
    return [{ ...e, isSidechain: false, ...(content && { message: { ...m, content } }) }];
  });
}
