// A Claude Code session's sub-agents on the phone: the row under its chat and the list it opens, and
// one agent's transcript as a read-only chat that follows it (the step cards are agentchat.tsx's).
// Nothing can be sent to an agent, or stopped, from here. Status rules: lib/subagents.ts.
import clsx from "clsx";
import { Ban, Bot, Check, ChevronRight, Clock } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { runHolds } from "../lib/follow";
import { call, errMsg } from "../lib/rpc";
import { host, nav, useApp } from "../lib/store";
import { cardOf, listShown, noSuchCommand, onPhoneClock, ordered, pollAfter, stateText, summaryText, sessionLife, wroteText, type Agent, type Life, type SubAgentList } from "../lib/subagents";
import { ErrorBox, Loading, OfflineNote, Screen, Sheet, Spinner } from "../ui";
import { EditedFiles } from "./agentchat";
import { Conversation } from "./claudechat";
import { EarlierButton, useSessionChat } from "./sessionchat";

/** The sub-agents of a chat's session, for its row, its step cards and an agent's page. */
export interface Helpers {
  /** Running ones first, then the newest. */
  agents: Agent[];
  /** All the session has (the computer lists the 200 written last). */
  total: number;
  /** The agent a tool call started. */
  byCall: (toolUseId: string) => Agent | undefined;
  /** DevCat on the computer is too old to tell. */
  old: boolean;
  online: boolean;
  open: (agentId: string) => void;
}

const useOnline = () => useApp((s) => s.conn[s.current ?? ""]?.state === "online");

/** The computer each held run is on: another one may be selected when it's let go of. */
const runOn = new Map<string, string>();
const hold = runHolds((runId) => {
  const id = runOn.get(runId);
  runOn.delete(runId);
  if (id) void call(id, "claude_detach", { runId }).catch(() => {});
});
/** Hold a phone's Claude Code run while a screen follows it (a chat, or an agent's page from it). */
export function holdRun(runId: string): () => void {
  const id = useApp.getState().current;
  if (id && !runOn.has(runId)) runOn.set(runId, id);
  return hold(runId);
}

/** Follow the run `runId` while this screen is there, and again after the connection was away. */
function useFollow(runId: string | undefined, online: boolean) {
  useEffect(() => (runId ? holdRun(runId) : undefined), [runId]);
  useEffect(() => {
    if (!online || !runId) return;
    const attach = () => void host("claude_attach", { runId }).catch(() => {}); // it ended meanwhile
    const onVis = () => { if (!document.hidden) attach(); };
    attach();
    document.addEventListener("visibilitychange", onVis);
    return () => document.removeEventListener("visibilitychange", onVis);
  }, [runId, online]);
}

/** [`sessionLife`] from the lists of the selected computer. */
export function useSessionLife(sessionId: string | null, pty?: string): { life: Life; working: boolean } {
  const loaded = useApp((s) => s.loaded);
  const terms = useApp((s) => s.terms);
  const agents = useApp((s) => s.agents);
  const runs = useApp((s) => s.claudeRuns);
  return sessionLife(sessionId, pty, { loaded, terms, agents, runs });
}

/** Ask the computer for the session's sub-agents while `on` (the chat is seen and online): every
 *  5 s while one runs or the session works (`working`), else every 20 s. `runId`: the phone's run
 *  the screen follows, which an agent's page opened from here follows too. */
