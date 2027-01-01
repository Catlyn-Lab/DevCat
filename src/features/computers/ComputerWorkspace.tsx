// Computers → a computer: the AI workspace of that computer. Its folder, the AI connection (account) for
// new chats, New chat / Terminal, what runs there now and the folder's past sessions, with
// the AI workspace's own pieces. Everything here is asked of the other computer (`computers::CALLS`).
import clsx from "clsx";
import { Check, FolderOpen, FolderSearch, History, Plus, RefreshCw, SquareTerminal, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent } from "react";
import { toast } from "sonner";
import { Button, IconButton, Select, Spin, Spinner } from "../../components/ui";
import { isRemote } from "../../lib/remotePath";
import type { AiProvider, AiSession, AiSessions, ClaudeProject, Project } from "../../lib/types";
import { ProviderButton } from "../claude/AiProviders";
import { KINDS, providerLabel } from "../claude/providers";
import { FolderButton, SectionHeader, under, useVisibleInterval } from "../claude/sidebar/parts";
import { SessionsList } from "../claude/sidebar/SessionsList";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { confirmDialog } from "../connections/dialogs";
import { relTime } from "../files/format";
import { connectionFor } from "../claude/history";
import { loadConversation, sessionsThere } from "../claude/conversation";
import { useWorkspace } from "../claude/sidebar/workspace";
import { callError, computersApi, type Computer } from "./api";
import { openAgent, openRunning, openShell } from "./open";
import {
  agentsMark, baseName, defaultProfile, launchModeArgs, launchModes, notSupported, programLabel, runningSessions, shortPath, sortRunning, startedBy, terminalProfiles, type AgentsAnswer, type RunningTerminal,
} from "./running";
import { useComputers } from "./store";
import { useRemoteWorkspace, useRemoteWorkspaces } from "./workspaces";

/** How often what runs there is asked for while the sidebar shows (the host doesn't log this call). */
const RUNNING_MS = 5000;

const byLastActive = (l: ClaudeProject[]) => l.filter((p) => !isRemote(p.cwd)).sort((a, b) => (b.lastActive ?? "").localeCompare(a.lastActive ?? ""));

