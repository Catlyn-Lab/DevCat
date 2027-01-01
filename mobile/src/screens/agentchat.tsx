// DevCat Agent chat on the phone: the same conversation as the desktop chat tab (steps folded into
// one line, approvals and questions as cards, reasoning folded away), with the composer docked at
// the bottom. The chat runs on the computer; this screen opens it and follows its `agent-event`s.
// Turning the session into items is shared with the desktop (src/features/agent/model.ts).
import clsx from "clsx";
import {
  ArrowDown, ArrowUp, Ban, BookOpen, Bot, Brain, Check, ChevronDown, ChevronRight, Cpu, File as FileIcon, FilePen, FileText, FolderOpen, GitBranch, Layers, MessageCircleQuestion, MoreVertical, Paperclip, Plug,
  ClipboardList, Clock, Ghost, Shield, ShieldAlert, ShieldCheck, ShieldOff, Square, TerminalSquare, SquareTerminal, TriangleAlert, Webhook, X,
} from "lucide-react";
import { HandOverSheet, conversationOf } from "./bots";
import { memo, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  PLAN_READY, POLICIES, SUBAGENT, SUGGESTIONS, ZERO, alwaysAllow, byRule, applyAll, approvalTitle, basename, contextWindow, describe, diffRows, editChanges, editedFiles, fmtDuration, fmtTokens, helperProgress, hookLabel, itemsFromLog, lastContext, planOutcome, planStart, retryLabel, shellsLabel, str, summarize, toBlocks, whyAsks, writing,
  type ChatView, type Item, type ToolItem, type ToolStatus, rel,
} from "../../../src/features/agent/model";
import type { AgentDecision, AgentLiveEvent, AgentModel, AgentOpened, AgentPlanAnswer, AgentPolicy } from "../../../src/lib/types";
import { errMsg, onEvent } from "../lib/rpc";
import { asAgentImage } from "../lib/transfer";
import { countsFrom, elapsed } from "../lib/steptime";
import { stateText } from "../lib/subagents";
import type { Helpers } from "./subagents";
import { host, nav, openPath, toastErr, top, useApp, useKept } from "../lib/store";
import { Btn, Confirm, Empty, ErrorBox, Item as Row, Loading, OfflineNote, Screen, Sheet, Spinner, folderName, useResize } from "../ui";
import { Markdown } from "./files";
import { termSize } from "./agents";
import type { PtyInfo } from "../lib/types";

interface Chat extends ChatView {
  sessionId: string;
  model: string;
  providerName: string;
}

const KEY_POLICY = "devcat.mobile.agentPolicy";
function savedPolicy(): AgentPolicy {
  try {
    const p = localStorage.getItem(KEY_POLICY);
    return p === "auto-edit" || p === "bypass" ? p : "ask";
  } catch {
    return "ask";
  }
}

const NO_PATHS: string[] = [];

/** What was just sent shows at once (`echo-` items); the computer's own copy replaces it. */
const ECHO = "echo-";
function withoutEcho(c: Chat, batch: AgentLiveEvent[]): Chat {
  if (!batch.some((e) => e.type === "turnStart" || e.type === "queued")) return c;
  return { ...c, items: c.items.filter((i) => !i.key.startsWith(ECHO)) };
}

function toBase64(f: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).replace(/^data:[^,]*,/, ""));
    r.onerror = () => reject(r.error);
    r.readAsDataURL(f);
  });
}

/** Open the chat on the computer and follow it: reopened when the app comes back or reconnects. */
function useChat(cwd: string, providerId: string, initial: string | null, ghost: boolean) {
  const [chat, setChat] = useState<Chat | null>(null);
  const [error, setError] = useState<string | null>(null);
  const id = useRef(initial);
  const online = useApp((s) => s.conn[s.current ?? ""]?.state === "online");

  useEffect(() => {
    if (!online) return;
    let disposed = false;
    // Events that arrive before the chat is open wait for it; ones it already has (by `seq`) are skipped.
    let opened: { seq: number } | null = null;
    let early: { event: AgentLiveEvent; seq?: number }[] = [];
    let queued: AgentLiveEvent[] = [];
    let frame = 0;
    const flush = () => {
      frame = 0;
      const batch = queued;
      queued = [];
      setChat((c) => {
        if (!c) return c;
        const next = applyAll(withoutEcho(c, batch), batch);
        // a plan started on the computer (or by another phone): the chip here follows
        const started = batch.map((e) => planStart(next.items, e)).find(Boolean);
        return started ? { ...next, policy: started } : next;
      });
    };
    const off = onEvent<{ sessionId: string; event: AgentLiveEvent; seq?: number }>("agent-event", (p) => {
      if (p.sessionId !== id.current && id.current) return;
      if (!opened) { early.push(p); return; }
      if (p.seq !== undefined && p.seq <= opened.seq) return;
      queued.push(p.event);
      // apply once per frame (streamed text comes in many small pieces); hidden, apply at once
      if (document.hidden) flush();
      else frame ||= requestAnimationFrame(flush);
    });
    const open = async () => {
      try {
        const o = await host<AgentOpened>("agent_open", { cwd, providerId, sessionId: id.current, ghost });
        if (disposed) return;
        id.current = o.sessionId;
        const seq = o.seq ?? 0;
        const later = early.filter((e) => e.seq === undefined || e.seq > seq).map((e) => e.event);
        early = [];
        opened = { seq };
        const base: Chat = {
          sessionId: o.sessionId, title: o.title, model: o.model, providerName: o.providerName, busy: o.busy, error: null,
          items: itemsFromLog(o.events), usage: o.usage ?? ZERO, context: o.context, contextTokens: lastContext(o.events), shells: o.shells ?? [],
        };
        setChat((prev) => ({ ...applyAll(base, [...(o.live ?? []), ...later]), model: prev?.sessionId === o.sessionId ? prev.model : o.model }));
        setError(null);
      } catch (e) {
        if (!disposed) setError(errMsg(e));
      }
    };
    void open();
    const onVis = () => {
      if (document.hidden) return;
      opened = null;
      void open();
    };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      disposed = true;
      off();
      if (frame) cancelAnimationFrame(frame);
      document.removeEventListener("visibilitychange", onVis);
      if (id.current) void host("agent_detach", { sessionId: id.current }).catch(() => {});
    };
  }, [cwd, providerId, online]);

  // A ghost chat ends when its screen closes (and nothing of it is kept, agent.rs).
  useEffect(() => () => {
    if (!ghost) return;
    // nothing of it is kept, what was typed neither
    useApp.setState({ drafts: Object.fromEntries(Object.entries(useApp.getState().drafts).filter(([k]) => !k.includes("/ghost:"))) });
    if (id.current) void host("agent_close", { sessionId: id.current }).catch(() => {});
  }, [ghost]);

  return { chat, setChat, error, setError };
}

