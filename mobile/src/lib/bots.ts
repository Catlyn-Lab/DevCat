// The bots of the computer this phone looks at (src-tauri/src/bots on the computer): their state,
// the open chats, what each writes now. Looking is `bots_read`; talking, answering, stopping and
// switching off are `bots_write` (full access). How bots are set up stays at the computer.
import { create } from "zustand";
import type { Answer, BotsState, Handed, Item, JobLog, Remind, Said, Tell, TopicMember, Waiting } from "../../../src/features/bots/api";
import { newest, newestOf, withItem } from "../../../src/features/bots/logic";
import { errMsg, onConn, onEvent } from "./rpc";
import { host, selectMachine, toastErr, useApp } from "./store";

const read = <T,>(cmd: string, args: Record<string, unknown> = {}) => host<T>("bots_read", { cmd, args });
const write = <T,>(cmd: string, args: Record<string, unknown> = {}) => host<T>("bots_write", { cmd, args });

export const bots = {
  log: (job: string) => read<JobLog>("log", { job, from: 0 }),
  file: (bot: string, file: string) => read<{ data: string }>("file", { bot, file }),
  /** `topic`: written in that topic's group chat. `all`: one id for the same message to several bots there. */
  send: (bot: string, text: string, files: string[], topic?: string, all?: string) => write<void>("send", { bot, text, files, topic: topic ?? null, all: all ?? null }),
  /** The same to bots of the topic that run on other computers, by name: this one passes it on (DevCat 0.48 and later). */
  pass: (to: string[], text: string, topic: string, all?: string) => write<void>("send", { to, text, topic, all: all ?? null }),
  /** Make a topic, or (`topic`) change one. Its id. */
  topicSave: (p: { topic: string | null; projectId: string; name: string; about: string; bots: TopicMember[] }) => write<string>("topic_save", p),
  topicDelete: (topic: string) => write<void>("topic_delete", { topic }),
  remove: (bot: string) => write<void>("delete", { bot }),
  handOver: (bot: string, chat: Handed) => write<void>("hand_over", { bot, chat }),
  answer: (bot: string, item: string, answer: Answer) => write<void>("answer", { bot, item, answer }),
  stop: (bot: string) => write<void>("stop", { bot }),
  /** How often Telegram says again what waits (DevCat 0.48 and later). */
  remind: (bot: string, remind: Remind) => write<void>("remind", { bot, remind }),
  pause: (bot: string, paused: boolean) => write<void>("pause", { bot, paused }),
  admin: (projectId: string) => write<{ id: string }>("admin", { projectId }),
  notify: (p: { notify?: Tell; notifyBots?: Record<string, Tell> }) => write<void>("notify", p),
};

interface Store {
  /** The computer these are of. */
  machine: string | null;
  state: BotsState | null;
  /** The cards that wait for the user, on any bot. */
  waiting: Waiting[];
  /** That DevCat can set a card aside and remind on Telegram (0.48 and later). */
  cancels: boolean;
  /** Its DevCat doesn't know bots. */
  unknown: boolean;
  error: string | null;
  chats: Record<string, { items: Item[]; more: boolean }>;
  live: Record<string, { writing: string; doing: string; agents?: string[] }>;
  /** Open group chats, by topic. */
  rooms: Record<string, { items: Said[]; more: boolean; error?: string }>;
}
const EMPTY = { state: null, waiting: [], cancels: false, unknown: false, error: null, chats: {}, live: {}, rooms: {} };
export const useBots = create<Store>(() => ({ machine: null, ...EMPTY }));

/** What waits on a computer that doesn't list it (DevCat 0.47 and older): read from its bots' chats, again only
 *  for a bot with something new. */
