// DevCat Agent chat view (AI workspace tabs whose AI connection is a DevCat Agent). Laid out like
// DeepSeek Harness / Zed's agent panel: a centered conversation; each tool call is one compact step
// row (click for details); approvals are inline cards; reasoning is folded away; the composer
// carries the permission mode, model and token use.
import clsx from "clsx";
import {
  ArrowDown, ArrowUp, Ban, Ghost, BookOpen, ClipboardList, Layers, Database, ListTodo, Circle, CircleCheck, CircleDot, CircleHelp, FoldVertical, Bot, Brain, Check, ChevronDown, ChevronRight, Cpu, FilePen, File as FileIcon, MessageCircleQuestion, Paperclip, Pencil, Plug, RotateCcw, TriangleAlert, Upload, GitCompare, Container, Shield, ShieldAlert, ShieldCheck, ShieldOff, Server, Square, SquareTerminal, Folder, Webhook, X, ImageOff,
} from "lucide-react";
import { Fragment, memo, useCallback, useDeferredValue, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Button, Dialog, Empty, Spinner, dialogOpen } from "../../components/ui";
import type { AgentModel, AgentPolicy, AiProvider } from "../../lib/types";
import { api } from "../../lib/api";
import { useTabs } from "../../store/tabs";
import { Markdown } from "../claude/Markdown";
import { openManageProviders } from "../claude/providers";
import { DRAG_PATHS } from "../files/format";
import { open as pickFiles } from "@tauri-apps/plugin-dialog";
import { alwaysThinks, GHOST_SUGGESTIONS, HARNESS, IMAGES, PLAN_READY, POLICIES, SUBAGENT, SUGGESTIONS, alwaysAllow, byRule, focusSuggestions, approvalTitle, basename, chatCost, contextWindow, describe, diffRows, editChanges, editedFiles, fmtDuration, fmtTokens, helperProgress, hookLabel, pageActionText, planOutcome, retryLabel, resultLine, stillChanged, str, summarize, toBlocks, todoList, turnStart, whyAsks, writing, type Item, type ToolItem, type ToolStatus } from "./model";
import { fmtCost } from "../claude/util";
import { EFFORTS, answer, answerPlan, answerQuestion, attach, clearChat, clearDraft, closeChat, connectionModels, dismissError, editMessage, loadSandbox, restoreFiles, openChat, runCommand, send, setEffort, setModel, setPolicy, setSandbox, type Effort, stop, trustHooks, unattach, useAgent, useSandbox, writeAgain } from "./store";
import { composing, escape, nextPolicy, numberKey, tooSoon } from "./keys";
import { useClaude } from "../claude/store";
import { isRemote } from "../../lib/remotePath";
import { IS_MAC } from "../../lib/windows";
import { PermissionsDialog } from "./Permissions";
import { historyFor, remember } from "./history";
import { useStepsView } from "./prefs";
import { allCommands, findModel, whatToDo, type SlashCommand } from "./slash";
import { CostDialog, HelpDialog, ModelDialog, ResumeDialog } from "./SlashDialogs";
import { openMemory } from "../memory/MemoryDialog";
import { FileIcon as TypeIcon } from "../files/FileIcon";
import { fuzzy } from "../files/fuzzy";
import { useContextMenu } from "../connections/ContextMenu";
import { ShellsBar, useRunningShells } from "./Shells";
import { Highlight } from "../files/QuickOpen";
import { asText, mention, mentionAt, mentionsIn, namedIn, shellCommand, without } from "./mentions";

export default function AgentChat({ tabId, cwd, connId = null, ghost = false, provider, visible, onReview }: { tabId: string; cwd: string; connId?: string | null; ghost?: boolean; provider: AiProvider; visible: boolean; onReview: () => void }) {
  const chat = useAgent((s) => s.chats[tabId]);
  const sessionId = useTabs((s) => {
    const t = s.tabs.find((x) => x.id === tabId);
    return t && t.type === "claude" ? t.sessionId ?? null : null;
  });

  // Open (or resume) the session; remember it on the tab so it comes back after a restart.
  useEffect(() => {
    if (useAgent.getState().chats[tabId]?.sessionId === sessionId && sessionId) return;
    void openChat(tabId, cwd, provider.id, sessionId, connId, ghost).then((id) => {
      if (id && id !== sessionId) useTabs.getState().update(tabId, { sessionId: id } as never);
    });
  }, [tabId, cwd, provider.id, sessionId, connId, ghost]);
  useEffect(() => () => void closeChat(tabId), [tabId]);

  if (!chat || (chat.opening && !chat.items.length)) {
    return <div className="flex h-full items-center justify-center"><Spinner className="size-5" /></div>;
  }
  if (!chat.sessionId && chat.error) {
    return (
      <Empty icon={<Bot className="size-8" />} title="DevCat Agent couldn't start">
        <div className="flex flex-col items-center gap-2">
          <p className="max-w-md text-danger">{chat.error}</p>
          <Button onClick={() => openManageProviders(provider.id)}>Edit {provider.name}</Button>
        </div>
      </Empty>
    );
  }
  return <ChatBody tabId={tabId} cwd={cwd} visible={visible} onReview={onReview} provider={provider} />;
}

function ChatBody({ tabId, cwd, visible, onReview, provider }: { tabId: string; cwd: string; visible: boolean; onReview: () => void; provider: AiProvider }) {
  const chat = useAgent((s) => s.chats[tabId])!;
  const scroller = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const [scrolledUp, setScrolledUp] = useState(false);
  const [permissions, setPermissions] = useState(false);
  const closePermissions = useCallback(() => setPermissions(false), []);

  // Follow new content while the view is at the bottom.
  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && stick.current) el.scrollTop = el.scrollHeight;
  }, [chat.items]);
  // (also when something in it grows by itself: a diff that's drawn once it's in view)
  const content = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = scroller.current, inner = content.current;
    if (!el || !inner) return;
    const grown = new ResizeObserver(() => { if (stick.current) el.scrollTop = el.scrollHeight; });
    grown.observe(inner);
    return () => grown.disconnect();
  }, []);
  const onScroll = () => {
    const el = scroller.current;
    if (!el) return;
    stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 120;
    setScrolledUp(!stick.current);
  };
  const jumpToLatest = () => {
    const el = scroller.current;
    if (!el) return;
    stick.current = true;
    setScrolledUp(false);
    el.scrollTop = el.scrollHeight;
  };

  // Esc refuses the call that waits for a yes, else stops the agent; twice while it's idle, with
  // nothing written: back to an earlier message.
  // What uses Esc itself (a list, a card, a dialog) marked the key as taken, or is on top.
  const lastEsc = useRef(0);
  const [earlier, setEarlier] = useState(false);
  const closeEarlier = useCallback(() => setEarlier(false), []);
  const onEsc = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "Escape" || e.defaultPrevented || dialogOpen() || e.target instanceof HTMLSelectElement) return;
    const empty = !e.currentTarget.querySelector<HTMLTextAreaElement>("textarea[data-composer]")?.value;
    const waiting = chat.items.find((i): i is ToolItem => i.kind === "tool" && i.status === "approval" && !!i.request);
    const { act, last } = escape(e.nativeEvent, { busy: chat.busy, empty, waiting: !!waiting }, lastEsc.current, Date.now());
    lastEsc.current = last;
    if (act) {
      e.preventDefault();
      // (this key would reach the dialog it opens, and close it)
      e.stopPropagation();
    }
    if (act === "deny" && waiting) {
      const card = [...e.currentTarget.querySelectorAll<HTMLElement>("[data-card]")].find((c) => c.dataset.card === waiting.id);
      if (!card || !fresh(card, e)) void answer(tabId, waiting.id, { decision: "deny" });
    }
    if (act === "stop") stop(tabId);
    if (act === "back" && chat.items.some((i) => i.kind === "user" && !i.queued && i.text)) setEarlier(true);
  };

  // the turn that's running shows each step on its own row (unless set to compact), the ones before fold
  const lastUser = useMemo(() => turnStart(chat.items), [chat.items]);
  const expanded = useStepsView((s) => s.steps === "expanded") && chat.busy;
  const blocks = useMemo(() => toBlocks(chat.items, expanded ? lastUser : undefined), [chat.items, expanded, lastUser]);
  const [dragging, setDragging] = useState(false);
  // Files from the system (their bytes) or from DevCat's Files tree (their paths).
  const hasFiles = (e: React.DragEvent) => [...e.dataTransfer.types].some((t) => t === "Files" || t === DRAG_PATHS);
  return (
    <div data-agent-chat tabIndex={-1} onKeyDown={onEsc} className="relative flex h-full flex-col outline-none focus-visible:outline-none"
      onDragOver={(e) => { if (hasFiles(e)) { e.preventDefault(); setDragging(true); } }}
      onDragLeave={(e) => { if (e.currentTarget === e.target || !e.currentTarget.contains(e.relatedTarget as Node)) setDragging(false); }}
      onDrop={(e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        setDragging(false);
        const fromTree = e.dataTransfer.getData(DRAG_PATHS);
        if (fromTree) {
          try { void attach(tabId, JSON.parse(fromTree) as string[]); } catch { /* not ours */ }
        } else {
          void attach(tabId, [...e.dataTransfer.files]);
        }
      }}>
      {dragging && (
        <div className="pointer-events-none absolute inset-3 z-10 flex flex-col items-center justify-center gap-2 rounded-xl border-2 border-dashed border-accent/60 bg-app/80 text-[13px] text-fg">
          <Upload className="size-6 text-accent" />Drop files to attach them<span className="text-[11px] text-muted">Images are shown to the model; PDFs and other files it reads with its tools</span>
        </div>
      )}
      {chat.context?.ghost && (
        <div className="flex shrink-0 items-center justify-center gap-1.5 border-b border-line bg-raised/60 px-3 py-1 text-[11.5px] text-muted">
          <Ghost className="size-3.5" />Ghost chat: no history, no memory. Everything here is deleted when you close it.
        </div>
      )}
      <div className="relative min-h-0 flex-1">
      <div ref={scroller} onScroll={onScroll} className="h-full overflow-y-auto">
        <div ref={content} className="mx-auto flex max-w-[780px] flex-col gap-3 px-5 pt-6 pb-4">
          {chat.items.length === 0 ? (
            <Welcome tabId={tabId} cwd={cwd} />
          ) : (
            blocks.map((b) => b.kind === "steps"
              ? <Steps key={b.items[0].key} items={b.items} tabId={tabId} cwd={cwd} live={chat.busy && b.last === chat.items.length - 1} working={chat.busy && b.last > lastUser} />
              : <ItemView key={b.item.key} item={b.item} tabId={tabId} cwd={cwd} working={chat.busy && b.n > lastUser} />)
          )}
          {chat.busy && blocks[blocks.length - 1]?.kind !== "steps" && <Working items={chat.items} />}
        </div>
      </div>
      {scrolledUp && (
        <button onClick={jumpToLatest} title="Scroll to the latest message"
          className="absolute bottom-2 left-1/2 flex -translate-x-1/2 items-center gap-1 rounded-full border border-line bg-raised px-3 py-1 text-[12px] text-muted shadow-lg hover:text-fg">
          <ArrowDown className="size-3.5" />Latest
        </button>
      )}
      </div>
      {chat.error && (
        <div className="mx-auto flex w-full max-w-[780px] items-start gap-2 px-5">
          <div className="flex flex-1 items-start gap-2 rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-[12px] text-danger">
            <span className="flex-1">{chat.error}</span>
            <button className="text-danger/70 hover:text-danger" onClick={() => dismissError(tabId)} aria-label="Dismiss"><X className="size-3.5" /></button>
          </div>
        </div>
      )}
      <TodoPanel items={chat.items} busy={chat.busy} />
      <EditedFiles items={chat.items} tabId={tabId} cwd={cwd} onReview={onReview} />
      <HooksReview tabId={tabId} />
      {chat.context?.rulesProblems?.map((p) => (
        <div key={p} role="alert" className="mx-auto flex w-full max-w-[780px] items-start gap-1.5 px-5 pb-1 text-[12px] text-warn"><TriangleAlert className="mt-0.5 size-3.5 shrink-0" />{p}</div>
      ))}
      {!!chat.context?.rulesWaiting && (
        <div className="mx-auto w-full max-w-[780px] px-5 pb-1 text-[12px] text-muted">
          This project's files allow {chat.context.rulesWaiting} thing{chat.context.rulesWaiting === 1 ? "" : "s"} without asking. They don't count until you accept them. <button onClick={() => setPermissions(true)} className="text-accent hover:underline">Review</button>
        </div>
      )}
      <Composer tabId={tabId} cwd={cwd} visible={visible} provider={provider} onPermissions={() => setPermissions(true)} onRewind={() => setEarlier(true)} />
      {earlier && <EarlierMessages tabId={tabId} onClose={closeEarlier} />}
      {permissions && <PermissionsDialog tabId={tabId} onClose={closePermissions} />}
    </div>
  );
}

