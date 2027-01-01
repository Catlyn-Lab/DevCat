// What the bots' views on the computer and on the phone both need, without anything of a window
// (checked by scripts/bots.test.mjs).
import type { Bot, BotsState, Item, Job, Rule, Said, Step, Tell, Told } from "./api";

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

// ------------------------------------------------------------------ the agents a bot starts

/** An agent that the bot's own agent started for a part of a task, with what it did. */
export interface Helper { kind: "helper"; id: string; name: string; state: "working" | "done" | "failed" | "stopped"; at: number; end: number | null; steps: Step[] }

/** A task's steps with each agent's own put together, where it was started. `working`: the task goes on. */
export function helpers(steps: Step[], working: boolean): (Step | Helper)[] {
  const out: (Step | Helper)[] = [];
  const by = new Map<string, Helper>();
  const close = () => by.forEach((h) => { if (h.state === "working") { h.state = "stopped"; h.end = h.steps[h.steps.length - 1]?.at ?? h.at; } });
  for (const s of steps) {
    // (the agent was started anew: what the one before it had running ended with it)
    if (s.kind === "start") close();
    if (!s.agent) { out.push(s); continue; }
    let h = by.get(s.agent);
    if (!h) { h = { kind: "helper", id: s.agent, name: s.kind === "agent" ? s.text : "Agent", state: "working", at: s.at, end: null, steps: [] }; by.set(s.agent, h); out.push(h); }
    if (s.kind === "agentEnd") { h.state = s.text === "failed" || s.text === "stopped" ? s.text : "done"; h.end = s.at; }
    else if (s.kind === "agent") { h.state = "working"; h.end = null; }
    else h.steps.push(s);
  }
  if (!working) close();
  return out;
}
export const HELPER = { working: "working", done: "done", failed: "failed", stopped: "stopped" };
/** "2 agents: Read the cart, Count the tests". */
export const agentsText = (names: string[]) => `${names.length === 1 ? "An agent" : `${names.length} agents`}: ${names.join(", ")}`;

// ------------------------------------------------------------------ handing a chat over

