// What a terminal tab (TerminalPane) talks to: this computer's terminals (`localPty`, today's
// `api.pty*` calls and the "pty-output" bus, unchanged) or those of another computer (`remotePty`,
// Computers: `computers_call` and the "computer-event" bus). docs/remote-computers.md.
import { listen } from "@tauri-apps/api/event";
import { api } from "../../lib/api";
import { WINDOW_LABEL } from "../../lib/windows";
import { b64ToBytes, ptyEventsReady, subscribePty } from "../claude/pty";
import { callError, computersApi, type ConnEvent } from "../computers/api";
import { backoffMs, WriteQueue } from "./remoteQueue";

export type OutFn = (bytes: Uint8Array, end?: number) => void;
export type ExitFn = (code: number | null) => void;
/** The terminal got another size (its owner resized it): an attached tab follows. */
export type ResizeFn = (cols: number, rows: number) => void;
/** The link to another computer: "lost" (reconnecting), "back" (connected again: show the terminal
 *  from where it was), "removed" (the computer unpaired this one: no more retries), "lagged" (this
 *  tab fell behind the output and was detached: fetch the screen again). */
export type LinkEvent = "lost" | "back" | "removed" | "lagged";
export type LinkFn = (e: LinkEvent, detail?: string) => void;

export interface PtyAttached {
  info: { id: string; cwd: string; program: string; agent: boolean; origin: string; cols: number; rows: number };
  /** The screen so far, base64. */
  data: string;
  /** What `data` is: the byte count of the output when it was taken (skip `pty-output`s ending at or below it). */
  end: number;
}

export interface PtyBackend {
  /** Another computer's: no image / file paste, no opening printed paths (they'd act on the wrong one). */
  readonly remote: boolean;
  /** Await before `open` / `attach` so no output is lost. */
  ready(): Promise<void>;
  open(cwd: string, program: string | null, args: string[], cols: number, rows: number, providerId?: string | null): Promise<string>;
  /** `redraw`: the tab shows the whole snapshot, so the program should draw its screen again
   *  (output written at other sizes leaves fragments). Older computers ignore it. */
  attach(id: string, opts?: { redraw?: boolean }): Promise<PtyAttached>;
  /** The tab has the output up to `end` (null: it stopped showing the terminal): see `outputAcks.ts`.
   *  Not for another computer's: that connection drops output by itself when it falls behind. */
  ack?(id: string, end: number | null): Promise<void>;
  /** The page was hidden or shown (only with `ack`): see `followHidden`. */
  hidden?(id: string, hidden: boolean): Promise<void>;
  write(id: string, data: string): Promise<void>;
  resize(id: string, cols: number, rows: number): Promise<void>;
  /** The tab that started the program goes. This computer's program ends; another computer's ends only
   *  when the user closed the tab (`endOnClose`), else it keeps running there. */
  close(id: string): Promise<void>;
  /** Stops showing a terminal that was attached (the program keeps running, unless `endOnClose`; its
   *  owner gets its size back). Only another computer's terminals need it: nothing here follows a local attach. */
  detach?(id: string): Promise<void>;
  /** Handlers for a pty's output and exit (and, for another computer, the link and the owner's resizes).
   *  Returns the unsubscribe. */
  subscribe(id: string, onOut: OutFn, onExit: ExitFn, onLink?: LinkFn, onResize?: ResizeFn): () => void;
}

export const localPty: PtyBackend = {
  remote: false,
  ready: ptyEventsReady,
  open: (cwd, program, args, cols, rows, providerId) => api.ptyOpen(cwd, program, args, cols, rows, providerId),
  attach: (id, opts) => api.ptyAttach(id, opts?.redraw),
  ack: (id, end) => api.ptyAck(id, end),
  hidden: (id, hidden) => api.ptyHidden(id, hidden),
  write: (id, data) => api.ptyWrite(id, data),
  resize: (id, cols, rows) => api.ptyResize(id, cols, rows),
  close: (id) => api.ptyClose(id),
  subscribe: (id, onOut, onExit) => subscribePty(id, onOut, onExit),
};

// ---------------------------------------------------------------------------------------------
// Another computer

interface Sub { out: OutFn; exit: ExitFn; link?: LinkFn; resize?: ResizeFn }

/** Per computer: its subscribed ptys, link state and reconnect timer. */
interface Link {
  subs: Map<string, Sub>;
  /** Connected as far as we know. */
  up: boolean;
  /** Unpaired by the computer: nothing is retried. */
  removed: boolean;
  attempts: number;
  timer: ReturnType<typeof setTimeout> | null;
  /** Output that came before its tab subscribed (the open call is still answering). */
  early: Map<string, { chunks: [Uint8Array, number | undefined][]; exit?: number | null; at: number }>;
}

