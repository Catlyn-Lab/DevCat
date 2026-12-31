// The bots of the computer this phone looks at (src-tauri/src/bots on the computer): their state,
// the open chats, what each writes now. Looking is `bots_read`; talking, answering, stopping and
// switching off are `bots_write` (full access). How bots are set up stays at the computer.
import { create } from "zustand";
import type { Answer, BotsState, Item, JobLog, Tell } from "../../../src/features/bots/api";
import { withItem } from "../../../src/features/bots/logic";
import { errMsg, onConn, onEvent } from "./rpc";
import { host, toastErr, useApp } from "./store";

const read = <T,>(cmd: string, args: Record<string, unknown> = {}) => host<T>("bots_read", { cmd, args });
const write = <T,>(cmd: string, args: Record<string, unknown> = {}) => host<T>("bots_write", { cmd, args });

export const bots = {
  log: (job: string) => read<JobLog>("log", { job, from: 0 }),
  file: (bot: string, file: string) => read<{ data: string }>("file", { bot, file }),
  send: (bot: string, text: string, files: string[]) => write<void>("send", { bot, text, files }),
  answer: (bot: string, item: string, answer: Answer) => write<void>("answer", { bot, item, answer }),
  stop: (bot: string) => write<void>("stop", { bot }),
  pause: (bot: string, paused: boolean) => write<void>("pause", { bot, paused }),
  admin: (projectId: string) => write<{ id: string }>("admin", { projectId }),
  notify: (p: { notify?: Tell; notifyBots?: Record<string, Tell> }) => write<void>("notify", p),
};

interface Store {
  /** The computer these are of. */
  machine: string | null;
  state: BotsState | null;
  /** Its DevCat doesn't know bots. */
  unknown: boolean;
  error: string | null;
  chats: Record<string, { items: Item[]; more: boolean }>;
  live: Record<string, { writing: string; doing: string }>;
}
const EMPTY = { state: null, unknown: false, error: null, chats: {}, live: {} };
export const useBots = create<Store>(() => ({ machine: null, ...EMPTY }));

export async function loadBots() {
  const machine = useApp.getState().current;
  if (!machine) return;
  if (useBots.getState().machine !== machine) useBots.setState({ machine, ...EMPTY });
  try {
    const s = await read<BotsState>("state");
    if (useApp.getState().current !== machine) return;
    useBots.setState(Array.isArray(s?.bots) ? { state: s, unknown: false, error: null } : { state: null, unknown: true });
  } catch (e) {
    if (useApp.getState().current !== machine) return;
    // (a DevCat from before bots; a lost connection keeps what was shown)
    if (errMsg(e).includes("available from a paired device")) useBots.setState({ state: null, unknown: true });
    else useBots.setState({ error: errMsg(e) });
  }
}

export async function loadChat(bot: string, older = false) {
  const machine = useApp.getState().current;
  const first = older ? useBots.getState().chats[bot]?.items[0]?.id : undefined;
  try {
    const r = await read<{ items: Item[]; more: boolean }>("chat", { bot, before: first ?? null, limit: 40 });
    if (useApp.getState().current !== machine) return;
    useBots.setState((x) => ({ chats: { ...x.chats, [bot]: { items: older ? [...r.items, ...(x.chats[bot]?.items ?? [])] : r.items, more: r.more } } }));
  } catch (e) {
    toastErr(e);
  }
}

type Ev = { type: "state"; lagged?: boolean } | { type: "item"; bot: string; item: Item } | { type: "live"; bot: string; writing: string; doing: string };

let timer: ReturnType<typeof setTimeout> | undefined;
/** Something changed: read the state again, once for changes that come together. */
function soon() {
  timer ??= setTimeout(() => { timer = undefined; void loadBots(); }, 250);
}
const again = () => Object.keys(useBots.getState().chats).forEach((b) => void loadChat(b));

let started = false;
export function startBots() {
  if (started) return;
  started = true;
  onEvent<Ev>("bots-event", (e, machine) => {
    if (machine !== useApp.getState().current) return;
    if (e.type === "state") { soon(); if (e.lagged) again(); return; }
    if (e.type === "live") return useBots.setState((x) => ({ live: { ...x.live, [e.bot]: { writing: e.writing, doing: e.doing } } }));
    soon();
    useBots.setState((x) => (x.chats[e.bot] ? { chats: { ...x.chats, [e.bot]: { ...x.chats[e.bot], items: withItem(x.chats[e.bot].items, e.item) } }, live: { ...x.live, [e.bot]: { writing: "", doing: x.live[e.bot]?.doing ?? "" } } } : x));
  });
  // connected (again): what happened meanwhile
  onConn((id, state) => { if (state === "online" && id === useApp.getState().current) { void loadBots(); again(); } });
  useApp.subscribe((s, was) => { if (s.current !== was.current) void loadBots(); });
  void loadBots();
}

/** Bots that wait for the user (the Chats tab's number). */
export const useBotsWaiting = () => useBots((s) => s.state?.bots.filter((b) => b.needs > 0).length ?? 0);