export function ComputerWorkspace({ c }: { c: Computer }) {
  const { cwd, recent, providerId } = useRemoteWorkspace(c.id);
  const { setCwd, setProvider, setMode, forgetRecent } = useRemoteWorkspaces.getState();
  const bypass = useRemoteWorkspaces((s) => !!s.bypass[c.id]);
  const storedMode = useRemoteWorkspaces((s) => s.byId[c.id]?.mode);
  const mode = bypass ? "bypass" : (storedMode ?? "");
  const readonly = c.access === "readonly";
  const menu = useContextMenu();
  const call = useCallback(<T,>(cmd: string, args?: Record<string, unknown>) => computersApi.call<T>(c.id, cmd, args), [c.id]);

  const [home, setHome] = useState<string | null>(null);
  const [providers, setProviders] = useState<AiProvider[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  // its home folder and AI connections, and the first time a folder to start in: the last one used there
  useEffect(() => {
    if (readonly) return;
    let live = true;
    call<string | null>("home_dir").then((h) => { if (live) setHome(h); }, () => {});
    call<AiProvider[]>("ai_providers_list").then((l) => { if (live) setProviders(l); }, (e) => { if (live) { setProviders([]); setError(callError(e)); } });
    if (!useRemoteWorkspaces.getState().byId[c.id]?.cwd) {
      call<ClaudeProject[]>("claude_projects").then((l) => {
        const last = byLastActive(l)[0];
        if (live && last && !useRemoteWorkspaces.getState().byId[c.id]?.cwd) setCwd(c.id, last.cwd);
      }, () => {});
    }
    return () => { live = false; };
  }, [c.id, call, readonly, setCwd]);

  // ---- what runs there
  const [there, setThere] = useState<AgentsAnswer | null>(null);
  const [thereError, setThereError] = useState<string | null>(null);
  const loadRunning = useCallback(async () => {
    try {
      setThere(await call<AgentsAnswer>("agents"));
      setThereError(null);
    } catch (e) {
      setThereError(callError(e));
    }
  }, [call]);
  useEffect(() => { void loadRunning(); }, [loadRunning]);
  useVisibleInterval(() => void loadRunning(), RUNNING_MS);

  // ---- past sessions of the folder
  const agents = useMemo(() => terminalProfiles(providers ?? []), [providers]);
  const provider = agents.find((p) => p.id === providerId) ?? agents.find((p) => p.id === defaultProfile(agents));
  const modes = launchModes(provider?.kind ?? "");
  // another agent's choice may not exist for this one: it starts with its default then
  const shownMode = modes.some((m) => m.value === mode) ? mode : "";
  const chooseMode = async (next: string) => {
    if (next === "bypass") {
      const ok = await confirmDialog({
        title: `Bypass permissions on ${c.name}?`,
        message: `New and resumed chats there run commands and change files without asking. This stays on until you choose another one or close DevCat.`,
        confirmLabel: "Bypass permissions",
        danger: true,
      });
      if (!ok) return;
    }
    setMode(c.id, next);
  };
  const [sessions, setSessions] = useState<AiSession[] | null>(null);
  const [notes, setNotes] = useState<AiSessions["notes"]>([]);
  const [old, setOld] = useState<string | null>(null);
  const sessionKind = useWorkspace((s) => s.sessionKind) ?? null; // (the agent picked here says nothing about that computer)
  const setSessionKind = useWorkspace((s) => s.setSessionKind);
  const [sessErr, setSessErr] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [query, setQuery] = useState("");
  const [now, setNow] = useState(Date.now());
  const folder = useRef(cwd);
  folder.current = cwd;
  const loadSessions = useCallback(async () => {
    if (!cwd || readonly) return;
    setLoading(true);
    try {
      const l = await sessionsThere(c.id, c.name, cwd);
      if (folder.current !== cwd) return;
      setSessions(l.sessions);
      setNotes(l.notes);
      setOld(l.old ?? null);
      setSessErr(null);
    } catch (e) {
      if (folder.current !== cwd) return;
      const msg = callError(e);
      setSessErr(notSupported(msg) ? `DevCat on ${c.name}${c.appVersion ? ` (${c.appVersion})` : ""} is too old to list its sessions. Update it there. New chats and terminals work.` : msg);
    } finally {
      if (folder.current === cwd) { setLoading(false); setNow(Date.now()); }
    }
  }, [c.id, c.name, c.appVersion, cwd, readonly]);
  useEffect(() => { setSessions(null); setQuery(""); }, [cwd]);
  // Read again when an agent there started, ended or finished a turn, not on a timer: the other
  // computer writes each of these calls in its activity log.
  const mark = there ? agentsMark(there) : "";
  useEffect(() => { void loadSessions(); }, [loadSessions, mark]);

  const running = useMemo(() => runningSessions(there ?? {}), [there]);
  const status = useMemo(() => new Map((there?.agents ?? []).map((a) => [a.ptyId, a.status])), [there]);
  const titles = useMemo(() => new Map((sessions ?? []).map((s) => [s.id, s.title])), [sessions]);
  const sessionOf = useMemo(() => new Map([...running].map(([id, t]) => [t.id, id])), [running]);

  const blocked = (s: AiSession): string | null => {
    if (running.has(s.id)) return null;
    if (s.kind === "agent") return `DevCat Agent chats go on in DevCat on ${c.name}. You can read and copy it here.`;
    if (!s.resume.length) return `${KINDS[s.kind].label} can't go on with one past session. You can read and copy it here.`;
    return connectionFor(s, agents, provider?.id) ? null : `${c.name} has no ${KINDS[s.kind].label} connection to go on with this session: add one in DevCat → AI connections there. You can read and copy it here.`;
  };
  const openSession = (s: AiSession) => {
    // it runs there already: that terminal, not a second agent on the same session
    const t = running.get(s.id);
    const p = connectionFor(s, agents, provider?.id);
    if (t) openRunning(c, t);
    else if (cwd && p) openAgent(c, cwd, p, s, launchModeArgs(p, shownMode));
  };

  // ---- menus
  const folderMenu = async (e: MouseEvent) => {
    const at = under(e);
    const [projects, history] = await Promise.all([
      call<Project[]>("list_projects").catch(() => [] as Project[]),
      call<ClaudeProject[]>("claude_projects").catch(() => [] as ClaudeProject[]),
    ]);
    const go = (f: string) => () => setCwd(c.id, f);
    const item = (f: string): MenuItem => ({ label: shortPath(f, home), icon: <FolderOpen className="size-3.5" />, onClick: go(f) });
    const none: MenuItem[] = [{ label: "None found", disabled: true, onClick: () => {} }];
    const own = projects.flatMap((p) => (p.folders ?? []).filter((f) => !isRemote(f)).map((f): MenuItem => ({ label: `${p.name}  ·  ${shortPath(f, home)}`, icon: <FolderOpen className="size-3.5" />, onClick: go(f) })));
    const past = byLastActive(history).slice(0, 20).map((p): MenuItem => ({
      label: `${shortPath(p.cwd, home)}  ·  ${p.sessionCount} session${p.sessionCount === 1 ? "" : "s"}${p.lastActive ? ` · ${relTime(p.lastActive)}` : ""}`,
      icon: <History className="size-3.5" />, onClick: go(p.cwd),
    }));
    const others = recent.filter((r) => r !== cwd);
    menu.show(at, [
      { label: `Browse folders on ${c.name}…`, icon: <FolderSearch className="size-3.5" />, onClick: () => useComputers.setState({ browsing: c }) },
      { label: "Folders with Claude history", icon: <History className="size-3.5" />, submenu: past.length ? past : none },
      { label: "Project folders", icon: <FolderOpen className="size-3.5" />, submenu: own.length ? own : none },
      ...(others.length ? ["separator" as const, ...others.map(item), { label: "Clear recent folders", icon: <X className="size-3.5" />, onClick: () => forgetRecent(c.id) }] : []),
    ]);
  };
  const connectionMenu = (e: MouseEvent) => menu.show(under(e), [
    ...agents.map((p): MenuItem => ({
      label: `${providerLabel(p)}${p.name !== KINDS[p.kind].label ? ` (${KINDS[p.kind].label})` : ""}`,
      icon: p.id === provider?.id ? <Check className="size-3.5 text-accent" /> : <span className="size-3.5" />,
      onClick: () => setProvider(c.id, p.id),
    })),
    // DevCat Agent has no program to run in a terminal
    ...(providers ?? []).filter((p) => p.kind === "agent").map((p): MenuItem => ({ label: `${p.name}: only in DevCat on ${c.name}`, disabled: true, onClick: () => {} })),
  ]);
  const runningMenu = (e: MouseEvent, t: RunningTerminal) => menu.show(e, [
    { label: "Open", icon: <SquareTerminal className="size-3.5" />, onClick: () => openRunning(c, t) },
    ...(readonly ? [] : ["separator" as const, { label: `End on ${c.name}…`, icon: <X className="size-3.5" />, danger: true, onClick: () => void endThere(t) }]),
  ]);
  const endThere = async (t: RunningTerminal) => {
    const ok = await confirmDialog({
      title: `End it on ${c.name}?`,
      message: `${programLabel(t.program, KINDS)} in ${shortPath(t.cwd, home)}, started ${t.origin === "desktop" ? "in" : "by"} ${startedBy(t.origin, c.name)}. The program and what it started end there.`,
      confirmLabel: `End on ${c.name}`,
      danger: true,
    });
    if (!ok) return;
    await call("pty_close", { id: t.id }).catch((e) => toast.error(`Couldn't end it on ${c.name}: ${callError(e)}`));
    void loadRunning();
  };

  const [runOpen, setRunOpen] = useState(true);
  const [sessOpen, setSessOpen] = useState(true);
  const list = there?.terminals ? sortRunning(there.terminals) : null;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {readonly ? (
        <div className="shrink-0 border-t border-line px-3 py-2 text-[12px] text-warn">{c.hostName} paired this computer as read-only: you can watch its terminals, not start, type into or end one. Change it there: DevCat → Mobile → Paired devices → Full access.</div>
      ) : (
        <div className="shrink-0 border-t border-line px-2 py-1.5">
          <FolderButton
            icon={<FolderOpen className={clsx("size-4 shrink-0", cwd ? "text-accent" : "text-faint")} />}
            name={cwd ? baseName(cwd) : null}
            path={cwd && shortPath(cwd, home)}
            title={cwd ? `${cwd} on ${c.name}` : `Open a folder on ${c.name}`}
            onClick={(e) => void folderMenu(e)}
          />
          {provider && <ProviderButton className="max-w-full" name={providerLabel(provider)} title={`AI connection of ${c.name} for new chats and resumed sessions`} onClick={connectionMenu} />}
          {providers?.length === 0 && error && <div className="px-1.5 py-1 text-[11px] text-danger">{error}</div>}
          {modes.length > 0 && (
            <label className="mt-1 flex items-center gap-2 px-1.5 text-[11px] text-faint" title={`For new chats and resumed sessions on ${c.name}. Default adds no option: that computer's setting applies, but a resumed Codex chat keeps what it had last.`}>
              Permissions
              <Select className={clsx("h-6 min-w-0 flex-1 text-xs", shownMode === "bypass" && "border-danger/60 text-danger")} value={shownMode} onChange={(e) => void chooseMode(e.target.value)}>
                {modes.map((m) => <option key={m.value} value={m.value}>{m.label}</option>)}
              </Select>
            </label>
          )}
          {cwd && (
            <div className="mt-1 flex gap-1.5">
              <Button variant="primary" className="min-w-0 flex-1 justify-center" disabled={!provider} title={provider ? `Start ${provider.name} in this folder on ${c.name}` : `${c.name} has no coding agent set up: DevCat → AI connections there`} onClick={() => provider && openAgent(c, cwd, provider, undefined, launchModeArgs(provider, mode))}>
                <Plus className="size-3.5" /> New {!provider || provider.id === "claude" ? "" : `${provider.name} `}chat
              </Button>
              <Button className="shrink-0" title={`Open a shell in this folder on ${c.name}`} onClick={() => openShell(c, cwd)}><SquareTerminal className="size-3.5" /> Terminal</Button>
            </div>
          )}
        </div>
      )}

      <SectionHeader title="Running" open={runOpen} onToggle={() => setRunOpen(!runOpen)} count={list?.length} />
      {runOpen && (
        <div className={clsx("overflow-y-auto pb-1", // (it gives way to the sessions below, down to one terminal and a bit)
          readonly ? "min-h-0 flex-1" : sessOpen ? "max-h-[40%] min-h-14 shrink" : "min-h-0 shrink")}>
          {thereError && <div className="px-3 py-1 text-[12px] text-danger">{thereError}</div>}
          {!list && !thereError && <div className="flex items-center gap-2 px-3 py-1.5 text-[12px] text-faint"><Spinner className="size-3" /> Asking {c.name}…</div>}
          {list?.length === 0 && <div className="px-3 py-1.5 text-[12px] text-faint italic">No terminal is running there</div>}
          {list?.map((t) => (
            <RunningRow key={t.id} t={t} name={c.name} home={home} status={status.get(t.id)} title={titles.get(sessionOf.get(t.id) ?? "")} onOpen={() => openRunning(c, t)} onMenu={(e) => runningMenu(e, t)} />
          ))}
        </div>
      )}

      {!readonly && (
        <>
          <SectionHeader title="Sessions" open={sessOpen} onToggle={() => setSessOpen(!sessOpen)} count={sessions?.length}>
            <IconButton title="Refresh sessions" className="size-5.5" onClick={() => { void loadSessions(); void loadRunning(); }}><Spin icon={RefreshCw} spinning={loading} className="size-3.5" /></IconButton>
          </SectionHeader>
          {sessOpen && (
            <div className="flex min-h-36 flex-1 flex-col">
              {old && <div className="shrink-0 px-3 pb-1 text-[11px] text-warn">{old}</div>}
              <div className="min-h-0 flex-1">
              {!cwd ? <div className="px-3 py-1.5 text-[12px] text-faint">Open a folder to see its past sessions.</div>
                : <SessionsList cwd={cwd} sessions={sessions} notes={notes} error={sessErr} loading={loading} query={query} setQuery={setQuery} kind={sessionKind} setKind={setSessionKind} now={now}
                    elsewhere={{ id: c.id, name: c.name, providers: providers ?? [], blocked, onOpen: openSession, load: (s) => loadConversation({ cwd, computer: c.id, computerName: c.name }, s), running: (id) => { const t = running.get(id); return t ? statusText(status.get(t.id)) : null; } }} />}
              </div>
            </div>
          )}
        </>
      )}
      {menu.element}
    </div>
  );
}

