// A Claude Code session that runs in a terminal on the computer, as a chat: its transcript is read
// as Claude Code writes it, and drawn like the other chats (claudechat.tsx). The terminal itself
// stays as it is; agents.tsx Terminal types into it, shows its menus as buttons, and reads what it
// says while it works (LivePart). Another agent's terminal reads the same way, from `ai_transcript`:
// its log as the same entries.
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useStore, type StoreApi } from "zustand";
import type { Item } from "../../../src/features/agent/model";
import { continueTranscript, emptyChat, fromTranscript, keepSent, withSent, type ClaudeChatState } from "../lib/claudechat";
import { newLines, shownText, type LiveScreen } from "../lib/livescreen";
import { errMsg, tooOld } from "../lib/rpc";
import { host } from "../lib/store";
import { agentEntries } from "../lib/subagents";
import { Spinner } from "../ui";

/** Entries read at first, and with each "Show earlier": a long session has tens of thousands. */
const PAGE = 300;
/** At most one read in this time while Claude Code writes. */
const EVERY = 1500;

interface Page { total: number; entries: unknown[]; /** A sub-agent's task, when asked for (`head`). */ prompt?: string | null }
/** The entries after the first `from` (a computer too old for `from` sends them all): of the
 *  session, or of one of its sub-agents. */
async function readFrom(cwd: string, sessionId: string, from: number, agentId?: string, head?: boolean, /** The task, if it was sent before. */ task: string | null = null, /** Another agent than Claude Code. */ kind?: string): Promise<Page> {
  if (kind) return host<Page>("ai_transcript", { kind, cwd, sessionId, from }).catch((e) => { throw tooOld(e); });
  // `head`: the read that opens it, which an agent's task comes with
  if (agentId) {
    const p = await host<Page>("claude_subagent_transcript", { cwd, sessionId, agentId, from, head }).catch((e) => { throw tooOld(e); });
    return { ...p, entries: agentEntries(p.entries, p.prompt ?? task) };
  }
  const r = await host<Page | unknown[]>("claude_transcript", { cwd, sessionId, from });
  return Array.isArray(r) ? { total: r.length, entries: r.slice(from) } : r;
}

export interface SessionChat {
  chat: ClaudeChatState | null;
  error: string | null;
  /** There's more above what's shown. */
  earlier: boolean;
  loadingEarlier: boolean;
  showEarlier: () => void;
  /** The terminal printed something: there may be new entries. */
  poke: () => void;
  /** Show a message just sent. `working`: Claude Code works as it's sent. */
  sent: (text: string, working: boolean) => void;
  /** A sub-agent's task (`agentId`). */
  prompt: string | null;
}

/** `agentId`: the transcript of that sub-agent of the session instead. `kind`: the session is another
 *  agent's than Claude Code. */
