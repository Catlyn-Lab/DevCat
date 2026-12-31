// What the bots' views on the computer and on the phone both need, without anything of a window
// (checked by scripts/bots.test.mjs).
import type { Bot, Item, Job, Rule, Tell, Told } from "./api";

export const DAY = 86_400_000;
export const hm = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** What an agent does, without the names machines use ("mcp__devcat__bot_screenshot x" → "Screenshot x"). */
const TOOLS: Record<string, string> = { bot_say: "Say", bot_show: "Show", bot_screenshot: "Screenshot", bot_pdf: "PDF", bot_ask: "Ask you", bot_run: "Ask to run", bot_team: "Look at the team", bot_give: "Give work to", bot_draft: "Draft a bot", bot_change: "Propose a change" };
export const plainTool = (t: string) => t.replace(/^(?:mcp__devcat__|devcat_)?(bot_\w+)/, (_, n: string) => TOOLS[n] ?? n).replace(/^mcp__(\w+?)__/, "$1: ");
/** An agent's name as people know it. */
const AGENTS: Record<string, string> = { "claude-code": "Claude Code", codex: "Codex", cursor: "Cursor", gemini: "Gemini", opencode: "opencode", copilot: "Copilot", "devcat-agent": "DevCat Agent" };
export const agentName = (n: string) => AGENTS[n] ?? n;

export function statusText(b: Pick<Bot, "status" | "doing" | "tokensAt" | "last">, short = false): string {
  switch (b.status) {
    case "working": return b.doing ? `working · ${plainTool(b.doing)}` : "working";
    case "asks": return "needs you";
    case "paused": return "off";
    case "queued": return short ? "waiting" : "waiting for its turn";
    case "noTokens": return `no tokens until ${b.tokensAt ? hm(b.tokensAt) : "later"}`;
    case "elsewhere": return "runs in its old program";
    default: return b.last ? "ready" : "new";
  }
}

export const TELL: [Tell, string][] = [["all", "Every message"], ["needs", "Only when it needs me"], ["off", "Off"]];
export const OUTCOME: Record<string, string> = { allowed: "You said yes", denied: "You said no", answered: "Answered", expired: "It doesn't wait for this any more" };

/** Put an entry where it belongs: a new one at the end, a changed one in its place. */
export function withItem(items: Item[], item: Item): Item[] {
  const i = items.findIndex((x) => x.id === item.id);
  if (i < 0) return [...items, item];
  const next = items.slice();
  next[i] = item;
  return next;
}

/** Tasks between two bots in the last day, both ways counted together. */
export function links(jobs: Job[], bots: Pick<Bot, "id">[], now: number): { a: string; b: string; n: number; active: boolean }[] {
  const out = new Map<string, { a: string; b: string; n: number; active: boolean }>();
  for (const j of jobs) {
    if (j.from.kind !== "bot" || j.kind === "reply" || now - j.createdAt > DAY || !bots.some((x) => x.id === j.from.id) || !bots.some((x) => x.id === j.bot)) continue;
    const [a, b] = [j.from.id, j.bot].sort();
    const l = out.get(a + b) ?? { a, b, n: 0, active: false };
    l.n++;
    l.active ||= j.state === "working" || j.state === "queued";
    out.set(a + b, l);
  }
  return [...out.values()];
}

/** Where a task's bar is, in percent of the last 24 hours (null: not in them). */
export function bar(j: Pick<Job, "startedAt" | "finishedAt" | "state">, now: number): { left: number; width: number } | null {
  if (!j.startedAt || j.state === "queued") return null;
  const end = j.finishedAt ?? now;
  const start = Math.max(j.startedAt, now - DAY);
  if (end < now - DAY) return null;
  return { left: ((start - (now - DAY)) / DAY) * 100, width: Math.max(((end - start) / DAY) * 100, 0.35) };
}

/** What a proposed change takes away ("-") and adds ("+"), line by line. */
export function changes(before: Told, after: Told): { sign: "-" | "+"; label: string; text: string }[] {
  const LABEL = { name: "Name", role: "Job", instructions: "How" };
  const KIND = { auto: "By itself", ask: "Asks first", never: "Never" };
  const same = (a: Rule, b: Rule) => a.kind === b.kind && a.text === b.text && a.patterns.join() === b.patterns.join();
  const out: ReturnType<typeof changes> = [];
  for (const k of ["name", "role", "instructions"] as const) {
    if (before[k] === after[k]) continue;
    if (before[k]) out.push({ sign: "-", label: LABEL[k], text: before[k] });
    // (the user must see it when the text is emptied: only the "-" line stands then)
    if (after[k]) out.push({ sign: "+", label: LABEL[k], text: after[k] });
  }
  const words = (r: Rule) => r.text + (r.patterns.length ? `  (${r.patterns.join(", ")})` : "");
  for (const r of before.rules) if (!after.rules.some((x) => same(x, r))) out.push({ sign: "-", label: KIND[r.kind], text: words(r) });
  for (const r of after.rules) if (!before.rules.some((x) => same(x, r))) out.push({ sign: "+", label: KIND[r.kind], text: words(r) });
  return out;
}
