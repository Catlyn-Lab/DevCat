// What the bots' views on the computer and on the phone both need, without anything of a window
// (checked by scripts/bots.test.mjs).
import type { Bot, BotsState, Item, Job, Remind, Rule, Said, Step, Tell, Told, TopicMember, Waiting } from "./api";

export const DAY = 86_400_000;
export const hm = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

/** What an agent does, without the names machines use ("mcp__devcat__bot_screenshot x" → "Screenshot x"). */
const TOOLS: Record<string, string> = { bot_say: "Say", bot_show: "Show", bot_screenshot: "Screenshot", bot_pdf: "PDF", bot_ask: "Ask you", bot_run: "Ask to run", bot_team: "Look at the team", bot_give: "Give work to", bot_draft: "Draft a bot", bot_change: "Propose a change", bot_message: "Write in the topic", bot_topic: "Set up a topic" };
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
export const OUTCOME: Record<string, string> = { allowed: "You said yes", denied: "You said no", cancelled: "Cancelled", answered: "Answered", expired: "It doesn't wait for this any more" };

/** The user wrote it, here or in the same topic on another computer, which passed it on. */
export const byUser = (i: Item) => i.from.kind === "user" || (i.from.kind === "computer" && i.from.via === "user");

/** Put an entry where it belongs: a new one at the end, a changed one in its place. */
export function withItem(items: Item[], item: Item): Item[] {
  // (kept there for a topic's group chat only)
  if (item.data?.passed) return items;
  const i = items.findIndex((x) => x.id === item.id);
  if (i < 0) return [...items, item];
  const next = items.slice();
  next[i] = item;
  return next;
}

// ------------------------------------------------------------------ nothing new

const SAYS = new Set(["nothing new", "nothing is new", "there is nothing new", "nothing new to report", "nothing to report", "nothing changed", "nothing has changed", "no changes", "no change", "no news", "no new activity", "no activity", "no updates", "no update",
  "tidak ada yang baru", "tak ada yang baru", "belum ada yang baru", "tidak ada hal baru", "tidak ada perubahan", "belum ada perubahan", "tidak ada aktivitas", "tidak ada aktivitas baru", "belum ada aktivitas baru", "tidak ada kabar baru", "tidak ada pembaruan", "tidak ada update", "tidak ada update baru"]);
/** A bot's word that there was nothing to tell (the same list as `nothing_new` in crates/remote-client). */
export const nothingNew = (text: string) => text.length <= 200 && SAYS.has(text.replace(/[^\p{L}\p{N}]+/gu, " ").trim().toLowerCase());

/** A chat without the runs that had nothing to tell (DevCat 0.47 and older wrote each of them down). What the user
 *  asked for stays answered. `job`: the task that goes on now. */
export function withoutQuiet(items: Item[], job: string | null): Item[] {
  const asked = new Set(items.filter(byUser).map((i) => i.job));
  const quiet = (i: Item) => (i.kind === "text" || i.kind === "say") && !byUser(i) && !i.data?.passed && !(i.job && asked.has(i.job)) && nothingNew(i.text);
  const told = new Set(items.filter((i) => i.kind !== "task" && !quiet(i)).map((i) => i.job));
  const kept = items.filter((i) => !quiet(i) && !(i.kind === "task" && i.from.kind === "schedule" && i.job && i.job !== job && !told.has(i.job)));
  return kept.length === items.length ? items : kept;
}

// ------------------------------------------------------------------ what waits for the user

