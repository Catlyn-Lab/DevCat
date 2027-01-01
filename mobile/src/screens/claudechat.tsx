// Claude Code as a chat on the phone, the way DevCat Agent chats look (agentchat.tsx): bubbles,
// answers in Markdown, steps folded into one line, permission prompts as cards with buttons, images
// from the phone, Stop. Claude Code runs on the computer in stream-json mode (claude/runner.rs,
// exposed by remote/claude_chat.rs); this screen starts or resumes it and follows its
// `claude-msg`s. After a reconnect it reads the session's transcript again (missed messages aren't
// replayed) and asks the run what's still waiting.
import clsx from "clsx";
import { ArrowDown, ArrowUp, Bot, ChevronDown, ClipboardList, FolderOpen, GitBranch, ImagePlus, MessageCircleQuestion, MoreVertical, Shield, ShieldAlert, ShieldCheck, ShieldOff, Square, TerminalSquare, TriangleAlert, X } from "lucide-react";
import { HandOverSheet, conversationOf } from "./bots";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { basename, editChanges, str, toBlocks } from "../../../src/features/agent/model";
import type { AiProvider, ClaudeRunInfo } from "../../../src/lib/types";
import { CLAUDE_MODES, applyClaude, emptyChat, fromTranscript, notSent, questionsOf, sending, withRunInfo, type ClaudeAsk, type ClaudeChatState } from "../lib/claudechat";
import { errMsg, onEvent } from "../lib/rpc";
import { host, moveKept, nav, toastErr, top, useApp, useKept } from "../lib/store";
import { uploadPasteImage } from "../lib/transfer";
import type { PtyInfo } from "../lib/types";
import { Btn, Confirm, Empty, Item as Row, Loading, OfflineNote, Screen, Sheet, Spinner, folderName, useLoad, useResize } from "../ui";
import { Chip, Code, Diff, EditedFiles, FileLink, ItemView, Steps, Working, type ItemCtx } from "./agentchat";
import type { AgentChoice } from "./chats";
import { termSize } from "./agents";
import { Markdown } from "./files";
import { SubAgentsRow, holdRun, useCardHelpers, useSessionLife, useSubAgents, type Helpers } from "./subagents";

const KEY_MODE = "devcat.mobile.claudeMode";
function savedMode(): string {
  try {
    const m = localStorage.getItem(KEY_MODE);
    // Bypass is chosen per chat, never remembered
    return m === "acceptEdits" || m === "plan" ? m : "default";
  } catch {
    return "default";
  }
}

const NO_PATHS: string[] = [];

type RunRow = { runId: string; mine: boolean; info: ClaudeRunInfo };
type Started = { runId: string; info: ClaudeRunInfo; /** The session was already running: that run was attached. */ reused?: boolean; /** ...and the account, model or mode picked here were not applied. */ optionsIgnored?: boolean };

/** Open the run (one already running on the session, else a new one) and follow it. `wanted`: the
 *  run picked from the list (it may have no session id yet). */
