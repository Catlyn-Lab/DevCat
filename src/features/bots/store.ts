// The bots as the window shows them: their state, the chats that are open, what each is writing
// now. One store for this computer's bots and, by computer, the ones of paired computers.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { create } from "zustand";
import { errMsg } from "../../lib/api";
import type { Project } from "../../lib/types";
import { useConnections } from "../../store/connections";
import { openTab, useTabs } from "../../store/tabs";
import { loadProviders, useProviders } from "../claude/providers";
import { shownState, useComputers } from "../computers/store";
import { botsApi, type Account, type Bot, type BotsState, type Item, type Said, type Step, type Where } from "./api";
import { membersFor, newest, newestOf, remembered, rooms, unreachable, withItem, type Room, type RoomMember, type Sending } from "./logic";

export interface Chat { items: Item[]; more: boolean; loaded: boolean }
interface Store {
  /** By computer; "" is this one. */
  states: Record<string, BotsState>;
  error: string | null;
  /** By computer: why its bots didn't answer the last time. */
  trouble: Record<string, string>;
  /** Everything is being read again (the refresh button). */
  refreshing: boolean;
  /** Topics' group chats, by "computer/topic". */
  rooms: Record<string, { items: Said[]; more: boolean; error?: string }>;
  chats: Record<string, Chat>;
  live: Record<string, { writing: string; doing: string; agents?: string[] }>;
  /** Messages on their way, by chat or topic. */
  sending: Record<string, Sending[]>;
  /** Dialogs: bots found on this computer. */
  finding: boolean;
  /** A chat that is handed to a bot. */
  handing: Handing | null;
}
/** A chat of the user with an agent. `computer`: where it is ("" = here). `load`: its text, without secrets. */
export interface Handing { agent: string; title: string; folder: string; branch: string; computer: string; computerName: string; load: () => Promise<{ markdown: string; messages: number; folder?: string; agent?: string }> }
export const useBots = create<Store>(() => ({ states: {}, error: null, trouble: {}, refreshing: false, rooms: {}, chats: {}, live: {}, sending: {}, finding: false, handing: null }));

const at = (c: Where) => c ?? "";
export const chatKey = (c: Where, bot: string) => `${at(c)}/${bot}`;

export async function loadState(c: Where = null) {
  try {
    const s = await botsApi.state(c);
    if (!Array.isArray(s?.bots)) throw new Error("DevCat there doesn't know bots");
    useBots.setState((x) => {
      const { [at(c)]: _, ...trouble } = x.trouble;
      return { states: { ...x.states, [at(c)]: s }, ...(c ? { trouble } : { error: null }) };
    });
    if (!c) remember();
  } catch (e) {
    // (another computer that is away keeps what it showed, as offline, and is asked again; one that is
    // too old for bots just has none)
    if (!c) useBots.setState({ error: errMsg(e) });
    else useBots.setState((x) => ({ trouble: { ...x.trouble, [c]: errMsg(e) } }));
  }
}

/** Paired computers that didn't tell their bots yet: as this one last heard of them. */
function remember() {
  const { computers } = useComputers.getState();
  const { states } = useBots.getState();
  const add = (states[""]?.others ?? []).filter((o) => o.bots.length && !states[o.computer] && computers.some((c) => c.id === o.computer));
  if (add.length) useBots.setState((x) => ({ states: { ...Object.fromEntries(add.map((o) => [o.computer, remembered(o)])), ...x.states } }));
}

/** Why the bots of `c` can't be reached now; "" when they can. */
export function useUnreachable(c: Where): string {
  const computer = useComputers((s) => s.computers.find((x) => x.id === c));
  const conn = useComputers((s) => (c ? s.conn[c] : undefined));
  const trouble = useBots((s) => (c ? s.trouble[c] : undefined));
  return c ? unreachable(computer?.name ?? "That computer", !!computer && shownState(computer, conn) === "online", trouble) : "";
}

const online = () => { const s = useComputers.getState(); return s.computers.filter((c) => shownState(c, s.conn[c.id]) === "online").map((c) => c.id); };