export function AgentChat({ cwd, providerId, sessionId, first, firstFiles, ghost = false }: { cwd: string; providerId: string; sessionId: string | null; first?: string; firstFiles?: File[]; ghost?: boolean }) {
  const { chat, setChat, error, setError } = useChat(cwd, providerId, sessionId, ghost);
  const readonly = useApp((s) => s.machines.find((m) => m.id === s.current)?.access === "readonly");
  const info = useApp((s) => s.chats.find((c) => c.sessionId === chat?.sessionId));
  const [chosenPolicy, setPolicyState] = useState(savedPolicy);
  // a queued message may have made the running turn stricter (`chat.policy`, from its event)
  const policy = chat?.policy ?? chosenPolicy;
  const [models, setModels] = useState<AgentModel[]>([]);
  const [menu, setMenu] = useState(false);
  const [handing, setHanding] = useState(false);
  const [end, setEnd] = useState(false);
  // what's typed stays when this screen is left (a ghost chat's goes with it)
  const self = useRef(top());
  const draft = ghost ? "ghost" : `agent:${sessionId ?? chat?.sessionId ?? "new"}`;
  const [composed, setAttachments] = useKept(`${draft}:files`, NO_PATHS);
  const sent = useRef(false);
  // this screen's place in the stack learns a new chat's id and forgets the first message, so coming
  // back finds the same chat instead of starting another one
  useEffect(() => {
    const r = self.current;
    if (r.s !== "agentchat" || ghost || !chat?.sessionId) return;
    if (!r.sessionId) {
      r.sessionId = chat.sessionId;
      r.started = true;
    }
    r.first = undefined;
    r.firstFiles = undefined;
  }, [chat?.sessionId, ghost]);

  useEffect(() => { void host<AgentModel[]>("agent_models", { providerId: info?.providerId || providerId }).then(setModels).catch(() => {}); }, [providerId, info?.providerId]);

  const keepPolicy = (p: AgentPolicy) => {
    try { localStorage.setItem(KEY_POLICY, p); } catch { /* private mode */ }
    setPolicyState(p);
    setChat((c) => c && { ...c, policy: undefined });
  };
  const setPolicy = (p: AgentPolicy) => {
    keepPolicy(p);
    // a running turn follows at once; otherwise the next message brings it
    if (chat?.busy) void host("agent_policy", { sessionId: chat.sessionId, policy: p }).catch((e) => setError(errMsg(e)));
  };

  /** `files`: paths to attach instead of the composer's (the first message's images). */
  const send = async (text: string, files?: string[]): Promise<boolean> => {
    const attachments = files ?? composed;
    if (!chat || (!text.trim() && !attachments.length)) return false;
    // shown right away; while it works, the computer queues it (`queued`)
    const echo = `${ECHO}${Date.now()}`;
    setChat((c) => c && { ...c, busy: true, items: [...c.items, { kind: "user", key: echo, text: text.trim(), attachments, queued: c.busy }] });
    try {
      // the window decides when the conversation gets summarized
      await host("agent_send", { sessionId: chat.sessionId, text: text.trim(), policy, model: chat.model || null, attachments, contextWindow: contextWindow(chat.model, models).tokens });
      if (!files) setAttachments([]);
      return true;
    } catch (e) {
      setChat((c) => c && { ...c, busy: c.items.some((i) => i.kind === "user" && i.key === echo) ? chat.busy : c.busy, items: c.items.filter((i) => i.key !== echo) });
      setError(errMsg(e));
      return false;
    }
  };
  // A first message from New chat: sent once the chat is open, its images saved on the
  // computer first (agent_attach), like files attached below.
  useEffect(() => {
    if (!chat || sent.current || (!first && !firstFiles?.length)) return;
    sent.current = true;
    void (async () => {
      const paths: string[] = [];
      for (const f of firstFiles ?? []) {
        try {
          const { blob, ext } = await asAgentImage(f);
          const name = `${(f.name || "image").replace(/\.[^.]*$/, "")}.${ext}`;
          paths.push(await host<string>("agent_attach", { sessionId: chat.sessionId, name, data: await toBase64(blob) }));
        } catch (e) {
          setError(`${f.name || "Image"}: ${errMsg(e)}`);
        }
      }
      await send(first ?? "", paths);
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chat?.sessionId]);

  /** Show an answer as given at once; if it didn't get there, the card comes back (a result that
   *  did arrive stays). */
  const answerNow = (toolUseId: string, status: ToolStatus, call: Promise<unknown>) => {
    const before = chat?.items.find((i): i is ToolItem => i.kind === "tool" && i.id === toolUseId);
    const set = (from: ToolStatus, change: Partial<ToolItem>) => setChat((c) => c && { ...c, items: c.items.map((i) => (i.kind === "tool" && i.id === toolUseId && i.status === from ? { ...i, ...change } : i)) });
    if (before) set(before.status, { status, request: null, question: null });
    void call.catch((e) => {
      if (before) set(status, { status: before.status, request: before.request, question: before.question });
      setError(errMsg(e));
    });
  };
  const decide = (toolUseId: string, decision: AgentDecision) => {
    if (!chat) return;
    answerNow(toolUseId, decision.decision === "deny" ? "denied" : "running", host("agent_approve", { sessionId: chat.sessionId, toolUseId, decision }));
  };
  const reply = (toolUseId: string, text: string) => {
    if (!chat || !text.trim()) return;
    answerNow(toolUseId, "running", host("agent_answer", { sessionId: chat.sessionId, toolUseId, answer: text.trim() }));
  };
  const answerPlan = (toolUseId: string, answer: AgentPlanAnswer) => {
    if (!chat) return;
    const show = (from: ToolStatus, to: ToolStatus) => setChat((c) => c && { ...c, items: c.items.map((i) => (i.kind === "tool" && i.id === toolUseId && i.status === from ? { ...i, status: to } : i)) });
    show("plan", "running");
    // starting switches the running turn's mode (the computer does it); no message is sent
    void host("agent_plan", { sessionId: chat.sessionId, toolUseId, answer }).then(() => { if (answer.choice === "start") keepPolicy(answer.policy); }, (e) => {
      // it didn't get there: the card comes back (a result that did arrive stays)
      show("running", "plan");
      setError(errMsg(e));
    });
  };
  const stop = () => { if (chat) void host("agent_stop", { sessionId: chat.sessionId }).catch(toastErr); };

  const waiting = chat?.items.some((i) => i.kind === "tool" && ((i.status === "approval" && i.request) || (i.status === "question" && i.question) || i.status === "plan"));
  const where = ghost ? "keeps nothing · ends when you leave" : `${folderName(cwd)} · ${chat?.providerName ?? "DevCat Agent"}`;
  const sub = !chat ? where : waiting ? <span className="text-warn">⚠ needs you · {folderName(cwd)}</span> : chat.busy ? <span className="text-warn">◐ working · {folderName(cwd)}</span> : where;
  const fromPhone = info?.origin.startsWith("phone:") ?? (!sessionId || (self.current.s === "agentchat" && !!self.current.started));
  /** A shell in the chat's folder, in the Terminal screen. */
  const openTerminal = async () => {
    try {
      const { cols, rows } = termSize();
      const t = await host<PtyInfo>("pty_open", { cwd, program: null, args: [], cols, rows, providerId: null });
      useApp.setState({ terms: [...useApp.getState().terms.filter((x) => x.id !== t.id), t] });
      nav.push({ s: "terminal", id: t.id });
    } catch (e) {
      toastErr(e);
    }
  };

  return (
    <Screen title={ghost ? <span className="flex items-center gap-1.5"><Ghost className="size-4" />Ghost chat</span> : chat?.title || folderName(cwd) || "Chat"} sub={sub} scroll={false} className="flex flex-col"
      right={chat && <button aria-label="Chat menu" className="flex size-9 items-center justify-center text-muted" onClick={() => setMenu(true)}><MoreVertical className="size-5" /></button>}>
      <OfflineNote className="mx-3 mt-2" />
      {!chat ? (
        error ? <div className="p-3"><Empty icon={<Bot className="size-8" />} title="DevCat Agent couldn't start"><span className="text-danger">{error}</span></Empty></div> : <Loading text="Opening the chat…" />
      ) : (
        <>
          <Conversation chat={chat} cwd={cwd} ghost={ghost} readonly={readonly} policy={policy} onSend={(t) => void send(t)} onDecide={decide} onReply={reply} onPlan={answerPlan} />
          {error && (
            <div className="px-3 pb-1">
              <div className="flex items-start gap-2 rounded-xl border border-danger/30 bg-danger/10 px-3 py-2 text-[12.5px] text-danger">
                <span className="selectable min-w-0 flex-1 break-words">{error}</span>
                <button aria-label="Dismiss" onClick={() => setError(null)}><X className="size-4" /></button>
              </div>
            </div>
          )}
          {/* (stopped at the computer: only told here) */}
          {chat.shells?.some((s) => s.state === "running") && (
            <div className="flex items-center gap-1.5 px-4 pt-1 text-[12px] text-muted">
              <SquareTerminal className="size-3.5 shrink-0 text-ok" /><span className="shrink-0">{shellsLabel(chat.shells)} in the background on the computer</span>
            </div>
          )}
          <EditedFiles items={chat.items} cwd={cwd} />
          {waiting && !readonly && (
            <div className="px-3 pt-1.5">
              <button onClick={() => document.querySelector("[data-needs]")?.scrollIntoView({ behavior: "smooth", block: "center" })}
                className="flex w-full items-center gap-2 rounded-xl bg-warn/15 px-3 py-2 text-left text-[13px] font-semibold text-warn active:bg-warn/25">
                <TriangleAlert className="size-4 shrink-0" /><span className="flex-1">The agent is waiting for your answer</span><span className="text-[12px] underline">Show</span>
              </button>
            </div>
          )}
          {readonly ? (
            <div className="mx-3 mb-2 rounded-lg bg-hover px-3 py-2 text-center text-[12px] text-muted">Read-only access: you can watch but not reply.</div>
          ) : (
            <Composer draft={`${draft}:text`} chat={chat} models={models} policy={policy} onPolicy={setPolicy} onModel={(m) => setChat((c) => c && { ...c, model: m })}
              attachments={composed} setAttachments={setAttachments} onSend={send} onStop={stop} onError={setError} />
          )}
        </>
      )}
      <Sheet open={menu} onClose={() => setMenu(false)} title={folderName(cwd)}>
        {chat && <ContextDetails chat={chat} models={models} />}
        {!ghost && <Row onClick={() => { setMenu(false); nav.push({ s: "files", dir: cwd, root: cwd }); }} icon={<FolderOpen className="size-4" />} title="Browse files" chevron />}
        {!ghost && <Row onClick={() => { setMenu(false); nav.push({ s: "git", cwd }); }} icon={<GitBranch className="size-4" />} title="Changes & commit" meta="Git: diffs, commit and push" chevron />}
        {!readonly && !ghost && chat && <Row onClick={() => { setMenu(false); setHanding(true); }} icon={<Bot className="size-4" />} title="Hand over to a bot" meta="It goes on from where this chat stops" chevron />}
        {!readonly && !ghost && <Row onClick={() => { setMenu(false); void openTerminal(); }} icon={<TerminalSquare className="size-4" />} title="Open a terminal here" meta={cwd} chevron />}
        {!readonly && chat?.busy && <Row onClick={() => { setMenu(false); stop(); }} icon={<Square className="size-4" />} title="Stop the agent" />}
        {!readonly && fromPhone && <Row onClick={() => { setMenu(false); setEnd(true); }} icon={<X className="size-4 text-danger" />} title={<span className="text-danger">End chat</span>} />}
      </Sheet>
      {chat && !ghost && <HandOverSheet open={handing} onClose={() => setHanding(false)} agent="DevCat Agent" title={chat.title || ""} cwd={cwd} load={conversationOf(cwd, "agent", chat.sessionId)} />}
      <Confirm open={end} danger title="End this chat?" confirm="End chat" onCancel={() => setEnd(false)}
        onConfirm={() => { setEnd(false); if (chat) void host("agent_close", { sessionId: chat.sessionId }).then(() => nav.back()).catch(toastErr); }}>
        {ghost ? "It stops on the computer, and everything of it is deleted." : "It stops on the computer. The conversation is kept: resume it from Session history."}
      </Confirm>
    </Screen>
  );
}

// ------------------------------------------------------------------ conversation

function Conversation({ chat, cwd, ghost, readonly, policy, onSend, onDecide, onReply, onPlan }: {
  chat: Chat; cwd: string; ghost: boolean; readonly: boolean; policy: AgentPolicy; onSend: (t: string) => void; onDecide: (id: string, d: AgentDecision) => void; onReply: (id: string, t: string) => void;
  onPlan: (id: string, a: AgentPlanAnswer) => void;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  // Follows the newest text while at the bottom. A finger on the list stops that (streamed text
  // would pull it back down on every piece and the chat couldn't be scrolled while working).
  const stick = useRef(true);
  const touching = useRef(false);
  const [away, setAway] = useState(false);
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current && !touching.current) el.scrollTop = el.scrollHeight;
  }, [chat.items]);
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
  const lastUser = chat.items.map((i) => i.kind).lastIndexOf("user");
  const blocks = useMemo(() => toBlocks(chat.items), [chat.items]);
  const ctx: ItemCtx = { cwd, readonly, onDecide, onReply, onPlan };
  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
    <div ref={scroller} onScroll={onScroll} className="min-h-0 flex-1 overflow-y-auto overscroll-contain"
      onTouchStart={() => { touching.current = true; stick.current = false; }}
      onTouchEnd={() => { touching.current = false; onScroll(); }} onTouchCancel={() => { touching.current = false; onScroll(); }}>
      <div className="flex flex-col gap-3 px-3.5 pt-4 pb-3">
        {chat.items.length === 0 ? (
          <Welcome chat={chat} cwd={cwd} ghost={ghost} policy={policy} onSend={readonly ? undefined : onSend} />
        ) : (
          blocks.map((b) => b.kind === "steps"
            ? <Steps key={b.items[0].key} items={b.items} ctx={ctx} live={chat.busy && b.last === chat.items.length - 1} working={chat.busy && b.last > lastUser} />
            : <ItemView key={b.item.key} item={b.item} ctx={ctx} working={chat.busy && b.n > lastUser} />)
        )}
        {chat.busy && blocks[blocks.length - 1]?.kind !== "steps" && <Working items={chat.items} />}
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

/** `onPlan`: answers a DevCat Agent's plan (Claude Code chats have none). */
export type ItemCtx = { /** Claude Code's sub-agents (subagents.tsx): their cards say whether they still run. */ helpers?: Helpers; /** A permission is asked for, or the computer is away: no step's time shows. */ held?: boolean; /** Steps count from here at the earliest: one was asked for until then (`countsFrom`). */ notBefore?: number; cwd: string; readonly: boolean; onDecide: (id: string, d: AgentDecision) => void; onReply: (id: string, t: string) => void; onPlan?: (id: string, a: AgentPlanAnswer) => void };

function Welcome({ chat, cwd, ghost, policy, onSend }: { chat: Chat; cwd: string; ghost: boolean; policy: AgentPolicy; onSend?: (t: string) => void }) {
  const p = POLICIES.find((x) => x.id === policy)!;
  if (ghost) {
    return (
      <div className="flex flex-col items-center gap-3 px-4 pt-[10vh] text-center">
        <div className="flex size-12 items-center justify-center rounded-2xl bg-fg/10"><Ghost className="size-6" /></div>
        <h2 className="text-[17px] font-semibold">A ghost chat</h2>
        <p className="text-[13px] text-muted">It starts from nothing: no project, no memory, no connections. When you leave this screen it ends, and everything in it is deleted from the computer.</p>
        <p className="text-[11.5px] text-faint">{chat.providerName} · {chat.model}</p>
      </div>
    );
  }
  return (
    <div className="flex flex-col items-center gap-4 pt-[8vh] text-center">
      <div className="flex size-11 items-center justify-center rounded-xl bg-accent/15 text-accent"><Bot className="size-6" /></div>
      <div>
        <h2 className="text-[17px] font-semibold">What should we do in {basename(cwd)}?</h2>
        <p className="mt-1 text-[12px] text-muted">{chat.providerName} · {chat.model} · {p.hint.toLowerCase()}.</p>
      </div>
      <ContextLine chat={chat} />
      {onSend && (
        <div className="flex flex-col items-stretch gap-2 self-stretch">
          {SUGGESTIONS.map((s) => (
            <button key={s} onClick={() => onSend(s)} className="rounded-xl border border-line px-3 py-2.5 text-[13px] text-muted active:bg-hover">{s}</button>
          ))}
        </div>
      )}
    </div>
  );
}

function ContextLine({ chat }: { chat: Chat }) {
  const ctx = chat.context;
  if (!ctx) return null;
  const parts: ReactNode[] = [];
  if (ctx.rules.length) parts.push(<span key="r" className="flex items-center gap-1"><BookOpen className="size-3" />{ctx.rules.length === 1 ? ctx.rules[0] : `${ctx.rules.length} rule files`}</span>);
  if (ctx.skills.length) parts.push(<span key="s">{ctx.skills.length} skill{ctx.skills.length === 1 ? "" : "s"}</span>);
  for (const m of ctx.mcp) parts.push(<span key={`m${m.name}`} className="flex items-center gap-1"><Plug className="size-3" />{m.name} ({m.tools} tool{m.tools === 1 ? "" : "s"})</span>);
  if (ctx.mcpLoading) parts.push(<span key="ml" className="flex items-center gap-1"><Spinner className="size-3" />connecting MCP servers…</span>);
  if (ctx.hooks?.length) parts.push(<span key="h" className="flex items-center gap-1"><Webhook className="size-3" />hooks from {ctx.hooks.length === 1 ? ctx.hooks[0] : `${ctx.hooks.length} files`}</span>);
  return (
    <div className="flex flex-col items-center gap-1 text-[11.5px] text-faint">
      {parts.length > 0 && <div className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1"><span>Using</span>{parts}</div>}
      {[...ctx.notices, ...(ctx.rulesProblems ?? [])].map((n) => <div key={n} className="flex items-start gap-1.5 text-warn"><TriangleAlert className="mt-0.5 size-3 shrink-0" />{n}</div>)}
      {/* they run commands on the computer: allowing them is the computer's call */}
      {ctx.hooksReview && <div className="flex items-start gap-1.5 text-warn"><Webhook className="mt-0.5 size-3 shrink-0" />This folder has hooks ({ctx.hooksReview.files.join(", ")}). They're off until you allow them in DevCat on the computer.</div>}
    </div>
  );
}

/** A run of steps folded into one line; the step in progress shows under it while it runs. */
export const Steps = memo(function Steps({ items, ctx, live, working }: { items: Item[]; ctx: ItemCtx; live: boolean; working: boolean }) {
  const [open, setOpen] = useState(false);
  const s = summarize(items);
  const current = live ? items[items.length - 1] : null;
  return (
    <div className="flex flex-col gap-1">
      <button onClick={() => setOpen(!open)} aria-expanded={open} className="flex w-full min-w-0 items-center gap-2 rounded-lg px-1 py-1 text-left text-[13px] active:bg-hover">
        {live ? <Spinner className="size-3.5 shrink-0" /> : <Layers className="size-3.5 shrink-0 text-muted" />}
        <span className="shrink-0">{live ? "Working" : s.explored ? "Explored" : "Worked"}</span>
        <span className="min-w-0 truncate text-muted">{s.text}</span>
        {s.failed > 0 && <span className="shrink-0 text-[12px] text-danger">· {s.failed} failed</span>}
        <ChevronRight className={clsx("ml-auto size-3.5 shrink-0 text-faint transition", open && "rotate-90")} />
      </button>
      {open ? (
        <div className="ml-[7px] flex flex-col gap-1 border-l border-line pl-3">
          {items.map((it) => <ItemView key={it.key} item={it} ctx={ctx} working={working} />)}
        </div>
      ) : current && (
        <div className="ml-[7px] border-l border-line pl-3"><ItemView key={current.key} item={current} ctx={ctx} working={working} /></div>
      )}
    </div>
  );
});

export function Working({ items }: { items: Item[] }) {
  const last = items[items.length - 1];
  const quiet = !last || last.kind === "user" || (last.kind === "tool" && (last.status === "done" || last.status === "error" || last.status === "denied"));
  if (!quiet) return null;
  return <div className="flex items-center gap-2 text-[12.5px] text-muted"><Spinner className="size-3.5" />Working…</div>;
}

export const ItemView = memo(function ItemView({ item, ctx, working }: { item: Item; ctx: ItemCtx; working: boolean }) {
  switch (item.kind) {
    case "user":
      return (
        <div className="flex flex-col items-end gap-1.5">
          {item.attachments.length > 0 && <div className="flex max-w-[88%] flex-wrap justify-end gap-1.5">{item.attachments.map((p) => <Chip key={p} path={p} />)}</div>}
          {item.text && <div className="selectable max-w-[88%] rounded-2xl rounded-br-md bg-raised px-3.5 py-2 text-[14px] break-words whitespace-pre-wrap">{item.text}</div>}
        </div>
      );
    case "answer":
      return <Answer item={item} cwd={ctx.cwd} />;
    case "tool":
      if (item.status === "approval" && item.request) return <ApprovalCard item={item} ctx={ctx} />;
      if (item.status === "question" && item.question) return <QuestionCard item={item} ctx={ctx} />;
      if (item.name === PLAN_READY && str(item.input?.plan)) return item.status === "plan" ? <PlanCard item={item} ctx={ctx} /> : <PlanRow item={item} cwd={ctx.cwd} working={working} />;
      return <ToolRow item={item} cwd={ctx.cwd} working={working} helpers={item.name === SUBAGENT ? ctx.helpers : undefined} since={ctx.held || item.since === undefined ? undefined : countsFrom(item.since, ctx.notBefore ?? 0, item.name === SUBAGENT)} />;
    case "end":
      return <TurnEnd item={item} />;
    case "compacted":
      return (
        <div className="flex items-center gap-2 text-[12px] text-muted">
          <span className="h-px flex-1 bg-line" />
          {item.state === "running" ? <><Spinner className="size-3.5" />Summarizing the conversation…</>
            : item.state === "failed" ? <span className="text-danger">Couldn't summarize the conversation{item.error ? ` (${item.error})` : ""}</span>
            : <>Conversation summarized{item.tokensBefore ? ` (${fmtTokens(item.tokensBefore)} tokens)` : ""}</>}
          <span className="h-px flex-1 bg-line" />
        </div>
      );
    case "hook":
      return (
        <div className="flex items-start gap-2 px-1 text-[12.5px] text-muted">
          <Webhook className="mt-0.5 size-3.5 shrink-0" />
          <span className="min-w-0 whitespace-pre-wrap"><span className="text-fg">{hookLabel(item.event)}</span> · {item.text.replace(/^\w+ hook feedback:\n/, "")}</span>
        </div>
      );
    case "retry":
      return (
        <div className="flex items-center gap-2 px-1 text-[12.5px] text-muted">
          <Spinner className="size-3.5 shrink-0" />
          <span className="min-w-0 truncate">{retryLabel(item.reason)}: trying again ({item.attempt} of {item.of})…</span>
        </div>
      );
  }
});

export function Chip({ path, onRemove }: { path: string; onRemove?: () => void }) {
  return (
    <span className="flex h-7 max-w-[220px] items-center gap-1.5 rounded-lg border border-line bg-panel px-2 text-[12px] text-muted">
      <FileIcon className="size-3.5 shrink-0" /><span className="truncate">{basename(path)}</span>
      {onRemove && <button onClick={onRemove} className="-mr-1 p-1 text-faint" aria-label={`Remove ${basename(path)}`}><X className="size-3" /></button>}
    </span>
  );
}

function Answer({ item, cwd }: { item: Extract<Item, { kind: "answer" }>; cwd: string }) {
  const [choice, setChoice] = useState<boolean | null>(null);
  const thinkingLive = item.streaming && !item.text;
  const open = choice ?? thinkingLive;
  const text = useDeferredValue(item.text);
  const thinking = useDeferredValue(item.thinking);
  return (
    <div className="flex flex-col gap-1.5">
      {item.thinking.trim() && (
        <div>
          <button className="flex items-center gap-1.5 py-0.5 text-[12.5px] text-muted" onClick={() => setChoice(!open)} aria-expanded={open}>
            <Brain className="size-3.5" />
            {thinkingLive ? <span className="animate-pulse">Thinking…</span> : item.thinkingMs ? `Thought for ${fmtDuration(item.thinkingMs)}` : "Thought"}
            <ChevronRight className={clsx("size-3 transition-transform", open && "rotate-90")} />
          </button>
          {open && <div className="selectable mt-1.5 max-h-64 overflow-y-auto border-l-2 border-line pl-3 text-[12.5px] leading-relaxed whitespace-pre-wrap text-muted">{thinking.trim()}</div>}
        </div>
      )}
      {text.trim() && <Markdown text={text} cwd={cwd} className="text-[14px]" />}
    </div>
  );
}

function StatusIcon({ status }: { status: ToolStatus }) {
  switch (status) {
    case "pending":
    case "running": return <Spinner className="size-3.5" />;
    case "approval": return <ShieldAlert className="size-3.5 text-accent" />;
    case "question": return <MessageCircleQuestion className="size-3.5 text-accent" />;
    case "plan": return <ClipboardList className="size-3.5 text-accent" />;
    case "done": return <Check className="size-3.5 text-ok" />;
    case "error": return <X className="size-3.5 text-danger" />;
    case "denied": return <Ban className="size-3.5 text-faint" />;
  }
}

/** How long a running step has run. It ticks only while the page is seen. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    let timer: ReturnType<typeof setInterval> | undefined;
    const run = () => {
      clearInterval(timer);
      if (document.hidden) return;
      setNow(Date.now());
      timer = setInterval(() => setNow(Date.now()), 1000);
    };
    run();
    document.addEventListener("visibilitychange", run);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", run); };
  }, []);
  return <span className="-ml-1 shrink-0 text-muted tabular-nums">· {elapsed(now - since)}</span>;
}

function ToolRow({ item, cwd, working, since, helpers }: { item: ToolItem; cwd: string; working: boolean; /** When it started, to show how long it runs. */ since?: number; helpers?: Helpers }) {
  const [open, setOpen] = useState(false);
  // a sub-agent's own state says more than its call: one in the background is "done" at once
  const agent = helpers?.byCall(item.id);
  const over = item.status === "error" || item.status === "denied";
  const runs = !over && agent?.state === "running" && helpers!.online;
  const left = !over && agent && agent.state !== "finished" && !runs ? agent : undefined;
  const status = over || !agent ? item.status : runs ? "running" : "done";
  const d = describe(item.name, item.input ?? item.progress?.input ?? null, status, cwd);
  const size = writing(item);
  const Icon = d.icon;
  const stale = !working && (status === "pending" || status === "running") && !runs;
  if (runs) since = agent.a.startedMs ?? undefined;
  return (
    <div className="text-[13px]">
      <button onClick={() => setOpen(!open)} className="flex w-full min-w-0 items-center gap-2 rounded-lg px-1 py-1 text-left active:bg-hover">
        <Icon className="size-3.5 shrink-0 text-muted" />
        <span className={clsx("shrink-0", item.status === "denied" && "text-faint line-through")}>{item.mine && d.verb === "Ran" ? "You ran" : d.verb}</span>
        {since !== undefined && !stale && status === "running" && <Elapsed since={since} />}
        <span className="min-w-0 truncate font-mono text-[12px] text-muted">{d.target}</span>
        {size && <span className="shrink-0 text-[11.5px] text-faint tabular-nums">{size}</span>}
        {d.plus !== undefined && item.input && item.status !== "denied" && <span className="shrink-0 font-mono text-[11px]"><span className="text-ok">+{d.plus}</span> <span className="text-danger">−{d.minus}</span></span>}
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {item.status === "denied" && <span className="text-[11px] text-faint">{byRule(item.output) ? "refused by a rule" : "declined"}</span>}
          {left ? <><span className="text-[11px] text-faint">{left.state === "running" ? "was running" : stateText(left, Date.now()).split(" · ")[0].toLowerCase()}</span>{left.state === "stopped" ? <Ban className="size-3.5 text-faint" /> : <Clock className="size-3.5 text-faint" />}</>
            : stale ? <X className="size-3.5 text-faint" /> : <StatusIcon status={status} />}
        </span>
      </button>
      {item.name === SUBAGENT && status === "running" && !stale && !open && !!item.helper?.length && (
        <div className="ml-[22px] truncate text-[12px] text-faint">{helperProgress(item.helper, cwd)}</div>
      )}
      {runs && item.status === "done" && <div className="ml-[22px] text-[12px] text-faint">Still running in the background</div>}
      {open && <ToolDetails item={item} cwd={cwd} />}
      {open && agent && <button onClick={() => helpers!.open(agent.a.id)} className="mt-1.5 ml-5 flex min-h-11 items-center gap-1.5 rounded-xl border border-line px-3 text-[13px] font-semibold text-accent active:bg-hover"><Bot className="size-4" />See what it does<ChevronRight className="size-3.5" /></button>}
      {open && !agent && helpers?.old && <div className="mt-1.5 ml-5 text-[12px] text-muted">Update DevCat on the computer to see what it does.</div>}
      {!stale && item.status === "running" && item.live && (
        <pre aria-label="Output so far" className="mt-1 ml-[22px] flex max-h-[9em] flex-col justify-end overflow-hidden border-l border-line pl-2.5 font-mono text-[11px] leading-snug break-words whitespace-pre-wrap text-faint">{item.live.trimEnd().split("\n").slice(-6).join("\n")}</pre>
      )}
      {item.images && <ToolImages images={item.images} unseen={!!item.unseen} />}
    </div>
  );
}

/** The images a call brought, under its row; a tap shows one full screen. */
function ToolImages({ images, unseen }: { images: string[]; unseen: boolean }) {
  const [big, setBig] = useState<string | null>(null);
  return (
    <div className="mt-1 mb-0.5 ml-[22px] flex flex-wrap items-end gap-1.5">
      {images.map((src, n) => (
        <button key={n} type="button" onClick={() => setBig(src)} aria-label={`Open image ${n + 1} full screen`} className="overflow-hidden rounded-lg border border-line bg-panel">
          <img src={src} alt="" className="max-h-28 max-w-[200px] object-contain" />
        </button>
      ))}
      <span className="text-[11px] text-faint">{unseen ? `this model couldn't see ${images.length > 1 ? "them" : "it"}` : "shown to the model"}</span>
      {big && (
        <button type="button" onClick={() => setBig(null)} aria-label="Close the image" className="fixed inset-0 z-50 flex items-center justify-center bg-black/90 p-3">
          <img src={big} alt="The image, full size" className="max-h-full max-w-full object-contain" />
        </button>
      )}
    </div>
  );
}

function ToolDetails({ item, cwd }: { item: ToolItem; cwd: string }) {
  const i = item.input ?? {};
  const file = item.name === "write" || item.name === "edit";
  const filePath = ["read", "write", "edit", "devcat_open_file"].includes(item.name) ? str(i.path) : "";
  if (item.name === SUBAGENT) return <HelperDetails item={item} cwd={cwd} />;
  return (
    <div className="mt-1 ml-5 flex flex-col gap-1.5">
      {filePath && <FileLink path={filePath} cwd={cwd} />}
      {item.name === "edit" && editChanges(i).map((c, n) => <Diff key={n} before={c.before} after={c.after} />)}
      {item.name === "write" && <Diff before="" after={str(i.content)} max={60} />}
      {item.name === "shell" && <Code>{`$ ${str(i.command)}`}</Code>}
      {item.output && !file && <Code tone={item.status === "error" ? "danger" : "muted"}>{item.output}</Code>}
      {item.output && file && (item.status === "error" || item.status === "denied") && <Code tone="danger">{item.output}</Code>}
    </div>
  );
}

/** The file of a Read / Write / Edit card: a tap opens it (FileView). */
export function FileLink({ path, cwd }: { path: string; cwd: string }) {
  return (
    <button type="button" onClick={() => openPath(path, cwd)} className="flex min-w-0 items-center gap-1.5 self-start rounded-lg border border-line px-2 py-1 text-left text-[12px] text-accent active:bg-hover">
      <FileText className="size-3.5 shrink-0" /><span className="min-w-0 break-all font-mono">{path}</span>
    </button>
  );
}

/** A helper's card, opened: the question it got, what it did, and its answer. */
function HelperDetails({ item, cwd }: { item: ToolItem; cwd: string }) {
  const steps = item.helper ?? [];
  return (
    <div className="mt-1 ml-5 flex flex-col gap-1.5">
      <Code tone="muted">{str(item.input?.prompt)}</Code>
      {steps.length > 0 && (
        <div className="flex flex-col gap-0.5 text-[12px] text-muted">
          {steps.map((s, n) => {
            const d = describe(s.name, s.input, item.status === "running" && n === steps.length - 1 ? "running" : "done", cwd);
            const Icon = d.icon;
            return <div key={n} className="flex min-w-0 items-center gap-1.5"><Icon className="size-3 shrink-0" /><span className="shrink-0">{d.verb}</span><span className="min-w-0 truncate font-mono text-[11px]">{d.target}</span></div>;
          })}
        </div>
      )}
      {item.output && !item.output.startsWith("Async agent launched") && (item.status === "error"
        ? <Code tone="danger">{item.output}</Code>
        : <div className="rounded-lg border border-line bg-panel px-3 py-2"><Markdown text={item.output} cwd={cwd} className="text-[13px]" /></div>)}
    </div>
  );
}

export function Code({ children, tone }: { children: ReactNode; tone?: "muted" | "danger" }) {
  return (
    <pre className={clsx("selectable max-h-72 overflow-auto rounded-lg border border-line bg-panel px-2.5 py-1.5 font-mono text-[11.5px] leading-relaxed break-words whitespace-pre-wrap",
      tone === "danger" ? "text-danger" : tone === "muted" ? "text-muted" : "text-fg")}>{children}</pre>
  );
}

export function Diff({ before, after, max = 200 }: { before: string; after: string; max?: number }) {
  const rows = useMemo(() => diffRows(before, after), [before, after]);
  return (
    <div className="selectable max-h-80 overflow-auto rounded-lg border border-line bg-panel py-1 font-mono text-[11.5px] leading-relaxed">
      {rows.slice(0, max).map(([sign, text], n) => (
        <div key={n} className={clsx("flex px-2 break-all whitespace-pre-wrap", sign === "+" ? "bg-ok/10 text-ok" : sign === "-" ? "bg-danger/10 text-danger" : "text-faint")}>
          <span className="w-4 shrink-0 opacity-70">{sign}</span><span className="text-fg/90">{text || " "}</span>
        </div>
      ))}
      {rows.length > max && <div className="px-2 text-faint">… {rows.length - max} more lines</div>}
    </div>
  );
}

/** A tool call waiting for the user: what it will do, and Allow / Always allow / Deny. */
function ApprovalCard({ item, ctx }: { item: ToolItem; ctx: ItemCtx }) {
  const req = item.request!;
  const i = item.input ?? {};
  const title = approvalTitle(item.name, req.kind, item.input);
  // (rules for the project are added on the computer)
  const always = alwaysAllow(item.name, req, false);
  return (
    <div data-needs className="rounded-xl border border-accent/40 bg-accent/5 p-3">
      <div className="mb-2 flex items-center gap-2 text-[14px] font-semibold"><ShieldAlert className="size-4 text-accent" />{title}</div>
      {item.name === "shell" && <Code>{str(i.command)}</Code>}
      {item.name === "edit" && <><div className="mb-1 font-mono text-[11.5px] break-all text-muted">{str(i.path)}</div>{editChanges(i).map((c, n) => <Diff key={n} before={c.before} after={c.after} />)}</>}
      {item.name === "write" && <><div className="mb-1 font-mono text-[11.5px] break-all text-muted">{str(i.path)}</div><Diff before="" after={str(i.content)} max={40} /></>}
      {item.name === "db_query" && <Code>{str(i.query)}</Code>}
      {item.name === "devcat_note_write" && <Code>{str(i.body)}</Code>}
      {item.name === "skill_save" && <><div className="mb-1 text-[12px] text-muted">{str(i.description)}</div><Code>{str(i.body)}</Code></>}
      {!["shell", "edit", "write", "db_query", "devcat_note_write", "skill_save"].includes(item.name) && <Code>{req.summary}</Code>}
      {ctx.readonly ? (
        <div className="mt-2 text-[12px] text-muted">Waiting for an answer on the computer or a phone with full access.</div>
      ) : req.confirm != null ? (
        // can't be undone (dropping a database): confirmed in DevCat on the computer only
        <div className="mt-2.5 flex flex-col gap-2">
          <div className="text-[12px] text-muted">This can't be undone, so it's confirmed in DevCat on the computer.</div>
          <Btn variant="ghost" block onClick={() => ctx.onDecide(item.id, { decision: "deny" })}>Deny</Btn>
        </div>
      ) : (
        <div className="mt-3 space-y-2">
          <div className="grid grid-cols-2 gap-2">
            <Btn onClick={() => ctx.onDecide(item.id, { decision: "deny" })}>Deny</Btn>
            <Btn variant="primary" onClick={() => ctx.onDecide(item.id, { decision: "allow" })}>Allow</Btn>
          </div>
          {req.warning ? (
            <div className="text-[12px] text-danger">{req.warning} It asks every time, whatever this chat's permissions.</div>
          ) : req.rule ? (
            <div className="text-[12px] text-muted">{whyAsks(req.rule)}</div>
          ) : always && (
            <button onClick={() => ctx.onDecide(item.id, always.decision)} className="w-full py-1.5 text-center text-[12.5px] font-semibold text-accent active:opacity-70">
              Always allow {always.code ? <code className="font-mono text-[12px] break-all">{always.what}</code> : always.what} {always.where}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** The model asks the user (ask_user): its options as buttons, or an answer in your own words. */
function QuestionCard({ item, ctx }: { item: ToolItem; ctx: ItemCtx }) {
  const q = item.question!;
  const [own, setOwn] = useState("");
  return (
    <div data-needs className="rounded-xl border border-accent/40 bg-accent/5 p-3">
      <div className="mb-2.5 flex items-start gap-2 text-[14px]">
        <MessageCircleQuestion className="mt-0.5 size-4 shrink-0 text-accent" />
        <span className="selectable whitespace-pre-wrap">{q.question}</span>
      </div>
      {!ctx.readonly && (
        <>
          {q.options.length > 0 && (
            <div className="mb-2 flex flex-col gap-1.5">
              {q.options.map((o, n) => (
                <button key={n} onClick={() => ctx.onReply(item.id, o)} className="flex items-center gap-2.5 rounded-xl border border-line bg-panel px-3 py-2.5 text-left text-[13.5px] active:bg-hover">
                  <span className="flex size-6 shrink-0 items-center justify-center rounded-full bg-hover font-mono text-[12px] font-bold">{n + 1}</span>{o}
                </button>
              ))}
            </div>
          )}
          <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); if (own.trim()) ctx.onReply(item.id, own); }}>
            <input value={own} onChange={(e) => setOwn(e.target.value)} placeholder={q.options.length ? "Or answer in your own words…" : "Your answer…"}
              className="h-10 min-w-0 flex-1 rounded-xl border border-line bg-panel px-3 text-[14px] outline-none placeholder:text-faint focus:border-accent/60" />
            <Btn variant="primary" type="submit" disabled={!own.trim()} className="h-10">Answer</Btn>
          </form>
        </>
      )}
    </div>
  );
}

/** The model's plan (plan_ready): start it, or keep planning with what to change. */
function PlanCard({ item, ctx }: { item: ToolItem; ctx: ItemCtx }) {
  const [comment, setComment] = useState("");
  return (
    <div data-needs className="rounded-xl border border-accent/40 bg-accent/5 p-3">
      <div className="mb-2 flex items-center gap-2 text-[14px] font-semibold"><ClipboardList className="size-4 text-accent" />Start with this plan?</div>
      <div className="selectable max-h-[50vh] overflow-y-auto rounded-lg border border-line bg-panel px-3 py-2">
        <Markdown text={str(item.input?.plan)} cwd={ctx.cwd} className="text-[13.5px]" />
      </div>
      {ctx.readonly ? (
        <div className="mt-2 text-[12px] text-muted">Waiting for an answer on the computer or a phone with full access.</div>
      ) : (
        <div className="mt-3 space-y-2">
          <div className="grid grid-cols-2 gap-2">
            <Btn variant="primary" onClick={() => ctx.onPlan?.(item.id, { choice: "start", policy: "ask" })}>Start (ask first)</Btn>
            <Btn onClick={() => ctx.onPlan?.(item.id, { choice: "start", policy: "auto-edit" })}>Start (auto-edit)</Btn>
          </div>
          <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); ctx.onPlan?.(item.id, { choice: "keep", comment: comment.trim() || null }); }}>
            <input value={comment} onChange={(e) => setComment(e.target.value)} aria-label="What to change in the plan" placeholder="What should change? (optional)"
              className="h-10 min-w-0 flex-1 rounded-xl border border-line bg-panel px-3 text-[14px] outline-none placeholder:text-faint focus:border-accent/60" />
            <Btn type="submit" className="h-10">Keep planning</Btn>
          </form>
        </div>
      )}
    </div>
  );
}

/** A plan that no longer waits (or is about to): one line with what became of it, the plan on tap. */
function PlanRow({ item, cwd, working }: { item: ToolItem; cwd: string; working: boolean }) {
  const [open, setOpen] = useState(false);
  const plan = str(item.input?.plan);
  const title = plan.split("\n").map((l) => l.replace(/^[#\s]+/, "").trim()).find(Boolean) ?? "";
  const outcome = item.status === "done" ? planOutcome(item.output) : null;
  const label = !outcome ? (item.status === "error" || item.status === "denied" ? "not started" : "")
    : "started" in outcome ? `started · ${POLICIES.find((p) => p.id === outcome.started)!.label}` : "kept planning";
  const comment = outcome && "kept" in outcome ? outcome.kept : "";
  const stale = !working && (item.status === "pending" || item.status === "running");
  return (
    <div className="text-[13px]">
      <button onClick={() => setOpen(!open)} aria-expanded={open} className="flex w-full min-w-0 items-center gap-2 rounded-lg px-1 py-1 text-left active:bg-hover">
        <ClipboardList className="size-3.5 shrink-0 text-muted" />
        <span className="shrink-0">Plan</span>
        <span className="min-w-0 truncate text-muted">{title}</span>
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {label && <span className="text-[11px] text-faint">{label}</span>}
          {stale ? <X className="size-3.5 text-faint" /> : <StatusIcon status={item.status} />}
        </span>
      </button>
      {comment && <div className="selectable ml-[22px] text-[12.5px] whitespace-pre-wrap text-muted">{comment}</div>}
      {open && (
        <div className="mt-1 ml-5 flex flex-col gap-1.5">
          <div className="selectable rounded-lg border border-line bg-panel px-3 py-2"><Markdown text={plan} cwd={cwd} className="text-[13px]" /></div>
          {item.status === "error" && item.output && <Code tone="danger">{item.output}</Code>}
        </div>
      )}
    </div>
  );
}

function TurnEnd({ item }: { item: Extract<Item, { kind: "end" }> }) {
  if (item.end === "error") return <ErrorBox error={item.error ?? "Something went wrong."} />;
  const parts = [
    item.end === "stopped" ? "Stopped" : item.end === "stepLimit" ? "Paused after many steps. Say “continue” to keep going" : null,
    item.elapsedMs ? `Took ${fmtDuration(item.elapsedMs)}` : null,
    item.tokens ? `${fmtTokens(item.tokens)} tokens` : null,
  ].filter(Boolean);
  if (!parts.length) return null;
  return <div className="border-b border-line/60 pb-3 text-[11.5px] text-faint">{parts.join(" · ")}</div>;
}

/** The files this chat changed; a tap shows what it changed in each. */
export function EditedFiles({ items, cwd, partial = false }: { items: Item[]; cwd: string; /** Earlier messages aren't loaded. */ partial?: boolean }) {
  const files = useMemo(() => editedFiles(items), [items]);
  const [open, setOpen] = useState(false);
  const [file, setFile] = useState<string | null>(null);
  if (!files.length) return null;
  const plus = files.reduce((n, [, f]) => n + f.plus, 0);
  const minus = files.reduce((n, [, f]) => n + f.minus, 0);
  const count = (f: { plus: number; minus: number }) => <span className="shrink-0 font-mono text-[11px]"><span className="text-ok">+{f.plus}</span> <span className="text-danger">−{f.minus}</span></span>;
  return (
    <div className="px-3 pt-1">
      <button onClick={() => { setFile(files.length === 1 ? files[0][0] : null); setOpen(true); }} className="flex min-h-10 w-full items-center gap-2 rounded-xl border border-line bg-panel/70 px-3 py-2 text-left text-[12.5px] active:bg-hover">
        <FilePen className="size-3.5 shrink-0 text-muted" />
        <span className="shrink-0">{files.length} file{files.length === 1 ? "" : "s"} changed</span>
        {count({ plus, minus })}
        <span className="min-w-0 truncate text-faint">{files.map(([p]) => basename(p)).join(", ")}</span>
        <ChevronRight className="ml-auto size-3.5 shrink-0 text-faint" />
      </button>
      <Sheet open={open} onClose={() => setOpen(false)} title="Changed in this chat">
        {partial && <p className="text-[12px] text-muted">In the messages loaded so far. "Show earlier messages" adds more.</p>}
        {files.map(([path, f]) => (
          <div key={path} className="rounded-xl bg-raised">
            <button aria-expanded={file === path} onClick={() => setFile(file === path ? null : path)} className="flex min-h-12 w-full items-center gap-2 px-3 py-2 text-left">
              <span className="min-w-0 flex-1"><span className="block truncate font-semibold">{basename(path)}</span><span className="block truncate text-[11.5px] text-muted">{rel(path, cwd)}</span></span>
              {count(f)}
              <ChevronRight className={clsx("size-4 shrink-0 text-faint transition", file === path && "rotate-90")} />
            </button>
            {file === path && (
              <div className="flex flex-col gap-1.5 px-2 pb-2">
                <FileLink path={path} cwd={cwd} />
                {items.map((it) => it.kind === "tool" && it.status === "done" && (it.name === "edit" || it.name === "write") && describe(it.name, it.input, it.status).target === path && (
                  it.name === "write" ? <Diff key={it.key} before="" after={str(it.input?.content)} /> : editChanges(it.input).map((c, n) => <Diff key={`${it.key}-${n}`} before={c.before} after={c.after} />)
                ))}
              </div>
            )}
          </div>
        ))}
        <Row onClick={() => { setOpen(false); nav.push({ s: "git", cwd }); }} icon={<GitBranch className="size-4" />} title="Changes & commit" meta="Git: diffs, commit and push" chevron />
        <Row onClick={() => { setOpen(false); nav.push({ s: "files", dir: cwd, root: cwd }); }} icon={<FolderOpen className="size-4" />} title="Browse files" chevron />
      </Sheet>
    </div>
  );
}

// ------------------------------------------------------------------ composer

function usedPct(chat: Chat, models: AgentModel[]) {
  const win = contextWindow(chat.model, models);
  return { win, pct: Math.min(100, Math.round((chat.contextTokens / win.tokens) * 100)) };
}

/** Context and token use (the chat menu). */
function ContextDetails({ chat, models }: { chat: Chat; models: AgentModel[] }) {
  const { win, pct } = usedPct(chat, models);
  const u = chat.usage;
  const rate = u.input_tokens ? Math.round((u.cache_read_tokens / u.input_tokens) * 100) : 0;
  const ctx = chat.context;
  const R = ({ label, children }: { label: string; children: ReactNode }) => <div className="flex justify-between gap-4"><span className="text-muted">{label}</span><span className="min-w-0 truncate text-right">{children}</span></div>;
  return (
    <div className="space-y-1.5 rounded-xl bg-raised px-3 py-2.5 text-[12.5px]">
      <div className="h-1.5 overflow-hidden rounded-full bg-hover">
        <div className={clsx("h-full rounded-full", pct >= 85 ? "bg-danger" : pct >= 60 ? "bg-warn" : "bg-accent")} style={{ width: `${Math.max(pct, chat.contextTokens ? 2 : 0)}%` }} />
      </div>
      <div className="text-[11.5px] text-muted">
        {fmtTokens(chat.contextTokens)} of {win.exact ? "" : "~"}{fmtTokens(win.tokens)} tokens of context used ({pct}%). The conversation is summarized automatically at 80% or earlier; /compact does it now.
      </div>
      <R label="Model">{chat.model}</R>
      <R label="This chat">{fmtTokens(u.input_tokens)} in · {fmtTokens(u.output_tokens)} out</R>
      <R label="From cache">{fmtTokens(u.cache_read_tokens)} ({rate}%)</R>
      <R label="Rules">{ctx?.rules.length ? `${ctx.rules.length} file${ctx.rules.length === 1 ? "" : "s"}` : "none"}</R>
      <R label="Skills">{ctx?.skills.length || "none"}</R>
      <R label="MCP">{ctx?.mcpLoading ? "connecting…" : ctx?.mcp.length ? `${ctx.mcp.length} server${ctx.mcp.length === 1 ? "" : "s"}` : "none"}</R>
    </div>
  );
}

function Composer({ draft, chat, models, policy, onPolicy, onModel, attachments, setAttachments, onSend, onStop, onError }: {
  draft: string; chat: Chat; models: AgentModel[]; policy: AgentPolicy; onPolicy: (p: AgentPolicy) => void; onModel: (m: string) => void;
  attachments: string[]; setAttachments: (f: (a: string[]) => string[]) => void; onSend: (t: string) => Promise<boolean>; onStop: () => void; onError: (e: string) => void;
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
    if (!text.trim() && !attachments.length) return;
    const t = text;
    setText("");
    if (!(await onSend(t))) setText(t);
  };
  // Files from the phone are saved on the computer first (agent_attach), then attached by path.
  const attach = async (files: File[]) => {
    for (const f of files) {
      setUploading((n) => n + 1);
      try {
        const path = await host<string>("agent_attach", { sessionId: chat.sessionId, name: f.name || "pasted", data: await toBase64(f) });
        setAttachments((a) => (a.includes(path) ? a : [...a, path]));
      } catch (e) {
        onError(`${f.name}: ${errMsg(e)}`);
      } finally {
        setUploading((n) => n - 1);
      }
    }
  };
  // the model the running turn started with: a change counts after it
  const [running, setRunning] = useState<string | null>(null);
  if (chat.busy !== (running !== null)) setRunning(chat.busy ? chat.model : null);
  const p = POLICIES.find((x) => x.id === policy)!;
  const PolicyIcon = policy === "bypass" ? ShieldOff : policy === "auto-edit" ? ShieldCheck : policy === "plan" ? ClipboardList : Shield;
  const { pct } = usedPct(chat, models);
  const r = 6, circ = 2 * Math.PI * r;
  return (
    <div className="px-3 pt-2 pb-2.5">
      {running !== null && chat.model !== running && <div role="status" className="mb-1.5 text-center text-[12px] text-muted">The new model counts after this turn</div>}
      <div className="rounded-2xl border border-line bg-panel transition-colors focus-within:border-accent/60">
        {attachments.length > 0 && (
          <div className="flex flex-wrap gap-1.5 px-3 pt-3">
            {attachments.map((a) => <Chip key={a} path={a} onRemove={() => setAttachments((x) => x.filter((y) => y !== a))} />)}
          </div>
        )}
        <textarea ref={box} rows={1} value={text} onChange={(e) => setText(e.target.value)}
          onPaste={(e) => { const fs = [...e.clipboardData.files]; if (fs.length) { e.preventDefault(); void attach(fs); } }}
          placeholder={chat.busy ? "Working… type your next message" : "Ask DevCat Agent to build, fix or explain"}
          className="block max-h-40 min-h-11 w-full resize-none border-0 bg-transparent px-3.5 pt-3 pb-1 text-[15px] leading-snug outline-none placeholder:text-faint" />
        <div className="flex items-center gap-1.5 px-2 pt-1 pb-2">
          <input ref={picker} type="file" multiple hidden onChange={(e) => { const fs = Array.from(e.target.files ?? []); e.target.value = ""; void attach(fs); }} />
          <button aria-label="Attach files" disabled={uploading > 0} onClick={() => picker.current?.click()} className="flex size-9 shrink-0 items-center justify-center rounded-full text-muted active:bg-hover disabled:opacity-60">
            {uploading > 0 ? <Spinner className="size-4" /> : <Paperclip className="size-4" />}
          </button>
          <label className={clsx("relative flex h-8 shrink-0 items-center gap-1 rounded-full border px-2.5 text-[12px]", policy === "bypass" ? "border-warn/40 bg-warn/10 text-warn" : policy === "plan" ? "border-accent/40 bg-accent/10 text-accent" : "border-line text-muted")}>
            <PolicyIcon className="size-3.5" />{p.label}<ChevronDown className="size-3 opacity-60" />
            <select value={policy} onChange={(e) => onPolicy(e.target.value as AgentPolicy)} className="absolute inset-0 opacity-0" aria-label="Permission mode">
              {POLICIES.map((x) => <option key={x.id} value={x.id}>{x.label}: {x.hint}</option>)}
            </select>
          </label>
          <label className="relative flex h-8 min-w-0 items-center gap-1 rounded-full bg-hover/70 px-2.5 text-[12px] text-muted">
            <Cpu className="size-3.5 shrink-0" /><span className="truncate">{chat.model}</span>
            {models.length > 0 && <ChevronDown className="size-3 shrink-0 opacity-60" />}
            {models.length > 0 && (
              <select value={chat.model} onChange={(e) => onModel(e.target.value)} className="absolute inset-0 opacity-0" aria-label="Model">
                {!models.some((m) => m.id === chat.model) && <option value={chat.model}>{chat.model}</option>}
                {models.map((m) => <option key={m.id} value={m.id}>{m.id}{m.context ? ` · ${fmtTokens(m.context)}` : ""}</option>)}
              </select>
            )}
          </label>
          <span className={clsx("ml-auto flex shrink-0 items-center gap-1 text-[11px]", pct >= 85 ? "text-danger" : pct >= 60 ? "text-warn" : "text-faint")} title="Context used">
            <svg viewBox="0 0 16 16" className="size-3.5 -rotate-90">
              <circle cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeOpacity="0.25" strokeWidth="2.2" />
              <circle cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeDasharray={`${(circ * pct) / 100} ${circ}`} />
            </svg>
            {pct}%
          </span>
          {chat.busy && !text.trim() && !attachments.length ? (
            <button aria-label="Stop" onClick={onStop} className="flex size-9 shrink-0 items-center justify-center rounded-full bg-fg text-app active:opacity-85"><Square className="size-3.5 fill-current" /></button>
          ) : (
            <button aria-label="Send" onClick={() => void submit()} disabled={!text.trim() && !attachments.length}
              className="flex size-9 shrink-0 items-center justify-center rounded-full bg-accent text-accent-fg active:brightness-90 disabled:bg-hover disabled:text-faint"><ArrowUp className="size-5" /></button>
          )}
        </div>
      </div>
    </div>
  );
}
