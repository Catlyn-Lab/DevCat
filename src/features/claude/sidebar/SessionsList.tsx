// Past sessions of every coding agent for the workspace folder (ai/history.rs), newest first, with a
// filter per agent. Also another computer's (Computers).
import { homeDir, join } from "@tauri-apps/api/path";
import clsx from "clsx";
import { AlertTriangle, Bot as BotIcon, ClipboardCopy, Copy, FileText, Gauge, GitBranch, MessageSquare, MessageSquareText, MoreHorizontal, Pencil, Plus, SquareArrowOutUpRight, X } from "lucide-react";
import { memo, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { toast } from "sonner";
import { Select, Spinner } from "../../../components/ui";
import { api } from "../../../lib/api";
import { isRemote } from "../../../lib/remotePath";
import type { AiConversation, AiKind, AiProvider, AiSession, AiSessions } from "../../../lib/types";
import { useTabs } from "../../../store/tabs";
import { useContextMenu, type MenuItem } from "../../connections/ContextMenu";
import { copyText, relTime, revealPath } from "../../files/format";
import { renameChat } from "../../agent/store";
import { ConversationDialog } from "../ConversationDialog";
import { copyConversation, handOver, loadConversation } from "../conversation";
import { connectionFor, filterSessions, kindsOf, resumeCommand, shownNotes } from "../history";
import { chatTabTitle, claudeTabKey, openClaudeWorkspace } from "../open";
import { KINDS, openManageProviders, useProviders } from "../providers";
import { useClaude } from "../store";
import { contextHint, fmtTokens, LARGE_CONTEXT } from "../util";

/** ~/.claude/projects/<cwd with every non-alphanumeric char replaced by "-">/<id>.jsonl */
async function transcriptPath(cwd: string, id: string): Promise<string> {
  return join(await homeDir(), ".claude", "projects", cwd.replace(/[^a-zA-Z0-9]/g, "-"), `${id}.jsonl`);
}

function fmtCost(c?: number | null): string | null {
  if (c == null || c <= 0) return null;
  return c < 0.01 ? "<$0.01" : `$${c.toFixed(c < 10 ? 2 : 0)}`;
}

/** Another computer's sessions (Computers): how one opens, and which run there now. */
export interface SessionsElsewhere {
  /** The computer. */
  id: string;
  name: string;
  /** Its AI connections. */
  providers: AiProvider[];
  /** Why this session can't go on from here; null: `onOpen` opens it. */
  blocked: (s: AiSession) => string | null;
  onOpen: (s: AiSession) => void;
  /** The session runs in a terminal there: what to say about it ("running", "needs you"). */
  running: (id: string) => string | null;
  load: (s: AiSession) => Promise<AiConversation>;
}

export function SessionsList({ cwd, sessions, notes, error, loading, query, setQuery, kind, setKind, now, onRenamed, elsewhere }: {
  cwd: string;
  sessions: AiSession[] | null;
  notes: AiSessions["notes"];
  error: string | null;
  loading: boolean;
  query: string;
  setQuery: (q: string) => void;
  /** The agent whose sessions show; null: all. */
  kind: AiKind | null;
  setKind: (k: AiKind | null) => void;
  now: number;
  onRenamed?: (s: AiSession, title: string) => void;
  elsewhere?: SessionsElsewhere;
}) {
  const menu = useContextMenu();
  const activeId = useTabs((s) => s.activeId);
  const own = useProviders((s) => s.providers);
  const selectedId = useProviders((s) => s.selectedId);
  const providers = elsewhere?.providers ?? own;
  const [reading, setReading] = useState<{ s: AiSession; note: string | null } | null>(null);
  // Rename…: the name turns into a field (Enter / click away saves, Esc cancels, empty = Claude's own title)
  const [editing, setEditing] = useState<string | null>(null);
  const cancelled = useRef(false);
  const rename = async (s: AiSession, value: string) => {
    setEditing(null);
    const name = value.trim().split(/\s+/).join(" ");
    if (cancelled.current || name === s.title) return;
    try {
      if (s.kind === "agent") {
        if (!name) return;
        await renameChat(s.id, name);
        onRenamed?.(s, name);
        return;
      }
      const title = await api.claudeRename(cwd, s.id, name);
      onRenamed?.(s, title);
      // its open tab takes the new name too (a new chat learns its session once it has one)
      const tabs = useTabs.getState();
      const running = useClaude.getState().tabs;
      for (const t of tabs.tabs) {
        if (t.type === "claude" && (t.sessionId === s.id || running[t.id]?.sessionId === s.id)) tabs.update(t.id, { title: chatTabTitle(t.cwd, title) } as never);
      }
    } catch (e) {
      toast.error(`Couldn't rename the session: ${String(e)}`);
    }
  };

  const kinds = useMemo(() => kindsOf(sessions ?? []), [sessions]);
  // the filter stays when a folder has none of that agent: the list says so and "All" is there
  const filters = kind && !kinds.includes(kind) ? [...kinds, kind] : kinds;
  const filtered = useMemo(() => filterSessions(sessions ?? [], kind, query), [sessions, kind, query]);
  const said = useMemo(() => shownNotes(notes, providers, kind), [notes, providers, kind]);

  /** Why a session can only be read; null: it opens. */
  const blocked = (s: AiSession): string | null => {
    if (elsewhere) return elsewhere.blocked(s);
    if (s.kind !== "agent" && !s.resume.length) return `${KINDS[s.kind].label} can't go on with one past session. You can read and copy it here.`;
    return connectionFor(s, providers, selectedId) ? null : `DevCat has no ${KINDS[s.kind].label} connection to go on with this session. Add one under AI connections. You can read and copy it here.`;
  };
  const load = (s: AiSession) => (elsewhere ? elsewhere.load(s) : loadConversation({ cwd }, s));
  const open = (s: AiSession) => {
    const why = blocked(s);
    if (why) { setReading({ s, note: why }); return; }
    if (elsewhere) { elsewhere.onOpen(s); return; }
    const p = connectionFor(s, providers, selectedId)!;
    openClaudeWorkspace(cwd, { sessionId: s.id, title: s.title, providerId: p.id, resume: s.kind === "claude" || s.kind === "agent" ? null : s.resume });
  };

  const showMenu = (e: MouseEvent | { clientX: number; clientY: number }, s: AiSession) => {
    // A session on an SSH host or another computer lives in that one's files: nothing to rename or reveal here.
    const remote = isRemote(cwd) || !!elsewhere;
    const why = blocked(s);
    const command = resumeCommand(s, KINDS[s.kind].program);
    const items: MenuItem[] = [
      { label: why ? "Show conversation" : "Open", icon: <SquareArrowOutUpRight className="size-3.5" />, onClick: () => open(s) },
      ...(why ? [] : [{ label: "Show conversation", icon: <MessageSquareText className="size-3.5" />, onClick: () => setReading({ s, note: null }) }]),
      ...((s.kind === "claude" && !remote) || (s.kind === "agent" && !elsewhere) ? [{ label: "Rename…", icon: <Pencil className="size-3.5" />, onClick: () => { cancelled.current = false; setEditing(s.id); } }] : []),
      "separator",
      ...(isRemote(cwd) ? [] : [{ label: "Hand over to a bot…", icon: <BotIcon className="size-3.5" />, onClick: () => handOver({ cwd, computer: elsewhere?.id, computerName: elsewhere?.name }, s, () => load(s)) }]),
      { label: "Copy conversation", icon: <ClipboardCopy className="size-3.5" />, onClick: () => void copyConversation(() => load(s)) },
      ...(command ? [{ label: "Copy resume command", icon: <Copy className="size-3.5" />, onClick: () => void copyText(command) }] : []),
      { label: "Copy session id", icon: <Copy className="size-3.5" />, onClick: () => void copyText(s.id) },
      ...(remote || s.kind !== "claude" ? [] : [{
        label: "Reveal transcript file", icon: <FileText className="size-3.5" />,
        onClick: () => void transcriptPath(cwd, s.id).then(revealPath).catch((err) => toast.error(String(err))),
      }]),
      ...(!elsewhere && why && !connectionFor(s, providers, selectedId) && s.resume.length ? ["separator" as const, { label: `Add a ${KINDS[s.kind].label} connection…`, icon: <Plus className="size-3.5" />, onClick: () => openManageProviders("", s.kind) }] : []),
    ];
    menu.show(e, items);
  };

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const rows = Array.from(e.currentTarget.querySelectorAll<HTMLElement>("[data-session-row]"));
    const i = rows.indexOf(document.activeElement as HTMLElement);
    const next = rows[e.key === "ArrowDown" ? Math.min(rows.length - 1, i + 1) : Math.max(0, i - 1)];
    if (next) { e.preventDefault(); next.focus(); }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      {((sessions?.length ?? 0) > 6 || filters.length > 1) && (
        <div className="flex shrink-0 gap-1 px-2 pb-1">
          <div className="relative min-w-0 flex-1">
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Escape" && setQuery("")}
              placeholder="Title, prompt, branch"
              aria-label="Search sessions"
              title="Search by title, first or last prompt, git branch, or the start of a session id"
              spellCheck={false}
              className="h-5.5 w-full rounded border border-line bg-app px-2 pr-5 text-[12px] placeholder:text-faint focus:border-accent focus:outline-none"
            />
            {query && (
              <button className="absolute top-1/2 right-1 -translate-y-1/2 text-faint hover:text-fg" onClick={() => setQuery("")} aria-label="Clear search">
                <X className="size-3" />
              </button>
            )}
          </div>
          {filters.length > 1 && (
            <Select className="!h-5.5 w-28 shrink-0 !py-0 !pl-1.5 !text-[12px]" value={kind ?? ""} aria-label="Filter by agent" title="Show the sessions of one agent" onChange={(e) => setKind((e.target.value || null) as AiKind | null)}>
              <option value="">All agents</option>
              {filters.map((k) => <option key={k} value={k}>{KINDS[k].label}</option>)}
            </Select>
          )}
        </div>
      )}
      <div className="min-h-0 flex-1 overflow-y-auto pb-1" onKeyDown={onKey}>
        {error ? (
          <div className="flex items-start gap-1.5 px-3 py-1.5 text-[12px] text-danger/90" title={error}>
            <AlertTriangle className="mt-0.5 size-3 shrink-0" />
            <span className="line-clamp-3 break-words">{error}</span>
          </div>
        ) : sessions === null ? (
          loading && <div className="flex items-center gap-2 px-3 py-1.5 text-[12px] text-faint"><Spinner className="size-3" /> Loading sessions…</div>
        ) : filtered.length === 0 ? (
          <div className="px-3 py-1.5 text-[12px] text-faint italic">{query ? "No matching session" : kind ? `No ${KINDS[kind].label} sessions in this folder` : "No sessions yet in this folder"}
            {kind && !!sessions.length && <button type="button" className="mt-1 block text-accent not-italic hover:underline" onClick={() => setKind(null)}>Show all agents</button>}
          </div>
        ) : (
          filtered.map((s) => editing === s.id ? (
            <div key={`${s.kind}/${s.id}`} className="mx-1 px-1 py-1">
              <input
                autoFocus
                defaultValue={s.title}
                aria-label="Session name"
                placeholder={s.kind === "claude" ? "Claude's own title" : undefined}
                spellCheck={false}
                onFocus={(e) => e.currentTarget.select()}
                onKeyDown={(e) => {
                  e.stopPropagation();
                  if (e.key === "Enter") e.currentTarget.blur();
                  else if (e.key === "Escape") { cancelled.current = true; e.currentTarget.blur(); }
                }}
                onBlur={(e) => void rename(s, e.currentTarget.value)}
                className="h-6.5 w-full rounded border border-accent bg-app px-1.5 text-[13px] text-fg placeholder:text-faint focus:outline-none"
              />
            </div>
          ) : (
            <SessionRow key={`${s.kind}/${s.id}`} s={s} now={now} label={kinds.length > 1 || s.kind !== "claude"} readOnly={!!blocked(s)} active={!elsewhere && activeId === claudeTabKey(cwd, s.id)} running={elsewhere?.running(s.id) ?? null} onOpen={open} onMenu={showMenu} />
          ))
        )}
        {said.map((n) => (
          <div key={n.kind + n.why} className={clsx("px-3 py-1 text-[11px]", n.failed ? "text-warn" : "text-faint")}>{n.why}</div>
        ))}
      </div>
      {menu.element}
      {reading && (
        <ConversationDialog session={reading.s} cwd={elsewhere || isRemote(cwd) ? null : cwd} note={reading.note} load={() => load(reading.s)}
          onResume={reading.note ? undefined : () => open(reading.s)} onClose={() => setReading(null)} />
      )}
    </div>
  );
}