function useClaudeRun(cwd: string, providerId: string, initialSession: string | null, readonly: boolean, wanted?: string) {
  const [chat, setChat] = useState<ClaudeChatState | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** The run is another phone's: watch only. */
  const [theirs, setTheirs] = useState(false);
  /** A note under the conversation (not an error). */
  const [note, setNote] = useState<string | null>(null);
  const run = useRef<string | null>(null);
  /** The screen is there: one that was left doesn't start to follow a run. */
  const here = useRef(false);
  const held = useRef<{ id: string; release: () => void } | null>(null);
  /** Hold the run this screen follows, or let go of it (null): lib/follow.ts says when the computer
   *  is told. Its id stays in the screen's place in the stack (the top one: only that is drawn), so
   *  that it's held again as the screen comes back. */
  const follow = (id: string | null) => {
    if (id && held.current?.id === id) return;
    held.current?.release();
    held.current = id ? { id, release: holdRun(id) } : null;
    const r = top();
    if (id && r.s === "claudechat") r.held = id;
  };
  useEffect(() => {
    here.current = true;
    return () => { here.current = false; };
  }, []);
  const session = useRef<string | null>(initialSession);
  const mode = useRef(savedMode());
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");

  /** The session so far (its transcript), or nothing for a new chat. */
  const history = async (): Promise<ClaudeChatState> => {
    if (!session.current) return emptyChat();
    try {
      const t = await host<{ entries: unknown[] }>("claude_transcript", { cwd, sessionId: session.current, from: 0 });
      return fromTranscript(t.entries ?? []);
    } catch {
      return emptyChat(); // a new session has no transcript until its first answer
    }
  };

  /** Attach to the run on this session, or start one (`start`), on the computer. */
  const connect = async (start: boolean, permissionMode: string = mode.current): Promise<ClaudeRunInfo | null> => {
    let id = run.current;
    let mine = true;
    if (!id && (session.current || wanted)) {
      const r = (await host<RunRow[]>("claude_runs").catch(() => [] as RunRow[])).find((x) => x.runId === wanted || (!!session.current && x.info.sessionId === session.current));
      if (r) { id = r.runId; mine = r.mine; }
    }
    if (id && (start || here.current)) {
      try {
        const info = await host<ClaudeRunInfo>("claude_attach", { runId: id });
        run.current = id;
        // (left meanwhile: the computer follows it for this phone, so let go of it)
        if (here.current) follow(id);
        else holdRun(id)();
        setTheirs(!mine);
        return info;
      } catch {
        run.current = null;
      }
    }
    if (!start || readonly) return null;
    const r = await host<Started>("claude_start", { cwd, opts: { resume: session.current, permissionMode, providerId: providerId || null } });
    run.current = r.runId;
    if (here.current) follow(r.runId);
    else holdRun(r.runId)();
    setTheirs(false);
    if (r.reused && r.optionsIgnored) setNote("This session was already running, so it keeps the account, model and mode it started with.");
    return r.info;
  };

  useEffect(() => {
    if (!online) return;
    // followed before, here or on a sub-agent's page over this screen: held at once, so that moving
    // between the two tells the computer nothing
    const r = top();
    const before = run.current ?? (r.s === "claudechat" ? r.held : undefined);
    if (before) follow(before);
    let disposed = false;
    let ready = false;
    let queued: Record<string, unknown>[] = [];
    let frame = 0;
    const flush = () => {
      frame = 0;
      const batch = queued;
      queued = [];
      setChat((c) => {
        if (!c) return c;
        const next = batch.reduce(applyClaude, c);
        if (next.sessionId) session.current = next.sessionId;
        return next;
      });
    };
    const offMsg = onEvent<{ runId: string; msg: Record<string, unknown> }>("claude-msg", (p) => {
      if (p.runId !== run.current) return;
      queued.push(p.msg);
      if (!ready) return;
      if (document.hidden) flush();
      else frame ||= requestAnimationFrame(flush);
    });
    const offExit = onEvent<{ runId: string; error?: string | null }>("claude-exit", (p) => {
      if (p.runId !== run.current) return;
      run.current = null;
      follow(null);
      const r = top();
      if (r.s === "claudechat") r.held = undefined;
      setChat((c) => c && { ...c, busy: false, asks: [], ended: { error: p.error ?? null } });
    });
    // one open at a time: a visibility change or reconnect during one that's in flight shares it
    // (two would each start a run, leaving one attached to nothing)
    let opening: Promise<void> | null = null;
    const doOpen = async () => {
      ready = false;
      try {
        const base = await history();
        // follow a run that's alive; never start Claude Code just to show the history (the first
        // message after it does, `live()`)
        const info = await connect(false);
        if (disposed) return;
        if (info?.sessionId) session.current = info.sessionId;
        const c = info ? withRunInfo(base, info) : { ...base, mode: mode.current, ended: { error: null } };
        ready = true;
        // what came since it attached (after the transcript was read)
        setChat(queued.reduce(applyClaude, c));
        queued = [];
        setError(null);
      } catch (e) {
        if (!disposed) setError(errMsg(e));
      }
    };
    const open = () => (opening ??= doOpen().finally(() => { opening = null; }));
    void open();
    const onVis = () => { if (!document.hidden) void open(); };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      disposed = true;
      offMsg();
      offExit();
      if (frame) cancelAnimationFrame(frame);
      document.removeEventListener("visibilitychange", onVis);
      // the computer stops it once it's idle and nobody follows it (remote/claude_chat.rs)
      follow(null);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cwd, providerId, online]);

  return { chat, setChat, error, setError, run, session, mode, theirs, connect, note, setNote };
}