/** Esc Esc: the messages you sent in this chat, newest first, to go back to one of them. */
function EarlierMessages({ tabId, onClose }: { tabId: string; onClose: () => void }) {
  const items = useAgent((s) => s.chats[tabId]?.items);
  const ghost = useAgent((s) => !!s.chats[tabId]?.context?.ghost);
  const host = useAgent((s) => !!s.chats[tabId]?.context?.host);
  const mine = useMemo(() => (items ?? []).flatMap((i) => (i.kind === "user" && !i.queued && i.text ? [i] : [])).reverse(), [items]);
  const [at, setAt] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => { list.current?.querySelectorAll<HTMLElement>("[data-message]")[at]?.focus(); }, [at]);
  // the chat box has the keyboard again when this closes
  useEffect(() => {
    const box = list.current?.closest("[data-agent-chat]")?.querySelector<HTMLTextAreaElement>("textarea[data-composer]");
    return () => box?.focus({ preventScroll: true });
  }, []);
  const edit = (n: number) => {
    onClose();
    // a ghost chat keeps no copy to go back to: its message comes back to the chat box
    if (ghost) writeAgain(tabId, mine[n].text);
    else void editMessage(tabId, mine[n].key);
  };
  const onKey = (e: KeyboardEvent) => {
    if (composing(e.nativeEvent) || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    setAt((n) => (n + (e.key === "ArrowDown" ? 1 : mine.length - 1)) % mine.length);
  };
  return (
    <Dialog open onClose={onClose} title="Go back to a message" width={560}>
      <p className="mb-2 text-[12px] text-muted">{ghost ? "Pick a message to write it again." : "Editing a message starts a new chat from there; this one stays as it is, in Sessions."}</p>
      <div ref={list} onKeyDown={onKey} className="flex flex-col gap-0.5">
        {mine.map((m, n) => (
          <div key={m.key} className={clsx("flex items-center gap-2 rounded-md pr-2", n === at ? "bg-hover" : "hover:bg-hover/60")}>
            <button data-message tabIndex={n === at ? 0 : -1} onFocus={() => setAt(n)} onClick={() => edit(n)} title={ghost ? "Write it again" : "Edit"}
              className="line-clamp-2 min-w-0 flex-1 rounded-md px-2.5 py-1.5 text-left text-[12.5px] whitespace-pre-wrap text-fg">{m.text}</button>
            {n === at && <Button size="sm" onClick={() => edit(n)}>{ghost ? "Write again" : "Edit"} <kbd className="ml-1 opacity-60">↵</kbd></Button>}
            {n === at && !ghost && !host && <Button size="sm" variant="ghost" title="Put the project's files back to how they were before this message (shows what changes first)" onClick={() => { onClose(); void restoreFiles(tabId, m.key); }}>Restore files</Button>}
          </div>
        ))}
      </div>
    </Dialog>
  );
}

function Welcome({ tabId, cwd }: { tabId: string; cwd: string }) {
  const chat = useAgent((s) => s.chats[tabId])!;
  const policy = POLICIES.find((p) => p.id === chat.policy)!;
  const focus = chat.context?.focus;
  const ghost = !!chat.context?.ghost;
  const suggestions = ghost ? GHOST_SUGGESTIONS : focus ? focusSuggestions(chat.context?.focusKind) : SUGGESTIONS;
  return (
    <div className="flex flex-col items-center gap-4 pt-[12vh] text-center">
      <div className="flex size-11 items-center justify-center rounded-xl bg-accent/15 text-accent">{ghost ? <Ghost className="size-6" /> : !focus ? <Bot className="size-6" /> : chat.context?.focusKind === "kubernetes" ? <Container className="size-6" /> : <Database className="size-6" />}</div>
      <div>
        <h2 className="text-lg font-semibold text-fg">{ghost ? "What's on your mind?" : focus ? `What would you like to know about ${focus}?` : `What should we do in ${basename(cwd)}?`}</h2>
        <p className="mt-1 text-[12px] text-muted">{chat.providerName} · {chat.model} · {policy.hint.toLowerCase()}.</p>
      </div>
      {!ghost && <ContextLine tabId={tabId} />}
      <div className="flex flex-wrap justify-center gap-2">
        {suggestions.map((s) => (
          <button key={s} onClick={() => void send(tabId, s)} className="rounded-full border border-line px-3 py-1.5 text-[12px] text-muted hover:border-accent/50 hover:text-fg">{s}</button>
        ))}
      </div>
    </div>
  );
}

/** A run of steps folded into one line; the step in progress shows under it while it runs, and so do
 *  the ones that failed. Drawn again only when one of its steps changed. */
const Steps = memo(function Steps({ items, tabId, cwd, live, working }: { items: Item[]; tabId: string; cwd: string; live: boolean; working: boolean }) {
  const [open, setOpen] = useState(false);
  const s = summarize(items);
  const current = live ? items[items.length - 1] : null;
  const shown = open ? items : items.filter((i) => i === current || (i.kind === "tool" && i.status === "error"));
  return (
    <div className="flex flex-col gap-1">
      <button onClick={() => setOpen(!open)} aria-expanded={open}
        className="group flex w-full min-w-0 items-center gap-2 rounded-md px-1 py-0.5 text-left text-[12.5px] hover:bg-hover/60">
        {live ? <Spinner className="size-3.5 shrink-0" /> : <Layers className="size-3.5 shrink-0 text-muted" />}
        <span className="shrink-0 text-fg">{live ? "Working" : s.explored ? "Explored" : "Worked"}</span>
        <span className="min-w-0 truncate text-muted">{s.text}</span>
        {s.failed > 0 && <span className="shrink-0 text-[11.5px] text-danger">· {s.failed} failed</span>}
        <ChevronRight className={clsx("ml-auto size-3 shrink-0 text-faint transition", open && "rotate-90")} />
      </button>
      {shown.length > 0 && (
        <div className="ml-[7px] flex flex-col gap-1 border-l border-line pl-3">
          {shown.map((it) => <ItemView key={it.key} item={it} tabId={tabId} cwd={cwd} working={working} />)}
        </div>
      )}
    </div>
  );
}, (a, b) => a.live === b.live && a.working === b.working && a.tabId === b.tabId && a.cwd === b.cwd && a.items.length === b.items.length && a.items.every((it, n) => it === b.items[n]));

/** "Thinking…" while the model hasn't started its answer or a tool yet. */
function Working({ items }: { items: Item[] }) {
  const last = items[items.length - 1];
  const quiet = !last || last.kind === "user" || (last.kind === "tool" && (last.status === "done" || last.status === "error" || last.status === "denied"));
  if (!quiet) return null;
  return <div className="flex items-center gap-2 text-[12px] text-muted"><Spinner className="size-3.5" />Working…</div>;
}

/** A message the user sent. "Edit" goes back to it: a new chat with the conversation before it
 *  and the message in the chat box to change (this chat stays as it is, in Sessions). */
function UserMessage({ item, tabId }: { item: Extract<Item, { kind: "user" }>; tabId: string }) {
  const canEdit = useAgent((s) => {
    const c = s.chats[tabId];
    return !!c?.sessionId && !c.busy && !c.context?.ghost && !item.queued;
  });
  // the files are saved before the agent changes them on this computer (not on an SSH host)
  const canRestore = useAgent((s) => canEdit && !s.chats[tabId]?.context?.host);
  return (
    <div className="group flex flex-col items-end gap-1.5">
      {item.attachments.length > 0 && <div className="flex max-w-[85%] flex-wrap justify-end gap-1.5">{item.attachments.map((p) => <AttachmentChip key={p} path={p} />)}</div>}
      {item.text && <div className={clsx("max-w-[85%] rounded-2xl rounded-br-md bg-raised px-3.5 py-2 text-[13px] whitespace-pre-wrap text-fg", item.queued && "opacity-60")}>{item.text}</div>}
      {item.queued && <span className="text-[11px] text-faint">Sent while it works: it reads this after its current step</span>}
      <div className="flex items-center gap-1">
      {canEdit && (
        <button onClick={() => void editMessage(tabId, item.key)} title="Go back to this message and write it again, in a new chat (this one stays as it is)"
          className="flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:text-fg focus-visible:opacity-100">
          <Pencil className="size-3" />Edit
        </button>
      )}
      {canRestore && (
        <button onClick={() => void restoreFiles(tabId, item.key)} title="Put the project's files back to how they were before this message (shows what changes first)"
          className="flex items-center gap-1 rounded px-1.5 py-0.5 text-[11px] text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:text-fg focus-visible:opacity-100">
          <RotateCcw className="size-3" />Restore files
        </button>
      )}
      </div>
    </div>
  );
}

const ItemView = memo(function ItemView({ item, tabId, cwd, working }: { item: Item; tabId: string; cwd: string; working: boolean }) {
  switch (item.kind) {
    case "user":
      return <UserMessage item={item} tabId={tabId} />;
    case "answer":
      return <Answer item={item} cwd={cwd} />;
    case "tool":
      return <ToolRow item={item} tabId={tabId} cwd={cwd} working={working} />;
    case "end":
      return <TurnEnd item={item} />;
    case "compacted":
      return <CompactedRow item={item} cwd={cwd} />;
    case "hook":
      return <HookNote item={item} />;
    case "retry":
      return (
        <div className="flex items-center gap-2 px-1 text-[12px] text-muted" title={item.reason}>
          <Spinner className="size-3.5 shrink-0" />
          <span className="min-w-0 truncate">{retryLabel(item.reason)}: trying again ({item.attempt} of {item.of})…</span>
        </div>
      );
  }
});

/** A hook's message: what it told the user, that it failed, or why it sent the agent on. */
function HookNote({ item }: { item: Extract<Item, { kind: "hook" }> }) {
  return (
    <div className="flex items-start gap-2 px-1 text-[12px] text-muted">
      {item.event === HARNESS ? <Bot className="mt-0.5 size-3.5 shrink-0" /> : item.event === IMAGES ? <ImageOff className="mt-0.5 size-3.5 shrink-0" /> : <Webhook className="mt-0.5 size-3.5 shrink-0" />}
      <span className="min-w-0 whitespace-pre-wrap"><span className="text-fg">{hookLabel(item.event)}</span> · {item.text.replace(/^\w+ hook feedback:\n/, "")}</span>
    </div>
  );
}

/** Hooks in this folder that aren't allowed yet: what they'd run, and the button that allows them. */
function HooksReview({ tabId }: { tabId: string }) {
  const chat = useAgent((s) => s.chats[tabId])!;
  const review = chat.context?.hooksReview;
  const [hidden, setHidden] = useState(false);
  const [busy, setBusy] = useState(false);
  if (!review || hidden || !chat.sessionId) return null;
  const allow = async () => {
    setBusy(true);
    await trustHooks(tabId, review.digest);
    setBusy(false);
  };
  return (
    <div className="mx-auto w-full max-w-[780px] px-5 pb-2">
      <div className="flex flex-col gap-2 rounded-lg border border-warn/40 bg-warn/5 px-3 py-2.5 text-[12px]">
        <div className="flex items-start gap-2 text-fg">
          <Webhook className="mt-0.5 size-3.5 shrink-0 text-warn" />
          <span>This folder has hooks from Claude Code or Codex ({review.files.join(", ")}). They run these commands on this computer while the agent works, so they're off until you allow them:</span>
        </div>
        <pre className="max-h-32 overflow-auto rounded-md border border-line bg-panel px-2.5 py-1.5 font-mono text-[11px] leading-relaxed whitespace-pre-wrap text-muted">{review.commands.join("\n")}</pre>
        {review.skipped.length > 0 && <div className="text-[11px] text-faint" title={review.skipped.join("\n")}>Not run by DevCat Agent: {review.skipped.length} other hook{review.skipped.length === 1 ? "" : "s"} (hover for which)</div>}
        <div className="flex items-center gap-2">
          <Button size="sm" variant="primary" loading={busy} onClick={() => void allow()}>Run hooks</Button>
          <Button size="sm" variant="ghost" onClick={() => setHidden(true)}>Not now</Button>
          <span className="text-[11px] text-faint">Asked again when a hook or a script it runs changes; a changed script doesn't run until then.</span>
        </div>
      </div>
    </div>
  );
}