/** Read all again: the projects, the bots here and on every connected computer, and what is open. */
export async function refreshBots() {
  if (useBots.getState().refreshing) return;
  useBots.setState({ refreshing: true });
  const { chats, rooms } = useBots.getState();
  const split = (k: string) => [k.slice(0, k.indexOf("/")) || null, k.slice(k.indexOf("/") + 1)] as const;
  try {
    await Promise.all([
      useConnections.getState().load().catch(() => {}), loadState(), ...online().map((c) => loadState(c)),
      ...Object.keys(chats).map((k) => loadChat(...split(k), false, true)), ...Object.keys(rooms).map((k) => loadRoom(...split(k), false)),
    ]);
  } finally {
    useBots.setState({ refreshing: false });
  }
}

/** A topic's group chat on one computer: its newest page, or (`older`) the one before. */
export async function loadRoom(c: Where, topic: string, older = false) {
  const key = chatKey(c, topic);
  const had = useBots.getState().rooms[key];
  try {
    const r = await botsApi.topic(c, topic, older ? had?.items[0]?.item.id : undefined);
    useBots.setState((x) => ({ rooms: { ...x.rooms, [key]: older ? { items: [...r.items, ...(x.rooms[key]?.items ?? [])], more: r.more } : newest(x.rooms[key], r) } }));
  } catch (e) {
    useBots.setState((x) => ({ rooms: { ...x.rooms, [key]: { ...(x.rooms[key] ?? { items: [], more: false }), error: errMsg(e) } } }));
  }
}
const roomTimers: Record<string, ReturnType<typeof setTimeout>> = {};
/** Something was written on that computer: its open group chats are read again, once for what comes together. */
function roomsSoon(c: Where) {
  const k = at(c);
  roomTimers[k] ??= setTimeout(() => {
    delete roomTimers[k];
    for (const key of Object.keys(useBots.getState().rooms)) if (key.startsWith(`${k}/`)) void loadRoom(c, key.slice(k.length + 1));
  }, 350);
}
/** The group chat is closed: not followed any more. */
export const leaveRoom = (c: Where, topic: string) => useBots.setState((x) => { const rooms = { ...x.rooms }; delete rooms[chatKey(c, topic)]; return { rooms }; });

const timers: Record<string, ReturnType<typeof setTimeout>> = {};
function soon(c: Where) {
  const k = at(c);
  timers[k] ??= setTimeout(() => { delete timers[k]; void loadState(c); }, 150);
}

/** How many entries of a chat were told by events: an answer that was on its way meanwhile lacks them. */
const told: Record<string, number> = {};
export async function loadChat(c: Where, bot: string, older = false, quiet = false) {
  const key = chatKey(c, bot);
  const had = useBots.getState().chats[key];
  try {
    const n = told[key];
    let r = await botsApi.chat(c, bot, older ? had?.items[0]?.id : undefined);
    if (!older && told[key] !== n) r = await botsApi.chat(c, bot);
    useBots.setState((x) => {
      const old = x.chats[key];
      const now = older ? { items: [...r.items, ...(old?.items ?? [])], more: r.more } : newestOf(old, r);
      return { chats: { ...x.chats, [key]: { ...now, loaded: true } } };
    });
  } catch (e) {
    // (of another computer, the chat itself says why)
    if (!quiet && (!c || older)) toast.error(errMsg(e));
  }
}

/** The chats on the screen, by key, and how many tabs show each. */
const open = new Map<string, number>();
export function showChat(c: Where, bot: string) {
  const key = chatKey(c, bot);
  open.set(key, (open.get(key) ?? 0) + 1);
  void loadChat(c, bot);
  if (c) void loadState(c);
  return () => { const n = (open.get(key) ?? 1) - 1; if (n) open.set(key, n); else open.delete(key); };
}
/** Read a computer's bots again, with the chats that are open. */
export async function look(c: string) {
  const mine = (k: string) => k.startsWith(`${c}/`);
  const id = (k: string) => k.slice(c.length + 1);
  await Promise.all([
    loadState(c || null), ...[...open.keys()].filter(mine).map((k) => loadChat(c || null, id(k), false, true)),
    ...Object.keys(useBots.getState().rooms).filter(mine).map((k) => loadRoom(c || null, id(k))),
  ]);
}
/** The computers whose bots tell what changes. Those with DevCat 0.46.0 or older don't: they're asked more often. */
const tells = new Set<string>();