/** Markdown as one line of plain text. */
export const plainText = (t: string) => t.replace(/!?\[([^\]\n]+)\]\([^)\s]+\)/g, "$1").replace(/\*\*|__|`+|^#{1,6}\s+|^>\s?/gm, "").replace(/\s+/g, " ").trim();
const WHAT: Partial<Record<Item["kind"], string>> = { approval: "Approval", question: "Question", draft: "New bot", change: "Rule change" };
/** A card in a list: what it is, and what it asks. */
export function cardLine(i: Item): { what: string; text: string } {
  const text = i.kind === "approval" ? request(i) : null;
  return { what: WHAT[i.kind] ?? "Question", text: plainText(text ? (text.plain ? text.title : text.code || text.title) : i.kind === "change" && i.data?.bot ? `${i.data.bot}: ${i.data.what}` : i.kind === "draft" && i.data?.bot?.name ? `${i.data.bot.name}: ${i.data.bot.role ?? ""}` : i.text) };
}
/** What waits in a chat of `bots` (one bot's), or in a topic's (`topic`). */
export const waitingIn = (all: Waiting[], at: { bot?: string; topic?: string }) => all.filter((w) => (at.topic ? w.topic === at.topic : w.bot === at.bot));

/** A project's topics in the order they matter: those that go on or need the user, the others the user made; then, apart,
 *  DevCat's own of before that are over. */
export function topicOrder(rooms: Room[], waiting: Waiting[]): { running: Room[]; quiet: Room[]; over: Room[] } {
  const on = (r: Room) => r.jobs.length > 0 || r.needs > 0 || waiting.some((w) => r.parts.some((p) => p.id === w.topic));
  return { running: rooms.filter(on), quiet: rooms.filter((r) => r.made && !on(r)), over: rooms.filter((r) => !r.made && !on(r)) };
}

export const REMIND: Remind = { on: true, minutes: 5, hours: { from: "08:00", to: "22:00", days: [] } };
export const REMIND_MINUTES = [5, 10, 15, 30, 60, 120, 240];
export const everyText = (m: number) => (m < 60 ? `${m} minutes` : m === 60 ? "hour" : m % 60 ? `${m} minutes` : `${m / 60} hours`);
/** "Every 5 minutes, 08:00 to 22:00". */
export const remindText = (r: Remind) => (r.on ? `Every ${everyText(r.minutes)}, ${r.hours.from && r.hours.to ? `${r.hours.from} to ${r.hours.to}` : "day and night"}${r.hours.days.length && r.hours.days.length < 7 ? `, ${r.hours.days.map((d) => DAYS[d - 1]).join(" ")}` : ""}` : "Off");
export const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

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
export interface Room { key: string; name: string; about: string; /** Set up on purpose; else one of the old automatic ones. */ made: boolean; project: string; parts: { computer: string; id: string }[]; members: RoomMember[]; at: number; needs: number; /** "computer/task" that go on. */ jobs: string[] }

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The topics of all computers, the newest first. The same subject in the same project (by name, also an
 *  earlier one) is one topic. `where`: a computer's name. */
export function rooms(states: Record<string, Pick<BotsState, "bots" | "topics">>, where: (computer: string) => string): Room[] {
  const out: (Room & { names: string[] })[] = [];
  // (this computer's first: its name for a topic is the one shown)
  for (const [computer, s] of Object.entries(states).sort(([a], [b]) => (a === "" ? -1 : b === "" ? 1 : a.localeCompare(b)))) {
    for (const t of s.topics ?? []) {
      const names = [t.name, ...t.was];
      let r = out.find((x) => x.made === !!t.made && same(x.project, t.project) && !x.parts.some((p) => p.computer === computer) && names.some((n) => x.names.some((m) => same(m, n))));
      if (!r) out.push((r = { key: `${computer}/${t.id}`, name: t.name, about: t.about ?? "", made: !!t.made, project: t.project, parts: [], members: [], at: 0, needs: 0, jobs: [], names: [] }));
      r.parts.push({ computer, id: t.id });
      r.names.push(...names);
      r.at = Math.max(r.at, t.at);
      r.needs += t.needs;
      r.jobs.push(...t.jobs.map((j) => `${computer}/${j}`));
      // (the Admin is in every topic: the first one there is, this computer's before another's)
      const admin = t.made && !r.members.some((m) => m.admin) ? s.bots.find((b) => b.admin && same(b.project, t.project)) : undefined;
      if (admin) r.members.push({ name: "Admin", computer, id: admin.id, where: computer ? where(computer) : "", admin: true });
      for (const m of t.bots) {
        const b = m.id ? s.bots.find((x) => x.id === m.id) : undefined;
        if (b && r.members.some((x) => x.computer === computer && x.id === b.id)) continue;
        r.members.push({ name: m.name, computer, id: b?.id ?? "", where: m.id ? (computer ? where(computer) : "") : m.computer, admin: !!b?.admin });
      }
    }
  }
  // a bot that one computer knows only by name is there itself when its own computer is
  return out.map(({ names: _, ...r }) => ({ ...r, members: r.members.filter((m, n) => m.id ? true : !r.members.some((o, k) => same(o.name, m.name) && (o.id ? o.computer !== m.computer : k < n))).sort((a, b) => Number(b.admin) - Number(a.admin)) })).sort((a, b) => b.at - a.at);
}

/** The bots a topic of `project` can have: those of every computer, without the Admins. A bot that only another
 *  computer knows of has no id. */
export function pickable(states: Record<string, Pick<BotsState, "bots" | "others">>, project: string, where: (computer: string) => string): RoomMember[] {
  const out: RoomMember[] = Object.entries(states).sort(([a], [b]) => a.localeCompare(b)).flatMap(([computer, s]) => s.bots.filter((b) => !b.admin && same(b.project, project)).map((b) => ({ name: b.name, computer, id: b.id, where: computer ? where(computer) : "", admin: false })));
  for (const o of states[""]?.others ?? []) for (const b of o.bots) if (!b.admin && same(b.project, project) && !states[o.computer || "?"] && !out.some((m) => m.where === o.name && same(m.name, b.name))) out.push({ name: b.name, computer: o.computer, id: "", where: o.name, admin: false });
  return out;
}
/** A topic's bots as the computer `on` is told them: its own by id, the others by their name and their computer's. */
export function membersFor(on: string, members: RoomMember[], others: BotsState["others"]): TopicMember[] {
  return members.filter((m) => !m.admin).map((m) => {
    if (m.id && m.computer === on) return { id: m.id, name: m.name, computer: "" };
    // (what that computer calls the other one: there it's looked up by that)
    const known = others.find((o) => o.bots.some((b) => !b.admin && same(b.name, m.name)));
    return { id: "", name: m.name, computer: known?.name || m.where || "another computer" };
  });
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

/** Every bot, in an `@`. (A bot of that name goes before it.) */
export const EVERYONE = "all";
const PART_OF_NAME = /^(?:[\p{L}\p{N}_]|-[\p{L}\p{N}])/u;
/** Which of `names` a text mentions with an `@`, in the order of the text. A name may have spaces; an `@` in a word (an
 *  email address) is none. */
export function mentioned(text: string, names: string[]): string[] {
  const long = [...new Set(names)].filter(Boolean).sort((a, b) => b.length - a.length);
  const out: string[] = [];
  for (const m of text.matchAll(/(^|[^\p{L}\p{N}_.@/-])@/gu)) {
    const rest = text.slice(m.index + m[0].length);
    const name = long.find((n) => same(rest.slice(0, n.length), n) && !PART_OF_NAME.test(rest.slice(n.length)));
    if (name && !out.includes(name)) out.push(name);
  }
  return out;
}
/** Who gets a message: the bots it mentions (`@all`: every bot but the Admin), else the one that is picked. */
export function toWhom<T extends { name: string; admin: boolean }>(text: string, people: T[], picked: T[]): T[] {
  const names = mentioned(text, [...people.map((p) => p.name), EVERYONE]).map((n) => n.toLowerCase());
  if (!names.length) return picked;
  const every = names.includes(EVERYONE) && !people.some((p) => same(p.name, EVERYONE));
  // (two of one name, on two computers: the first, as when a bot names one. The other can be picked)
  return people.filter((p, n) => (every && !p.admin) || (names.includes(p.name.toLowerCase()) && people.findIndex((o) => same(o.name, p.name)) === n));
}
/** The `@` that is being written at `caret`, and what stands after it. */
export function mentionBeing(text: string, caret: number): { start: number; query: string } | null {
  // (no lookbehind: the web view of an older macOS doesn't know it)
  const m = /(^|[^\p{L}\p{N}_.@/-])@([^\s@]*)$/u.exec(text.slice(0, caret));
  return m && { start: m.index + m[1].length, query: m[2] };
}
/** The names that fit what was typed after an `@`, those that start so first. */
export function namesFor(query: string, people: { name: string; admin: boolean }[]): string[] {
  const q = query.toLowerCase();
  const all = [...new Set(people.map((p) => p.name))];
  if (people.filter((p) => !p.admin).length > 1 && !all.some((n) => same(n, EVERYONE))) all.push(EVERYONE);
  return [...all.filter((n) => n.toLowerCase() === q), ...all.filter((n) => n.toLowerCase() !== q && n.toLowerCase().startsWith(q)), ...all.filter((n) => n.toLowerCase().indexOf(q) > 0)];
}
/** The text with `name` mentioned from `start` to `end` (what was typed of it), and where the cursor goes. */
export function withMention(text: string, start: number, end: number, name: string): { text: string; caret: number } {
  const [before, after] = [text.slice(0, start), text.slice(end)];
  const put = `${before && !/[\s([{"']$/.test(before) ? " " : ""}@${name}${/^[\s.,;:!?)]/.test(after) ? "" : " "}`;
  return { text: before + put + after, caret: before.length + put.length + (after.startsWith(" ") ? 1 : 0) };
}
/** Why a computer with an older DevCat can't pass a message on to a bot of another one. */
export const cantPass = (name: string, where: string) => `${name} runs on ${where}. Update DevCat on the computer you're connected to, to write to it from here.`;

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

/** `got`: every bot that has it, of a message that went to several. */
export interface RoomEntry extends Said { computer: string; got?: { computer: string; bot: string }[]; /** The names of those on other computers it was passed on to. */ also?: string[] }
/** Who got a message of the user in a topic ("Otto, Mira"); none when only the bot whose chat it's in. */
export function gotBy(x: RoomEntry, name: (computer: string, bot: string) => string | undefined): string | undefined {
  const all = [...new Set([...(x.got ?? []).map((g) => name(g.computer, g.bot) ?? ""), ...(x.also ?? [])].filter(Boolean))];
  return all.length > 1 || x.also ? all.join(", ") : undefined;
}
/** Whom a bot wrote to in a topic ("Otto, Mira"); "" for anything else. */
export const toNames = (i: Item): string => (i.kind !== "task" && Array.isArray(i.data?.to) ? i.data.to.join(", ") : "");
const words = (i: Item) => i.text.replace(/^(I|It) couldn't do it: /, "").slice(0, 300).trim();

/** The group chat of a topic: what each computer has of it, in order. A task or an answer is in two chats
 *  (who wrote it, who got it): it's shown once. Nothing before what every part has loaded. */
export function talk(parts: { computer: string; items: Said[]; more: boolean }[]): RoomEntry[] {
  const all = parts.flatMap((p) => { const keep = new Set(withoutQuiet(p.items.map((x) => x.item), null)); return p.items.filter((x) => keep.has(x.item) || x.item.kind === "task").map((x) => ({ ...x, computer: p.computer })); });
  const from = Math.max(0, ...parts.filter((p) => p.more && p.items.length).map((p) => p.items[0].item.at));
  const given = new Set(all.filter((x) => x.item.kind === "task" && !x.item.data?.to).map((x) => x.item.text));
  const answers = new Set(all.filter((x) => (x.item.kind === "text" || x.item.kind === "problem") && !x.item.data?.about).map((x) => words(x.item)));
  const list: RoomEntry[] = all
    .filter(({ item: i }) => i.at >= from && !(i.kind === "task" && i.data?.to && given.has(i.text)) && !(i.data?.about && answers.has(words(i))))
    .map((x, n) => ({ x, n })).sort((a, b) => a.x.item.at - b.x.item.at || a.n - b.n).map(({ x }) => x);
  // (one message to several is in the chat of each)
  const first = new Map<string, RoomEntry>();
  return list.filter((x) => {
    const msg: string | undefined = x.item.data?.msg;
    if (!msg) return true;
    const had = first.get(msg);
    // (what was passed on is in the Admin's chat, who isn't one that got it)
    const got = x.item.data.passed ? [] : [{ computer: x.computer, bot: x.bot }];
    if (had) { had.got!.push(...got); if (x.item.data.passed) had.also = x.item.data.to; }
    else { x.got = got; if (x.item.data.passed) x.also = x.item.data.to; first.set(msg, x); }
    return !had;
  });
}

/** "14:05", "Mon 14:05", "3 Dec": short, for a list. */
export function when(ms: number, now: number): string {
  const d = new Date(ms);
  if (d.toDateString() === new Date(now).toDateString()) return hm(ms);
  return now - ms < 6 * DAY ? d.toLocaleDateString([], { weekday: "short" }) : d.toLocaleDateString([], { day: "numeric", month: "short" });
}