function AttachmentChip({ path, onRemove }: { path: string; onRemove?: () => void }) {
  return (
    <span className="flex h-7 max-w-[240px] items-center gap-1.5 rounded-md border border-line bg-panel px-2 text-[12px] text-muted" title={path}>
      <FileIcon className="size-3.5 shrink-0" /><span className="truncate">{basename(path)}</span>
      {onRemove && <button onClick={onRemove} className="text-faint hover:text-fg" aria-label={`Remove ${basename(path)}`}><X className="size-3" /></button>}
    </span>
  );
}

/** What the agent loaded for this folder: rules, skills, MCP servers (and problems). */
function ContextLine({ tabId }: { tabId: string }) {
  const ctx = useAgent((s) => s.chats[tabId]?.context);
  if (!ctx) return null;
  const parts: ReactNode[] = [];
  if (ctx.host) parts.push(<span key="host" title={`Files, commands and git run on ${ctx.host} over SSH`} className="flex items-center gap-1"><Server className="size-3" />{ctx.host} over SSH</span>);
  if (ctx.rules.length) parts.push(<span key="r" title={ctx.rules.join("\n")} className="flex items-center gap-1"><BookOpen className="size-3" />{ctx.rules.length === 1 ? ctx.rules[0] : `${ctx.rules.length} rule files`}</span>);
  if (ctx.skills.length) parts.push(<span key="s" title={ctx.skills.join("\n")}>{ctx.skills.length} skill{ctx.skills.length === 1 ? "" : "s"}</span>);
  for (const m of ctx.mcp) parts.push(<span key={`m${m.name}`} className="flex items-center gap-1"><Plug className="size-3" />{m.name} ({m.tools} tool{m.tools === 1 ? "" : "s"})</span>);
  if (ctx.connections?.length) parts.push(<span key="c" title={ctx.connections.join("\n")} className="flex items-center gap-1"><Database className="size-3" />{ctx.connections.length} DevCat connection{ctx.connections.length === 1 ? "" : "s"}</span>);
  if (ctx.hooks?.length) parts.push(<span key="h" title={ctx.hooks.join("\n")} className="flex items-center gap-1"><Webhook className="size-3" />hooks from {ctx.hooks.length === 1 ? ctx.hooks[0] : `${ctx.hooks.length} files`}</span>);
  if (ctx.mcpLoading) parts.push(<span key="ml" className="flex items-center gap-1"><Spinner className="size-3" />connecting MCP servers…</span>);
  return (
    <div className="flex flex-col items-center gap-1 text-[11.5px] text-faint">
      {parts.length > 0 && <div className="flex flex-wrap items-center justify-center gap-x-3 gap-y-1"><span>Using</span>{parts}</div>}
      {ctx.notices.map((n) => <div key={n} className="flex items-start gap-1.5 text-warn"><TriangleAlert className="mt-0.5 size-3 shrink-0" />{n}</div>)}
    </div>
  );
}

/** How often a streaming answer is parsed again (ms): the whole text each time, so not every frame. */
const STREAM_PARSE_MS = 100;

/** `value`, taken at most once per `ms` while `live`; itself as soon as it isn't. */
function useThrottled<T>(value: T, ms: number, live: boolean): T {
  const [shown, setShown] = useState(value);
  const latest = useRef(value);
  latest.current = value;
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const stop = () => { clearTimeout(timer.current); timer.current = undefined; };
  // one timer at a time: a new value doesn't push it back, so a fast stream still shows
  useEffect(() => {
    if (!live) stop();
    else timer.current ??= setTimeout(() => { timer.current = undefined; setShown(latest.current); }, ms);
  }, [value, ms, live]);
  useEffect(() => stop, []);
  return live ? shown : value;
}

function Answer({ item, cwd }: { item: Extract<Item, { kind: "answer" }>; cwd: string }) {
  // Shown while the model thinks, folded once it answers; a click always wins.
  const [choice, setChoice] = useState<boolean | null>(null);
  const thinkingLive = item.streaming && !item.text;
  const open = choice ?? thinkingLive;
  // While streaming, the Markdown re-render runs at low priority (typing and scrolling stay smooth)
  // and only a few times a second.
  const text = useDeferredValue(useThrottled(item.text, STREAM_PARSE_MS, item.streaming));
  const thinking = useDeferredValue(item.thinking);
  return (
    <div className="flex flex-col gap-1.5">
      {item.thinking.trim() && (
        <div>
          <button className="flex items-center gap-1.5 text-[12px] text-muted hover:text-fg" onClick={() => setChoice(!open)} aria-expanded={open}>
            <Brain className="size-3.5" />
            {thinkingLive ? <span className="animate-pulse">Thinking…</span> : item.thinkingMs ? `Thought for ${fmtDuration(item.thinkingMs)}` : "Thought"}
            <ChevronRight className={clsx("size-3 transition-transform", open && "rotate-90")} />
          </button>
          {open && (
            <div className="mt-1.5 max-h-64 overflow-y-auto border-l-2 border-line pl-3 text-[12px] leading-relaxed whitespace-pre-wrap text-muted">{thinking.trim()}</div>
          )}
        </div>
      )}
      {text.trim() && <Markdown text={text} cwd={cwd} className="text-[13px]" />}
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

function ToolRow({ item, tabId, cwd, working }: { item: ToolItem; tabId: string; cwd: string; working: boolean }) {
  // a running command shows what it prints and folds back when it's done; a click always wins
  const [choice, setChoice] = useState<boolean | null>(null);
  const live = working && item.status === "running" && item.live ? item.live : null;
  // what the user ran themselves shows its output
  const open = choice ?? (!!item.mine && !!item.output);
  const d = describe(item.name, item.input ?? item.progress?.input ?? null, item.status, cwd);
  const Icon = d.icon;
  const size = writing(item);
  const stale = !working && (item.status === "pending" || item.status === "running");
  // what an edit changes shows without a click (not one that was refused or failed)
  const diff = !!item.input && (item.name === "edit" || item.name === "write") && (item.status === "done" || item.status === "running" || item.status === "pending");
  const result = useMemo(() => resultLine(item), [item]);
  if (item.status === "approval" && item.request) return <ApprovalCard item={item} tabId={tabId} />;
  if (item.status === "question" && item.question) return <QuestionCard item={item} tabId={tabId} />;
  if (item.name === PLAN_READY && str(item.input?.plan)) return item.status === "plan" ? <PlanCard item={item} tabId={tabId} cwd={cwd} /> : <PlanRow item={item} cwd={cwd} stale={stale} />;
  return (
    <div className="text-[12.5px]">
      <button onClick={() => setChoice(!(choice ?? (!!live || diff || open)))} aria-expanded={choice ?? (!!live || diff || open)} className="group flex w-full min-w-0 items-center gap-2 rounded-md px-1 py-0.5 text-left hover:bg-hover/60">
        <Icon className="size-3.5 shrink-0 text-muted" />
        <span className={clsx("shrink-0", item.status === "denied" ? "text-faint line-through" : "text-fg")}>{item.mine && d.verb === "Ran" ? "You ran" : d.verb}</span>
        <span className="min-w-0 truncate font-mono text-[12px] text-muted" title={str(item.input?.path) || undefined}>{d.target}</span>
        {size && <span className="shrink-0 text-[11.5px] text-faint tabular-nums">{size}</span>}
        {d.plus !== undefined && item.input && item.status !== "denied" && (
          <span className="shrink-0 font-mono text-[11px]"><span className="text-ok">+{d.plus}</span> <span className="text-danger">−{d.minus}</span></span>
        )}
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {item.status === "denied" && <span className="text-[11px] text-faint">{byRule(item.output) ? "refused by a rule" : "declined"}</span>}
          {stale ? <X className="size-3.5 text-faint" /> : <StatusIcon status={item.status} />}
          <ChevronRight className={clsx("size-3 text-faint opacity-0 transition group-hover:opacity-100", (open || (diff && choice !== false)) && "rotate-90 opacity-100")} />
        </span>
      </button>
      {item.name === SUBAGENT && item.status === "running" && !stale && !open && !!item.helper?.length && (
        <div className="ml-[22px] truncate text-[11.5px] text-faint">{helperProgress(item.helper, cwd)}</div>
      )}
      {!stale && !open && size && item.progress?.preview && (
        <pre aria-hidden className="mt-0.5 ml-[22px] flex h-[4.6em] flex-col justify-end overflow-hidden border-l border-line pl-2.5 font-mono text-[11px] leading-snug whitespace-pre text-faint">{item.progress.preview.split("\n").slice(-4).join("\n")}</pre>
      )}
      {!open && result && <div className={clsx("ml-[22px] truncate text-[11.5px]", item.status === "error" ? "text-danger" : "text-faint")}>{result}</div>}
      {diff && choice !== false && <div className="mt-1 ml-5 flex flex-col gap-1.5"><Changes input={item.input!} write={item.name === "write"} /></div>}
      {open && !diff && <ToolDetails item={item} cwd={cwd} />}
      {live && choice !== false && <LiveOutput text={live} />}
      {item.images && <ToolImages images={item.images} unseen={!!item.unseen} />}
    </div>
  );
}

/** The images a call brought (a screenshot), under its row; a click shows one full size. */
function ToolImages({ images, unseen }: { images: string[]; unseen: boolean }) {
  const [big, setBig] = useState<string | null>(null);
  return (
    <div className="mt-1 mb-0.5 ml-[22px] flex flex-wrap items-end gap-1.5">
      {images.map((src, n) => (
        <button key={n} type="button" onClick={() => setBig(src)} title="Open full size" className="overflow-hidden rounded-md border border-line bg-panel hover:border-faint">
          <img src={src} alt={`Image ${n + 1} from this call`} className="max-h-28 max-w-[220px] cursor-zoom-in object-contain" />
        </button>
      ))}
      <span className="text-[11px] text-faint">{unseen ? `this model couldn't see ${images.length > 1 ? "them" : "it"}` : "shown to the model"}</span>
      {big && (
        <Dialog open onClose={() => setBig(null)} title="Image" width={900}>
          <img src={big} alt="The image, full size" className="mx-auto max-h-[70vh] max-w-full object-contain" />
        </Dialog>
      )}
    </div>
  );
}

/** The last lines of a command that's still running. */
function LiveOutput({ text }: { text: string }) {
  return (
    <pre aria-label="Output so far" className="mt-1 ml-5 flex max-h-[23em] flex-col justify-end overflow-hidden rounded-md border border-line bg-panel px-2.5 py-1.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap text-muted">{text.trimEnd()}</pre>
  );
}

/** A card that waits for the user takes the keyboard only when nobody is typing: its Enter or
 *  Space would otherwise answer it in place of the composer, an editor or a terminal (both of those
 *  type into a textarea). Also not while the composer holds a message. The chat's empty composer
 *  keeps the focus after Enter, so the card takes it from there after a second without a key. */
function focusIfIdle(el: HTMLElement | null) {
  if (!el) return;
  const take = () => {
    const card = el.closest<HTMLElement>("[data-card]");
    if (card) shownAt.set(card, performance.now());
    el.focus();
  };
  const composer = el.closest("[data-agent-chat]")?.querySelector<HTMLTextAreaElement>("textarea[data-composer]");
  if (composer?.value) return;
  const active = document.activeElement;
  if (!composer || active !== composer) {
    if (!active?.matches("input, textarea, select, [contenteditable=true], [role=textbox]")) take();
    return;
  }
  const cancel = () => { clearTimeout(timer); window.removeEventListener("keydown", cancel, true); };
  const timer = setTimeout(() => {
    cancel();
    if (document.activeElement !== composer || composer.value) return;
    el.dataset.unasked = "";
    const left = () => {
      // (the window lost the focus, not the card: it comes back here by itself)
      if (document.activeElement === el) return;
      el.removeEventListener("blur", left);
      delete el.dataset.unasked;
    };
    el.addEventListener("blur", left);
    take();
  }, 1000);
  window.addEventListener("keydown", cancel, true);
  return cancel;
}

/** When a card showed up, or took the keyboard by itself. */
const shownAt = new WeakMap<Element, number>();

/** Whether a key on `card` came too soon after that to be meant for it (see `tooSoon`). */
const fresh = (card: Element, e: KeyboardEvent) => !(card.contains(e.target as Node) && isTyping(e.target)) && tooSoon(e.nativeEvent, shownAt.get(card) ?? 0, performance.now());

/** `focusIfIdle` took the focus here from the composer: the user didn't move it and may be about to
 *  type, so a digit is text there, not Allow. Enter still answers. Until the focus moves on. */
const unasked = (el: EventTarget) => el instanceof Element && el.hasAttribute("data-unasked");

/** A card with the focus still lets the user just type: a character goes to the chat's composer. Space
 *  stays with the focused button. */
function typeToComposer(e: KeyboardEvent) {
  if (e.key.length !== 1 || e.key === " " || e.metaKey || e.ctrlKey || e.altKey) return;
  if ((e.target as Element).matches("input, textarea")) return;
  e.currentTarget.closest("[data-agent-chat]")?.querySelector<HTMLTextAreaElement>("textarea[data-composer]")?.focus();
}

/** What a step did: the diff of an edit, the file written, the command and its output. */
function ToolDetails({ item, cwd }: { item: ToolItem; cwd: string }) {
  const i = item.input ?? {};
  if (item.name === SUBAGENT) return <HelperDetails item={item} cwd={cwd} />;
  return (
    <div className="mt-1 ml-5 flex flex-col gap-1.5">
      {(item.name === "edit" || item.name === "write") && <Changes input={i} write={item.name === "write"} />}
      {item.name === "shell" && <Code>{`$ ${str(i.command)}`}</Code>}
      {item.output && !(item.name === "write" || item.name === "edit") && <Code muted={item.status !== "error"} danger={item.status === "error"}>{item.output}</Code>}
      {item.output && (item.name === "write" || item.name === "edit") && (item.status === "error" || item.status === "denied") && <Code danger>{item.output}</Code>}
    </div>
  );
}

/** How hard the model thinks before it answers, for the next messages. `off`: the connection turns
 *  thinking off, which is what "Auto" then means. */
function EffortPicker({ tabId, off }: { tabId: string; off: boolean }) {
  const effort = useAgent((s) => s.chats[tabId]?.effort ?? "auto");
  const efforts = off ? EFFORTS.map((x) => (x.id === "auto" ? { ...x, label: "Off", hint: "the connection turns thinking off" } : x)) : EFFORTS;
  const e = efforts.find((x) => x.id === effort) ?? efforts[0];
  return (
    <label title={`Thinking: ${e.label}, ${e.hint}. For the next messages; providers that don't reason may refuse anything but ${efforts[0].label}.`}
      className={clsx("relative flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[12px] whitespace-nowrap transition-colors", effort === "auto" ? "border-line text-muted hover:border-faint hover:text-fg" : "border-accent/40 bg-accent/10 text-accent")}>
      <Brain className="size-3.5" />
      {effort === "auto" ? (off ? "Thinking off" : "Thinking") : e.label}
      <ChevronDown className="size-3 opacity-60" />
      <select value={effort} onChange={(ev) => setEffort(tabId, ev.target.value as Effort)} className="absolute inset-0 cursor-pointer opacity-0" aria-label="Thinking effort">
        {efforts.map((x) => <option key={x.id} value={x.id}>{x.label}: {x.hint}</option>)}
      </select>
    </label>
  );
}

/** The OS sandbox for the agent's commands, on or off (only where there is one: macOS, Linux). */
function SandboxChip({ tabId }: { tabId: string }) {
  const on = useAgent((s) => s.chats[tabId]?.sandbox ?? false);
  const available = useSandbox((s) => s.available);
  useEffect(() => loadSandbox(), []);
  if (!available) return null;
  return (
    <button onClick={() => setSandbox(tabId, !on)} aria-pressed={on}
      title={on
        ? "Sandbox on: the agent's commands can write only in this project (and the temp folders). They still ask: reading and the network aren't limited. Click to turn it off."
        : "Sandbox off: the agent's commands can change anything you can. Click to run them in the OS sandbox, where they can write only in this project."}
      className={clsx("flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-[12px] transition-colors", on ? "border-ok/40 bg-ok/10 text-ok" : "border-line text-muted hover:border-faint hover:text-fg")}>
      <Container className="size-3.5" />Sandbox
    </button>
  );
}

/** A helper's card, opened: the question it got, what it did, and its answer. */
function HelperDetails({ item, cwd }: { item: ToolItem; cwd: string }) {
  const steps = item.helper ?? [];
  return (
    <div className="mt-1 ml-5 flex flex-col gap-1.5">
      <Code muted>{str(item.input?.prompt)}</Code>
      {steps.length > 0 && (
        <div className="flex flex-col gap-0.5 text-[11.5px] text-muted">
          {steps.map((s, n) => {
            const d = describe(s.name, s.input, item.status === "running" && n === steps.length - 1 ? "running" : "done", cwd);
            const Icon = d.icon;
            return <div key={n} className="flex min-w-0 items-center gap-1.5"><Icon className="size-3 shrink-0" /><span className="shrink-0">{d.verb}</span><span className="min-w-0 truncate font-mono text-[11px]">{d.target}</span></div>;
          })}
        </div>
      )}
      {item.output && (item.status === "error"
        ? <Code danger>{item.output}</Code>
        : <div className="rounded-md border border-line bg-panel px-3 py-2"><Markdown text={item.output} cwd={cwd} className="text-[12.5px]" /></div>)}
    </div>
  );
}

function Code({ children, muted, danger }: { children: ReactNode; muted?: boolean; danger?: boolean }) {
  return (
    <pre className={clsx("max-h-72 overflow-auto rounded-md border border-line bg-panel px-2.5 py-1.5 font-mono text-[11.5px] leading-relaxed whitespace-pre-wrap",
      danger ? "text-danger" : muted ? "text-muted" : "text-fg")}>{children}</pre>
  );
}

/** Lines of a diff that show before "Show more", and all it ever shows. */
const DIFF_LINES = 12;
const DIFF_MOST = 2_000;

/** What an `edit` or `write` call changes in the file. */
function Changes({ input, write, max = DIFF_LINES }: { input: Record<string, unknown>; write: boolean; max?: number }) {
  if (write) return str(input.content) ? <Diff before="" after={str(input.content)} max={max} /> : null;
  return editChanges(input).map((c, n) => <Diff key={n} before={c.before} after={c.after} max={max} />);
}

/** Whether an element has been in view: a long chat works out only the diffs someone looks at. */
function useSeen() {
  const ref = useRef<HTMLDivElement>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    if (seen || !ref.current) return;
    const look = new IntersectionObserver((es) => { if (es.some((e) => e.isIntersecting)) setSeen(true); });
    look.observe(ref.current);
    return () => look.disconnect();
  }, [seen]);
  return [ref, seen] as const;
}