/** Like `act`, for a bot: what came of it shows at once, also when its computer doesn't tell. */
export async function actOn(c: Where, f: () => Promise<unknown>): Promise<boolean> {
  const ok = await act(f);
  if (c) await look(c);
  return ok;
}

/** Send a message, in a topic also to several bots: it's in the chat at once, as on its way. `key`: the chat or topic it
 *  was written in. `names`: bots that `computer` passes it on to. False: nobody has it. */
export async function sendTo(key: string, after: string | null, to: ({ computer: Where; bot: string } | { computer: Where; names: string[] })[], text: string, files: string[], room?: Room, several = to.length > 1): Promise<boolean> {
  const s: Sending = { id: crypto.randomUUID(), text: text.trim(), after };
  const set = (f: (l: Sending[]) => Sending[]) => useBots.setState((x) => ({ sending: { ...x.sending, [key]: f(x.sending[key] ?? []) } }));
  set((l) => [...l, s]);
  const all = several ? s.id : undefined;
  const sent = await Promise.all(to.map((t) => actOn(t.computer, async () => {
    const part = room && (await partOn(room, t.computer));
    return "bot" in t ? botsApi.send(t.computer, t.bot, text, files, part, all) : botsApi.pass(t.computer, t.names, text, part ?? "", all);
  })));
  set((l) => l.filter((x) => x.id !== s.id));
  return sent.includes(true);
}

// ------------------------------------------------------------------ setting topics up

const named = (c: string) => useComputers.getState().computers.find((x) => x.id === c)?.name ?? "another computer";
/** The topics of all computers. */
export const allRooms = () => rooms(useBots.getState().states, named);

/** Save a topic on one computer. Its id there. */
async function saveOn(c: string, room: Room | null, p: { project: string; name: string; about: string; members: RoomMember[] }): Promise<string> {
  const s = useBots.getState().states[c];
  const projectId = s?.bots.find((b) => b.project.toLowerCase() === p.project.toLowerCase())?.projectId;
  if (!projectId) throw new Error(`${p.project} has no bots there`);
  return botsApi.topicSave(c || null, { topic: room?.parts.find((x) => x.computer === c)?.id ?? null, projectId, name: p.name, about: p.about, bots: membersFor(c, p.members, s.others) });
}

/** The topic's id on a computer; it's made there when only the others have it yet. */
async function partOn(room: Room, c: Where): Promise<string | undefined> {
  const part = room.parts.find((p) => p.computer === at(c));
  return part || !room.made ? part?.id : saveOn(at(c), room, room);
}

/** Make a topic or change one (`room`), on this computer and on each that has one of its bots. Null: nowhere. */
export async function saveTopic(room: Room | null, p: { project: string; name: string; about: string; members: RoomMember[] }): Promise<Room | null> {
  const { states } = useBots.getState();
  const has = (c: string) => states[c]?.bots.some((b) => b.project.toLowerCase() === p.project.toLowerCase());
  const on = [...new Set(["", ...(room?.parts.map((x) => x.computer) ?? []), ...p.members.filter((m) => m.id).map((m) => m.computer)])].filter(has);
  const saved = await Promise.all(on.map(async (c) => {
    try { return { c, id: await saveOn(c, room, p) }; } catch (e) { toast.error(c ? `On ${named(c)}: ${errMsg(e)}` : errMsg(e)); return null; }
  }));
  await Promise.all(on.map((c) => loadState(c || null)));
  const first = saved.find((x) => x);
  return first ? allRooms().find((r) => r.parts.some((x) => x.computer === first.c && x.id === first.id)) ?? null : null;
}

