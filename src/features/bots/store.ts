// The bots as the window shows them: their state, the chats that are open, what each is writing
// now. One store for this computer's bots and, by computer, the ones of paired computers.
import { listen } from "@tauri-apps/api/event";
import { toast } from "sonner";
import { create } from "zustand";
import { errMsg } from "../../lib/api";
import type { Project } from "../../lib/types";
import { useConnections } from "../../store/connections";
import { openTab } from "../../store/tabs";
import { loadProviders, useProviders } from "../claude/providers";
import { useComputers } from "../computers/store";
import { botsApi, type Account, type Bot, type BotsState, type Item, type Step, type Where } from "./api";
import { withItem } from "./logic";

export interface Chat { items: Item[]; more: boolean; loaded: boolean }
interface Store {
  /** By computer; "" is this one. */
  states: Record<string, BotsState>;
  error: string | null;
  chats: Record<string, Chat>;
  live: Record<string, { writing: string; doing: string }>;
  /** Dialogs: bots found on this computer. */
  finding: boolean;
}
export const useBots = create<Store>(() => ({ states: {}, error: null, chats: {}, live: {}, finding: false }));

const at = (c: Where) => c ?? "";
export const chatKey = (c: Where, bot: string) => `${at(c)}/${bot}`;

export async function loadState(c: Where = null) {
  try {
    const s = await botsApi.state(c);
    if (!Array.isArray(s?.bots)) throw new Error("DevCat there doesn't know bots");
    useBots.setState((x) => ({ states: { ...x.states, [at(c)]: s }, ...(c ? {} : { error: null }) }));
  } catch (e) {
    // (another computer that is too old for bots, or away: it just has none to show)
    if (!c) useBots.setState({ error: errMsg(e) });
    else useBots.setState((x) => { const states = { ...x.states }; delete states[c]; return { states }; });
  }
}

const timers: Record<string, ReturnType<typeof setTimeout>> = {};
function soon(c: Where) {
  const k = at(c);
  timers[k] ??= setTimeout(() => { delete timers[k]; void loadState(c); }, 150);
}

export async function loadChat(c: Where, bot: string, older = false) {
  const key = chatKey(c, bot);
  const had = useBots.getState().chats[key];
  try {
    const r = await botsApi.chat(c, bot, older ? had?.items[0]?.id : undefined);
    useBots.setState((x) => {
      const items = older ? [...r.items, ...(x.chats[key]?.items ?? [])] : r.items;
      return { chats: { ...x.chats, [key]: { items, more: r.more, loaded: true } } };
    });
  } catch (e) {
    toast.error(errMsg(e));
  }
}

type Ev = { type: "state"; lagged?: boolean } | { type: "item"; bot: string; item: Item } | { type: "live"; bot: string; writing: string; doing: string };

function heard(c: Where, e: Ev) {
  if (e.type === "state") {
    soon(c);
    // (something was missed: what is open is read again)
    if (e.lagged) Object.keys(useBots.getState().chats).filter((k) => k.startsWith(`${at(c)}/`)).forEach((k) => void loadChat(c, k.slice(at(c).length + 1)));
    return;
  }
  const key = chatKey(c, e.bot);
  if (e.type === "live") useBots.setState((x) => ({ live: { ...x.live, [key]: { writing: e.writing, doing: e.doing } } }));
  else {
    soon(c);
    useBots.setState((x) => (x.chats[key] ? { chats: { ...x.chats, [key]: { ...x.chats[key], items: withItem(x.chats[key].items, e.item) } }, live: { ...x.live, [key]: { writing: "", doing: x.live[key]?.doing ?? "" } } } : x));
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
  const look = (s: ReturnType<typeof useComputers.getState>) => {
    for (const c of s.computers) {
      const online = (s.conn[c.id]?.state ?? (c.online ? "online" : "offline")) === "online";
      if (online && !known.has(c.id)) { known.add(c.id); void loadState(c.id); }
      if (!online) known.delete(c.id);
    }
  };
  look(useComputers.getState());
  useComputers.subscribe(look);
  // a click on a notification (Windows)
  void listen<{ open?: { kind?: string; botId?: string } }>("computer-note-open", (e) => {
    const o = e.payload.open;
    if (o?.kind === "bot" && o.botId) void openBotById(o.botId);
  });
}

export async function openBotById(id: string) {
  await loadState();
  const b = useBots.getState().states[""]?.bots.find((x) => x.id === id);
  if (b) openBot(b);
}

export const adminOf = (s: BotsState | undefined, projectId: string) => s?.bots.find((b) => b.admin && b.projectId === projectId);
export const waiting = (s: BotsState | undefined) => s?.bots.reduce((n, b) => n + b.needs, 0) ?? 0;

export type BotView = "chat" | "map" | "memory" | "setup";
export function openBot(b: Pick<Bot, "id" | "name" | "admin" | "project" | "projectId">, computer: Where = null, view: BotView = "chat") {
  const title = b.admin ? `${b.project} · Bots` : b.name;
  openTab({ type: "bots", projectId: b.projectId, botId: b.id, ...(computer ? { computer } : {}), view }, title, `bots:${at(computer)}:${b.id}`);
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