/** A diff, its first `max` lines until it's opened (more than a few of them scroll: a card asks about
 *  them, so they're all there). */
function Diff({ before, after, max }: { before: string; after: string; max: number }) {
  const [ref, seen] = useSeen();
  const [all, setAll] = useState(false);
  const rows = useMemo(() => (seen ? diffRows(before, after) : []), [seen, before, after]);
  // from just before the first change when it's folded: what stays the same above it says little
  const first = rows.findIndex(([sign]) => sign !== " ");
  const from = all || rows.length <= max ? 0 : Math.min(Math.max(0, first - 2), rows.length - max);
  const shown = rows.slice(from, all ? DIFF_MOST : from + max);
  const more = rows.length - max;
  return (
    <div ref={ref} className="overflow-hidden rounded-md border border-line bg-panel font-mono text-[11.5px] leading-relaxed">
      <div className={clsx("py-1", all ? "max-h-[60vh] overflow-auto" : max > DIFF_LINES && "max-h-80 overflow-auto")}>
        {/* (as high as it will be, so the chat doesn't jump) */}
        {!seen && <div style={{ height: `${Math.min(max, Math.max(1, lineCount(before, max) + lineCount(after, max))) * 1.625}em` }} />}
        {shown.map(([sign, text], n) => (
          <div key={n} className={clsx("flex whitespace-pre-wrap px-2", sign === "+" ? "bg-ok/10 text-ok" : sign === "-" ? "bg-danger/10 text-danger" : "text-faint")}>
            <span className="w-4 shrink-0 select-none opacity-70">{sign === "-" ? "−" : sign}</span><span className={clsx("min-w-0 break-words", sign === " " ? "text-muted" : "text-fg/90")}>{text || " "}</span>
          </div>
        ))}
        {all && rows.length > DIFF_MOST && <div className="px-2 text-faint">… {rows.length - DIFF_MOST} more lines</div>}
      </div>
      {more > 0 && (
        <button onClick={() => setAll(!all)} aria-expanded={all} className="w-full border-t border-line px-2 py-0.5 text-left font-sans text-[11.5px] text-muted hover:bg-hover/60 hover:text-fg">
          {all ? "Show less" : `Show ${more} more line${more === 1 ? "" : "s"}`}
        </button>
      )}
    </div>
  );
}

/** Lines in `s`, counted up to `max`. */
function lineCount(s: string, max: number) {
  if (!s) return 0;
  let n = 1;
  for (let i = s.indexOf("\n"); i >= 0 && i < s.length - 1 && n < max; i = s.indexOf("\n", i + 1)) n++;
  return n;
}

/** A tool call waiting for the user: what it will do, and Allow / Always allow / Deny. */
function ApprovalCard({ item, tabId }: { item: ToolItem; tabId: string }) {
  const req = item.request!;
  const card = useKeyboardBack();
  if (req.confirm != null) return <ConfirmCard item={item} tabId={tabId} />;
  const i = item.input ?? {};
  const title = approvalTitle(item.name, req.kind, item.input);
  const always = alwaysAllow(item.name, req, true);
  const deny = () => void answer(tabId, item.id, { decision: "deny" });
  const allow = () => void answer(tabId, item.id, { decision: "allow" });
  // 1 Allow, 2 Always allow, 3 Deny: the numbers stay when there's no "always"
  const onKey = (e: KeyboardEvent) => {
    if (composing(e.nativeEvent)) return;
    // a second press for the card before, or a key held down since, must not answer this one
    if (fresh(e.currentTarget, e) || (e.repeat && (e.key === "Enter" || e.key === "Escape"))) return e.preventDefault();
    if (e.key === "Escape") { e.preventDefault(); return deny(); }
    const n = numberKey(e.nativeEvent, 3, isTyping(e.target));
    // (on a focus the user didn't move there, only Deny has a number: see `unasked`)
    if (n === null || (n === 1 && !always) || (n !== 2 && unasked(e.target))) return typeToComposer(e);
    e.preventDefault();
    if (n === 0) allow();
    else if (n === 1) void answer(tabId, item.id, always!.decision);
    else deny();
  };
  return (
    <div ref={card} data-card={item.id} onKeyDown={onKey} tabIndex={-1} className="group/card rounded-lg border border-accent/40 bg-accent/5 p-3 kb-ring outline-none focus-visible:outline-none">
      <div className="mb-2 flex items-center gap-2 text-[13px] font-medium text-fg"><ShieldAlert className="size-4 text-accent" />{title}</div>
      {item.name === "shell" && <Code>{str(i.command)}</Code>}
      {item.name === "db_query" && <Code>{str(i.query)}</Code>}
      {item.name === "devcat_note_write" && <Code>{str(i.body)}</Code>}
      {item.name === "skill_save" && <><div className="mb-1 text-[12px] text-muted">{str(i.description)}</div><Code>{str(i.body)}</Code></>}
      {item.name === "edit" && <><div className="mb-1 font-mono text-[11.5px] text-muted">{str(i.path)}</div><Changes input={i} write={false} max={200} /></>}
      {item.name === "write" && <><div className="mb-1 font-mono text-[11.5px] text-muted">{str(i.path)}</div><Changes input={i} write max={200} /></>}
      {!["shell", "edit", "write", "db_query", "devcat_note_write", "skill_save"].includes(item.name) && <Code>{req.summary}</Code>}
      {item.name === "review_act" && pageActionText(i) && <div className="mt-1.5"><Code>{pageActionText(i)}</Code></div>}
      {/* a command a person must always allow: it asks every time, whatever the chat's setting */}
      {req.warning && <div className="mt-2 flex items-start gap-1.5 text-[12.5px] text-danger"><ShieldAlert className="mt-0.5 size-3.5 shrink-0" />{req.warning} It asks every time, whatever this chat's permissions.</div>}
      {req.rule && <div className="mt-2 text-[12px] text-muted">{whyAsks(req.rule)}</div>}
      <div className="mt-2.5 flex flex-wrap items-center gap-2">
        <Button ref={focusIfIdle} size="sm" variant="primary" title="Allow (Enter or 1)" onClick={allow}>Allow <CardKey n={1} /></Button>
        {always && <Button size="sm" className="h-auto! min-h-6 max-w-full py-0.5 text-left whitespace-normal!" onClick={() => void answer(tabId, item.id, always.decision)}>
          {/* all it covers, however long: this is what the user says yes to */}
          <span className="min-w-0">Always allow {always.code ? always.parts.map((p, n) => <Fragment key={p}>{n > 0 && ", "}<code className="font-mono text-[11.5px] break-all">{p}</code></Fragment>) : always.what} {always.where} <CardKey n={2} /></span>
        </Button>}
        <Button size="sm" variant="ghost" title="Deny (Esc or 3)" onClick={deny}>Deny <CardKey n={3} /></Button>
      </div>
    </div>
  );
}

/** A number key of a card, shown while the card has the keyboard and the key works. */
const CardKey = ({ n }: { n: number }) => <kbd className={clsx("ml-1 hidden opacity-60 group-focus-within/card:inline", n !== 3 && "group-has-[[data-unasked]:focus]/card:hidden!")}>{n}</kbd>;

/** A card that goes away with the keyboard in it gives it to the chat, not to nothing: Esc still
 *  stops the agent, and the next card can take it. But from a text field, or from a focus the user
 *  didn't move there, it goes back to the composer: the next card then waits for a pause again,
 *  instead of getting keys meant as text. */
function useKeyboardBack() {
  const card = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = card.current;
    if (el) shownAt.set(el, performance.now());
    const pane = el?.closest<HTMLElement>("[data-agent-chat]");
    return () => {
      const at = document.activeElement;
      if (!at || !el?.contains(at)) return;
      const back = isTyping(at) || unasked(at) ? pane?.querySelector<HTMLTextAreaElement>("textarea[data-composer]") : pane;
      back?.focus({ preventScroll: true });
    };
  }, []);
  return card;
}