/** Delete topics everywhere. What was said in them stays in each bot's own chat. A computer that can't be reached
 *  doesn't keep the others from it: it hears of it from them once it's back. */
export async function deleteTopics(list: Room[]): Promise<boolean> {
  const wrong = new Map<string, string>();
  let ok = true;
  for (const r of list) {
    const done = await Promise.all(r.parts.map(async (p) => {
      try { await botsApi.topicDelete(p.computer || null, p.id); return true; } catch (e) { wrong.set(p.computer, errMsg(e)); return false; }
    }));
    ok &&= done.includes(true);
  }
  for (const [c, e] of wrong) toast.error(c ? `On ${named(c)}: ${e}` : e);
  await Promise.all([...new Set(list.flatMap((r) => r.parts.map((p) => p.computer)))].map((c) => loadState(c || null)));
  return ok;
}

type Ev = { type: "state"; lagged?: boolean } | { type: "item"; bot: string; item: Item } | { type: "live"; bot: string; writing: string; doing: string; agents?: string[] };

function heard(c: Where, e: Ev) {
  if (c) tells.add(c);
  if (e.type === "state") {
    soon(c);
    roomsSoon(c);
    // (something was missed: what is open is read again)
    if (e.lagged) Object.keys(useBots.getState().chats).filter((k) => k.startsWith(`${at(c)}/`)).forEach((k) => void loadChat(c, k.slice(at(c).length + 1)));
    return;
  }
  const key = chatKey(c, e.bot);
  if (e.type === "live") useBots.setState((x) => ({ live: { ...x.live, [key]: { writing: e.writing, doing: e.doing, agents: e.agents } } }));
  else {
    told[key] = (told[key] ?? 0) + 1;
    soon(c);
    roomsSoon(c);
    useBots.setState((x) => (x.chats[key] ? { chats: { ...x.chats, [key]: { ...x.chats[key], items: withItem(x.chats[key].items, e.item) } }, live: { ...x.live, [key]: { ...x.live[key], writing: "", doing: x.live[key]?.doing ?? "" } } } : x));
  }
}

const steps = new Set<(job: string, s: Step) => void>();
/** Each new step of the tasks on this computer. */
export function onStep(f: (job: string, s: Step) => void) {
  steps.add(f);
  return () => void steps.delete(f);
}

let started = false;
/** Subscribe once per window. */
export function startBots() {
  if (started) return;
  started = true;
  void loadState();
  void listen<Ev>("bots-event", (e) => heard(null, e.payload));
  void listen<{ job: string; step: Step }>("bots-step", (e) => steps.forEach((f) => f(e.payload.job, e.payload.step)));
  void listen<{ computer: string; event: string; payload: Ev }>("computer-event", (e) => {
    if (e.payload.event === "bots-event") heard(e.payload.computer, e.payload.payload);
  });
  // the bots of the computers that are connected
  const known = new Set<string>();
  const seen = (s: ReturnType<typeof useComputers.getState>) => {
    const on = online();
    remember();
    // (connected again: what happened meanwhile)
    for (const c of on) if (!known.has(c)) { known.add(c); void look(c); }
    for (const c of known) if (!on.includes(c)) known.delete(c);
    // (a computer that was forgotten takes its bots along)
    const gone = Object.keys(useBots.getState().states).filter((c) => c && s.loaded && !s.computers.some((x) => x.id === c));
    if (gone.length) useBots.setState((x) => ({ states: Object.fromEntries(Object.entries(x.states).filter(([c]) => !gone.includes(c))) }));
  };
  seen(useComputers.getState());
  useComputers.subscribe(seen);
  // Their events tell what changes, but one that was missed (a bot made before this window listened, an
  // answer that got lost) must not need a restart: they're asked again while the window is looked at.
  const again = () => { if (document.visibilityState === "visible") { online().forEach((c) => void look(c)); if (useBots.getState().error) void loadState(); } };
  setInterval(again, 20_000);
  // (a computer that doesn't tell: what is on the screen is asked for, one at a time)
  let asking = false;
  setInterval(() => {
    const shown = [...open.keys(), ...Object.keys(useBots.getState().rooms)];
    const quiet = online().filter((c) => !tells.has(c) && shown.some((k) => k.startsWith(`${c}/`)));
    if (asking || !quiet.length || document.visibilityState !== "visible") return;
    asking = true;
    void Promise.all(quiet.map(look)).finally(() => { asking = false; });
  }, 3000);
  window.addEventListener("focus", () => { again(); void loadState(); });
  // a click on a notification (Windows)
  void listen<{ open?: { kind?: string; botId?: string; topic?: string | null } }>("computer-note-open", (e) => {
    const o = e.payload.open;
    if (o?.kind !== "bot" || !o.botId) return;
    const room = o.topic && allRooms().find((r) => r.parts.some((p) => !p.computer && p.id === o.topic));
    if (room) openRoom(room); else void openBotById(o.botId);
  });
}