const statusText = (s?: string) => (s === "working" ? "working" : s === "waiting" ? "needs you" : "open there");

function RunningRow({ t, name, home, status, title, onOpen, onMenu }: {
  t: RunningTerminal; name: string; home: string | null; status?: string; title?: string; onOpen: () => void; onMenu: (e: MouseEvent) => void;
}) {
  const label = programLabel(t.program, KINDS);
  const here = (t.tabsHere ?? 0) > 0;
  return (
    <button className="mx-1 flex w-[calc(100%-0.5rem)] flex-col rounded px-2 py-1 text-left hover:bg-hover/70" onClick={onOpen} onContextMenu={onMenu}
      title={`${label} in ${t.cwd}\nStarted ${t.origin === "desktop" ? "in" : "by"} ${startedBy(t.origin, name)}${t.viewers?.length ? `\nAlso shown on ${t.viewers.join(", ")}` : ""}`}>
      <span className="flex w-full items-center gap-1.5 text-[13px] text-fg/90">
        <span className={clsx("size-1.5 shrink-0 rounded-full", status === "working" ? "bg-accent" : status === "waiting" ? "bg-warn" : "bg-faint")} />
        <span className="truncate">{title?.trim() || `${label} · ${baseName(t.cwd)}`}</span>
      </span>
      <span className="flex w-full items-center gap-2 pl-3 text-[11px] text-faint">
        {status && status !== "idle" && <span className={clsx("shrink-0", status === "waiting" ? "text-warn" : "text-accent")}>{statusText(status)}</span>}
        <span className="truncate">{title ? `${label} · ` : ""}{shortPath(t.cwd, home)}</span>
        {here && <span className="shrink-0 text-muted">in a tab here</span>}
        <span className="ml-auto shrink-0">{t.mine ? "from here" : startedBy(t.origin, name)}</span>
      </span>
    </button>
  );
}
