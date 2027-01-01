// App state: paired computers, the selected one, connection states, live agent status, the
// navigation stack (mirrored into browser history so Android's back button works) and toasts.
import { create } from "zustand";
import { call, errMsg, onConn, onEvent, onPath, phone, type ConnPath, type ConnState, type Machine, type PhoneInfo } from "./rpc";
import { resolvePath } from "./filepaths";
import type { AgentChatInfo, AgentStatus, ClaudeChatRow, PtyInfo, Route, TabRoot } from "./types";

export interface Toast { id: number; text: string; tone: "ok" | "err" | "info" }
/** A file an agent opened with `devcat_open_file` on a computer: a banner with Open (`phone-open-file`). */
export interface FileOffer { machine: string; path: string; name: string; size: number }

/** A change an agent on a computer waits to make (the computer's src-tauri/src/mcp_gate.rs). */
export interface McpAsk { machine: string; id: string; agent: string; connection: string; tool: string; statement: string; tooLong?: boolean }

interface State {
  info: PhoneInfo | null;
  machines: Machine[];
  current: string | null;
  conn: Record<string, { state: ConnState; error?: string | null; path?: ConnPath | null }>;
  /** Live terminals and agent status of the current computer. */
  terms: PtyInfo[];
  agents: Record<string, AgentStatus>;
  /** DevCat Agent chats open on the current computer. */
  chats: AgentChatInfo[];
  /** Claude Code chats phones started on the current computer. */
  claudeRuns: ClaudeChatRow[];
  /** The agent kinds besides Claude Code whose terminals the computer can read as a chat. */
  transcripts: string[];
  /** The lists above came from the current computer at least once. */
  loaded: boolean;
  /** What was typed or filtered on a screen, kept while the app runs (`useKept`). */
  drafts: Record<string, unknown>;
  stack: Route[];
  toasts: Toast[];
  offer: FileOffer | null;
  /** Of every connected computer that gave this phone full access. */
  asks: McpAsk[];
  /** Computers that ask one of these to pair, over Tailscale (full access only). */
  pairAsks: PairAsk[];
}

const LAST = "devcat.mobile.current";

export const useApp = create<State>(() => ({
  info: null,
  machines: [],
  current: localStorage.getItem(LAST),
  conn: {},
  terms: [],
  agents: {},
  chats: [],
  claudeRuns: [],
  transcripts: [],
  loaded: false,
  drafts: {},
  stack: [{ s: "loading" }],
  toasts: [],
  offer: null,
  asks: [],
  pairAsks: [],
}));

const get = useApp.getState;
const set = useApp.setState;

// ------------------------------------------------------------------ navigation

// The browser history is kept as deep as the screens plus the open sheets, so the system back
// button closes a sheet first, then goes back a screen. Changes only say what they want; the history
// follows in one go (a sheet that closes as a screen opens then leaves it as it was).
const sheets: { close: () => void }[] = [];
let traveling = false;
let scheduled = false;
const depth = () => (history.state as { d?: number } | null)?.d ?? 0;
const wanted = () => get().stack.length - 1 + sheets.length;
// a reloaded page starts over: the depth written before it counts for nothing now
if (depth() > 0) history.replaceState(null, "");

function syncHistory() {
  if (scheduled) return;
  scheduled = true;
  setTimeout(() => {
    scheduled = false;
    if (traveling) return; // its popstate syncs again
    const have = depth();
    const want = wanted();
    for (let d = have + 1; d <= want; d++) history.pushState({ d }, "");
    if (want < have) {
      traveling = true;
      history.go(want - have);
    }
  }, 0);
}

window.addEventListener("popstate", () => {
  if (traveling) traveling = false;
  else if (depth() < wanted()) {
    // the user went back
    const sheet = sheets[sheets.length - 1];
    const st = get().stack;
    if (sheet) sheet.close();
    else if (st.length > 1) set({ stack: st.slice(0, -1) });
  }
  syncHistory();
});

/** Let the system back button call `close` (an open sheet). Returns how to give that up. */
export function holdBack(close: () => void): () => void {
  const sheet = { close };
  sheets.push(sheet);
  syncHistory();
  return () => {
    const n = sheets.indexOf(sheet);
    if (n >= 0) sheets.splice(n, 1);
    syncHistory();
  };
}