export async function openBotById(id: string) {
  await loadState();
  const b = useBots.getState().states[""]?.bots.find((x) => x.id === id);
  if (b) openBot(b);
}

export const adminOf = (s: BotsState | undefined, projectId: string) => s?.bots.find((b) => b.admin && b.projectId === projectId);
export const waiting = (s: BotsState | undefined) => s?.bots.reduce((n, b) => n + b.needs, 0) ?? 0;

/** Open a topic's group chat. */
export function openRoom(r: Pick<Room, "name" | "parts">) {
  const p = r.parts[0];
  openTab({ type: "bots", projectId: "", topic: { computer: p.computer, id: p.id } }, r.name, `bots:topic:${p.computer}:${p.id}`);
}

export type BotView = "chat" | "map" | "memory" | "setup";
export function openBot(b: Pick<Bot, "id" | "name" | "admin" | "project" | "projectId">, computer: Where = null, view: BotView = "chat") {
  const title = b.admin ? `${b.project} · Bots` : b.name;
  const id = openTab({ type: "bots", projectId: b.projectId, botId: b.id, ...(computer ? { computer } : {}), view }, title, `bots:${at(computer)}:${b.id}`);
  // (a tab that is there already shows what was asked for)
  useTabs.getState().update(id, { view } as never);
}

/** The accounts a project's first bot gets: the AI connection the user works with. */
export async function firstAccounts(): Promise<Account[]> {
  await loadProviders();
  const { providers, selectedId } = useProviders.getState();
  const fit = providers.filter((p) => p.kind !== "custom");
  const first = fit.find((p) => p.id === selectedId) ?? fit[0];
  return first ? [{ provider: first.id, model: "" }] : [];
}

/** Open a project's Admin; it's made when it isn't there yet. The project must have a folder. */
export async function openAdmin(p: Project) {
  const admin = adminOf(useBots.getState().states[""], p.id);
  const folder = p.folders?.[0] ?? admin?.folder;
  if (!folder) {
    openTab({ type: "bots", projectId: p.id, view: "chat" }, `${p.name} · Bots`, `bots:start:${p.id}`);
    return;
  }
  // (shown at once; its project's name or folder may have changed since)
  if (admin) openBot(admin);
  try {
    const b = await botsApi.admin({ projectId: p.id, project: p.name, folder, accounts: await firstAccounts() });
    await loadState();
    if (!admin) openBot(b);
  } catch (e) {
    toast.error(errMsg(e));
  }
}

/** The bots area for the focused project, else the one with bots, else the first steps. */
export function openTeam() {
  const { projects, focusProjectId } = useConnections.getState();
  const bots = useBots.getState().states[""]?.bots ?? [];
  const p = projects.find((x) => x.id === focusProjectId) ?? projects.find((x) => bots.some((b) => b.projectId === x.id));
  if (p) void openAdmin(p);
  else openTab({ type: "bots", projectId: "", view: "chat" }, "Bots", "bots:start:");
}

/** Run a call and say what went wrong. */
export async function act(f: () => Promise<unknown>, done?: string): Promise<boolean> {
  try {
    await f();
    if (done) toast.success(done);
    return true;
  } catch (e) {
    toast.error(errMsg(e));
    return false;
  }
}