const links = new Map<string, Link>();
const names = new Map<string, string>();
const writes = new WriteQueue((key, data) => {
  const i = key.indexOf("/");
  return computersApi.call<void>(key.slice(0, i), "pty_write", { id: key.slice(i + 1), data });
});
/** One terminal a tab started or attached to. `end`: the user closed the tab on it, so its program ends
 *  there when it goes (`endOnClose`). A tab that goes in any other way (Detach, moved to a window, the
 *  window closed, a crash) has none, so its program keeps running: leaving is the default, ending is
 *  asked for. */
interface Showing { end?: (error: string) => void }
/** Tab id → what it shows now. A tab id comes back (a session's tab opened again), so each start and
 *  attach has its own: what was asked of the one before never counts for it. */
const showing = new Map<string, Showing>();
/** `<tab id>/<terminal>` → the start or attach that brought it. */
const brought = new Map<string, Showing>();
/** Open remote tabs: tab id → the terminal it shows (null: none yet, or it ended). */
const tabs = new Map<string, { computer: string; pty: string | null }>();

const EARLY_MS = 10_000;
const EARLY_MAX = 2000;
const EARLY_KEYS = 50;

function link(computer: string): Link {
  let l = links.get(computer);
  if (!l) links.set(computer, (l = { subs: new Map(), up: true, removed: false, attempts: 0, timer: null, early: new Map() }));
  return l;
}

/** Drop what no tab claimed within EARLY_MS (a terminal with no tab here) and keep the map small. */
function pruneEarly(l: Link, now: number) {
  for (const [k, v] of l.early) if (now - v.at > EARLY_MS) l.early.delete(k);
  while (l.early.size > EARLY_KEYS) l.early.delete(l.early.keys().next().value as string);
}

function notify(l: Link, e: LinkEvent, detail?: string) {
  for (const s of l.subs.values()) s.link?.(e, detail);
}

function stopRetry(l: Link) {
  if (l.timer) clearTimeout(l.timer);
  l.timer = null;
}

/** While a tab is open on the computer: try to connect again, 1 s, doubling to 30 s. */
function scheduleRetry(computer: string) {
  const l = link(computer);
  if (l.timer || l.removed || l.up || !l.subs.size) return;
  l.timer = setTimeout(() => {
    l.timer = null;
    if (l.up || l.removed || !l.subs.size) return;
    l.attempts++;
    // the answer arrives as a "computer-conn" event; a failure with no event (the call never got
    // that far) schedules the next try here
    computersApi.connect(computer).catch((e) => {
      const msg = callError(e);
      // not paired any more (forgotten here) or no client at all: retrying can't help
      if (/isn't paired|isn't initialized/i.test(msg)) markRemoved(computer, msg);
      else scheduleRetry(computer);
    });
  }, backoffMs(l.attempts));
}

/** The computer can't be reached any more (removed there, or forgotten here): its tabs say so, nothing is retried. */
function markRemoved(computer: string, detail?: string) {
  const l = link(computer);
  l.removed = true;
  l.up = false;
  stopRetry(l);
  notify(l, "removed", detail);
}

/** `removed`'s detail when the user forgot the computer here (not the computer removing this one). */
export const FORGOTTEN = "forgotten";

/** Forget in the Computers panel: this computer's open tabs stop reconnecting and say so. */
export function computerForgotten(computer: string) {
  markRemoved(computer, FORGOTTEN);
}

function onConn(c: ConnEvent) {
  const l = link(c.computer);
  if (c.state === "online") {
    l.up = true;
    l.removed = false;
    l.attempts = 0;
    stopRetry(l);
    // every "online" is a connection the host has not seen this client's attaches on (also pairing
    // again while online replaces the session without an "offline"): the tabs attach again
    notify(l, "back");
  } else if (c.state === "offline") {
    if (c.denied) return markRemoved(c.computer, c.error ?? undefined);
    const wasUp = l.up;
    l.up = false;
    if (wasUp) notify(l, "lost", c.error ?? undefined);
    scheduleRetry(c.computer);
  }
}

function onEvent(computer: string, event: string, p: Record<string, unknown>) {
  const l = link(computer);
  const id = String(p.id ?? "");
  const sub = l.subs.get(id);
  if (event === "pty-output") {
    const bytes = b64ToBytes(String(p.data ?? ""));
    const end = typeof p.end === "number" ? p.end : undefined;
    if (sub) return sub.out(bytes, end);
    // before the tab subscribes (the open call is still answering): keep a little, drop the rest
    const now = Date.now();
    pruneEarly(l, now);
    const e = l.early.get(id) ?? { chunks: [], at: now };
    if (e.chunks.length < EARLY_MAX) e.chunks.push([bytes, end]);
    l.early.set(id, e);
  } else if (event === "pty-exit") {
    const code = typeof p.code === "number" ? p.code : null;
    if (sub) sub.exit(code);
    else {
      pruneEarly(l, Date.now());
      const e = l.early.get(id) ?? { chunks: [], at: Date.now() };
      e.exit = code;
      l.early.set(id, e);
    }
  } else if (event === "pty-lagged") {
    sub?.link?.("lagged");
  } else if (event === "pty-resize") {
    if (typeof p.cols === "number" && typeof p.rows === "number") sub?.resize?.(p.cols, p.rows);
  }
}