const isTyping = (el: EventTarget) => el instanceof HTMLElement && el.matches("input, textarea, select, [contenteditable=true]");

/** A call that can't be undone (dropping a database), confirmed twice: Drop…, then typing its name. */
function ConfirmCard({ item, tabId }: { item: ToolItem; tabId: string }) {
  const req = item.request!;
  const want = req.confirm!;
  const [typing, setTyping] = useState(false);
  const [typed, setTyped] = useState("");
  const card = useKeyboardBack();
  const deny = () => void answer(tabId, item.id, { decision: "deny" });
  const onKey = (e: KeyboardEvent) => {
    if (fresh(e.currentTarget, e) || (e.repeat && e.key === "Escape")) e.preventDefault();
    else if (e.key === "Escape") { e.preventDefault(); deny(); }
    else typeToComposer(e);
  };
  return (
    <div ref={card} data-card={item.id} onKeyDown={onKey} className="group/card rounded-lg border border-danger/50 bg-danger/5 p-3">
      <div className="mb-2 flex items-center gap-2 text-[13px] font-medium text-fg"><TriangleAlert className="size-4 text-danger" />{approvalTitle(item.name, req.kind, item.input)}</div>
      <Code>{req.summary}</Code>
      {!typing ? (
        <div className="mt-2.5 flex flex-wrap items-center gap-2">
          <Button size="sm" variant="danger" onClick={() => setTyping(true)}>Drop…</Button>
          <Button ref={focusIfIdle} size="sm" variant="ghost" onClick={deny}>Cancel <kbd className="ml-1 hidden opacity-60 group-focus-within/card:inline">Esc</kbd></Button>
        </div>
      ) : (
        <form className="mt-2.5 flex flex-col gap-2" onSubmit={(e) => { e.preventDefault(); if (typed.trim() === want) void answer(tabId, item.id, { decision: "confirm", text: typed }); }}>
          <label className="text-[12.5px] text-muted">Everything in it is deleted for good. Type <span className="font-mono font-medium text-fg">{want}</span> to confirm.</label>
          <div className="flex items-center gap-2">
            <input value={typed} onChange={(e) => setTyped(e.target.value)} autoFocus spellCheck={false} autoComplete="off" aria-label={`Type ${want} to confirm`}
              className="h-8 min-w-0 flex-1 rounded-md border border-line bg-panel px-2.5 font-mono text-[12.5px] text-fg outline-none placeholder:text-faint focus:border-danger/60 focus-visible:outline-none" />
            <Button size="sm" variant="danger" type="submit" disabled={typed.trim() !== want}>Drop for good</Button>
            <Button size="sm" variant="ghost" type="button" onClick={deny}>Cancel</Button>
          </div>
        </form>
      )}
    </div>
  );
}

/** The model asks the user (ask_user): its options as buttons, or an answer in your own words. */
function QuestionCard({ item, tabId }: { item: ToolItem; tabId: string }) {
  const q = item.question!;
  const [own, setOwn] = useState("");
  const card = useKeyboardBack();
  const reply = (text: string) => void answerQuestion(tabId, item.id, text);
  // 1–9 pick an option while the card has the keyboard (in the answer's own field they're text)
  const onKey = (e: KeyboardEvent) => {
    if (fresh(e.currentTarget, e) || (e.repeat && e.key === "Enter")) return e.preventDefault();
    const n = numberKey(e.nativeEvent, q.options.length, isTyping(e.target));
    if (n === null || unasked(e.target)) return typeToComposer(e);
    e.preventDefault();
    reply(q.options[n]);
  };
  return (
    <div ref={card} data-card={item.id} onKeyDown={onKey} tabIndex={-1} className="rounded-lg border border-accent/40 bg-accent/5 p-3 kb-ring outline-none focus-visible:outline-none">
      <div className="mb-2.5 flex items-start gap-2 text-[13px] text-fg">
        <MessageCircleQuestion className="mt-0.5 size-4 shrink-0 text-accent" />
        <span className="whitespace-pre-wrap">{q.question}</span>
      </div>
      {q.options.length > 0 && (
        <div className="mb-2 flex flex-col gap-1.5">
          {q.options.map((o, n) => (
            <button key={n} onClick={() => reply(o)} ref={n === 0 ? focusIfIdle : undefined}
              className="flex items-center gap-2.5 rounded-md border border-line bg-panel px-3 py-2 text-left text-[12.5px] text-fg hover:border-accent/60 hover:bg-hover">
              <span className="flex size-5 shrink-0 items-center justify-center rounded border border-line font-mono text-[10.5px] text-muted">{n + 1}</span>{o}
            </button>
          ))}
        </div>
      )}
      <form className="flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); if (own.trim()) reply(own); }}>
        <input value={own} onChange={(e) => setOwn(e.target.value)} ref={q.options.length ? undefined : focusIfIdle}
          placeholder={q.options.length ? "Or answer in your own words…" : "Your answer…"}
          className="h-8 min-w-0 flex-1 rounded-md border border-line bg-panel px-2.5 text-[12.5px] text-fg outline-none placeholder:text-faint focus:border-accent/60 focus-visible:outline-none" />
        <Button size="sm" variant="primary" type="submit" disabled={!own.trim()}>Answer</Button>
      </form>
    </div>
  );
}

/** The model's plan (plan_ready): start it, or keep planning. No key answers it on its own: when
 *  nobody is typing the keyboard goes to the plan itself (arrows scroll it, Tab reaches the
 *  buttons), and a character typed there goes to the chat box. */
function PlanCard({ item, tabId, cwd }: { item: ToolItem; tabId: string; cwd: string }) {
  const [comment, setComment] = useState("");
  const card = useKeyboardBack();
  const body = useRef<HTMLDivElement | null>(null);
  const idle = useCallback((el: HTMLDivElement | null) => {
    body.current = el;
    return focusIfIdle(el);
  }, []);
  const start = (policy: "ask" | "auto-edit") => void answerPlan(tabId, item.id, { choice: "start", policy });
  const onKey = (e: KeyboardEvent) => {
    if (composing(e.nativeEvent)) return;
    // Enter held down since the card before must not answer this one
    if (e.repeat && e.key === "Enter") return e.preventDefault();
    typeToComposer(e);
  };
  return (
    <div ref={card} onKeyDown={onKey} className="rounded-lg border border-accent/40 bg-accent/5 p-3">
      <div className="mb-2 flex items-center gap-2 text-[13px] font-medium text-fg"><ClipboardList className="size-4 text-accent" />Start with this plan?</div>
      <div ref={idle} tabIndex={-1} role="group" aria-label="The plan" className="max-h-[45vh] overflow-y-auto rounded-md border border-line bg-panel px-3 py-2 kb-ring outline-none focus-visible:outline-none">
        <Markdown text={str(item.input?.plan)} cwd={cwd} className="text-[12.5px]" />
      </div>
      <div className="mt-2.5 flex flex-wrap items-center gap-2">
        <Button size="sm" variant="primary" title="Ask before every file edit and command" onClick={() => start("ask")}>Start (ask first)</Button>
        <Button size="sm" title="Edit files in the project without asking; ask before commands" onClick={() => start("auto-edit")}>Start (auto-edit)</Button>
      </div>
      <form className="mt-2 flex items-center gap-2" onSubmit={(e) => { e.preventDefault(); void answerPlan(tabId, item.id, { choice: "keep", comment: comment.trim() || null }); }}>
        <input value={comment} onChange={(e) => setComment(e.target.value)} aria-label="What to change in the plan" placeholder="What should change? (optional)"
          onKeyDown={(e) => {
            // the input method's Enter doesn't send; Esc leaves the field, not the turn (the comment stays)
            if (composing(e.nativeEvent)) { if (e.key === "Enter") e.preventDefault(); }
            else if (e.key === "Escape") { e.preventDefault(); body.current?.focus(); }
          }}
          className="h-8 min-w-0 flex-1 rounded-md border border-line bg-panel px-2.5 text-[12.5px] text-fg outline-none placeholder:text-faint focus:border-accent/60 focus-visible:outline-none" />
        <Button size="sm" variant="ghost" type="submit">Keep planning</Button>
      </form>
    </div>
  );
}