const looked = new Map<string, { as: string; items: Waiting[] }>();
async function waitingOf(machine: string, s: BotsState): Promise<Waiting[]> {
  const all = await Promise.all(s.bots.filter((b) => b.needs > 0).map(async (b) => {
    const [key, as] = [`${machine}/${b.id}`, `${b.needs}/${b.last?.at}/${b.status}`];
    const had = looked.get(key);
    if (had?.as === as) return had.items;
    const r = await read<{ items: Item[] }>("chat", { bot: b.id, before: null, limit: 200 }).catch(() => null);
    if (!r) return had?.items ?? [];
    const items = r.items.filter((i) => i.state === "open").map((item) => ({ bot: b.id, topic: null, item }));
    looked.set(key, { as, items });
    return items;
  }));
  return all.flat().sort((a, b) => a.item.at - b.item.at);
}

export async function loadBots() {
  const machine = useApp.getState().current;
  if (!machine) return;
  if (useBots.getState().machine !== machine) useBots.setState({ machine, ...EMPTY });
  try {
    const s = await read<BotsState>("state");
    if (useApp.getState().current !== machine) return;
    if (!Array.isArray(s?.bots)) return useBots.setState({ state: null, waiting: [], unknown: true });
    useBots.setState({ state: s, unknown: false, error: null, cancels: !!s.waiting, ...(s.waiting && { waiting: s.waiting }) });
    if (s.waiting) return;
    const waiting = await waitingOf(machine, s);
    if (useBots.getState().state === s) useBots.setState({ waiting });
  } catch (e) {
    if (useApp.getState().current !== machine) return;
    // (a DevCat from before bots; a lost connection keeps what was shown)
    if (errMsg(e).includes("available from a paired device")) useBots.setState({ state: null, unknown: true });
    else useBots.setState({ error: errMsg(e) });
  }
}

/** Entries told by events, by chat: an answer that was on its way meanwhile lacks them. */
const told: Record<string, number> = {};
export async function loadChat(bot: string, older = false, quiet = false) {
  const machine = useApp.getState().current;
  const first = older ? useBots.getState().chats[bot]?.items[0]?.id : undefined;
  try {
    const page = (before: string | null) => read<{ items: Item[]; more: boolean }>("chat", { bot, before, limit: 40 });
    const n = told[bot];
    let r = await page(first ?? null);
    if (!older && told[bot] !== n) r = await page(null);
    if (useApp.getState().current !== machine) return;
    useBots.setState((x) => ({ chats: { ...x.chats, [bot]: older ? { items: [...r.items, ...(x.chats[bot]?.items ?? [])], more: r.more } : newestOf(x.chats[bot], r) } }));
  } catch (e) {
    if (!quiet) toastErr(e);
  }
}

/** A topic's group chat: its newest page, or (`older`) the one before. */
export async function loadRoom(topic: string, older = false) {
  const machine = useApp.getState().current;
  const first = older ? useBots.getState().rooms[topic]?.items[0]?.item.id : undefined;
  try {
    const r = await read<{ items: Said[]; more: boolean }>("topic", { topic, before: first ?? null, limit: 40 });
    if (useApp.getState().current !== machine) return;
    useBots.setState((x) => ({ rooms: { ...x.rooms, [topic]: older ? { items: [...r.items, ...(x.rooms[topic]?.items ?? [])], more: r.more } : newest(x.rooms[topic], r) } }));
  } catch (e) {
    if (useApp.getState().current !== machine) return;
    useBots.setState((x) => ({ rooms: { ...x.rooms, [topic]: { ...(x.rooms[topic] ?? { items: [], more: false }), error: errMsg(e) } } }));
  }
}
/** The group chat is closed: not followed any more. */
export const leaveRoom = (topic: string) => useBots.setState((x) => { const rooms = { ...x.rooms }; delete rooms[topic]; return { rooms }; });
let roomTimer: ReturnType<typeof setTimeout> | undefined;
/** Something was written: the open group chat is read again, once for what comes together. */
function roomsSoon() {
  roomTimer ??= setTimeout(() => { roomTimer = undefined; Object.keys(useBots.getState().rooms).forEach((t) => void loadRoom(t)); }, 400);
}