export const nav = {
  push(r: Route) {
    set({ stack: [...get().stack, r] });
    syncHistory();
  },
  /** Back one screen (same as the system back button). */
  back() {
    const st = get().stack;
    if (st.length > 1) set({ stack: st.slice(0, -1) });
    syncHistory();
  },
  replace(r: Route) {
    const st = get().stack;
    set({ stack: [...st.slice(0, -1), r] });
  },
  /** Start over with this stack (history follows). */
  reset(stack: Route[]) {
    set({ stack });
    syncHistory();
  },
  /** Switch the bottom tab: Computers › tab root. */
  tab(t: TabRoot) {
    nav.reset([{ s: "computers" }, { s: t }]);
  },
};

/** State that survives leaving a screen (back, another tab) while the app runs: drafts and filters,
 *  per computer. */
export function useKept<T>(key: string, initial: T): [T, (v: T | ((prev: T) => T)) => void] {
  const full = `${useApp((s) => s.current)}/${key}`;
  const kept = useApp((s) => s.drafts[full]) as T | undefined;
  const setValue = (v: T | ((prev: T) => T)) => {
    const drafts = get().drafts;
    const prev = full in drafts ? (drafts[full] as T) : initial;
    set({ drafts: { ...drafts, [full]: typeof v === "function" ? (v as (p: T) => T)(prev) : v } });
  };
  return [kept === undefined ? initial : kept, setValue];
}

/** A new chat learned its session id: what was typed moves along. */
export function moveKept(from: string, to: string) {
  const m = get().current;
  const { [`${m}/${from}`]: value, ...rest } = get().drafts;
  if (value !== undefined && from !== to) set({ drafts: { ...rest, [`${m}/${to}`]: value } });
}

export const top = (): Route => { const s = get().stack; return s[s.length - 1]; };

// ------------------------------------------------------------------ toasts

let toastId = 0;
export function toast(text: string, tone: Toast["tone"] = "info") {
  const id = ++toastId;
  set({ toasts: [...get().toasts, { id, text, tone }] });
  setTimeout(() => set({ toasts: get().toasts.filter((t) => t.id !== id) }), tone === "err" ? 5000 : 2800);
}

/** Open the file of a tapped path in FileView (`cwd`: the chat's folder, for a relative path). */
export function openPath(path: string, cwd: string) {
  nav.push({ s: "file", path: resolvePath(path, cwd), root: cwd || undefined });
}

/** Open the file of a banner (on its computer), and drop the banner. */
export function openOffer(o: FileOffer) {
  set({ offer: null });
  if (o.machine !== get().current) selectMachine(o.machine);
  nav.push({ s: "file", path: o.path });
}

// ------------------------------------------------------------------ changes agents ask to make

/** Read what waits on a computer (after connecting, or back on screen: events may have been missed). */
export async function loadAsks(machine: string) {
  if (get().machines.find((m) => m.id === machine)?.access !== "full") return;
  try {
    const l = await call<Omit<McpAsk, "machine">[]>(machine, "mcp_approval_pending");
    set({ asks: [...get().asks.filter((a) => a.machine !== machine), ...l.map((a) => ({ ...a, machine }))] });
  } catch { /* an older DevCat there, or offline */ }
}

/** Another computer asks to pair with `machine`; both show `number`. */
export interface PairAsk { requestId: string; name: string; platform: string; number: string; machine: string }
/** The ones that wait now (an older computer has none). */
export async function loadPairAsks(machine: string) {
  const l = await call<Omit<PairAsk, "machine">[]>(machine, "pair_asks").catch(() => []);
  set({ pairAsks: [...get().pairAsks.filter((a) => a.machine !== machine), ...(Array.isArray(l) ? l : []).map((a) => ({ ...a, machine }))] });
}
export const hidePairAsk = (id: string) => set({ pairAsks: get().pairAsks.filter((a) => a.requestId !== id) });
export async function answerPairAsk(a: PairAsk, access: "full" | "readonly" | null) {
  await call(a.machine, "pair_ask_answer", { id: a.requestId, access });
  hidePairAsk(a.requestId);
}

export const hideAsk = (id: string) => set({ asks: get().asks.filter((a) => a.id !== id) });

/** Fails when the answer didn't get through and the question still waits. */
export async function answerAsk(a: McpAsk, ok: boolean) {
  try {
    await call(a.machine, "mcp_approval_answer", { id: a.id, ok });
  } catch (e) {
    await loadAsks(a.machine);
    if (get().asks.some((x) => x.id === a.id)) throw e;
    if (ok) toastErr(e);
    return;
  }
  hideAsk(a.id);
}