/** A plan that no longer waits (or is about to): one line with what became of it, the plan on click. */
function PlanRow({ item, cwd, stale }: { item: ToolItem; cwd: string; stale: boolean }) {
  const [open, setOpen] = useState(false);
  const plan = str(item.input?.plan);
  const title = plan.split("\n").map((l) => l.replace(/^[#\s]+/, "").trim()).find(Boolean) ?? "";
  const outcome = item.status === "done" ? planOutcome(item.output) : null;
  const label = !outcome ? (item.status === "error" || item.status === "denied" ? "not started" : "")
    : "started" in outcome ? `started · ${POLICIES.find((p) => p.id === outcome.started)!.label}` : "kept planning";
  const comment = outcome && "kept" in outcome ? outcome.kept : "";
  return (
    <div className="text-[12.5px]">
      <button onClick={() => setOpen(!open)} aria-expanded={open} className="group flex w-full min-w-0 items-center gap-2 rounded-md px-1 py-0.5 text-left hover:bg-hover/60">
        <ClipboardList className="size-3.5 shrink-0 text-muted" />
        <span className="shrink-0 text-fg">Plan</span>
        <span className="min-w-0 truncate text-muted">{title}</span>
        <span className="ml-auto flex shrink-0 items-center gap-1.5">
          {label && <span className="text-[11px] text-faint">{label}</span>}
          {stale ? <X className="size-3.5 text-faint" /> : <StatusIcon status={item.status} />}
          <ChevronRight className={clsx("size-3 text-faint transition", open && "rotate-90")} />
        </span>
      </button>
      {comment && <div className="ml-[22px] text-[12px] whitespace-pre-wrap text-muted">{comment}</div>}
      {open && (
        <div className="mt-1 ml-5 flex flex-col gap-1.5">
          <div className="rounded-md border border-line bg-panel px-3 py-2"><Markdown text={plan} cwd={cwd} className="text-[12.5px]" /></div>
          {item.status === "error" && item.output && <Code danger>{item.output}</Code>}
        </div>
      )}
    </div>
  );
}

/** Where the conversation was summarized: from here on the model works from the summary. */
function CompactedRow({ item, cwd }: { item: Extract<Item, { kind: "compacted" }>; cwd: string }) {
  const [open, setOpen] = useState(false);
  const label = item.state === "running" ? "Summarizing the conversation to free the context window…"
    : item.state === "failed" ? `Couldn't summarize the conversation${item.error ? ` (${item.error})` : ""}`
    : `Conversation summarized${item.tokensBefore ? ` (${fmtTokens(item.tokensBefore)} tokens)` : ""}: the model continues from the summary`;
  return (
    <div className="flex flex-col gap-1.5">
      <button disabled={item.state !== "done"} onClick={() => setOpen(!open)} aria-expanded={open}
        className={clsx("flex items-center gap-2 text-[12px]", item.state === "failed" ? "text-danger" : "text-muted hover:text-fg")}>
        <span className="h-px flex-1 bg-line" />
        {item.state === "running" ? <Spinner className="size-3.5" /> : <FoldVertical className="size-3.5" />}
        <span>{label}</span>
        {item.state === "done" && <ChevronRight className={clsx("size-3 transition-transform", open && "rotate-90")} />}
        <span className="h-px flex-1 bg-line" />
      </button>
      {open && <div className="rounded-md border border-line bg-panel/60 px-3 py-2"><Markdown text={item.summary} cwd={cwd} className="text-[12.5px]" /></div>}
    </div>
  );
}

/** The agent's checklist (its latest `todo_write`), above the composer: while the agent works, and
 *  after that (folded to one line) as long as an item is open. */
function TodoPanel({ items, busy }: { items: Item[]; busy: boolean }) {
  // open while the agent works, folded after; a click holds until the turn starts or ends
  const [toggled, setToggled] = useState<{ busy: boolean; open: boolean } | null>(null);
  const open = toggled?.busy === busy ? toggled.open : busy;
  const todos = useMemo(() => {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      // a new message starts a new plan, unless the turn before it was cut short (step limit,
      // stopped, error) and the user says "continue": that turn's plan carries on
      if (it.kind === "user") {
        const prev = items[i - 1];
        if (prev?.kind === "end" && prev.end !== "answered") continue;
        return [];
      }
      if (it.kind === "tool" && it.name === "todo_write" && it.status !== "denied") return todoList(it.input);
    }
    return [];
  }, [items]);
  const done = todos.filter((t) => t.status === "completed").length;
  if (!todos.length || (!busy && done === todos.length)) return null;
  const current = todos.find((t) => t.status === "in_progress") ?? (busy ? undefined : todos.find((t) => t.status === "pending"));
  return (
    <div className="mx-auto mt-2 w-full max-w-[780px] px-5">
      <div className="rounded-xl border border-line bg-panel/70 text-[12px]">
        <button onClick={() => setToggled({ busy, open: !open })} aria-expanded={open} className="flex w-full min-w-0 items-center gap-2 px-3 py-1.5 text-left">
          <ListTodo className="size-3.5 shrink-0 text-muted" />
          <span className="shrink-0 text-fg">Plan</span>
          <span className="shrink-0 text-faint">{done}/{todos.length}</span>
          {!open && current && <span className="min-w-0 truncate text-muted">· {busy ? "" : "next: "}{current.content}</span>}
          <ChevronDown className={clsx("ml-auto size-3 shrink-0 text-faint transition-transform", !open && "-rotate-90")} />
        </button>
        {open && (
          <ul className="flex max-h-40 flex-col gap-0.5 overflow-y-auto px-3 pb-2">
            {todos.map((t, n) => (
              <li key={n} className={clsx("flex items-start gap-2", t.status === "completed" ? "text-faint line-through" : t.status === "in_progress" ? "text-fg" : "text-muted")}>
                {t.status === "completed" ? <CircleCheck className="mt-px size-3.5 shrink-0 text-ok" /> : t.status === "in_progress" ? <CircleDot className="mt-px size-3.5 shrink-0 text-accent" /> : <Circle className="mt-px size-3.5 shrink-0" />}
                <span>{t.content}</span>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

function TurnEnd({ item }: { item: Extract<Item, { kind: "end" }> }) {
  if (item.end === "error") {
    return <div className="rounded-md border border-danger/30 bg-danger/10 px-3 py-2 text-[12px] text-danger">{item.error ?? "Something went wrong."}</div>;
  }
  const parts = [
    item.end === "stopped" ? "Stopped" : item.end === "stepLimit" ? "Paused after many steps. Say “continue” to keep going (set “Steps per turn” in the connection’s settings)" : null,
    item.elapsedMs ? `Took ${fmtDuration(item.elapsedMs)}` : null,
    item.tokens ? `${fmtTokens(item.tokens)} tokens` : null,
  ].filter(Boolean);
  if (!parts.length) return null;
  return <div className="border-b border-line/60 pb-3 text-[11px] text-faint">{parts.join(" · ")}</div>;
}

/** Files this chat changed, with a shortcut to the Diff view (like Zed's edits bar). */
/** Files the agent changed that are still changed in the project: the ones Review shows. */
function EditedFiles({ items, tabId, cwd, onReview }: { items: Item[]; tabId: string; cwd: string; onReview: () => void }) {
  const git = useClaude((s) => s.tabs[tabId]?.git ?? null);
  // on an SSH host: the folder as the host resolved it (`~` becomes /home/me)
  const base = useAgent((s) => s.chats[tabId]?.context?.hostFolder) ?? cwd;
  const files = useMemo(() => stillChanged(editedFiles(items), git, base), [items, git, base]);
  if (!files.length) return null;
  const plus = files.reduce((n, [, f]) => n + f.plus, 0);
  const minus = files.reduce((n, [, f]) => n + f.minus, 0);
  return (
    <div className="mx-auto mt-2 w-full max-w-[780px] px-5">
      <div className="flex items-center gap-2 rounded-xl border border-line bg-panel/70 px-3 py-1.5 text-[12px]">
        <FilePen className="size-3.5 text-muted" />
        <span className="text-fg">{files.length} file{files.length === 1 ? "" : "s"} changed</span>
        <span className="font-mono text-[11px]"><span className="text-ok">+{plus}</span> <span className="text-danger">−{minus}</span></span>
        <span className="min-w-0 truncate text-faint" title={files.map(([p]) => p).join("\n")}>{files.map(([p]) => basename(p)).join(", ")}</span>
        <Button size="sm" variant="ghost" className="ml-auto" onClick={onReview}><GitCompare className="size-3.5" />Review</Button>
      </div>
    </div>
  );
}

/** How full the context window is (ring + %), with the details on click. */
function ContextMeter({ tabId, models, open, setOpen, hint }: { tabId: string; models: AgentModel[]; open: boolean; setOpen: (open: boolean) => void; hint: string }) {
  const chat = useAgent((s) => s.chats[tabId])!;
  const win = contextWindow(chat.model, models);
  const used = chat.contextTokens;
  const pct = Math.min(100, Math.round((used / win.tokens) * 100));
  const tone = pct >= 85 ? "text-danger" : pct >= 60 ? "text-warn" : "text-muted";
  const r = 6, circ = 2 * Math.PI * r;
  const ctx = chat.context;
  const mcpTools = ctx?.mcp.reduce((n, m) => n + m.tools, 0) ?? 0;
  const u = chat.usage;
  const rate = u.input_tokens ? Math.round((u.cache_read_tokens / u.input_tokens) * 100) : 0;
  const Row = ({ label, children }: { label: string; children: ReactNode }) => (
    <div className="flex justify-between gap-6"><span className="text-muted">{label}</span><span className="text-right text-fg">{children}</span></div>
  );
  return (
    <span className="relative">
      <button onClick={() => setOpen(!open)} title={`Context used: click for details${hint ? `\n${hint}` : ""}`} className={clsx("flex h-7 items-center gap-1.5 rounded-full px-2 hover:bg-hover", tone)}>
        <svg viewBox="0 0 16 16" className="size-3.5 -rotate-90">
          <circle cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeOpacity="0.25" strokeWidth="2.2" />
          <circle cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeDasharray={`${(circ * pct) / 100} ${circ}`} />
        </svg>
        {used ? `${pct}%` : "0%"}
      </button>
      {open && (
        <>
          <div className="fixed inset-0 z-20" onMouseDown={() => setOpen(false)} />
          <div className="absolute right-0 bottom-9 z-30 w-72 rounded-lg border border-line bg-panel p-3 text-[12px] shadow-2xl">
            <div className="mb-2 font-medium text-fg">Context</div>
            <div className="mb-1.5 h-1.5 overflow-hidden rounded-full bg-hover">
              <div className={clsx("h-full rounded-full", pct >= 85 ? "bg-danger" : pct >= 60 ? "bg-warn" : "bg-accent")} style={{ width: `${Math.max(pct, used ? 2 : 0)}%` }} />
            </div>
            <div className="mb-3 text-[11.5px] text-muted">
              {fmtTokens(used)} of {win.exact ? "" : "~"}{fmtTokens(win.tokens)} tokens used ({pct}%){win.exact ? "" : ". Window size is a guess for this model"}.
              {" The conversation is summarized automatically at 80% or earlier; /compact does it now."}
            </div>
            <div className="flex flex-col gap-1">
              <Row label="Model">{chat.model}</Row>
              <Row label="This session">{fmtTokens(u.input_tokens)} in · {fmtTokens(u.output_tokens)} out</Row>
              <Row label="From cache">{fmtTokens(u.cache_read_tokens)} ({rate}%)</Row>
              <Row label="Rules">{ctx?.rules.length ? <span title={ctx.rules.join("\n")}>{ctx.rules.length} file{ctx.rules.length === 1 ? "" : "s"}</span> : "none"}</Row>
              <Row label="Skills">{ctx?.skills.length ? <span title={ctx.skills.join("\n")}>{ctx.skills.length}</span> : "none"}</Row>
              <Row label="Connections">{ctx?.connections?.length ? <span title={ctx.connections.join("\n")}>{ctx.connections.length}</span> : "none"}</Row>
              <Row label="MCP">{ctx?.mcpLoading ? "connecting…" : ctx?.mcp.length ? <span title={ctx.mcp.map((m) => `${m.name}: ${m.tools} tools`).join("\n")}>{ctx.mcp.length} server{ctx.mcp.length === 1 ? "" : "s"} · {mcpTools} tools</span> : "none"}</Row>
            </div>
            {!!ctx?.notices.length && (
              <div className="mt-2.5 flex flex-col gap-1.5 border-t border-line pt-2.5 text-[11.5px] text-warn">
                {ctx.notices.map((n) => <div key={n} className="flex items-start gap-1.5"><TriangleAlert className="mt-0.5 size-3 shrink-0" />{n}</div>)}
              </div>
            )}
          </div>
        </>
      )}
    </span>
  );
}

const SHORTCUTS = [
  "Enter: send  ·  Shift+Enter: new line",
  "Esc: deny what waits for your OK, else stop the agent",
  "Esc Esc (nothing written): go back to an earlier message",
  "Shift+Tab: Plan, Ask first, Auto-edit",
  "↑ / ↓: messages you sent",
  "@: name a file or folder, and the agent gets what's in it",
  "! first: run a command in this folder yourself; the agent sees its output with your next message",
  "1 – 9: pick an answer; 1 / 2 / 3: Allow, Always allow, Deny",
  IS_MAC ? "Tabs: ⌘W close · ⇧⌘T reopen · ⇧⌘J next that needs you · ⇧⌘[ / ⇧⌘] or ⌃Tab previous / next · ⌘1 – ⌘9"
    : "Tabs: Ctrl+W close · Ctrl+Shift+T reopen · Ctrl+Shift+J next that needs you · Ctrl+Tab / Ctrl+Shift+Tab next / previous · Ctrl+1 – 9",
];
const SHORTCUT_TEXT = SHORTCUTS.join("\n");

/** Rows of the `@` list. */
const FILES_SHOWN = 50;
type Listed = { path: string; hits: number[] };

/** What `@` can name in the chat's folder: asked for again each time a mention starts (the agent may
 *  have made files), with the last list shown meanwhile. */
function useFiles(sessionId: string | null, wanted: boolean) {
  const [list, setList] = useState<{ files: string[]; truncated: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => { setList(null); setError(null); }, [sessionId]);
  useEffect(() => {
    if (!wanted || !sessionId) return;
    let live = true;
    api.agentFiles(sessionId).then((l) => { if (live) { setList(l); setError(null); } }, (e) => live && setError(String(e)));
    return () => { live = false; };
  }, [sessionId, wanted]);
  return { list, error };
}

function findFiles(files: string[], query: string): Listed[] {
  const q = query.toLowerCase().replace(/^\.\//, "");
  // nothing typed: what's at the top of the folder
  if (!q) return files.filter((f) => !f.slice(0, -1).includes("/")).slice(0, FILES_SHOWN).map((path) => ({ path, hits: [] }));
  const found: (Listed & { score: number })[] = [];
  for (const path of files) {
    // (a folder by its name, without the / it ends with)
    const m = fuzzy(q, q.endsWith("/") ? path : path.replace(/\/$/, ""));
    if (m) found.push({ path, hits: m.hits, score: m.score });
  }
  return found.sort((a, b) => b.score - a.score || a.path.length - b.path.length).slice(0, FILES_SHOWN);
}

function Composer({ tabId, cwd, visible, provider, onPermissions, onRewind }: { tabId: string; cwd: string; visible: boolean; provider: AiProvider; onPermissions: () => void; onRewind: () => void }) {
  const chat = useAgent((s) => s.chats[tabId])!;
  const [text, setText] = useState("");
  // ↑ / ↓: where in the history (null = the message being written), and that message meanwhile
  const [recall, setRecall] = useState<{ at: number; draft: string } | null>(null);
  const [models, setModels] = useState<AgentModel[]>([]);
  useEffect(() => { void connectionModels(provider).then(setModels); }, [provider]);
  const box = useRef<HTMLTextAreaElement>(null);
  // the mode Shift+Tab went to, shown for a moment
  const [switched, setSwitched] = useState<AgentPolicy | null>(null);
  useEffect(() => {
    if (!switched) return;
    const t = setTimeout(() => setSwitched(null), 2_000);
    return () => clearTimeout(t);
  }, [switched]);
  const now = POLICIES.find((p) => p.id === switched);
  const sandboxed = useSandbox((s) => s.available) === true;
  // the model and thinking level the running turn started with: a change counts after it
  const [running, setRunning] = useState<{ model: string; effort: Effort } | null>(null);
  if (chat.busy !== !!running) setRunning(chat.busy ? { model: chat.model, effort: chat.effort } : null);
  const later = running ? [chat.model !== running.model && "model", chat.effort !== running.effort && "thinking level"].filter(Boolean).join(" and ") : "";
  // `/…`: DevCat's commands, and the folder's commands and skills (a ghost chat has none, nor has a
  // chat on an SSH host)
  const ghost = !!chat.context?.ghost;
  const [theirs, setTheirs] = useState<SlashCommand[]>([]);
  useEffect(() => {
    if (ghost || isRemote(cwd)) return void setTheirs([]);
    let live = true;
    void api.agentCommands(cwd).then((c) => { if (live) setTheirs(c); }, () => {});
    return () => { live = false; };
  }, [cwd, ghost]);
  const commands = useMemo(() => allCommands(theirs, ghost), [theirs, ghost]);
  const [dialog, setDialog] = useState<{ kind: "model" | "resume" | "cost" | "help"; typed?: string } | null>(null);
  const closeDialog = useCallback(() => {
    setDialog(null);
    box.current?.focus({ preventScroll: true });
  }, []);
  const [meter, setMeter] = useState(false);
  // why a command didn't run, or what it did: until the next key
  const [notice, setNotice] = useState<string | null>(null);
  /** Run a command of the chat's window. */
  const run = (name: string, args: string) => {
    switch (name) {
      case "clear": return void clearChat(tabId);
      case "resume": return setDialog({ kind: "resume" });
      case "rewind": return chat.items.some((i) => i.kind === "user" && !i.queued && i.text) ? onRewind() : setNotice("You haven't sent a message in this chat yet.");
      case "context": return setMeter(true);
      case "cost": return setDialog({ kind: "cost" });
      case "permissions": return onPermissions();
      case "memory": return openMemory("memories", cwd);
      case "help": return setDialog({ kind: "help" });
      case "model": {
        // (a provider that doesn't list its models takes any name)
        const id = args && (models.length ? findModel(args, models.map((m) => m.id)) : args);
        if (id) {
          setModel(tabId, id);
          return setNotice(`Model: ${id}${chat.busy ? ", after this turn" : ""}`);
        }
        if (!models.length) return setNotice("This connection doesn't list its models: write /model and the model's name.");
        return setDialog({ kind: "model", typed: args });
      }
    }
  };
  const [pick, setPick] = useState(0);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const slash = /^\/(\S*)$/.exec(text);
  // (not while stepping through what was sent: ↑ / ↓ keep doing that)
  const shellsRunning = useRunningShells(tabId);
  const stopMenu = useContextMenu();
  // `!command`: the chat box is a shell for this one message. No message can wait for one that runs
  const ownCommand = chat.busy && chat.items.some((i) => i.kind === "tool" && i.mine && (i.status === "pending" || i.status === "running" || i.status === "approval"));
  const shell = shellCommand(text);
  // `@path`: where the cursor is decides which one is being written
  const [caret, setCaret] = useState(0);
  const at = useMemo(() => (ghost || shell !== null || recall || dismissed === text ? null : mentionAt(text, caret)), [ghost, shell, recall, dismissed, text, caret]);
  const { list: files, error: filesError } = useFiles(chat.sessionId, !!at);
  const found = useMemo(() => (at && files ? findFiles(files.files, at.query) : []), [files, at]);
  const fileRow = Math.min(pick, found.length - 1);
  const filebox = useRef<HTMLDivElement>(null);
  useEffect(() => { filebox.current?.children[fileRow]?.scrollIntoView({ block: "nearest" }); }, [fileRow]);
  const pickFile = (path: string) => {
    if (!at) return;
    // a folder leaves the cursor at its end, to type on into it
    const put = mention(path) + (path.endsWith("/") ? "" : " ");
    const next = text.slice(0, at.start) + put + text.slice(caret);
    setText(next);
    setPick(0);
    setDismissed(next);
    const end = at.start + put.length;
    setCaret(end);
    requestAnimationFrame(() => { box.current?.focus(); box.current?.setSelectionRange(end, end); });
  };
  const matches = slash && dismissed !== text && !recall ? commands.filter((c) => c.name.startsWith(slash[1])) : [];
  const picked = Math.min(pick, matches.length - 1);
  const listbox = useRef<HTMLDivElement>(null);
  useEffect(() => { listbox.current?.children[picked]?.scrollIntoView({ block: "nearest" }); }, [picked]);
  const complete = (c: SlashCommand) => {
    // the window's own: right away
    if (c.own?.kind === "window") return void submit(`/${c.name}`);
    setText(`/${c.name} `);
    setPick(0);
    box.current?.focus();
  };

  useEffect(() => { if (visible) box.current?.focus({ preventScroll: true }); }, [visible]);
  // grow with the text, up to about ten lines
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
  }, [text]);

  // what it didn't read (it was stopped) comes back here. As text: it's no `!command`, and what a
  // phone or a chat app sent names no files (`held`: those names, until the box is emptied or sent)
  const held = useRef(new Set<string>());
  useEffect(() => {
    if (!chat.draft) return;
    const d = chat.draft;
    if (chat.draftElsewhere) {
      for (const name of namedIn(chat.draftElsewhere)) held.current.add(name);
      setNotice("A message sent from elsewhere came back unread. It's plain text here: a ! runs nothing, and an @ sends no file.");
    }
    // the whole box as text: added under a `!command` of yours, it would run as part of it
    setText((t) => asText(t.trim() ? `${t}\n\n${d}` : d));
    clearDraft(tabId);
  }, [chat.draft, chat.draftElsewhere, tabId]);

  // while it works too: the message goes in before its next step, as in Claude Code
  const submit = async (t = text) => {
    if (!t.trim() && !chat.attachments.length) return;
    if (ownCommand) return setNotice("Your command is still running: send this when it's done, or stop it (Esc).");
    const command = shellCommand(t);
    if (command !== null) {
      if (!command) return setNotice("Type a command after the !");
      if (chat.busy) return setNotice("Your command can't run while the agent works. Stop it (Esc) or wait until it's done.");
      setNotice(null);
      setText("");
      setRecall(null);
      if (!(await runCommand(tabId, command))) setText(t);
      else if (!ghost) remember(cwd, t);
      return;
    }
    // DevCat's own commands are never sent to the model
    const what = whatToDo(t, commands, { busy: chat.busy, ghost });
    if ("refuse" in what) return setNotice(what.refuse);
    setNotice(null);
    setText("");
    setRecall(null);
    if ("run" in what) return run(what.run, what.args);
    // a ghost chat's messages aren't kept for ↑ either
    const known = new Set(files?.files);
    // (a name the list doesn't have may be a new file: the backend leaves out what isn't there)
    const mentions = ghost ? [] : mentionsIn(t, without(held.current, (p) => known.has(p) || !/[.,;:!?)\]}'’”]$/.test(p)));
    if (await send(tabId, t, mentions)) {
      held.current.clear();
      // (history is trimmed: a ` !…` sent as text would come back from ↑ as a command)
      if (!chat.context?.ghost && shellCommand(t.trim()) === null) remember(cwd, t);
    } else setText(t);
  };
  /** Step through what was sent in this folder; false when there's nowhere to go. */
  const step = (back: boolean, el: HTMLTextAreaElement) => {
    // (a `!` message in the chat may be from a phone or a bot: ↑ must not bring it back as a command)
    const own = chat.items.flatMap((i) => (i.kind === "user" && !i.queued && shellCommand(i.text) === null ? [i.text] : []));
    const list = chat.context?.ghost ? own : historyFor(cwd, own);
    const at = recall?.at ?? list.length;
    const next = back ? at - 1 : at + 1;
    if (next < 0 || (!recall && !back)) return false;
    if (next >= list.length) {
      setText(recall?.draft ?? "");
      setRecall(null);
    } else {
      setText(list[next]);
      setRecall({ at: next, draft: recall?.draft ?? text });
    }
    // the cursor at the end, as in a shell
    requestAnimationFrame(() => el.setSelectionRange(el.value.length, el.value.length));
    return true;
  };
  const onKey = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (composing(e.nativeEvent)) return;
    // the next permission mode, also with the command list open
    if (e.key === "Tab" && e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      if (e.repeat) return;
      const next = nextPolicy(chat.policy);
      setPolicy(tabId, next);
      setSwitched(next);
      return;
    }
    // the list of files, the same way
    if (at && found.length) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        return setPick((fileRow + (e.key === "ArrowDown" ? 1 : found.length - 1)) % found.length);
      }
      // Enter on a path typed out in full sends the message
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey && !found.some((f) => f.path.replace(/\/$/, "") === at.query.replace(/\/$/, "")))) {
        e.preventDefault();
        return pickFile(found[fileRow].path);
      }
    }
    if (at && e.key === "Escape") {
      e.preventDefault();
      return setDismissed(text);
    }
    // the command list: ↑ / ↓ choose, Tab or Enter take it, Esc closes it
    if (matches.length) {
      const at = picked;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        setPick((at + (e.key === "ArrowDown" ? 1 : matches.length - 1)) % matches.length);
        return;
      }
      if (e.key === "Escape") {
        e.preventDefault();
        setDismissed(text);
        return;
      }
      // Enter on a name typed out in full sends it (also one that starts another's name)
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && !matches.some((m) => text === `/${m.name}`))) {
        e.preventDefault();
        complete(matches[at]);
        return;
      }
    }
    // ↑ on the first line goes back through what you sent here, ↓ on the last line forward
    if ((e.key === "ArrowUp" || e.key === "ArrowDown") && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
      const el = e.currentTarget;
      if (el.selectionStart !== el.selectionEnd) return;
      const edge = e.key === "ArrowUp" ? !el.value.slice(0, el.selectionStart).includes("\n") : !el.value.slice(el.selectionEnd).includes("\n");
      if (edge && step(e.key === "ArrowUp", el)) e.preventDefault();
      return;
    }
    if (e.key !== "Enter") return;
    // Shift+Enter makes a new line by itself; Ctrl+Enter and Alt+Enter do too, here
    if (e.ctrlKey || e.altKey || e.metaKey) {
      e.preventDefault();
      document.execCommand("insertText", false, "\n");
      return;
    }
    if (!e.shiftKey) {
      e.preventDefault();
      void submit();
    }
  };
  const tokens = chat.usage.input_tokens + chat.usage.output_tokens;
  const cacheRate = chat.usage.input_tokens ? Math.round((chat.usage.cache_read_tokens / chat.usage.input_tokens) * 100) : null;
  const price = models.find((m) => m.id === chat.model)?.price ?? null;
  const cost = tokens > 0 ? chatCost(chat.usage, price) : null;
  // the context meter's tooltip: what came from the cache, and roughly what the chat cost
  const spent = [
    tokens > 0 && cacheRate !== null && cacheRate > 0 ? `${cacheRate}% of this chat's input was read from the provider's cache` : "",
    cost !== null && price ? `≈${fmtCost(cost)}, estimated at ${chat.model}'s list price: $${price.input.toFixed(2)} in, $${price.output.toFixed(2)} out${price.cacheRead !== null ? `, $${price.cacheRead.toFixed(2)} cached` : ""} per million tokens (OpenRouter's catalog when the provider doesn't say)` : "",
  ].filter(Boolean).join("\n");
  const policy = POLICIES.find((p) => p.id === chat.policy)!;
  const PolicyIcon = chat.policy === "bypass" ? ShieldOff : chat.policy === "auto-edit" ? ShieldCheck : chat.policy === "plan" ? ClipboardList : Shield;
  // plan mode, after an answer in a chat without a plan card (a model that doesn't call plan_ready,
  // or a job's or chat app's chat, where it isn't offered): start in one click
  const last = chat.items[chat.items.length - 1];
  const planReady = chat.policy === "plan" && !chat.busy && last?.kind === "end" && last.end === "answered"
    && !chat.items.some((i) => i.kind === "tool" && i.name === PLAN_READY && i.status === "done");
  const startPlan = (p: "ask" | "auto-edit") => {
    setPolicy(tabId, p);
    void send(tabId, "Go ahead with the plan.");
  };
  return (
    <div className="mx-auto w-full max-w-[780px] px-5 pt-2 pb-3">
      {planReady && (
        <div className="mb-2 flex flex-wrap items-center gap-2 rounded-lg border border-accent/40 bg-accent/5 px-3 py-2 text-[12.5px]">
          <ClipboardList className="size-4 shrink-0 text-accent" />
          <span className="text-fg">Start with this plan?</span>
          <Button size="sm" variant="primary" onClick={() => startPlan("ask")}>Start, ask first</Button>
          <Button size="sm" onClick={() => startPlan("auto-edit")}>Start, auto-edit</Button>
          <span className="text-faint">or keep chatting to change it</span>
        </div>
      )}
      <ShellsBar tabId={tabId} />
      <div role="status" className={clsx("flex flex-wrap justify-center gap-1.5 text-[12px] text-muted", (now || later || notice) && "mb-1.5")}>
        {notice && <span className="rounded-full border border-line bg-raised px-3 py-0.5 text-fg">{notice}</span>}
        {now && <span className="rounded-full border border-line bg-raised px-3 py-0.5"><span className="font-medium text-fg">{now.label}</span> · {now.hint}</span>}
        {later && <span className="rounded-full border border-line bg-raised px-3 py-0.5">The new {later} counts after this turn</span>}
      </div>
      <div className={clsx("rounded-2xl border bg-panel transition-[border-color,box-shadow]", shell !== null
        ? "border-ok/70 shadow-[0_0_0_3px_color-mix(in_srgb,var(--color-ok)_16%,transparent)]"
        : "border-line shadow-[0_6px_24px_rgba(0,0,0,0.25)] focus-within:border-accent/60 focus-within:shadow-[0_0_0_3px_color-mix(in_srgb,var(--color-accent)_14%,transparent)]")}>
        {shell !== null && (
          <div role="status" className="flex items-center gap-1.5 border-b border-ok/30 px-4 py-1.5 text-[12px] text-ok">
            <SquareTerminal className="size-3.5 shrink-0" /><span className="font-medium">Shell mode</span>
            <span className="min-w-0 truncate text-muted">Enter runs this {ghost ? "in this chat's scratch folder" : `in ${basename(cwd)}`}{chat.context?.host ? ` on ${chat.context.host}` : ""}{chat.sandbox && !isRemote(cwd) && sandboxed ? ", in the sandbox" : ""}. The agent sees the output with your next message.</span>
          </div>
        )}
        {chat.attachments.length > 0 && (
          <div className="flex flex-wrap gap-1.5 px-3 pt-3">
            {chat.attachments.map((p) => <AttachmentChip key={p} path={p} onRemove={() => unattach(tabId, p)} />)}
          </div>
        )}
        {at && (found.length > 0 ? (
          <div ref={filebox} role="listbox" aria-label="Files" className="flex max-h-[min(40vh,300px)] flex-col gap-0.5 overflow-y-auto border-b border-line px-1.5 py-1.5">
            {found.map((f, n) => {
              const folder = f.path.endsWith("/"), whole = folder ? f.path.slice(0, -1) : f.path;
              const cut = whole.lastIndexOf("/") + 1, hits = new Set(f.hits);
              return (
                <button key={f.path} role="option" aria-selected={n === fileRow} onMouseDown={(e) => { e.preventDefault(); pickFile(f.path); }}
                  className={clsx("flex min-w-0 shrink-0 items-center gap-2 rounded-md px-2 py-1 text-left text-[12.5px]", n === fileRow ? "bg-hover" : "hover:bg-hover/60")}>
                  {folder ? <Folder className="size-4 shrink-0 text-muted" /> : <TypeIcon name={whole.slice(cut)} className="size-4 shrink-0" />}
                  <span className="shrink-0 text-fg"><Highlight text={whole.slice(cut) + (folder ? "/" : "")} from={cut} hits={hits} /></span>
                  <span className="min-w-0 truncate text-[11.5px] text-faint"><Highlight text={whole.slice(0, Math.max(cut - 1, 0))} from={0} hits={hits} /></span>
                </button>
              );
            })}
            {files?.truncated && <div className="px-2 py-1 text-[11.5px] text-warn">Only the first {files.files.length.toLocaleString()} files are searched.</div>}
          </div>
        ) : (!files || filesError) && (
          <div className="flex items-center gap-2 border-b border-line px-3.5 py-2 text-[12px] text-muted">{filesError ? `The files couldn't be listed: ${filesError}` : <><Spinner className="size-3.5" />Listing the files…</>}</div>
        ))}
        {matches.length > 0 && (
          <div ref={listbox} role="listbox" aria-label="Commands" className="flex max-h-[min(40vh,380px)] flex-col gap-0.5 overflow-y-auto border-b border-line px-1.5 py-1.5">
            {matches.map((c, n) => (
              <button key={c.name} role="option" aria-selected={n === picked} onMouseDown={(e) => { e.preventDefault(); complete(c); }}
                className={clsx("flex min-w-0 items-baseline gap-2 rounded-md px-2 py-1 text-left text-[12.5px]", n === picked ? "bg-hover text-fg" : "text-muted hover:bg-hover/60")}>
                <span className="shrink-0 font-mono text-fg">/{c.name}</span>
                {c.argumentHint && <span className="shrink-0 font-mono text-[11.5px] text-faint">{c.argumentHint}</span>}
                <span className="min-w-0 truncate">{c.skill ? `Skill · ${c.description}` : c.description}</span>
                {c.replaces && <span className="ml-auto shrink-0 text-[11.5px] text-faint" title={`DevCat has a /${c.name} too: yours runs`}>yours, instead of DevCat's</span>}
                {chat.busy && c.own?.idle && <span className="ml-auto shrink-0 text-[11.5px] text-faint">once it's done</span>}
              </button>
            ))}
          </div>
        )}
        <textarea
          ref={box}
          data-composer
          rows={2}
          value={text}
          onChange={(e) => { if (!e.target.value) held.current.clear(); setText(e.target.value); setCaret(e.target.selectionStart); setRecall(null); setPick(0); setNotice(null); }}
          onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
          onKeyDown={onKey}
          onPaste={(e) => {
            const files = [...e.clipboardData.files];
            if (files.length) { e.preventDefault(); void attach(tabId, files); }
          }}
          placeholder={ownCommand ? "Your command is running  ·  Esc to stop it" : chat.busy ? "Working… send a message and it reads it after its current step  ·  Esc to stop" : "Ask DevCat Agent to build, fix or explain something  ·  / commands  ·  @ files  ·  ! shell"}
          spellCheck={shell === null}
          className={clsx("block max-h-[240px] min-h-[52px] w-full resize-none border-0 bg-transparent px-4 pt-3.5 pb-1 leading-relaxed text-fg outline-none placeholder:text-faint focus-visible:outline-none", shell !== null ? "font-mono text-[13px]" : "text-[13.5px]")}
          // the composer's border shows focus; no second outline around the text box
          style={{ outline: "none", boxShadow: "none" }}
        />
        <div className="@container">
        {/* one row where it fits, else the row wraps: the model's name is never cut to make room */}
        <div className="flex flex-wrap items-center gap-1.5 px-2.5 pt-1 pb-2.5">
          <button title="Attach files (or drop them here, or paste an image)" aria-label="Attach files"
            onClick={async () => {
              const picked = await pickFiles({ multiple: true, title: "Attach files" }).catch(() => null);
              const list = Array.isArray(picked) ? picked : picked ? [picked] : [];
              if (list.length) void attach(tabId, list.map(String));
            }}
            className="flex size-7 items-center justify-center rounded-full text-muted hover:bg-hover hover:text-fg"><Paperclip className="size-3.5" /></button>
          <label title={policy.hint} className={clsx("relative flex h-7 shrink-0 cursor-pointer items-center gap-1.5 rounded-full border px-2.5 text-[12px] whitespace-nowrap transition-colors",
            chat.policy === "bypass" ? "border-warn/40 bg-warn/10 text-warn" : chat.policy === "plan" ? "border-accent/40 bg-accent/10 text-accent" : "border-line text-muted hover:border-faint hover:text-fg")}>
            <PolicyIcon className="size-3.5" />
            {policy.label}
            <ChevronDown className="size-3 opacity-60" />
            <select value={chat.policy} onChange={(e) => setPolicy(tabId, e.target.value as AgentPolicy)} className="absolute inset-0 cursor-pointer opacity-0" aria-label="Permission mode">
              {POLICIES.map((p) => <option key={p.id} value={p.id}>{p.label}: {p.hint}</option>)}
            </select>
          </label>
          {!isRemote(cwd) && <SandboxChip tabId={tabId} />}
          <EffortPicker tabId={tabId} off={!!provider.agent?.thinkingOff && provider.agent.protocol === "anthropic" && !alwaysThinks(chat.model)} />
          <label className="relative flex h-7 max-w-[240px] shrink-0 cursor-pointer items-center gap-1.5 rounded-full bg-hover/70 px-2.5 text-[12px] text-muted hover:text-fg"
            title={models.length ? `${chat.model}\nModel for the next messages (${chat.providerName})` : `${chat.providerName}: ${chat.model}`}>
            <Cpu className="size-3.5 shrink-0" /><span className="truncate">{chat.model}</span>
            {models.length > 0 && <ChevronDown className="size-3 shrink-0 opacity-60" />}
            {models.length > 0 && (
              <select value={chat.model} onChange={(e) => setModel(tabId, e.target.value)} className="absolute inset-0 cursor-pointer opacity-0" aria-label="Model">
                {!models.some((m) => m.id === chat.model) && <option value={chat.model}>{chat.model}</option>}
                {models.map((m) => <option key={m.id} value={m.id}>{m.id}{m.context ? ` · ${fmtTokens(m.context)}` : ""}</option>)}
              </select>
            )}
          </label>
          <div className="ml-auto flex shrink-0 items-center gap-1.5">
          <span className="flex items-center gap-2 text-[11px] whitespace-nowrap text-faint">
            <button type="button" title={`${SHORTCUT_TEXT}\n\nClick for the commands too`} aria-label={`Commands and keyboard shortcuts. ${SHORTCUT_TEXT}`} onClick={() => setDialog({ kind: "help" })} className="flex size-5 items-center justify-center rounded-full hover:bg-hover hover:text-fg"><CircleHelp className="size-3.5" /></button>
            <ContextMeter tabId={tabId} models={models} open={meter} setOpen={setMeter} hint={spent} />
          </span>
          {chat.busy && (
            <button onClick={(e) => {
              if (!shellsRunning) return stop(tabId);
              // (from the keyboard there's no pointer: at the button)
              const r = e.currentTarget.getBoundingClientRect();
              stopMenu.show({ clientX: r.left, clientY: r.top - 72 }, [
                { label: "Stop the agent", onClick: () => stop(tabId) },
                { label: `Stop the agent and its ${shellsRunning === 1 ? "background command" : `${shellsRunning} background commands`}`, onClick: () => stop(tabId, true) },
              ]);
            }} aria-label="Stop" aria-haspopup={shellsRunning ? "menu" : undefined} title={shellsRunning ? "Stop the agent (Esc), or its background commands too" : "Stop (Esc)"} className="solid flex size-8 items-center justify-center rounded-full bg-fg text-app transition hover:opacity-85"><Square className="size-3 fill-current" /></button>
          )}
          {(!chat.busy || text.trim() || chat.attachments.length > 0) && (
            <button onClick={() => void submit()} disabled={!text.trim() && !chat.attachments.length} aria-label={shell !== null ? "Run the command" : "Send"} title={shell !== null ? "Run this command (Enter)" : chat.busy ? "Send now: it reads it after its current step (Enter)" : "Send (Enter) · new line: Shift+Enter or Ctrl+Enter"}
              className="flex size-8 items-center justify-center rounded-full bg-accent text-accent-fg transition hover:brightness-110 disabled:bg-hover disabled:text-faint">{shell !== null ? <SquareTerminal className="size-4" /> : <ArrowUp className="size-4" />}</button>
          )}
          </div>
        </div>
        </div>
      </div>
      {stopMenu.element}
      {dialog?.kind === "model" && <ModelDialog tabId={tabId} models={models} typed={dialog.typed ?? ""} onClose={closeDialog} />}
      {dialog?.kind === "resume" && <ResumeDialog tabId={tabId} cwd={cwd} onClose={closeDialog} />}
      {dialog?.kind === "cost" && <CostDialog tabId={tabId} models={models} onClose={closeDialog} />}
      {dialog?.kind === "help" && <HelpDialog commands={commands} shortcuts={SHORTCUTS} onClose={closeDialog} />}
    </div>
  );
}