export function useSubAgents(cwd: string, sessionId: string | null, on: boolean, life: Life, working: boolean, pty?: string, runId?: () => string | null): Helpers {
  const [got, setGot] = useState<{ id: string; list: SubAgentList; skew: number } | null>(null);
  const [old, setOld] = useState(false);
  const online = useOnline();
  const asked = useRef(0);
  /** The computer's clock against the phone's: kept while it holds, so that times don't jitter. */
  const skew = useRef<number | null>(null);
  /** What the last answer that was drawn shows ([`listShown`]). */
  const drawn = useRef("");
  const now = useRef({ life, working });
  now.current = { life, working };
  /** Ask now, or as soon as 5 s have passed since the last time. */
  const soon = useRef(() => {});

  // it may have been updated while it was away
  useEffect(() => { if (!online) setOld(false); }, [online]);
  useEffect(() => {
    if (!on || !sessionId || old) return;
    let over = false;
    let busy = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const later = (ms: number) => {
      clearTimeout(timer);
      timer = setTimeout(() => void read(), ms);
    };
    const read = async () => {
      if (over || busy || document.hidden) return;
      busy = true;
      asked.current = Date.now();
      const { life, working } = now.current;
      let wait = pollAfter(false, working);
      try {
        const r = await host<SubAgentList>("claude_subagents", { cwd, sessionId });
        if (over) return;
        const off = Date.now() - r.nowMs;
        if (skew.current === null || Math.abs(off - skew.current) > 5000) skew.current = off;
        const list = onPhoneClock(r, r.nowMs + skew.current);
        const since = life.since ? life.since + skew.current : life.since;
        const states = ordered(list.agents, { ...life, since }, Date.now());
        // the screen is drawn again only when what it shows of the list changed (by the answer, or
        // by time passing: a quiet agent stops reading as running)
        const shows = `${sessionId}\n${listShown(list.total, states, Date.now())}`;
        if (shows !== drawn.current) {
          drawn.current = shows;
          setGot({ id: sessionId, list, skew: skew.current });
        }
        // the session's state as it is now: it may have changed while the computer answered
        wait = pollAfter(states.some((h) => h.state === "running"), now.current.working);
      } catch (e) {
        if (noSuchCommand(errMsg(e))) {
          if (!over) setOld(true);
          return;
        }
        // no transcript yet, or a passing failure: what's there stays
      } finally {
        busy = false;
      }
      if (!over) later(wait);
    };
    // at most one in 5 s, whatever asks for it
    soon.current = () => later(Math.max(0, asked.current + 5000 - Date.now()));
    soon.current();
    const onVis = () => { if (!document.hidden) soon.current(); };
    document.addEventListener("visibilitychange", onVis);
    return () => {
      over = true;
      clearTimeout(timer);
      soon.current = () => {};
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [cwd, sessionId, on, old]);
  // a turn that starts or ends may start or finish an agent: not after the slow pace's wait
  useEffect(() => { soon.current(); }, [working]);

  const mine = got && got.id === sessionId ? got : null;
  // worked out again with the screen, and by each answer that changes what's shown
  const since = life.since && mine ? life.since + mine.skew : life.since;
  const agents = mine ? ordered(mine.list.agents, { live: life.live, since }, Date.now()) : [];
  return {
    agents,
    total: mine?.list.total ?? 0,
    byCall: (id) => agents.find((h) => h.a.toolUseId === id),
    old,
    online,
    open: (agentId) => sessionId && nav.push({ s: "subagent", cwd, sessionId, agentId, pty, runId: runId?.() ?? undefined }),
  };
}

/** `helpers` as the conversation's step cards get it: the same one until a card would look different
 *  ([`cardOf`]), so that the conversation isn't drawn again for a list that only says it wrote more. */
export function useCardHelpers(helpers: Helpers | undefined): Helpers | undefined {
  const now = Date.now();
  const key = helpers ? JSON.stringify([helpers.old, helpers.online, helpers.agents.map((h) => cardOf(h, now))]) : "";
  const open = useRef(helpers?.open);
  open.current = helpers?.open;
  // eslint-disable-next-line react-hooks/exhaustive-deps
  return useMemo(() => helpers && { ...helpers, open: (id: string) => open.current?.(id) }, [key]);
}

/** The time, ticking each `every` ms while `on` and the page is seen. Only for a part of its own:
 *  whatever holds it is drawn at each tick. */
function useNow(on: boolean, every = 1000): number {
  const [, tick] = useState(0);
  useEffect(() => {
    if (!on) return;
    const t = setInterval(() => { if (!document.hidden) tick((n) => n + 1); }, every);
    return () => clearInterval(t);
  }, [on, every]);
  return Date.now();
}

function StateIcon({ h, online }: { h: Agent; online: boolean }) {
  if (h.state === "running" && online) return <Spinner className="size-4" />;
  if (h.state === "finished") return <Check className="size-4 text-ok" />;
  if (h.state === "stopped") return <Ban className="size-4 text-faint" />;
  return <Clock className="size-4 text-faint" />;
}

const kindOf = (h: Agent) => [h.a.agentType, h.a.model].filter(Boolean).join(" · ");

/** "3 sub-agents · 1 running", which opens the list. Nothing when the session has none. */
export function SubAgentsRow({ helpers }: { helpers: Helpers }) {
  const [open, setOpen] = useState(false);
  if (!helpers.total) return null;
  const running = helpers.online ? helpers.agents.filter((h) => h.state === "running").length : 0;
  return (
    <div className="px-3 pt-1">
      <button onClick={() => setOpen(true)} aria-haspopup="dialog" className="flex min-h-11 w-full items-center gap-2 rounded-xl border border-line bg-panel/70 px-3 py-2 text-left text-[12.5px] active:bg-hover">
        {running ? <Spinner className="size-3.5 shrink-0" /> : <Bot className="size-3.5 shrink-0 text-muted" />}
        <span className="min-w-0 truncate">{summaryText(helpers.total, running)}</span>
        <ChevronRight className="ml-auto size-3.5 shrink-0 text-faint" />
      </button>
      <AgentList open={open} onClose={() => setOpen(false)} helpers={helpers} />
    </div>
  );
}

function AgentList({ open, onClose, helpers }: { open: boolean; onClose: () => void; helpers: Helpers }) {
  const now = useNow(open && helpers.online);
  return (
    <Sheet open={open} onClose={onClose} title="Sub-agents">
      {!helpers.online && <p className="text-[12px] text-warn">Offline: as last seen.</p>}
      {helpers.total > helpers.agents.length && <p className="text-[12px] text-muted">The {helpers.agents.length} written last of {helpers.total}.</p>}
      {helpers.agents.map((h) => (
        <button key={h.a.id} data-agent={h.a.id} onClick={() => { onClose(); helpers.open(h.a.id); }} className="flex min-h-12 w-full items-start gap-2.5 rounded-xl bg-raised px-3 py-2.5 text-left active:bg-hover">
          <span className="mt-0.5 shrink-0"><StateIcon h={h} online={helpers.online} /></span>
          <span className="min-w-0 flex-1">
            <span className="line-clamp-2 font-semibold break-words">{h.a.description || "Sub-agent"}</span>
            {kindOf(h) && <span className="block truncate text-[11.5px] text-muted">{kindOf(h)}</span>}
            <span className="block text-[11.5px] text-muted tabular-nums">
              <span className={clsx(h.state === "running" && helpers.online && "font-semibold text-warn")}>{stateText(h, now, helpers.online)}</span>
              {wroteText(h, now) && ` · ${wroteText(h, now)}`}
            </span>
          </span>
          <ChevronRight className="mt-0.5 size-4 shrink-0 text-faint" />
        </button>
      ))}
    </Sheet>
  );
}

/** The task the agent got, above what it did. */
function Prompt({ text }: { text: string }) {
  const [all, setAll] = useState(false);
  const long = text.length > 500 || text.split("\n").length > 8;
  return (
    <div className="rounded-xl border border-line bg-raised px-3.5 py-2.5">
      <div className="mb-1 text-[10.5px] font-semibold tracking-wider text-faint uppercase">Prompt</div>
      <div className={clsx("selectable text-[13.5px] break-words whitespace-pre-wrap", long && !all && "max-h-40 overflow-hidden")}>{text}</div>
      {long && <button aria-expanded={all} onClick={() => setAll(!all)} className="-mb-2 flex min-h-11 items-center text-[13px] font-semibold text-accent">{all ? "Show less" : "Show the whole prompt"}</button>}
    </div>
  );
}

/** One sub-agent's transcript, drawn like the session's chat. View only. */
export function SubAgentPage({ cwd, sessionId, agentId, pty, runId }: { cwd: string; sessionId: string; agentId: string; pty?: string; /** The phone's chat it was opened from runs this. */ runId?: string }) {
  const online = useOnline();
  // the computer stops a run that's idle and unfollowed, and agents run on after its turn
  useFollow(runId, online);
  const { life, working } = useSessionLife(sessionId, pty);
  const helpers = useSubAgents(cwd, sessionId, online, life, working, pty, () => runId ?? null);
  const me = helpers.agents.find((h) => h.a.id === agentId);
  const running = online && me?.state === "running";
  const t = useSessionChat(cwd, sessionId, online, agentId);
  // no terminal pokes it: a timer while the agent runs, and once when the list says more was written
  const { poke } = t;
  useEffect(() => {
    if (!running) return;
    const timer = setInterval(poke, 2000);
    return () => clearInterval(timer);
  }, [running, poke]);
  useEffect(() => { poke(); }, [me?.a.writtenMs, me?.state, poke]);
  const chat = useMemo(() => t.chat && { ...t.chat, busy: !!running }, [t.chat, running]);

  return (
    <Screen title={me?.a.description || "Sub-agent"} sub={(me && kindOf(me)) || "Sub-agent"} scroll={false} className="flex flex-col">
      <OfflineNote className="mx-3 mt-2" />
      {t.error && <div className="p-3"><ErrorBox error={t.error} onRetry={t.poke} /></div>}
      {!chat ? !t.error && <Loading text="Opening the sub-agent…" /> : (
        <Conversation chat={chat} cwd={cwd} watchOnly onAnswer={() => {}} onSend={() => {}} whole helpers={helpers}
          top={<>{t.prompt && <Prompt text={t.prompt} />}<EarlierButton session={t} /></>}
          empty={<div className="py-6 text-center text-[12.5px] text-muted">{running ? "Nothing written yet." : "Nothing to show."}</div>} />
      )}
      {chat && <EditedFiles items={chat.items} cwd={cwd} partial={t.earlier} />}
      <AgentFooter h={me} online={online} />
    </Screen>
  );
}

/** How the agent is, under its page. Its own component: the time in it ticks, and the transcript
 *  above isn't drawn for that. */
function AgentFooter({ h, online }: { h: Agent | undefined; online: boolean }) {
  const running = online && h?.state === "running";
  // "wrote 3m ago" goes on too, more slowly
  const now = useNow(online && !!h, running ? 1000 : 15_000);
  return (
    <div className="shrink-0 px-3 pt-1.5 pb-2 text-center text-[12px] text-muted tabular-nums" data-agent-state={h?.state}>
      {h && <><span className={clsx(running && "font-semibold text-warn")}>{stateText(h, now, online)}</span>{wroteText(h, now) && ` · ${wroteText(h, now)}`}<br /></>}
      View only
    </div>
  );
}