export const toastErr = (e: unknown) => toast(errMsg(e), "err");

// ------------------------------------------------------------------ computers

export async function loadMachines(): Promise<Machine[]> {
  const machines = await phone.machines();
  set({ machines });
  return machines;
}

export function selectMachine(id: string) {
  localStorage.setItem(LAST, id);
  set({ current: id, terms: [], agents: {}, chats: [], claudeRuns: [], transcripts: [], loaded: false });
  void refreshAgents();
}

export function currentMachine(): Machine | null {
  const { machines, current } = get();
  return machines.find((m) => m.id === current) ?? null;
}

/** Call a command on the selected computer. */
export function host<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const id = get().current;
  if (!id) return Promise.reject("No computer selected");
  return call<T>(id, cmd, args);
}

/** The `agents` call in flight: screens asking at the same time share it instead of queuing
 *  more on the connection. */
let agentsCall: { id: string; done: Promise<void> } | null = null;
export function refreshAgents(): Promise<void> {
  const id = get().current;
  if (!id) return Promise.resolve();
  if (agentsCall?.id === id) return agentsCall.done;
  const mine = { id, done: Promise.resolve() };
  agentsCall = mine;
  mine.done = (async () => {
    try {
      const r = await call<{ terminals: PtyInfo[]; agents: AgentStatus[]; chats?: AgentChatInfo[]; claude?: ClaudeChatRow[]; transcripts?: string[] }>(id, "agents");
      if (get().current !== id) return;
      set({ terms: r.terminals, agents: Object.fromEntries(r.agents.map((a) => [a.ptyId, a])), chats: r.chats ?? [], claudeRuns: r.claude ?? [], transcripts: r.transcripts ?? [], loaded: true });
    } catch { /* offline: the connection state shows it */ } finally {
      if (agentsCall === mine) agentsCall = null;
    }
  })();
  return mine.done;
}

/** How many agents wait for the user on the selected computer. */
export function waitingCount(s: State = get()): number {
  return Object.values(s.agents).filter((a) => a.status === "waiting" && s.terms.some((t) => t.id === a.ptyId)).length + s.chats.filter((c) => c.waiting).length
    + s.claudeRuns.filter((c) => c.mine && c.waiting).length;
}

// ------------------------------------------------------------------ events
// While the page is on screen: toasts. Off screen the app's Rust side notifies (src-tauri
// watch.rs), also for the other computers and while Android has paused this page.

const folder = (p?: string | null) => (p ?? "").split(/[\\/]/).filter(Boolean).pop() ?? "agent";