/** The most of a chat that is sent to a bot: its end. (DevCat there keeps 2 MB.) */
export const HAND_MAX = 1_500_000;
/** A chat's title from its Markdown ("# Speed up the search"); "" when it has none. */
export const chatTitle = (markdown: string) => { const t = /^# (.+)/.exec(markdown)?.[1].trim() ?? ""; return t === "Conversation" ? "" : t; };
/** Whether DevCat `version` can take a chat over (0.46 and later; a development version can). */
export const canHandOver = (version: string | undefined) => { const m = /^(\d+)\.(\d+)/.exec(version ?? ""); return !m || Number(m[1]) > 0 || Number(m[2]) >= 46; };

// ------------------------------------------------------------------ topics

/** One person of a topic's group chat. `id`: a bot that can be written to (on `computer`, "" = here). */
export interface RoomMember { name: string; computer: string; id: string; /** The other computer's name. */ where: string; admin: boolean }
/** A topic as it is shown: the same one on several computers is one. */
export interface Room { key: string; name: string; project: string; parts: { computer: string; id: string }[]; members: RoomMember[]; at: number; needs: number; /** "computer/task" that go on. */ jobs: string[] }

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The topics of all computers, the newest first. The same subject in the same project (by name, also an
 *  earlier one) is one topic. `where`: a computer's name. */
export function rooms(states: Record<string, Pick<BotsState, "bots" | "topics">>, where: (computer: string) => string): Room[] {
  const out: (Room & { names: string[] })[] = [];
  // (this computer's first: its name for a topic is the one shown)
  for (const [computer, s] of Object.entries(states).sort(([a], [b]) => (a === "" ? -1 : b === "" ? 1 : a.localeCompare(b)))) {
    for (const t of s.topics ?? []) {
      const names = [t.name, ...t.was];
      let r = out.find((x) => same(x.project, t.project) && !x.parts.some((p) => p.computer === computer) && names.some((n) => x.names.some((m) => same(m, n))));
      if (!r) out.push((r = { key: `${computer}/${t.id}`, name: t.name, project: t.project, parts: [], members: [], at: 0, needs: 0, jobs: [], names: [] }));
      r.parts.push({ computer, id: t.id });
      r.names.push(...names);
      r.at = Math.max(r.at, t.at);
      r.needs += t.needs;
      r.jobs.push(...t.jobs.map((j) => `${computer}/${j}`));
      for (const m of t.bots) {
        const b = m.id ? s.bots.find((x) => x.id === m.id) : undefined;
        r.members.push({ name: m.name, computer, id: b?.id ?? "", where: m.id ? (computer ? where(computer) : "") : m.computer, admin: !!b?.admin });
      }
    }
  }
  // a bot that one computer knows only by name is there itself when its own computer is
  return out.map(({ names: _, ...r }) => ({ ...r, members: r.members.filter((m, n) => m.id ? true : !r.members.some((o, k) => same(o.name, m.name) && (o.id ? o.computer !== m.computer : k < n))).sort((a, b) => Number(b.admin) - Number(a.admin)) })).sort((a, b) => b.at - a.at);
}

interface Page<T> { items: T[]; more: boolean }
function again<T>(old: Page<T> | undefined, page: Page<T>, id: (x: T) => string): Page<T> {
  const ids = new Set(page.items.map(id));
  // (nothing in common: more came than fits a page, and a gap must not look like the whole talk)
  const from = old?.items.findIndex((x) => ids.has(id(x))) ?? -1;
  if (!old || from < 0) return page;
  // (an entry that is as it was stays the same object: it isn't drawn again)
  const was = new Map(old.items.slice(from).map((x) => [id(x), x]));
  const items = page.items.map((x) => { const o = was.get(id(x)); return o && JSON.stringify(o) === JSON.stringify(x) ? o : x; });
  return { items: [...old.items.slice(0, from), ...items], more: from ? old.more : page.more };
}
/** A topic's newest page, read again: what was loaded before it stays above. */
export const newest = (old: Page<Said> | undefined, page: Page<Said>): Page<Said> => again(old, page, (x) => x.item.id);
/** The same for a bot's own chat. */
export const newestOf = (old: Page<Item> | undefined, page: Page<Item>): Page<Item> => again(old, page, (x) => x.id);

// ------------------------------------------------------------------ what the user sent, and what waits for them

/** A message on its way to a bot. `after`: the chat's last entry when it was sent. */
export interface Sending { id: string; text: string; after: string | null }
/** Those that aren't in the chat yet. */
export function onTheWay(items: Item[], sending: Sending[]): Sending[] {
  return sending.filter((s) => !items.slice(s.after ? items.findIndex((i) => i.id === s.after) + 1 : 0).some((i) => i.from.kind === "user" && i.text === s.text));
}

/** The paired computer another one calls `name`; none when it isn't paired, or two have that name. */
export function pairedAs(machines: { id: string; name: string }[], name: string, not?: string): string | undefined {
  const fit = machines.filter((m) => m.id !== not && same(m.name, name));
  return fit.length === 1 ? fit[0].id : undefined;
}

/** The bots of a computer that didn't say anything yet since DevCat started, as they were when it last did: they stay
 *  on the list while it's off or doesn't answer. */
export function remembered(o: BotsState["others"][number]): BotsState {
  const told = { instructions: "", rules: [], accounts: [], effort: "", mode: "auto" as const, fullAccess: false, hours: { from: "", to: "", days: [] }, plans: [], service: null, history: [], createdAt: 0, folder: "" };
  const now = { status: "idle" as const, paused: false, needs: 0, queued: 0, job: null, doing: null, writing: null, tokensAt: null, telegramNow: null, last: null };
  const bots = o.bots.filter((b) => b.id).map((b) => ({ ...told, ...now, telegram: { enabled: false } as Bot["telegram"], id: b.id, name: b.name, role: b.role, project: b.project, projectId: "", admin: !!b.admin }));
  return { bots, jobs: [], topics: [], limits: {}, settings: { notify: "all", notifyBots: {}, keepAlive: true }, others: [], keptAlive: true, running: false, version: "" };
}
/** Why the bots of another computer can't be reached now; "" when they can. */
export const unreachable = (name: string, online: boolean, trouble: string | undefined) => (!online ? `${name} isn't connected. Its bots go on there if it's on.` : trouble ? `${name} is connected, but: ${trouble}` : "");

/** The card a bot waits at in the middle of a task: nothing else it was given starts before the answer. */
export const waitsAt = (bot: Pick<Bot, "job" | "status">, items: Item[]): Item | undefined => (bot.status === "asks" && bot.job ? items.find((i) => i.state === "open" && i.job === bot.job && i.data?.live) : undefined);
export const waitsText = (bot: Pick<Bot, "name" | "queued">) => `${bot.name} waits for your answer${bot.queued ? `. ${bot.queued === 1 ? "Your next message starts" : `${bot.queued} things start`} after it` : ""}`;

/** What a bot asks to do, in words; the command behind it is for who wants to look. `plain`: there are words for it. */
export function request(i: Pick<Item, "text" | "data">): { title: string; code: string; plain: boolean } {
  const d = i.data ?? {};
  const code: string = d.run ?? d.detail ?? "";
  const words: string = d.run ? (i.text === "May I run this?" ? "" : i.text) : d.purpose ?? "";
  return { title: words || (d.run || d.tool === "Bash" || d.tool === "shell" ? "May I run this command?" : "May I do this?"), code, plain: !!words };
}

export interface RoomEntry extends Said { computer: string }
const words = (i: Item) => i.text.replace(/^(I|It) couldn't do it: /, "").slice(0, 300).trim();

/** The group chat of a topic: what each computer has of it, in order. A task or an answer is in two chats
 *  (who wrote it, who got it): it's shown once. Nothing before what every part has loaded. */
export function talk(parts: { computer: string; items: Said[]; more: boolean }[]): RoomEntry[] {
  const all = parts.flatMap((p) => p.items.map((x) => ({ ...x, computer: p.computer })));
  const from = Math.max(0, ...parts.filter((p) => p.more && p.items.length).map((p) => p.items[0].item.at));
  const given = new Set(all.filter((x) => x.item.kind === "task" && !x.item.data?.to).map((x) => x.item.text));
  const answers = new Set(all.filter((x) => (x.item.kind === "text" || x.item.kind === "problem") && !x.item.data?.about).map((x) => words(x.item)));
  return all
    .filter(({ item: i }) => i.at >= from && !(i.kind === "task" && i.data?.to && given.has(i.text)) && !(i.data?.about && answers.has(words(i))))
    .map((x, n) => ({ x, n })).sort((a, b) => a.x.item.at - b.x.item.at || a.n - b.n).map(({ x }) => x);
}

/** "14:05", "Mon 14:05", "3 Dec": short, for a list. */
export function when(ms: number, now: number): string {
  const d = new Date(ms);
  if (d.toDateString() === new Date(now).toDateString()) return hm(ms);
  return now - ms < 6 * DAY ? d.toLocaleDateString([], { weekday: "short" }) : d.toLocaleDateString([], { day: "numeric", month: "short" });
}