type Ev = { type: "state"; lagged?: boolean } | { type: "item"; bot: string; item: Item } | { type: "live"; bot: string; writing: string; doing: string; agents?: string[] };

let timer: ReturnType<typeof setTimeout> | undefined;
/** Something changed: read the state again, once for changes that come together. */
function soon() {
  timer ??= setTimeout(() => { timer = undefined; void loadBots(); }, 250);
}
/** The chat on the screen. */
const open = new Set<string>();
export function showChat(bot: string) {
  open.add(bot);
  void loadChat(bot);
  return () => void open.delete(bot);
}
/** Read the bots again, with what is open. */
export const look = () => Promise.all([loadBots(), ...[...open].map((b) => loadChat(b, false, true)), ...Object.keys(useBots.getState().rooms).map((t) => loadRoom(t))]).then(() => {});
/** The computers whose bots tell what changes. One with DevCat 0.46.0 or older doesn't: it's asked more often. */
const tells = new Set<string>();

let started = false;
export function startBots() {
  if (started) return;
  started = true;
  onEvent<Ev>("bots-event", (e, machine) => {
    tells.add(machine);
    if (machine !== useApp.getState().current) return;
    if (e.type === "state") { soon(); roomsSoon(); if (e.lagged) void look(); return; }
    if (e.type === "live") return useBots.setState((x) => ({ live: { ...x.live, [e.bot]: { writing: e.writing, doing: e.doing, agents: e.agents } } }));
    told[e.bot] = (told[e.bot] ?? 0) + 1;
    soon();
    roomsSoon();
    useBots.setState((x) => (x.chats[e.bot] ? { chats: { ...x.chats, [e.bot]: { ...x.chats[e.bot], items: withItem(x.chats[e.bot].items, e.item) } }, live: { ...x.live, [e.bot]: { ...x.live[e.bot], writing: "", doing: x.live[e.bot]?.doing ?? "" } } } : x));
  });
  // connected (again): what happened meanwhile
  onConn((id, state) => { if (state === "online" && id === useApp.getState().current) void look(); });
  useApp.subscribe((s, was) => { if (s.current !== was.current) void loadBots(); });
  void loadBots();
  let asking = false;
  setInterval(() => {
    const { current: c, conn } = useApp.getState();
    const shown = open.size > 0 || Object.keys(useBots.getState().rooms).length > 0;
    if (asking || !c || tells.has(c) || !shown || conn[c]?.state !== "online" || document.visibilityState !== "visible") return;
    asking = true;
    void look().finally(() => { asking = false; });
  }, 3000);
}

/** Look at another paired computer, and find a bot there by its name (the computer before knows no more of it).
 *  Null: the user went on to another computer meanwhile. */
export async function openOn(machine: string, b: { name: string; project: string; admin: boolean }): Promise<string | null> {
  selectMachine(machine);
  const here = () => useApp.getState().current === machine;
  await loadBots();
  if (!here()) return null;
  const { state, error, unknown } = useBots.getState();
  const same = (x: string, y: string) => x.toLowerCase() === y.toLowerCase();
  const found = state?.bots.find((x) => same(x.project, b.project) && (b.admin ? x.admin : !x.admin && same(x.name, b.name)));
  if (!found) throw new Error(unknown ? "DevCat on that computer is too old for bots: update it there" : error ?? `${b.name} isn't there any more`);
  return found.id;
}

/** Read everything that is shown again. */
export async function refreshBots() {
  await Promise.all([loadBots(), ...Object.keys(useBots.getState().chats).map((b) => loadChat(b)), ...Object.keys(useBots.getState().rooms).map((t) => loadRoom(t))]);
}

/** What waits for the user (the Bots tab's number). */
export const useBotsWaiting = () => useBots((s) => s.waiting.length);