export function startStateEvents() {
  onPath((id, path) => {
    // Arrives first while connecting, then on every change.
    const c = get().conn[id] ?? { state: "connecting" as ConnState };
    if (c.state !== "offline") set({ conn: { ...get().conn, [id]: { ...c, path } } });
  });
  const heard = (id: string, state: ConnState, error?: string | null, unpaired?: boolean) => {
    set({ conn: { ...get().conn, [id]: { state, error, path: state === "offline" ? null : get().conn[id]?.path } } });
    if (state === "online" && id === get().current) void refreshAgents();
    if (state === "online") void loadMachines().then(() => Promise.all([loadAsks(id), loadPairAsks(id)]));
    // nothing here can be answered now; what still waits comes back with the connection
    if (state === "offline") set({ asks: get().asks.filter((a) => a.machine !== id), pairAsks: get().pairAsks.filter((a) => a.machine !== id) });
    // Browser: the computer no longer knows this pairing, which is now forgotten. Back to pairing.
    if (unpaired) {
      void loadMachines().then((rest) => {
        const top = get().stack[get().stack.length - 1]?.s;
        if (top === "weblanding" || top === "pairing") return; // already pairing with a new code
        toast(error ?? "This browser isn't paired with the computer any more. Scan the QR code again.", "err");
        nav.reset(rest.length ? [{ s: "computers" }] : [{ s: "welcome" }]);
      });
    }
  };
  onConn(heard);
  // The app's Rust side may have connected before this page listened (a notification or a link that
  // starts the app, a page loaded anew): nothing says "online" again, so ask once.
  void phone.info().then(({ online }) => {
    for (const id of online ?? []) {
      const s = get().conn[id]?.state;
      if (!s || s === "connecting") heard(id, "online");
    }
  }).catch(() => {});
  onEvent<AgentStatus>("agent-status", (a, mid) => {
    if (mid !== get().current) return;
    const prev = get().agents[a.ptyId];
    set({ agents: { ...get().agents, [a.ptyId]: a } });
    if (!get().terms.some((t) => t.id === a.ptyId)) void refreshAgents();
    const changed = prev?.status !== a.status;
    if (!changed) return;
    const watching = (() => { const r = top(); return r.s === "terminal" && r.id === a.ptyId; })();
    if (document.hidden || watching) return;
    if (a.status === "waiting") toast(`${folder(a.cwd)}: ${a.message ?? "needs you"}`, "info");
    else if (a.status === "idle" && prev?.status === "working") toast(`${folder(a.cwd)} finished`, "ok");
  });
  onEvent<{ ptyId: string }>("agent-gone", (p, mid) => {
    if (mid !== get().current) return;
    const { [p.ptyId]: _gone, ...rest } = get().agents;
    set({ agents: rest });
  });
  // DevCat Agent chats: started working, waiting for the user, finished
  onEvent<AgentChatInfo>("agent-chat", (c, mid) => {
    if (mid !== get().current) return;
    const prev = get().chats.find((x) => x.sessionId === c.sessionId);
    set({ chats: [c, ...get().chats.filter((x) => x.sessionId !== c.sessionId)] });
    const watching = (() => { const r = top(); return r.s === "agentchat" && r.sessionId === c.sessionId; })();
    if (watching || document.hidden) return;
    const name = folder(c.cwd);
    if (c.waiting && c.waiting !== prev?.waiting) toast(`${name}: ${c.waiting}`, "info");
    else if (!c.busy && prev?.busy) toast(`${name} finished`, "ok");
  });
  onEvent<{ sessionId: string }>("agent-chat-gone", (p, mid) => {
    if (mid !== get().current) return;
    set({ chats: get().chats.filter((c) => c.sessionId !== p.sessionId) });
  });
  // Claude Code chats phones started: the same, for the ones this phone may answer
  onEvent<ClaudeChatRow>("claude-chat", (c, mid) => {
    if (mid !== get().current) return;
    const prev = get().claudeRuns.find((x) => x.runId === c.runId);
    set({ claudeRuns: [c, ...get().claudeRuns.filter((x) => x.runId !== c.runId)] });
    const watching = (() => { const r = top(); return r.s === "claudechat" && (r.runId === c.runId || (!!c.sessionId && r.sessionId === c.sessionId)); })();
    if (!c.mine || watching || document.hidden) return;
    const name = folder(c.cwd);
    if (c.waiting && c.waiting !== prev?.waiting) toast(`${name}: ${c.waiting}`, "info");
    else if (!c.busy && prev?.busy) toast(`${name} finished`, "ok");
  });
  onEvent<{ runId: string }>("claude-chat-gone", (p, mid) => {
    if (mid !== get().current) return;
    set({ claudeRuns: get().claudeRuns.filter((c) => c.runId !== p.runId) });
  });
  onEvent<{ id: string }>("pty-exit", (p, mid) => {
    if (mid !== get().current) return;
    set({ terms: get().terms.filter((t) => t.id !== p.id) });
  });
  // an agent on the computer opened a file for the user (src-tauri remote/open_file.rs): offer it
  onEvent<{ path?: string; name?: string; size?: number }>("phone-open-file", (p, mid) => {
    if (!p.path) return;
    set({ offer: { machine: mid, path: p.path, name: p.name || p.path.split(/[\\/]/).pop() || p.path, size: p.size ?? 0 } });
  });
  onEvent<Omit<McpAsk, "machine">>("mcp-approval", (a, machine) => {
    set({ asks: [...get().asks.filter((x) => x.id !== a.id), { ...a, machine }] });
  });
  onEvent<Omit<PairAsk, "machine">>("pair-ask", (a, machine) => set({ pairAsks: [...get().pairAsks.filter((x) => x.requestId !== a.requestId), { ...a, machine }] }));
  onEvent<{ requestId: string }>("pair-ask-resolved", (p) => hidePairAsk(p.requestId));
  onEvent<{ id: string }>("mcp-approval-resolved", (p) => hideAsk(p.id));
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) for (const m of get().machines) if (get().conn[m.id]?.state === "online") { void loadAsks(m.id); void loadPairAsks(m.id); }
  });
  onEvent<PtyInfo>("remote-pty-opened", (p, mid) => {
    if (mid !== get().current) return;
    if (!get().terms.some((t) => t.id === p.id)) set({ terms: [...get().terms, p] });
  });
}