export function ClaudeChat({ cwd, providerId, sessionId, runId, first, firstFiles }: { cwd: string; providerId: string; sessionId: string | null; runId?: string; first?: string; firstFiles?: File[] }) {
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  const { chat, setChat, error, setError, run, session, mode, theirs, connect, note, setNote } = useClaudeRun(cwd, providerId, sessionId, readonly, runId);
  const providers = useLoad(() => host<AiProvider[]>("ai_providers_list"), []);
  const account = (providers.data ?? []).find((p) => p.id === providerId);
  const accountName = account ? (account.login ? `${account.name} · ${account.login}` : account.name) : "Claude Code";
  const [menu, setMenu] = useState(false);
  const [handing, setHanding] = useState(false);
  const [end, setEnd] = useState(false);
  const [bypass, setBypass] = useState(false);
  // what's typed stays when this screen is left (one name while it's open: a send still on its way
  // clears what it sent)
  const [draft] = useState(() => `claude:${sessionId ?? `new:${cwd}:${providerId}`}`);
  const [images, setImages] = useKept(`${draft}:images`, NO_PATHS);
  const sent = useRef(false);
  const watchOnly = readonly || theirs;
  // its sub-agents, once the session is known. A run of this chat that lives is on it.
  const onSession = chat?.sessionId ?? sessionId;
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  const elsewhere = useSessionLife(onSession);
  // (not while one is being started for a first message: there's none yet)
  const alive = !!chat && !chat.ended && !!run.current;
  const helpers = useSubAgents(cwd, onSession, online, alive ? { live: true, since: chat.startedAt } : elsewhere.life, alive ? chat.busy : elsewhere.working, undefined, () => run.current);
  // This screen's place in the stack: it learns the session id (a new chat's comes with its first
  // answer) and forgets the first message once sent, so coming back (from Files…) finds the same
  // run instead of starting another one or sending the first message again.
  const self = useRef(top());
  useEffect(() => {
    const r = self.current;
    if (r.s === "claudechat" && chat?.sessionId) r.sessionId = chat.sessionId;
  }, [chat?.sessionId]);
  // leaving a new chat: what was typed goes to the session it became
  useEffect(() => () => {
    const r = self.current;
    if (r.s !== "claudechat" || !r.sessionId) return;
    for (const part of ["text", "images"]) moveKept(`${draft}:${part}`, `claude:${r.sessionId}:${part}`);
  }, [draft]);

  /** A live run to send to: the one open, else this session resumed (it stopped while idle). */
  const live = async (): Promise<string> => {
    if (run.current && !chat?.ended) return run.current;
    const info = await connect(true);
    if (!info || !run.current) throw "Couldn't start Claude Code.";
    setChat((c) => c && withRunInfo(c, info));
    return run.current;
  };

  const send = async (text: string, paths: string[] = images): Promise<boolean> => {
    if (!chat || (!text.trim() && !paths.length)) return false;
    const echo = `me-${Date.now()}`;
    setChat((c) => c && sending(c, echo, text.trim(), paths));
    try {
      const runId = await live();
      await host("claude_send", { runId, text: text.trim(), images: paths });
      setImages([]);
      return true;
    } catch (e) {
      setChat((c) => c && notSent(c, echo));
      setError(errMsg(e));
      return false;
    }
  };
  // a first message from New chat, with its images (uploaded to the computer's paste folder)
  useEffect(() => {
    if (!chat || sent.current || (!first && !firstFiles?.length)) return;
    sent.current = true;
    const r = self.current;
    if (r.s === "claudechat") { r.first = undefined; r.firstFiles = undefined; }
    void (async () => {
      const paths: string[] = [];
      for (const f of firstFiles ?? []) {
        try {
          paths.push(await uploadPasteImage(f));
        } catch (e) {
          setError(`${f.name || "Image"}: ${errMsg(e)}`);
        }
      }
      await send(first ?? "", paths);
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chat !== null]);

  const answer = (ask: ClaudeAsk, decision: Record<string, unknown>) => {
    if (!run.current) return;
    const denied = decision.behavior === "deny";
    setChat((c) => c && {
      ...c, asks: c.asks.filter((a) => a.requestId !== ask.requestId),
      items: c.items.map((i) => (i.kind === "tool" && i.id === ask.toolUseId ? { ...i, status: denied ? "denied" : "running" } : i)),
    });
    const id = run.current;
    void host("claude_permission", { runId: id, requestId: ask.requestId, decision }).catch(async (e) => {
      setError(errMsg(e));
      // it didn't get there: the card comes back, unless the computer no longer waits for it (answered
      // elsewhere) or the run ended
      const info = await host<ClaudeRunInfo>("claude_run_info", { runId: id }).catch(() => null);
      if (run.current !== id || (info && !(ask.requestId in info.pendingPermissions))) return;
      setChat((c) => c && !c.asks.some((a) => a.requestId === ask.requestId)
        ? { ...c, asks: [...c.asks, ask], items: c.items.map((i) => (i.kind === "tool" && i.id === ask.toolUseId ? { ...i, status: "running" } : i)) }
        : c);
    });
  };
  const interrupt = () => {
    if (!run.current) return;
    setChat((c) => c && { ...c, interrupted: true });
    void host("claude_control", { runId: run.current, subtype: "interrupt" }).catch(toastErr);
  };
  const setMode = async (m: string) => {
    if (m === "bypassPermissions" && !bypass) return setBypass(true);
    setBypass(false);
    const prev = mode.current;
    const back = () => { mode.current = prev; setChat((c) => c && { ...c, mode: prev }); };
    mode.current = m;
    if (m !== "bypassPermissions") try { localStorage.setItem(KEY_MODE, m); } catch { /* private mode */ }
    setChat((c) => c && { ...c, mode: m });
    if (!run.current || chat?.ended) return; // the next start uses it
    try {
      if (m === "bypassPermissions") {
        // Claude Code only enters bypass if it was launched in it, so the (idle) run restarts on the
        // same session; the computer still allows it only for a phone with full access
        if (chat?.busy || chat?.asks.length) throw "Wait until Claude Code is done (or stop the answer), then switch to Bypass.";
        const old = run.current;
        await host("claude_stop", { runId: old });
        if (run.current === old) run.current = null;
        const info = await connect(true, m).catch((e) => {
          // stopped, and not started again
          setChat((c) => c && { ...c, busy: false, ended: c.ended ?? { error: null } });
          throw e;
        });
        if (!info) throw "Couldn't restart Claude Code.";
        setChat((c) => c && withRunInfo(c, info));
      } else {
        await host("claude_control", { runId: run.current, subtype: "set_permission_mode", payload: { mode: m } });
      }
    } catch (e) {
      back();
      setError(errMsg(e));
    }
  };
  const stopRun = async () => {
    if (run.current) await host("claude_stop", { runId: run.current }).catch(toastErr);
  };
  /** The same session in a terminal (this chat's run stops first: one process per session). */
  const asTerminal = async () => {
    try {
      await stopRun();
      const { cols, rows } = termSize();
      const args = session.current ? ["--resume", session.current] : [];
      const info = await host<PtyInfo>("pty_open", { cwd, program: providerId ? null : "claude", args, cols, rows, providerId: providerId || null });
      useApp.setState({ terms: [...useApp.getState().terms.filter((t) => t.id !== info.id), info] });
      nav.replace({ s: "terminal", id: info.id });
    } catch (e) {
      toastErr(e);
    }
  };

  const asks = chat?.asks ?? [];
  const title = useApp((s) => s.claudeRuns.find((r) => (runId && r.runId === runId) || (!!chat?.sessionId && r.sessionId === chat.sessionId))?.title);
  const sub = !chat ? accountName
    : asks.length ? <span className="text-warn">⚠ needs you · {folderName(cwd)}</span>
    : chat.busy ? <span className="text-warn">◐ working · {folderName(cwd)}</span>
    : chat.ended ? `stopped · ${accountName}` : accountName;

  return (
    <Screen title={title || folderName(cwd) || "Claude Code"} sub={sub} scroll={false} className="flex flex-col"
      right={<button aria-label="Chat menu" className="flex size-9 items-center justify-center text-muted" onClick={() => setMenu(true)}><MoreVertical className="size-5" /></button>}>
      <OfflineNote className="mx-3 mt-2" />
      {!chat ? (
        error ? <div className="p-3"><Empty icon={<Bot className="size-8" />} title="Claude Code couldn't start"><span className="text-danger">{error}</span></Empty></div> : <Loading text="Opening Claude Code…" />
      ) : (
        <>
          <Conversation chat={chat} cwd={cwd} watchOnly={watchOnly} onAnswer={answer} onSend={(t) => void send(t, [])} helpers={helpers} />
          {error && (
            <div className="px-3 pb-1">
              <div className="flex items-start gap-2 rounded-xl border border-danger/30 bg-danger/10 px-3 py-2 text-[12.5px] text-danger">
                <span className="selectable min-w-0 flex-1 break-words">{error}</span>
                <button aria-label="Dismiss" onClick={() => setError(null)}><X className="size-4" /></button>
              </div>
            </div>
          )}
          {note && (
            <div className="px-3 pb-1">
              <div className="flex items-start gap-2 rounded-xl bg-hover px-3 py-2 text-[12.5px] text-muted">
                <span className="min-w-0 flex-1 break-words">{note}</span>
                <button aria-label="Dismiss" onClick={() => setNote(null)}><X className="size-4" /></button>
              </div>
            </div>
          )}
          <SubAgentsRow helpers={helpers} />
          <EditedFiles items={chat.items} cwd={cwd} />
          {watchOnly ? (
            <div className="mx-3 mb-2 rounded-lg bg-hover px-3 py-2 text-center text-[12px] text-muted">
              {readonly ? "Read-only access: you can watch but not reply." : "Another phone started this chat: you can watch it here."}
            </div>
          ) : (
            <Composer draft={`${draft}:text`} chat={chat} images={images} setImages={setImages} onSend={send} onInterrupt={interrupt} onMode={(m) => void setMode(m)} onError={setError} />
          )}
        </>
      )}
      <Sheet open={menu} onClose={() => setMenu(false)} title={folderName(cwd)}>
        <div className="rounded-xl bg-raised px-3 py-2.5 text-[12.5px]">
          <div className="flex justify-between gap-4"><span className="text-muted">Account</span><span className="min-w-0 truncate text-right">{accountName}</span></div>
          {chat?.model && <div className="flex justify-between gap-4"><span className="text-muted">Model</span><span className="min-w-0 truncate text-right">{chat.model}</span></div>}
          {!!chat?.costUsd && <div className="flex justify-between gap-4"><span className="text-muted">This chat</span><span>${chat.costUsd.toFixed(2)}</span></div>}
        </div>
        <Row onClick={() => { setMenu(false); nav.push({ s: "files", dir: cwd, root: cwd }); }} icon={<FolderOpen className="size-4" />} title="Browse files" chevron />
        <Row onClick={() => { setMenu(false); nav.push({ s: "git", cwd }); }} icon={<GitBranch className="size-4" />} title="Changes & commit" meta="Git: diffs, commit and push" chevron />
        {!readonly && onSession && <Row onClick={() => { setMenu(false); setHanding(true); }} icon={<Bot className="size-4" />} title="Hand over to a bot" meta="It goes on from where this chat stops" chevron />}
        {!watchOnly && <Row onClick={() => { setMenu(false); void asTerminal(); }} icon={<TerminalSquare className="size-4" />} title="Open as terminal" meta="The same session in Claude Code's own screen" chevron />}
        {!watchOnly && chat?.busy && <Row onClick={() => { setMenu(false); interrupt(); }} icon={<Square className="size-4" />} title="Stop the answer" />}
        {!watchOnly && !chat?.ended && <Row onClick={() => { setMenu(false); setEnd(true); }} icon={<X className="size-4 text-danger" />} title={<span className="text-danger">End chat</span>} />}
      </Sheet>
      {onSession && <HandOverSheet open={handing} onClose={() => setHanding(false)} agent="Claude Code" title={title || ""} cwd={cwd} load={conversationOf(cwd, "claude", onSession)} />}
      <Confirm open={end} danger title="End this chat?" confirm="End chat" onCancel={() => setEnd(false)}
        onConfirm={() => { setEnd(false); void stopRun().then(() => nav.back()); }}>
        Claude Code stops on the computer. The conversation is kept: resume it from Session history.
      </Confirm>
      <Confirm open={bypass} danger title="Bypass permissions?" confirm="Bypass permissions" onCancel={() => setBypass(false)} onConfirm={() => void setMode("bypassPermissions")}>
        Claude Code will edit files and run commands on the computer without asking, until you change it back.
      </Confirm>
    </Screen>
  );
}

// ------------------------------------------------------------------ conversation

const NO_DECIDE: ItemCtx["onDecide"] = () => {};
const NO_REPLY: ItemCtx["onReply"] = () => {};

/** When a permission was last waited for (0: never): a step it held back counts from then. */
export function useWaitedUntil(waiting: boolean): number {
  const [at, setAt] = useState(0);
  useEffect(() => {
    if (waiting) return () => setAt(Date.now());
  }, [waiting]);
  return at;
}

export function Conversation({ chat, cwd, watchOnly, onAnswer, onSend, top: above, whole = false, live, waitedUntil, helpers, empty }: {
  chat: ClaudeChatState; cwd: string; watchOnly: boolean; onAnswer: (a: ClaudeAsk, d: Record<string, unknown>) => void; onSend: (t: string) => void;
  /** Above the first message ("Show earlier"). */
  top?: ReactNode;
  /** Its text comes a message at a time (a transcript), so "Working" shows until the turn ends. */
  whole?: boolean;
  /** What's below the last item instead of `idle` (the "Working…" line): the terminal's own words.
   *  `grown`: what it shows changed. */
  live?: (idle: ReactNode, grown: () => void) => ReactNode;
  /** [`useWaitedUntil`] of a chat whose permissions aren't in `chat.asks`. */
  waitedUntil?: number;
  /** The session's sub-agents, for their step cards. */
  helpers?: Helpers;
  /** Instead of the welcome, when there's no message. */
  empty?: ReactNode;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const touching = useRef(false);
  const [away, setAway] = useState(false);
  const shown = useRef<{ first?: string; height: number }>({ height: 0 });
  /** The list's height as last laid out, for `follow`. */
  const tall = useRef(0);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const first = chat.items[0]?.key;
    if (stick.current && !touching.current) el.scrollTop = el.scrollHeight;
    // earlier messages came in above: what's being read stays where it is
    else if (shown.current.first && first !== shown.current.first) el.scrollTop += el.scrollHeight - shown.current.height;
    shown.current = { first, height: el.scrollHeight };
  }, [chat.items, chat.asks]);
  // at each draw of this screen: what's under the items also goes with no call to `follow`, and comes
  // back no taller than before. What's in it asks first (a child's effects run before these).
  useLayoutEffect(() => { tall.current = scroller.current?.scrollHeight ?? 0; });
  // the keyboard opens: the newest text and its Allow / Deny stay in view
  const height = useRef(0);
  useResize(scroller, () => {
    const el = scroller.current;
    if (!el) return;
    height.current = el.clientHeight;
    if (stick.current && !touching.current) el.scrollTop = el.scrollHeight;
  });
  const onScroll = () => {
    const el = scroller.current;
    // a scroll that comes of the list's new height isn't the user's (the observer follows it)
    if (!el || (height.current && el.clientHeight !== height.current)) return;
    const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 80;
    stick.current = atEnd;
    setAway(!atEnd);
  };
  const toEnd = () => {
    const el = scroller.current;
    if (!el) return;
    stick.current = true;
    setAway(false);
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };
  // the turn that runs starts at the user's last message (not one sent while a step ran)
  const lastUser = chat.items.map((i) => i.kind === "user" && !i.during).lastIndexOf(true);
  const blocks = useMemo(() => toBlocks(chat.items), [chat.items]);
  const asked = useWaitedUntil(chat.asks.length > 0);
  // nor is a step's time known to run while the computer is away
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");
  // the same until something in it changes: every step and message is drawn again for a new one
  const held = chat.asks.length > 0 || !online;
  const notBefore = Math.max(asked, waitedUntil ?? 0);
  const cards = useCardHelpers(helpers);
  const ctx: ItemCtx = useMemo(() => ({ cwd, readonly: watchOnly, onDecide: NO_DECIDE, onReply: NO_REPLY, held, notBefore, helpers: cards }), [cwd, watchOnly, held, notBefore, cards]);
  // what's below the items grew: whoever is at the end stays there. A change in it that adds no height
  // (the status line ticks) moves nobody, or a short scroll up would be taken back at each tick.
  const follow = useCallback(() => {
    const el = scroller.current;
    if (!el) return;
    const grew = el.scrollHeight > tall.current;
    tall.current = el.scrollHeight;
    if (grew && stick.current && !touching.current) el.scrollTop = el.scrollHeight;
  }, []);
  const idle = chat.busy && !chat.asks.length && (whole && blocks[blocks.length - 1]?.kind !== "steps"
    ? <div role="status" className="flex items-center gap-2 text-[12.5px] text-muted"><Spinner className="size-3.5" />Working…</div>
    : blocks[blocks.length - 1]?.kind !== "steps" && <Working items={chat.items} />);
  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div ref={scroller} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto overscroll-contain"
        onTouchStart={() => { touching.current = true; stick.current = false; }}
        onTouchEnd={() => { touching.current = false; onScroll(); }} onTouchCancel={() => { touching.current = false; onScroll(); }}>
        <div className="flex flex-col gap-3 px-3.5 pt-4 pb-3">
          {above}
          {chat.items.length === 0 ? (
            empty ?? <Welcome cwd={cwd} model={chat.model} onSend={watchOnly ? undefined : onSend} />
          ) : (
            blocks.map((b) => b.kind === "steps"
              ? <Steps key={b.items[0].key} items={b.items} ctx={ctx} live={chat.busy && b.last === chat.items.length - 1} working={chat.busy && b.last > lastUser} />
              : <ItemView key={b.item.key} item={b.item} ctx={ctx} working={chat.busy && b.n > lastUser} />)
          )}
          {chat.asks.map((a) => <AskCard key={a.requestId} ask={a} cwd={cwd} watchOnly={watchOnly} onAnswer={onAnswer} />)}
          {live ? live(idle, follow) : idle}
          {chat.ended?.error && !chat.busy && <div className="rounded-xl border border-danger/30 bg-danger/10 px-3 py-2 text-[12.5px] whitespace-pre-wrap text-danger">{chat.ended.error}</div>}
          {chat.ended && !chat.ended.error && !chat.busy && chat.items.length > 0 && <div className="text-center text-[11.5px] text-faint">Claude Code isn't running: your next message resumes this session.</div>}
        </div>
      </div>
      {away && (
        <button onClick={toEnd} className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-line bg-raised/95 px-3 py-1.5 text-[12.5px] font-semibold shadow-lg active:bg-hover">
          <ArrowDown className="size-3.5" />Latest
        </button>
      )}
    </div>
  );
}

const SUGGESTIONS = ["Explain how this project is organized", "Find and fix failing tests", "Review my uncommitted changes for bugs"];

function Welcome({ cwd, model, onSend }: { cwd: string; model: string; onSend?: (t: string) => void }) {
  return (
    <div className="flex flex-col items-center gap-4 pt-[8vh] text-center">
      <div className="flex size-11 items-center justify-center rounded-xl bg-accent/15 text-accent"><Bot className="size-6" /></div>
      <div>
        <h2 className="text-[17px] font-semibold">What should Claude Code do in {basename(cwd)}?</h2>
        {model && <p className="mt-1 text-[12px] text-muted">{model}</p>}
      </div>
      {onSend && (
        <div className="flex flex-col items-stretch gap-2 self-stretch">
          {SUGGESTIONS.map((s) => <button key={s} onClick={() => onSend(s)} className="rounded-xl border border-line px-3 py-2.5 text-[13px] text-muted active:bg-hover">{s}</button>)}
        </div>
      )}
    </div>
  );
}

/** What a permission prompt asks, in words. */
function askTitle(a: ClaudeAsk) {
  const path = basename(str(a.input.file_path) || str(a.input.notebook_path) || str(a.input.path));
  switch (a.tool) {
    case "Bash": return "Run this command?";
    case "Write": return `Write ${path}?`;
    case "Edit":
    case "MultiEdit":
    case "NotebookEdit": return `Edit ${path}?`;
    case "WebFetch": return "Fetch this page?";
    case "WebSearch": return "Search the web?";
    case "ExitPlanMode": return "Ready to start on this plan?";
    default: return a.tool.startsWith("mcp__") ? `Use ${a.tool.split("__").slice(1).join(" · ")}?` : `Use ${a.tool}?`;
  }
}

/** A permission prompt: what Claude Code wants to do, and Allow / Always allow / Deny. */
function AskCard({ ask, cwd, watchOnly, onAnswer }: { ask: ClaudeAsk; cwd: string; watchOnly: boolean; onAnswer: (a: ClaudeAsk, d: Record<string, unknown>) => void }) {
  if (ask.tool === "AskUserQuestion") return <QuestionCard ask={ask} watchOnly={watchOnly} onAnswer={onAnswer} />;
  const i = ask.input;
  const deny = () => onAnswer(ask, { behavior: "deny", message: "Denied from the phone" });
  return (
    <div data-needs className="rounded-xl border border-accent/40 bg-accent/5 p-3">
      <div className="mb-2 flex items-center gap-2 text-[14px] font-semibold">
        {ask.tool === "ExitPlanMode" ? <ClipboardList className="size-4 text-accent" /> : <ShieldAlert className="size-4 text-accent" />}{askTitle(ask)}
      </div>
      {ask.tool === "Bash" && <Code>{str(i.command)}</Code>}
      {ask.tool === "Bash" && str(i.description) && <div className="mt-1 text-[12px] text-muted">{str(i.description)}</div>}
      {(ask.tool === "Edit" || ask.tool === "MultiEdit") && <><div className="mb-1"><FileLink path={str(i.file_path)} cwd={cwd} /></div>{editChanges(ask.tool === "Edit" ? i : { edits: i.edits }).map((c, n) => <Diff key={n} before={c.before} after={c.after} />)}</>}
      {ask.tool === "Write" && <><div className="mb-1"><FileLink path={str(i.file_path)} cwd={cwd} /></div><Diff before="" after={str(i.content)} max={40} /></>}
      {ask.tool === "ExitPlanMode" && <div className="max-h-80 overflow-y-auto rounded-lg border border-line bg-panel px-3 py-2"><Markdown text={str(i.plan)} cwd={cwd} className="text-[13px]" /></div>}
      {(ask.tool === "WebFetch" || ask.tool === "WebSearch") && <Code>{str(i.url) || str(i.query)}</Code>}
      {!["Bash", "Edit", "MultiEdit", "Write", "ExitPlanMode", "WebFetch", "WebSearch"].includes(ask.tool) && <Code>{JSON.stringify(i, null, 2).slice(0, 3000)}</Code>}
      {ask.reason && <div className="mt-1.5 text-[12px] text-muted">{ask.reason.startsWith("/") || /^[a-z]:[\\/]/i.test(ask.reason) ? `Outside the project: ${ask.reason}` : ask.reason}</div>}
      {watchOnly ? (
        <div className="mt-2 text-[12px] text-muted">Waiting for an answer on the phone that started this chat.</div>
      ) : (
        <div className="mt-3 space-y-2">
          <div className="grid grid-cols-2 gap-2">
            <Btn onClick={deny}>{ask.tool === "ExitPlanMode" ? "Keep planning" : "Deny"}</Btn>
            <Btn variant="primary" onClick={() => onAnswer(ask, { behavior: "allow" })}>{ask.tool === "ExitPlanMode" ? "Start" : "Allow"}</Btn>
          </div>
          {ask.suggestions.length > 0 && ask.tool !== "ExitPlanMode" && (
            <button onClick={() => onAnswer(ask, { behavior: "allow", updatedPermissions: ask.suggestions })} className="w-full py-1.5 text-center text-[12.5px] font-semibold text-accent active:opacity-70">
              {ask.tool === "Bash" ? "Always allow commands like this" : "Always allow this"} in {basename(cwd) || "this folder"}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** Claude Code asks the user (AskUserQuestion): each question's options as buttons, or own words. */
function QuestionCard({ ask, watchOnly, onAnswer }: { ask: ClaudeAsk; watchOnly: boolean; onAnswer: (a: ClaudeAsk, d: Record<string, unknown>) => void }) {
  const qs = questionsOf(ask.input);
  const [picked, setPicked] = useState<Record<string, string[]>>({});
  const [own, setOwn] = useState<Record<string, string>>({});
  const value = (q: string) => (own[q]?.trim() ? own[q].trim() : (picked[q] ?? []).join(", "));
  const done = qs.every((q) => value(q.question));
  const submit = () => onAnswer(ask, { behavior: "allow", updatedInput: { answers: Object.fromEntries(qs.map((q) => [q.question, value(q.question)])) } });
  const pick = (q: string, label: string, multi: boolean) => setPicked((p) => {
    const cur = p[q] ?? [];
    return { ...p, [q]: multi ? (cur.includes(label) ? cur.filter((x) => x !== label) : [...cur, label]) : [label] };
  });
  return (
    <div data-needs className="flex flex-col gap-3 rounded-xl border border-accent/40 bg-accent/5 p-3">
      {qs.map((q) => (
        <div key={q.question}>
          <div className="mb-2 flex items-start gap-2 text-[14px]">
            <MessageCircleQuestion className="mt-0.5 size-4 shrink-0 text-accent" /><span className="selectable whitespace-pre-wrap">{q.question}</span>
          </div>
          {!watchOnly && (
            <div className="flex flex-col gap-1.5">
              {q.options.map((o, n) => {
                const on = (picked[q.question] ?? []).includes(o.label) && !own[q.question]?.trim();
                return (
                  <button key={n} onClick={() => pick(q.question, o.label, q.multiSelect)} className={clsx("flex items-start gap-2.5 rounded-xl border px-3 py-2.5 text-left text-[13.5px] active:bg-hover", on ? "border-accent bg-accent/10" : "border-line bg-panel")}>
                    <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-hover font-mono text-[12px] font-bold">{n + 1}</span>
                    <span className="min-w-0"><span className="block">{o.label}</span>{o.description && <span className="block text-[12px] text-muted">{o.description}</span>}</span>
                  </button>
                );
              })}
              <input value={own[q.question] ?? ""} onChange={(e) => setOwn((x) => ({ ...x, [q.question]: e.target.value }))} placeholder="Or answer in your own words…"
                className="h-10 min-w-0 rounded-xl border border-line bg-panel px-3 text-[14px] outline-none placeholder:text-faint focus:border-accent/60" />
            </div>
          )}
        </div>
      ))}
      {!watchOnly && (
        <div className="grid grid-cols-2 gap-2">
          <Btn onClick={() => onAnswer(ask, { behavior: "deny", message: "The user didn't answer" })}>Skip</Btn>
          <Btn variant="primary" disabled={!done} onClick={submit}>Answer</Btn>
        </div>
      )}
    </div>
  );
}

// ------------------------------------------------------------------ composer

function Composer({ draft, chat, images, setImages, onSend, onInterrupt, onMode, onError }: {
  draft: string; chat: ClaudeChatState; images: string[]; setImages: (f: (a: string[]) => string[]) => void; onSend: (t: string) => Promise<boolean>; onInterrupt: () => void; onMode: (m: string) => void; onError: (e: string) => void;
}) {
  const [text, setText] = useKept(draft, "");
  const [uploading, setUploading] = useState(0);
  const box = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 160)}px`;
  }, [text]);
  const submit = async () => {
    if (!text.trim() && !images.length) return;
    const t = text;
    setText("");
    if (!(await onSend(t))) setText(t);
  };
  // images go to the computer's paste folder first (like Claude Code's own image paste)
  const attach = async (files: File[]) => {
    for (const f of files.filter((f) => f.type.startsWith("image/"))) {
      setUploading((n) => n + 1);
      try {
        const path = await uploadPasteImage(f);
        setImages((a) => (a.includes(path) ? a : [...a, path]));
      } catch (e) {
        onError(`${f.name || "Image"}: ${errMsg(e)}`);
      } finally {
        setUploading((n) => n - 1);
      }
    }
  };
  const m = CLAUDE_MODES.find((x) => x.id === chat.mode) ?? { id: chat.mode, label: chat.mode, hint: "" };
  const ModeIcon = chat.mode === "bypassPermissions" ? ShieldOff : chat.mode === "acceptEdits" ? ShieldCheck : chat.mode === "plan" ? ClipboardList : Shield;
  const waiting = chat.asks.length > 0;
  return (
    <div className="px-3 pt-2 pb-2.5">
      {waiting && (
        <button onClick={() => document.querySelector("[data-needs]")?.scrollIntoView({ behavior: "smooth", block: "center" })}
          className="mb-1.5 flex w-full items-center gap-2 rounded-xl bg-warn/15 px-3 py-2 text-left text-[13px] font-semibold text-warn active:bg-warn/25">
          <TriangleAlert className="size-4 shrink-0" /><span className="flex-1">Claude Code is waiting for your answer</span><span className="text-[12px] underline">Show</span>
        </button>
      )}
      <div className="rounded-2xl border border-line bg-panel transition-colors focus-within:border-accent/60">
        {images.length > 0 && (
          <div className="flex flex-wrap gap-1.5 px-3 pt-3">
            {images.map((a) => <Chip key={a} path={a} onRemove={() => setImages((x) => x.filter((y) => y !== a))} />)}
          </div>
        )}
        <textarea ref={box} rows={1} value={text} onChange={(e) => setText(e.target.value)}
          onPaste={(e) => { const fs = [...e.clipboardData.files]; if (fs.length) { e.preventDefault(); void attach(fs); } }}
          placeholder={chat.busy ? "Working… type your next message" : "Ask Claude Code to build, fix or explain"}
          className="block max-h-40 min-h-11 w-full resize-none border-0 bg-transparent px-3.5 pt-3 pb-1 text-[15px] leading-snug outline-none placeholder:text-faint" />
        <div className="flex items-center gap-1.5 px-2 pt-1 pb-2">
          <input ref={picker} type="file" accept="image/*" multiple hidden onChange={(e) => { const fs = Array.from(e.target.files ?? []); e.target.value = ""; void attach(fs); }} />
          <button aria-label="Add image" disabled={uploading > 0} onClick={() => picker.current?.click()} className="flex size-9 shrink-0 items-center justify-center rounded-full text-muted active:bg-hover disabled:opacity-60">
            {uploading > 0 ? <Spinner className="size-4" /> : <ImagePlus className="size-4" />}
          </button>
          <label className={clsx("relative flex h-8 shrink-0 items-center gap-1 rounded-full border px-2.5 text-[12px]", chat.mode === "bypassPermissions" ? "border-warn/40 bg-warn/10 text-warn" : chat.mode === "plan" ? "border-accent/40 bg-accent/10 text-accent" : "border-line text-muted")}>
            <ModeIcon className="size-3.5" />{m.label}<ChevronDown className="size-3 opacity-60" />
            <select value={chat.mode} onChange={(e) => onMode(e.target.value)} className="absolute inset-0 opacity-0" aria-label="Permission mode">
              {!CLAUDE_MODES.some((x) => x.id === chat.mode) && <option value={chat.mode}>{chat.mode}</option>}
              {CLAUDE_MODES.map((x) => <option key={x.id} value={x.id}>{x.label}: {x.hint}</option>)}
            </select>
          </label>
          <span className="ml-auto" />
          {chat.busy && !text.trim() && !images.length ? (
            <button aria-label="Stop" onClick={onInterrupt} className="flex size-9 shrink-0 items-center justify-center rounded-full bg-fg text-app active:opacity-85"><Square className="size-3.5 fill-current" /></button>
          ) : (
            <button aria-label="Send" onClick={() => void submit()} disabled={!text.trim() && !images.length}
              className="flex size-9 shrink-0 items-center justify-center rounded-full bg-accent text-accent-fg active:brightness-90 disabled:bg-hover disabled:text-faint"><ArrowUp className="size-5" /></button>
          )}
        </div>
      </div>
    </div>
  );
}

/** Pick the account to continue a session with: as a chat, or in a terminal. `accounts` is the list the
 *  caller loaded (the built-in login first); nothing here falls back to the default login. */
export function ResumeSheet({ open, onClose, accounts, cwd, sessionId, onTerminal }: { open: boolean; onClose: () => void; accounts: AgentChoice[]; cwd: string; sessionId: string; onTerminal: (providerId: string) => void }) {
  return (
    <Sheet open={open} onClose={onClose} title="Resume with">
      {accounts.map((a) => (
        <Row key={a.id || "claude"} onClick={() => { onClose(); nav.replace({ s: "claudechat", cwd, providerId: a.id, sessionId }); }}
          icon={<Bot className="size-4" />} title={a.name} meta={a.login ?? "As a chat"} chevron />
      ))}
      {accounts.map((a) => (
        <Row key={`t-${a.id || "claude"}`} onClick={() => { onClose(); onTerminal(a.id); }} icon={<TerminalSquare className="size-4" />}
          title={accounts.length > 1 ? `Open as terminal · ${a.name}` : "Open as terminal"} meta={a.login ?? "Claude Code's own screen, with a key row"} chevron />
      ))}
    </Sheet>
  );
}