export function useSessionChat(cwd: string, sessionId: string | null, on: boolean, agentId?: string, kind?: string): SessionChat {
  const [chat, setChat] = useState<ClaudeChatState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [prompt, setPrompt] = useState<string | null>(null);
  /** The same, for the reads that don't send it. */
  const task = useRef<string | null>(null);
  const [start, setStart] = useState(0);
  const [loadingEarlier, setLoadingEarlier] = useState(false);
  /** What's read of this session: entries `start`..`total`. A new object for another session. */
  const at = useRef<{ start: number; total: number } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const busy = useRef(false);
  const again = useRef(false);
  const wait = useRef(EVERY);
  /** When the terminal printed last. */
  const poked = useRef(0);
  const live = useRef({ cwd, sessionId, on, agentId, kind });
  live.current = { cwd, sessionId, on, agentId, kind };

  const read = useCallback(async () => {
    const { cwd, sessionId, on, agentId, kind } = live.current;
    if (!on || !sessionId) return;
    if (busy.current) { again.current = true; return; }
    busy.current = true;
    let began = Date.now();
    const before = at.current;
    // still the same session, and nothing else read it meanwhile ("Show earlier")
    const mine = () => live.current.sessionId === sessionId && at.current === before;
    try {
      let have = before;
      if (!have) {
        // how long it is, without its entries; then only the last page
        const { total } = await readFrom(cwd, sessionId, Number.MAX_SAFE_INTEGER, agentId, false, null, kind);
        have = { start: Math.max(0, total - PAGE), total: -1 };
      }
      const from = have.total < 0 ? have.start : have.total;
      // the first read of a long session takes the computer a while, later ones don't
      began = Date.now();
      const p = await readFrom(cwd, sessionId, from, agentId, have.total < 0, task.current, kind);
      if (!mine()) { again.current = true; return; }
      if (p.prompt) {
        task.current = p.prompt;
        setPrompt(p.prompt);
      }
      if (p.total < from) {
        at.current = null; // the file was written anew: from the top
        again.current = true;
        return;
      }
      const first = have.total < 0;
      at.current = { start: have.start, total: p.total };
      if (first) {
        setStart(have.start);
        setChat((c) => keepSent(fromTranscript(p.entries), c));
      } else if (p.entries.length) {
        setChat((c) => continueTranscript(c ?? emptyChat(), p.entries));
      }
      setError(null);
    } catch (e) {
      if (!mine()) return;
      // no transcript until the first message
      if (/not found/i.test(errMsg(e))) setChat((c) => c ?? emptyChat());
      else setError(errMsg(e));
    } finally {
      busy.current = false;
      // a slow read (a computer that reads the whole file each time, a slow link) is asked for less often
      wait.current = Math.min(15_000, Math.max(EVERY, (Date.now() - began) * 5));
      const other = live.current.sessionId !== sessionId;
      // it printed just before this read, or during it: what it wrote may not have been there yet, and
      // nothing may print after it
      if (again.current || other || began - poked.current < EVERY) { again.current = false; schedule(other ? 0 : wait.current); }
    }
  }, []);
  const schedule = (ms: number) => {
    if (timer.current !== undefined) return;
    timer.current = setTimeout(() => { timer.current = undefined; if (!document.hidden) void read(); }, ms);
  };
  const poke = useCallback(() => { poked.current = Date.now(); schedule(wait.current); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    at.current = null;
    task.current = null;
    setPrompt(null);
    setStart(0);
    setError(null);
    setChat(sessionId ? null : emptyChat());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId, agentId, kind]);
  useEffect(() => {
    if (!on) return;
    void read();
    const onVis = () => { if (!document.hidden) void read(); };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      document.removeEventListener("visibilitychange", onVis);
      clearTimeout(timer.current);
      timer.current = undefined;
    };
  }, [cwd, sessionId, agentId, kind, on, read]);

  const showEarlier = async () => {
    const have = at.current;
    const id = sessionId;
    if (!have || !id || loadingEarlier) return;
    setLoadingEarlier(true);
    try {
      const from = Math.max(0, have.start - 2 * PAGE);
      const p = await readFrom(cwd, id, from, agentId, false, task.current, kind);
      if (live.current.sessionId !== id) return;
      at.current = { start: from, total: p.total };
      setStart(from);
      setChat((c) => keepSent(fromTranscript(p.entries), c));
      poke();
    } catch (e) {
      setError(errMsg(e));
    } finally {
      setLoadingEarlier(false);
    }
  };

  return { chat, prompt, error, earlier: start > 0, loadingEarlier, showEarlier: () => void showEarlier(), poke, sent: (text, working) => setChat((c) => withSent(c ?? emptyChat(), text, working)) };
}

export function EarlierButton({ session: s }: { session: SessionChat }) {
  if (!s.earlier) return null;
  return <button disabled={s.loadingEarlier} onClick={s.showEarlier} className="flex min-h-11 items-center justify-center gap-2 text-[13px] font-semibold text-accent">{s.loadingEarlier && <Spinner className="size-3.5" />}Show earlier messages</button>;
}

/** What Claude Code says on its screen while it works: its status line and its newest lines that the
 *  chat doesn't have (its text is prepared when `items` change, not at each tick). It follows `screen`
 *  by itself (the terminal prints all the time, and the chat isn't drawn again for that). Not a live
 *  region: it would be read out at every change. */
export function LivePart({ screen, items, idle, grown }: { screen: StoreApi<LiveScreen | null>; items: Item[]; /** Shown when nothing can be read. */ idle: ReactNode; grown: () => void }) {
  const now = useStore(screen);
  const shown = useMemo(() => shownText(items), [items]);
  // an answer being written has no status line, and is worth more lines than a step's output
  const lines = now ? newLines(now.lines, shown, now.status ? 4 : 8) : [];
  useLayoutEffect(grown, [grown, now?.status, lines.join("\n")]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!now || (!now.status && !lines.length)) return idle;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-start gap-2 text-[12.5px] text-muted tabular-nums"><Spinner className="mt-0.5 size-3.5 shrink-0" /><span className="min-w-0 break-words">{now.status || "Writing…"}</span></div>
      {lines.length > 0 && (
        <div className="ml-[7px] flex max-h-[15em] flex-col justify-end overflow-hidden border-l border-line pl-3 font-mono text-[11px] leading-snug break-words whitespace-pre-wrap text-faint">
          {lines.map((l, i) => <div key={i}>{l}</div>)}
        </div>
      )}
    </div>
  );
}