const SessionRow = memo(function SessionRow({ s, now, label, readOnly, active, running, onOpen, onMenu }: {
  s: AiSession;
  now: number;
  /** Say which agent's it is. */
  label: boolean;
  readOnly: boolean;
  active: boolean;
  running: string | null;
  onOpen: (s: AiSession) => void;
  onMenu: (e: MouseEvent | { clientX: number; clientY: number }, s: AiSession) => void;
}) {
  const cost = fmtCost(s.costUsd);
  // only where it matters: resuming a session with a large context costs that much on every step
  const context = s.contextTokens != null && s.contextTokens >= LARGE_CONTEXT / 2 ? s.contextTokens : null;
  const title = s.title.trim() || s.firstPrompt?.trim() || "(untitled session)";
  return (
    <div
      data-session-row
      tabIndex={0}
      className={clsx(
        "group relative mx-1 cursor-default rounded px-2 py-1 outline-none focus-visible:bg-hover",
        active ? "bg-accent/15" : "hover:bg-hover/70",
      )}
      title={`${title}\n${KINDS[s.kind].label} ${s.id}${s.lastPrompt ? `\nLast: ${s.lastPrompt.slice(0, 200)}` : ""}`}
      onClick={() => onOpen(s)}
      onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && onOpen(s)}
      onContextMenu={(e) => onMenu(e, s)}
    >
      <div className="truncate text-[13px] text-fg/90 group-focus-within:pr-6 group-hover:pr-6">{title}</div>
      {/* the right-click menu, where it can be seen */}
      <button
        type="button"
        title="Session actions"
        aria-label={`Actions for ${title}`}
        aria-haspopup="menu"
        onClick={(e) => {
          e.stopPropagation();
          const r = e.currentTarget.getBoundingClientRect();
          onMenu({ clientX: r.left, clientY: r.bottom + 2 }, s);
        }}
        className="absolute top-1 right-1 flex size-5 items-center justify-center rounded text-muted opacity-0 group-hover:opacity-100 hover:bg-raised hover:text-fg focus-visible:opacity-100"
      >
        <MoreHorizontal className="size-3.5" />
      </button>
      <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-faint">
        {running && <span className="inline-flex shrink-0 items-center gap-1 text-ok"><span className="size-1.5 rounded-full bg-current" />{running}</span>}
        {label && <span className="shrink-0 text-muted">{KINDS[s.kind].label}</span>}
        {readOnly && <span className="shrink-0" title="It can't be resumed here: click to read it">read only</span>}
        <span className="shrink-0">{relTime(s.updatedAt ?? s.createdAt, now)}</span>
        <span className="inline-flex shrink-0 items-center gap-0.5"><MessageSquare className="size-2.5" />{s.messageCount}</span>
        {s.gitBranch && (
          <span className="inline-flex min-w-0 items-center gap-0.5 truncate"><GitBranch className="size-2.5 shrink-0" /><span className="truncate">{s.gitBranch}</span></span>
        )}
        {context != null && (
          <span className={clsx("inline-flex shrink-0 items-center gap-0.5 tabular-nums", context >= LARGE_CONTEXT && "text-warn")} title={contextHint(context)}><Gauge className="size-2.5" />{fmtTokens(context)}</span>
        )}
        {cost && <span className="ml-auto shrink-0 font-mono">{cost}</span>}
      </div>
    </div>
  );
});