let started: Promise<void> | null = null;
function remoteEventsReady(): Promise<void> {
  started ??= Promise.all([
    listen<{ computer: string; event: string; payload: Record<string, unknown> }>("computer-event", (e) => onEvent(e.payload.computer, e.payload.event, e.payload.payload ?? {})),
    listen<ConnEvent>("computer-conn", (e) => onConn(e.payload)),
  ]).then(() => undefined);
  return started;
}

/** The terminals of another computer, by its id (`name`: for messages; `tabId`: the tab that shows them). */
export function remotePty(computer: string, name?: string, tabId?: string): PtyBackend {
  if (name) names.set(computer, name);
  const view = tabId ? `${WINDOW_LABEL}/${tabId}` : undefined;
  const call = <T,>(cmd: string, args: Record<string, unknown>) => computersApi.call<T>(computer, cmd, args, view);
  const show = (): Showing => {
    const s: Showing = {};
    if (tabId) showing.set(tabId, s);
    return s;
  };
  const forget = (s?: Showing) => { if (tabId && s && showing.get(tabId) === s) showing.delete(tabId); };
  /** The tab goes: end the program if the user asked for that, else only stop showing it. */
  const leave = async (id: string) => {
    writes.clear(`${computer}/${id}`);
    const s = tabId ? brought.get(`${tabId}/${id}`) ?? showing.get(tabId) : undefined;
    brought.delete(`${tabId}/${id}`);
    forget(s);
    if (!s?.end) return void (await call("pty_detach", { id }).catch(() => {}));
    await call("pty_close", { id }).catch((e) => s.end!(callError(e)));
  };
  return {
    remote: true,
    ready: remoteEventsReady,
    open: async (cwd, program, args, cols, rows, providerId) => {
      const s = show();
      const info = await call<{ id: string }>("pty_open", { cwd, program, args, cols, rows, providerId: providerId ?? null }).catch((e) => { forget(s); throw new Error(callError(e)); });
      if (tabId) brought.set(`${tabId}/${info.id}`, s);
      link(computer).up = true;
      return info.id;
    },
    attach: (id, opts) => {
      // (attached again after a lost connection: still the same one)
      if (tabId && !brought.has(`${tabId}/${id}`)) brought.set(`${tabId}/${id}`, show());
      return call<PtyAttached>("pty_attach", { id, ...(opts?.redraw ? { redraw: true } : {}) }).catch((e) => { throw new Error(callError(e)); });
    },
    write: (id, data) => {
      const l = link(computer);
      // nothing is typed into a connection that is down (it would only queue connects)
      if (!l.up || l.removed) return Promise.reject(new Error(`${names.get(computer) ?? "The computer"} is offline`));
      return writes.write(`${computer}/${id}`, data).catch((e) => { throw new Error(callError(e)); });
    },
    resize: (id, cols, rows) => call<void>("pty_resize", { id, cols, rows }).then(() => undefined),
    close: leave,
    detach: leave,
    subscribe: (id, onOut, onExit, onLink, onResize) => {
      const l = link(computer);
      l.subs.set(id, { out: onOut, exit: onExit, link: onLink, resize: onResize });
      const early = l.early.get(id);
      l.early.delete(id);
      early?.chunks.forEach(([b, end]) => onOut(b, end));
      if (early && early.exit !== undefined) onExit(early.exit);
      return () => {
        l.subs.delete(id);
        if (!l.subs.size) stopRetry(l);
      };
    },
  };
}

/** A remote tab's terminal started (or ended: `pty` null). */
export function noteRemoteTab(tabId: string, computer: string, pty: string | null) {
  tabs.set(tabId, { computer, pty });
}

/** The terminal a remote tab shows now, if any. */
export const remoteTabPty = (tabId: string): string | null => tabs.get(tabId)?.pty ?? null;

/** The open tab that shows a terminal of a computer (one this window started or attached), if any. */
export function findRemoteTab(computer: string, pty: string): string | null {
  for (const [id, t] of tabs) if (t.computer === computer && t.pty === pty) return id;
  return null;
}

export function forgetRemoteTab(tabId: string) {
  tabs.delete(tabId);
}

/** The user closes the tab: its program ends on the other computer when the tab goes (also one that is
 *  still starting). `failed`: it couldn't be ended. The caller then closes the tab. */
export function endOnClose(tabId: string, failed: (error: string) => void) {
  const s = showing.get(tabId) ?? {};
  s.end = failed;
  showing.set(tabId, s);
}
